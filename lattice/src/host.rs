mod server;

pub use server::ApiServer;

use crate::{
    grid::WorkflowEffects, gui, CancellationToken, Cell, Document, Error, ErrorKind, ProgramMode,
    ProgramStatus, Result, Value, Workbook,
};
use serde_json::{json, Value as Json};
use std::{
    cell::Cell as Counter,
    collections::{BTreeMap, VecDeque},
    path::{Path, PathBuf},
    sync::{mpsc, Arc, Condvar, Mutex, MutexGuard},
    thread,
    time::{Duration, Instant},
};

const RUN_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_ACTIVE: usize = 32;
const HISTORY: usize = 128;
const BODY_LIMIT: usize = 65_536;

#[derive(Clone)]
pub struct Host(Arc<Shared>);

struct Shared {
    state: Mutex<State>,
    progress: Condvar,
}

struct State {
    book: Document,
    observers: Vec<mpsc::SyncSender<u64>>,
    file_path: Option<PathBuf>,
    saved_revision: Option<u64>,
    next: u64,
    active: BTreeMap<Cell, u64>,
    jobs: BTreeMap<u64, Job>,
    completed: VecDeque<u64>,
    api_origin: Option<String>,
}

struct Job {
    cell: Cell,
    trigger: &'static str,
    wait: Option<Waiting>,
    done: Arc<Mutex<Option<Result<Value>>>>,
    token: CancellationToken,
}

#[derive(Clone, Copy)]
enum Waiting {
    Http,
    Program(u64),
}

impl Host {
    pub fn new(book: Workbook) -> Self {
        Self(Arc::new(Shared {
            state: Mutex::new(State {
                book: Document::from_single(book, "Sheet 1".into()),
                observers: Vec::new(),
                file_path: None,
                saved_revision: None,
                next: 1,
                active: BTreeMap::new(),
                jobs: BTreeMap::new(),
                completed: VecDeque::new(),
                api_origin: None,
            }),
            progress: Condvar::new(),
        }))
    }

    pub fn demo() -> Result<Self> {
        let mut book = gui::demo()?;
        book.set(book.cell(6, 8)?, Value::Text("处理请求".into()))?;
        book.set(book.cell(6, 9)?, Value::Text("倍率".into()))?;
        book.create_program(
            book.cell(7, 8)?,
            r#"
payload = workflow.input()
amount = 21
if payload != null {
    amount = workflow.json(payload, ["amount"])
}
return amount * workflow.wait(7, 9)
"#
            .trim(),
        )?;
        book.create_program(book.cell(7, 9)?, "return 2")?;
        Ok(Self::new(book))
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.0.state.lock().expect("workbook lock")
    }

    /// A coalescing notification channel. Consumers fetch the latest viewport.
    pub fn subscribe(&self) -> mpsc::Receiver<u64> {
        let (sender, receiver) = mpsc::sync_channel(1);
        let mut state = self.lock();
        let _ = sender.try_send(state.book.revision);
        state.observers.push(sender);
        receiver
    }

    pub fn open_file(&self, path: &Path) -> std::result::Result<u32, String> {
        let mut state = self.lock();
        if !state.active.is_empty() {
            return Err("finish or cancel active Programs before opening a workbook".into());
        }
        let mut book = crate::persistence::load(path).map_err(|e| e.to_string())?;
        if book.sheets().next().is_none() {
            book.create_sheet("Sheet 1").map_err(|e| e.to_string())?;
        }
        let id = book.sheets().next().expect("workbook has a sheet").0;
        book.revision = state.book.revision.saturating_add(1);
        state.saved_revision = Some(book.revision);
        state.book = book;
        state.file_path = Some(path.to_path_buf());
        state.jobs.clear();
        state.completed.clear();
        state.notify();
        Ok(id)
    }

    pub fn save_file(&self, path: Option<&Path>) -> std::result::Result<bool, String> {
        let mut state = self.lock();
        if !state.active.is_empty() {
            return Err("finish or cancel active Programs before saving".into());
        }
        let Some(path) = path.map(PathBuf::from).or_else(|| state.file_path.clone()) else {
            return Ok(false);
        };
        let revision = state.book.revision;
        crate::persistence::save(&path, &state.book).map_err(|e| e.to_string())?;
        state.file_path = Some(path);
        state.saved_revision = Some(revision);
        state.notify();
        Ok(true)
    }

