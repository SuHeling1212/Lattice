use super::{
    Cell, CellEdit, Execution, PendingContent, ProgramStatus, Workbook, WorkflowEffects,
    MAX_SELECTION,
};
use crate::{clock::Deadline, language, Error, ErrorKind, Result, Value};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProgramMode {
    #[default]
    Manual,
    Reactive,
}

impl ProgramMode {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Manual => "manual",
            Self::Reactive => "reactive",
        }
    }
}

#[derive(Default)]
struct WorkflowChanges {
    values: Vec<Cell>,
    initialize_reactive: Vec<Cell>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunEvent {
    pub program: Cell,
    pub triggers: Vec<Cell>,
    pub changed: bool,
    pub error: Option<Error>,
}

const MAX_WAVE_RUNS: usize = 256;

pub(crate) struct RunAttempt {
    result: Result<Value>,
    edits: BTreeMap<Cell, CellEdit>,
    reads: BTreeSet<Cell>,
    selection: super::Selection,
}

impl Workbook {
    pub fn program_mode(&self, cell: Cell) -> Result<ProgramMode> {
        Ok(self.program(cell)?.mode)
    }

    pub fn program_dependencies(&self, cell: Cell) -> Result<impl Iterator<Item = Cell> + '_> {
        Ok(self.program(cell)?.reads.iter().copied())
    }