    pub fn dispatch_gui(&self, request: &[u8]) -> Json {
        let Ok(mut request) = serde_json::from_slice::<gui::Request>(request) else {
            return json!({"error": {"kind": "Bridge", "message": "invalid workbook request"}});
        };
        let mut state = self.lock();
        let mut launch = None;
        let mut error = None;
        let sheet = request.sheet_id.unwrap_or(state.book.grid().scope);
        let cell = state
            .book
            .grid()
            .cell_on(sheet, request.selected[0], request.selected[1])
            .ok();
        let reset = matches!(
            request.action,
            gui::Action::NewWorkbook { .. } | gui::Action::ImportWorkbook { .. }
        );
        let removing = matches!(request.action, gui::Action::DeleteSheet);
        let restoring = matches!(request.action, gui::Action::Undo | gui::Action::Redo);
        if ((reset || restoring) && !state.active.is_empty())
            || (removing && state.active.keys().any(|cell| cell.sheet() == sheet))
        {
            return json!({"error":gui::describe_error(&busy())});
        }
        let before = state.book.revision;
        if matches!(request.action, gui::Action::CancelRun) {
            if let Some(job) = cell
                .and_then(|cell| state.active.get(&cell))
                .and_then(|id| state.jobs.get(id))
            {
                job.token.cancel();
                self.0.progress.notify_all();
                request.action = gui::Action::Inspect;
            }
        }
        match (cell, &request.action) {
            (_, gui::Action::Initialize { .. }) => request.action = gui::Action::Inspect,
            (Some(cell), gui::Action::Run)
                if state.book.grid().program_mode(cell) == Ok(ProgramMode::Manual) =>
            {
                request.action = gui::Action::Inspect;
                launch = Some(cell);
            }
            (
                Some(cell),
                gui::Action::Update { .. }
                | gui::Action::SetMode { .. }
                | gui::Action::ClearProgram
                | gui::Action::ChangeKind { .. },
            ) if state.active.contains_key(&cell) => {
                request.action = gui::Action::Inspect;
                error = Some(busy());
            }
            _ => {}
        }
        let mut response = gui::process_document(&mut state.book, request);
        if reset && response["error"].is_null() {
            state.saved_revision = None;
            state.file_path = None;
            state.jobs.clear();
            state.completed.clear();
        }
        if before != state.book.revision {
            state.notify();
        }
        if response["error"].is_null() {
            if let Some(cell) = launch {
                match self.start(&mut state, cell, Value::Null, "workbook") {
                    Ok(id) => {
                        response["run_id"] = json!(id);
                        response["selected"]["status"] = json!("running");
                        response["selected"]["program_error"] = Json::Null;
                        for shown in response["cells"].as_array_mut().into_iter().flatten() {
                            if shown["x"] == cell.x() && shown["y"] == cell.y() {
                                shown["status"] = json!("running");
                            }
                        }
                    }
                    Err(failure) => error = Some(failure),
                }
            }
            if let Some(error) = error {
                response["error"] = gui::describe_error(&error);
            }
        }
        response["api_origin"] = json!(state.api_origin);
        response["history_locked"] = json!(!state.active.is_empty());
        response["file_path"] = json!(state.file_path);
        response["saved"] = json!(state.saved_revision == Some(state.book.revision));
        response["revision"] = json!(state.book.revision);
        response["host_runs"] = json!(state
            .completed
            .iter()
            .rev()
            .take(24)
            .filter_map(|id| {
                let job = state.jobs.get(id)?;
                let result = job.done.lock().expect("run result");
                let outcome = result.as_ref()?;
                Some(json!({
                    "id": id, "program": coordinate(job.cell), "sheet_id": job.cell.sheet(), "trigger": job.trigger,
                    "cancelled": outcome.as_ref().is_err_and(|error| error.kind == ErrorKind::Cancelled),
                    "error": outcome.as_ref().err().filter(|error|error.kind != ErrorKind::Cancelled).map(gui::describe_error),
                }))
            })
            .collect::<Vec<_>>());
        if let Some(cell) = cell.filter(|_| response["selected"].is_object()) {
            if let Some(id) = state.active.get(&cell) {
                response["selected"]["run"] = self.describe_job(&state, *id);
            }
            if let Some((id, job)) = state.completed.iter().rev().find_map(|id| {
                let job = state.jobs.get(id)?;
                (job.cell == cell).then_some((id, job))
            }) {
                response["selected"]["last_run"] = json!({ "id": id, "trigger": job.trigger });
            }
        }
        response
    }

    fn start(
        &self,
        state: &mut State,
        cell: Cell,
        input: Value,
        trigger: &'static str,
    ) -> Result<u64> {
        if state.book.grid().program_mode(cell)? != ProgramMode::Manual {
            return Err(Error::new(
                ErrorKind::InvalidProgramState,
                "workflow runs require a manual Program",
            ));
        }
        if state.active.contains_key(&cell) {
            return Err(busy());
        }
        if state.active.len() >= MAX_ACTIVE {
            return Err(Error::new(
                ErrorKind::ResourceLimit,
                "too many active workflow runs",
            ));
        }
        let id = state.next;
        state.next += 1;
        let snapshot = state.book.grid().clone();
        let token = CancellationToken::default();
        let run_token = token.clone();
        let host = self.clone();
        let done = Arc::new(Mutex::new(None));
        let job = Job {
            cell,
            trigger,
            wait: None,
            done: done.clone(),
            token,
        };
        thread::Builder::new()
            .name(format!("lattice-run-{id}"))
            .stack_size(4 * 1024 * 1024)
            .spawn(move || {
                let effects = Effects {
                    host: host.clone(),
                    id,
                    input,
                    deadline: Instant::now() + RUN_TIMEOUT,
                    calls: Counter::new(0),
                    token: run_token.clone(),
                };
                let attempt =
                    snapshot.evaluate_with_cancellation(cell, Some(&effects), Some(&run_token));
                let mut state = host.lock();
                let result = if run_token.is_cancelled() {
                    state.book.grid_mut().cancel_active_run(cell);
                    Err(Error::new(
                        ErrorKind::Cancelled,
                        "Program execution cancelled",
                    ))
                } else {
                    attempt.and_then(|attempt| {
                        state
                            .book
                            .grid_mut()
                            .commit_host_run(cell, &snapshot, attempt)
                    })
                };
                state.changed();
                *done.lock().expect("run result") = Some(result);
                state.active.remove(&cell);
                state.completed.push_back(id);
                if state.completed.len() > HISTORY {
                    let oldest = state.completed.pop_front().expect("history entry");
                    state.jobs.remove(&oldest);
                }
                host.0.progress.notify_all();
            })
            .map_err(|error| Error::new(ErrorKind::ResourceLimit, error.to_string()))?;
        state.active.insert(cell, id);
        state.jobs.insert(id, job);
        state
            .book
            .grid_mut()
            .mark_host_run(cell, ProgramStatus::Running);
        state.changed();
        Ok(id)
    }

    fn describe_job(&self, state: &State, id: u64) -> Json {
        let Some(job) = state.jobs.get(&id) else {
            return Json::Null;
        };
        let done = job.done.lock().expect("run result");
        let (status, result, error) = match done.as_ref() {
            Some(Ok(value)) => ("succeeded", describe_value(value), Json::Null),
            Some(Err(error)) if error.kind == ErrorKind::Cancelled => {
                ("cancelled", Json::Null, Json::Null)
            }
            Some(Err(error)) => ("failed", Json::Null, gui::describe_error(error)),
            None if job.wait.is_some() => ("waiting", Json::Null, Json::Null),
            None => ("running", Json::Null, Json::Null),
        };
        let waiting = job.wait.map(|reason| match reason {
            Waiting::Http => json!({"kind": "http"}),
            Waiting::Program(target) => json!({
                "kind": "program", "id": target, "cell": state.jobs.get(&target).map(|job| coordinate(job.cell))
            }),
        });
        json!({
            "id": id, "cell": coordinate(job.cell), "trigger": job.trigger,
            "status": status, "waiting": waiting, "result": result, "error": error,
        })
    }
}

impl State {
    fn notify(&mut self) {
        let revision = self.book.revision;
        self.observers.retain(|observer| {
            !matches!(
                observer.try_send(revision),
                Err(mpsc::TrySendError::Disconnected(_))
            )
        });
    }

    fn changed(&mut self) {
        self.book.change_revision();
        self.notify();
    }

    fn set_waiting(&mut self, id: u64, waiting: Option<Waiting>) {
        let job = self.jobs.get_mut(&id).expect("active run");
        job.wait = waiting;
        let status = if waiting.is_some() {
            ProgramStatus::Waiting
        } else {
            ProgramStatus::Running
        };
        self.book.grid_mut().mark_host_run(job.cell, status);
        self.changed();
    }
}

struct Effects {
    host: Host,
    id: u64,
    input: Value,
    deadline: Instant,
    calls: Counter<u32>,
    token: CancellationToken,
}

impl Effects {
    fn begin(&self) -> Result<Duration> {
        self.calls.set(self.calls.get() + 1);
        if self.calls.get() > 32 {
            return Err(Error::new(
                ErrorKind::ResourceLimit,
                "too many workflow effects in one run",
            ));
        }
        self.remaining()
    }

    fn remaining(&self) -> Result<Duration> {
        if self.token.is_cancelled() {
            return Err(Error::new(
                ErrorKind::Cancelled,
                "Program execution cancelled",
            ));
        }
        self.deadline
            .checked_duration_since(Instant::now())
            .ok_or_else(|| {
                Error::new(
                    ErrorKind::WorkflowTimeout,
                    "workflow wait exceeded the run deadline",
                )
            })
    }
}

impl WorkflowEffects for Effects {
    fn input(&self) -> Value {
        self.input.clone()
    }