    pub fn program_dependents(&self, cell: Cell) -> Result<impl Iterator<Item = Cell> + '_> {
        self.check_cell(cell)?;
        Ok(self.watchers.get(&cell).into_iter().flatten().copied())
    }

    pub fn program_error(&self, cell: Cell) -> Result<Option<&Error>> {
        Ok(self.program(cell)?.error.as_ref())
    }

    pub fn program_triggers(&self, cell: Cell) -> Result<&[Cell]> {
        Ok(&self.program(cell)?.triggers)
    }

    pub(crate) fn clear_run_events(&mut self) {
        self.events.clear();
    }

    pub fn run_events(&self) -> &[RunEvent] {
        &self.events
    }

    pub fn set_program_mode(&mut self, cell: Cell, mode: ProgramMode) -> Result<()> {
        let program = self.program(cell)?;
        program.check_inactive()?;
        let previous = program.mode;
        self.events.clear();
        if previous == mode {
            return Ok(());
        }
        self.unwatch(cell);
        let program = self.programs.get_mut(&cell).expect("validated Program");
        program.change_mode(mode);
        if mode == ProgramMode::Reactive {
            self.run(cell)?;
        } else {
            self.watch(cell);
        }
        Ok(())
    }

    pub fn run(&mut self, cell: Cell) -> Result<Value> {
        self.program(cell)?;
        self.events.clear();
        let (output, changed) = self.run_once(cell, Vec::new())?;
        self.schedule_wave(changed);
        Ok(output)
    }

    fn run_once(&mut self, cell: Cell, triggers: Vec<Cell>) -> Result<(Value, WorkflowChanges)> {
        let attempt = self.evaluate_program(cell, None)?;
        self.finish_run(cell, triggers, attempt)
    }

    pub(crate) fn evaluate_program(
        &self,
        cell: Cell,
        effects: Option<&dyn WorkflowEffects>,
    ) -> Result<RunAttempt> {
        let program = self.program(cell)?;
        let reactive = program.mode == ProgramMode::Reactive;
        let mut execution = Execution {
            workbook: self,
            owner: cell,
            edits: BTreeMap::new(),
            reads: BTreeSet::new(),
            selection: program.selection.clone(),
            reactive,
            effects: if reactive { None } else { effects },
        };
        let result = language::execute(&program.code, &mut execution);
        Ok(RunAttempt {
            result,
            edits: execution.edits,
            reads: execution.reads,
            selection: execution.selection,
        })
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn mark_host_run(&mut self, cell: Cell, status: ProgramStatus) {
        if let Some(program) = self.programs.get_mut(&cell) {
            program.status = status;
            program.error = None;
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn commit_host_run(
        &mut self,
        cell: Cell,
        snapshot: &Self,
        mut attempt: RunAttempt,
    ) -> Result<Value> {
        if attempt.result.is_ok() {
            let value_changed = |target: &Cell| {
                self.get_ref(*target) != snapshot.get_ref(*target)
                    || self.programs.contains_key(target) != snapshot.programs.contains_key(target)
            };
            let conflicts = attempt.reads.iter().any(value_changed)
                || attempt.edits.iter().any(|(target, edit)| {
                    let color_changed = edit.colors.is_some()
                        && self.cell_colors(*target) != snapshot.cell_colors(*target);
                    let content_changed = edit.content.is_some()
                        && (value_changed(target)
                            || self
                                .programs
                                .get(target)
                                .zip(snapshot.programs.get(target))
                                .is_some_and(|(current, old)| !current.unchanged_from(old)));
                    color_changed || content_changed
                });
            if conflicts {
                attempt.result = Err(Error::new(
                    ErrorKind::WorkflowConflict,
                    "a cell read or written by this run changed while it was executing",
                ));
            }
        }
        self.events.clear();
        let (output, changed) = self.finish_run(cell, Vec::new(), attempt)?;
        self.schedule_wave(changed);
        Ok(output)
    }

    fn finish_run(
        &mut self,
        cell: Cell,
        triggers: Vec<Cell>,
        attempt: RunAttempt,
    ) -> Result<(Value, WorkflowChanges)> {
        let RunAttempt {
            result,
            edits,
            mut reads,
            selection,
        } = attempt;
        let reactive = self.program(cell)?.mode == ProgramMode::Reactive;
        let result = result.and_then(|value| {
            if reactive {
                if let Some(route) = self.cycle_from(cell, &reads) {
                    return Err(Error::new(
                        ErrorKind::DependencyCycle,
                        format!("reactive dependency cycle: {}", coordinate_path(route)),
                    ));
                }
            }
            Ok(value)
        });
        self.unwatch(cell);
        match result {
            Ok(value) => {
                let mut changed = WorkflowChanges::default();
                for (target, edit) in edits {
                    if let Some(colors) = edit.colors {
                        self.store_cell_colors(target, colors);
                    }
                    match edit.content {
                        Some(PendingContent::Value(entry)) => {
                            if self.get_ref(target) != &entry || self.programs.contains_key(&target)
                            {
                                changed.values.push(target);
                            }
                            if self.programs.contains_key(&target) {
                                self.unwatch(target);
                                self.programs.remove(&target);
                            }
                            self.insert(target, entry);
                        }
                        Some(PendingContent::Program(program)) => {
                            let existed = self.programs.contains_key(&target);
                            if !existed || self.get_ref(target) != &program.result {
                                changed.values.push(target);
                            }
                            if existed {
                                self.unwatch(target);
                            }
                            if edit.initialize_reactive {
                                changed.initialize_reactive.push(target);
                            }
                            self.values.remove(&target);
                            self.programs.insert(target, *program);
                            self.watch(target);
                        }
                        None => {}
                    }
                }
                let program = self.programs.get_mut(&cell).expect("validated Program");
                let output_changed = program.result != value;
                program.result = value.clone();
                program.has_result = true;
                program.selection = selection;
                program.status = ProgramStatus::Idle;
                program.error = None;
                program.triggers.clone_from(&triggers);
                program.reads = reads;
                program.retry_reads.clear();
                if output_changed {
                    changed.values.push(cell);
                }
                self.watch(cell);
                self.events.push(RunEvent {
                    program: cell,
                    triggers,
                    changed: output_changed,
                    error: None,
                });
                Ok((value, changed))
            }
            Err(error) => {
                reads.remove(&cell);
                let program = self.programs.get_mut(&cell).expect("validated Program");
                program.status = ProgramStatus::Failed;
                program.error = Some(error.clone());
                program.triggers.clone_from(&triggers);
                if reactive {
                    program.retry_reads = reads;
                }
                self.watch(cell);
                self.events.push(RunEvent {
                    program: cell,
                    triggers,
                    changed: false,
                    error: Some(error.clone()),
                });
                Err(error)
            }
        }
    }

    pub(super) fn cycle_from(&self, cell: Cell, reads: &BTreeSet<Cell>) -> Option<Vec<Cell>> {
        let mut stack = reads
            .iter()
            .copied()
            .map(|input| (input, cell))
            .collect::<Vec<_>>();
        let mut parents = BTreeMap::new();
        while let Some((input, parent)) = stack.pop() {
            if input == cell {
                let mut route = vec![cell, parent];
                while *route.last()? != cell {
                    route.push(*parents.get(route.last()?)?);
                }
                route.reverse();
                return Some(route);
            }
            if parents.contains_key(&input) {
                continue;
            }
            parents.insert(input, parent);
            if let Some(program) = self
                .programs
                .get(&input)
                .filter(|p| p.mode == ProgramMode::Reactive)
            {
                stack.extend(program.reads.iter().copied().map(|next| (next, input)));
            }
        }
        None
    }

    /// Removes the program and its subscriptions, keeping the cell's formatting.
    pub fn clear_program(&mut self, cell: Cell) -> Result<()> {
        self.program(cell)?;
        self.replace_with_value(cell, Value::Null)
    }

    pub(crate) fn replace_with_value(&mut self, cell: Cell, value: Value) -> Result<()> {
        self.check_cell(cell)?;
        if let Some(program) = self.programs.get(&cell) {
            program.check_inactive()?;
            self.events.clear();
            self.unwatch(cell);
            self.programs.remove(&cell);
            self.insert(cell, value);
            self.schedule(vec![cell]);
            Ok(())
        } else {
            self.set(cell, value)
        }
    }

    fn unwatch(&mut self, cell: Cell) {
        let program = &self.programs[&cell];
        for dependency in program.reads.union(&program.retry_reads) {
            if let Some(watchers) = self.watchers.get_mut(dependency) {
                watchers.remove(&cell);
                if watchers.is_empty() {
                    self.watchers.remove(dependency);
                }
            }
        }
    }

    pub(super) fn watch(&mut self, cell: Cell) {
        let program = &self.programs[&cell];
        for dependency in program.reads.union(&program.retry_reads) {
            if *dependency != cell {
                self.watchers.entry(*dependency).or_default().insert(cell);
            }
        }
    }

    fn enqueue(&mut self, changed: Vec<Cell>, pending: &mut BTreeMap<Cell, BTreeSet<Cell>>) {
        for source in changed {
            if let Some(targets) = self.watchers.get(&source) {
                for target in targets {
                    let program = self.programs.get_mut(target).expect("indexed Program");
                    if program.mode == ProgramMode::Reactive {
                        pending.entry(*target).or_default().insert(source);
                    } else if !matches!(program.status, ProgramStatus::Running | ProgramStatus::Waiting) {
                        program.status = ProgramStatus::Pending;
                    }
                }
            }
        }
    }

    pub(super) fn schedule(&mut self, changed: Vec<Cell>) {
        self.schedule_wave(WorkflowChanges {
            values: changed,
            ..WorkflowChanges::default()
        });
    }

    fn schedule_wave(&mut self, changes: WorkflowChanges) {
        let mut pending = BTreeMap::new();
        for cell in changes.initialize_reactive {
            pending.insert(cell, BTreeSet::new());
        }
        self.enqueue(changes.values, &mut pending);
        let deadline = Deadline::start();
        let mut remaining = MAX_WAVE_RUNS;
        while !pending.is_empty() && remaining > 0 && !deadline.expired() {
            let next = pending
                .keys()
                .copied()
                .find(|cell| !self.has_pending_upstream(*cell, &pending))
                .expect("committed reactive metadata is acyclic");
            let causes = pending.remove(&next).expect("selected scheduled Program");
            remaining -= 1;
            if let Ok((_, changes)) = self.run_once(next, causes.into_iter().collect()) {
                self.enqueue(changes.values, &mut pending);
            }
        }
        if !pending.is_empty() {
            for (cell, triggers) in pending {
                let error = Error::new(
                    ErrorKind::ResourceLimit,
                    "reactive execution wave exceeded its budget",
                );
                let program = self.programs.get_mut(&cell).expect("scheduled Program");
                program.status = ProgramStatus::Failed;
                program.error = Some(error.clone());
                let triggers: Vec<_> = triggers.into_iter().collect();
                program.triggers.clone_from(&triggers);
                self.events.push(RunEvent {
                    program: cell,
                    triggers,
                    changed: false,
                    error: Some(error),
                });
            }
        }
    }

    fn has_pending_upstream(&self, cell: Cell, pending: &BTreeMap<Cell, BTreeSet<Cell>>) -> bool {
        let mut stack = vec![cell];
        let mut visited = BTreeSet::from([cell]);
        while let Some(upstream) = stack.pop() {
            if let Some(program) = self
                .programs
                .get(&upstream)
                .filter(|p| p.mode == ProgramMode::Reactive)
            {
                for dependency in &program.reads {
                    if pending.contains_key(dependency) {
                        return true;
                    }
                    if visited.insert(*dependency) {
                        stack.push(*dependency);
                    }
                }
            }
        }
        false
    }
}

pub(super) fn record_read(reads: &mut BTreeSet<Cell>, cell: Cell) -> Result<()> {
    if reads.len() >= MAX_SELECTION && !reads.contains(&cell) {
        return Err(Error::new(
            ErrorKind::ResourceLimit,
            "too many distinct cell reads in one Program run",
        ));
    }
    reads.insert(cell);
    Ok(())
}

fn coordinate_path(route: Vec<Cell>) -> String {
    route
        .into_iter()
        .map(|c| format!("({}, {})", c.x(), c.y()))
        .collect::<Vec<_>>()
        .join(" → ")
}