    fn wait(&self, cell: Cell) -> Result<Value> {
        self.begin()?;
        let mut state = self.host.lock();
        let id = if let Some(id) = state.active.get(&cell) {
            *id
        } else {
            self.host.start(&mut state, cell, Value::Null, "program")?
        };
        let mut route = vec![self.id];
        let mut next = id;
        loop {
            route.push(next);
            if next == self.id {
                let cells = route
                    .into_iter()
                    .map(|id| {
                        let cell = state.jobs[&id].cell;
                        format!("({}, {})", cell.x(), cell.y())
                    })
                    .collect::<Vec<_>>();
                return Err(Error::new(ErrorKind::WorkflowDeadlock, cells.join(" → ")));
            }
            match state.jobs.get(&next).and_then(|job| job.wait) {
                Some(Waiting::Program(target)) => next = target,
                _ => break,
            }
        }
        let done = state.jobs[&id].done.clone();
        state.set_waiting(self.id, Some(Waiting::Program(id)));
        let result = loop {
            if let Some(result) = done.lock().expect("run result").as_ref() {
                break result.clone();
            }
            let remaining = match self.remaining() {
                Ok(remaining) => remaining,
                Err(error) => break Err(error),
            };
            (state, _) = self
                .host
                .0
                .progress
                .wait_timeout(state, remaining)
                .expect("workbook lock");
        };
        state.set_waiting(self.id, None);
        result
    }

    fn http(&self, url: &str, body: Option<&str>) -> Result<Value> {
        let timeout = self.begin()?;
        if body.is_some_and(|text| text.len() > BODY_LIMIT) {
            return Err(Error::new(
                ErrorKind::ResourceLimit,
                "HTTP request body exceeds 64 KiB",
            ));
        }
        let uri = url.parse::<ureq::http::Uri>().map_err(network)?;
        if !matches!(uri.scheme_str(), Some("http" | "https"))
            || uri
                .authority()
                .is_none_or(|host| host.as_str().contains('@'))
        {
            return Err(network(
                "expected an absolute HTTP or HTTPS URL without credentials",
            ));
        }
        self.host.lock().set_waiting(self.id, Some(Waiting::Http));
        let result = request(uri, body, timeout);
        self.host.lock().set_waiting(self.id, None);
        result
    }
}

fn request(uri: ureq::http::Uri, body: Option<&str>, timeout: Duration) -> Result<Value> {
    let agent = ureq::Agent::config_builder()
        .timeout_global(Some(timeout))
        .max_redirects(0)
        .max_redirects_will_error(false)
        .proxy(None)
        .http_status_as_error(false)
        .build()
        .new_agent();
    let result = match body {
        Some(text) => agent
            .post(uri)
            .header("Content-Type", "application/json")
            .send(text),
        None => agent.get(uri).call(),
    };
    let mut response = result.map_err(http_error)?;
    let status = response.status().as_u16();
    let mut bytes = Vec::new();
    use std::io::Read;
    response
        .body_mut()
        .as_reader()
        .take(BODY_LIMIT as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| {
            if error.kind() == std::io::ErrorKind::TimedOut {
                Error::new(
                    ErrorKind::WorkflowTimeout,
                    "HTTP response deadline exceeded",
                )
            } else {
                network(error)
            }
        })?;
    if bytes.len() > BODY_LIMIT {
        return Err(Error::new(
            ErrorKind::ResourceLimit,
            "HTTP response body exceeds 64 KiB",
        ));
    }
    let text = String::from_utf8(bytes).map_err(network)?;
    Ok(Value::Array(
        vec![i64::from(status).into(), Value::Text(text.into())].into(),
    ))
}

fn http_error(error: ureq::Error) -> Error {
    match error {
        ureq::Error::Timeout(_) => Error::new(ErrorKind::WorkflowTimeout, "HTTP deadline exceeded"),
        error => network(error),
    }
}

fn network(error: impl std::fmt::Display) -> Error {
    Error::new(ErrorKind::Network, error.to_string())
}

fn busy() -> Error {
    Error::new(
        ErrorKind::InvalidProgramState,
        "Program already has an active run",
    )
}

fn coordinate(cell: Cell) -> [u32; 2] {
    [cell.x(), cell.y()]
}

fn describe_value(value: &Value) -> Json {
    match value {
        Value::Null => json!({"kind": "null", "value": null}),
        Value::Bool(value) => json!({"kind": "bool", "value": value}),
        Value::Number(value) => json!({"kind": "number", "value": value.to_string()}),
        Value::Text(value) => json!({"kind": "text", "value": value.as_ref()}),
        Value::Array(items) => json!({
            "kind": "array", "value": items.iter().map(describe_value).collect::<Vec<_>>(),
        }),
        value => json!({"kind": "display", "value": value.to_string()}),
    }
}
