use crate::grid::{input_value, snapshot::SheetSnapshot, CellColors, InputKind, Target};
use crate::{
    CancellationToken, Cell, Document, Error, ErrorKind, ProgramMode, ProgramStatus, Result,
    Selection, Value, Workbook,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value as Json};
#[cfg(target_arch = "wasm32")]
use std::cell::RefCell;

#[cfg(target_arch = "wasm32")]
const REQUEST_LIMIT: usize = 28 * 1024 * 1024;
const PORTABLE_LIMIT: usize = 12 * 1024 * 1024;

#[cfg(target_arch = "wasm32")]
thread_local! {
    static BRIDGE: RefCell<Bridge> = RefCell::new(Bridge::default());
}

#[cfg(target_arch = "wasm32")]
#[derive(Default)]
struct Bridge {
    input: Vec<u8>,
    output: Vec<u8>,
    book: Document,
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub(crate) enum Action {
    Initialize {
        sheet_name: Option<String>,
    },
    Inspect,
    NewWorkbook {
        name: String,
    },
    CreateSheet {
        name: String,
    },
    RenameSheet {
        name: String,
    },
    DeleteSheet,
    CopySheet {
        name: String,
    },
    MoveSheet {
        index: usize,
    },
    ExportWorkbook,
    ImportWorkbook {
        contents: String,
    },
    Undo,
    Redo,
    ScheduleWave,
    SetSchedulePaused {
        paused: bool,
    },
    CancelRun,
    PrintSheet {
        areas: Vec<[u32; 4]>,
    },
    Set {
        kind: InputKind,
        text: String,
    },
    SetMany {
        edits: Vec<ValueEdit>,
    },
    ChangeKind {
        kind: InputKind,
    },
    SetColors {
        colors: CellColors,
    },
    SetFontSize {
        size: Option<u8>,
        #[serde(default)]
        areas: Vec<[u32; 4]>,
    },
    Create {
        source: String,
    },
    Update {
        source: String,
    },
    Run,
    ClearProgram,
    SetMode {
        reactive: bool,
    },
}

impl Action {
    fn records_history(&self) -> bool {
        matches!(
            self,
            Self::CreateSheet { .. }
                | Self::RenameSheet { .. }
                | Self::DeleteSheet
                | Self::CopySheet { .. }
                | Self::MoveSheet { .. }
                | Self::Set { .. }
                | Self::SetMany { .. }
                | Self::ChangeKind { .. }
                | Self::SetColors { .. }
                | Self::SetFontSize { .. }
                | Self::Create { .. }
                | Self::Update { .. }
                | Self::Run
                | Self::ClearProgram
                | Self::SetMode { .. }
        )
    }
}

#[derive(Deserialize)]
pub(crate) struct ValueEdit {
    cell: [u32; 2],
    kind: InputKind,
    text: String,
}

#[derive(Deserialize)]
pub(crate) struct Request {
    pub(crate) selected: [u32; 2],
    #[serde(default)]
    pub(crate) sheet_id: Option<u32>,
    origin: [u32; 2],
    width: u32,
    height: u32,
    #[serde(flatten)]
    pub(crate) action: Action,
}

#[cfg(target_arch = "wasm32")]
#[no_mangle]
extern "C" fn request_buffer(len: usize) -> *mut u8 {
    if len == 0 || len > REQUEST_LIMIT {
        return std::ptr::null_mut();
    }
    BRIDGE.with_borrow_mut(|bridge| {
        bridge.input.resize(len, 0);
        bridge.input.as_mut_ptr()
    })
}

#[cfg(target_arch = "wasm32")]
#[no_mangle]
extern "C" fn dispatch() -> *const u8 {
    BRIDGE.with_borrow_mut(|bridge| {
        let Bridge { book, input, .. } = &mut *bridge;
        let response = book.dispatch_gui(input);
        bridge.output = serde_json::to_vec(&response).expect("JSON response is serializable");
        bridge.output.as_ptr()
    })
}

#[cfg(target_arch = "wasm32")]
#[no_mangle]
extern "C" fn response_len() -> usize {
    BRIDGE.with_borrow(|bridge| bridge.output.len())
}

impl Workbook {
    /// Applies one editor request and returns the visible workbook state.
    pub fn dispatch_gui(&mut self, request: &[u8]) -> Json {
        match serde_json::from_slice(request) {
            Ok(request) => process(self, request),
            Err(error) => json!({ "error": { "kind": "Bridge", "message": error.to_string() } }),
        }
    }
}

#[derive(Serialize, Deserialize)]
struct PortableWorkbook {
    format: u32,
    high_water: u32,
    sheets: Vec<(u32, String, SheetSnapshot)>,
}

fn export_workbook(document: &Document) -> Result<String> {
    SheetSnapshot::ensure_saveable(document.grid())?;
    let sheets = document
        .sheets()
        .map(|(id, sheet)| {
            Ok((
                id,
                sheet.name().to_owned(),
                SheetSnapshot::capture(document.grid(), id)?,
            ))
        })
        .collect::<Result<_>>()?;
    let portable = PortableWorkbook {
        format: 1,
        high_water: document.high_water,
        sheets,
    };
    let text = serde_json::to_string(&portable)
        .map_err(|e| Error::new(ErrorKind::InvalidJson, e.to_string()))?;
    if text.len() > PORTABLE_LIMIT {
        return Err(Error::new(
            ErrorKind::ResourceLimit,
            "workbook exceeds portable file limit",
        ));
    }
    Ok(text)
}

fn import_workbook(contents: &str) -> Result<Document> {
    if contents.len() > PORTABLE_LIMIT {
        return Err(Error::new(
            ErrorKind::ResourceLimit,
            "workbook exceeds portable file limit",
        ));
    }
    let file: PortableWorkbook = serde_json::from_str(contents)
        .map_err(|e| Error::new(ErrorKind::InvalidJson, e.to_string()))?;
    if file.format != 1 {
        return Err(Error::new(
            ErrorKind::TypeError,
            "unsupported portable workbook version",
        ));
    }
    let mut document = Document::default();
    document.high_water = file.high_water;
    for (id, name, sheet) in file.sheets {
        document.insert_sheet(id, name)?;
        sheet.restore_into(document.grid_mut(), id)?;
    }
    if document.sheets().next().is_none() {
        document.create_sheet("Sheet 1")?;
    }
    SheetSnapshot::finish_restore(document.grid_mut())?;
    Ok(document)
}

impl Document {
    pub fn dispatch_gui(&mut self, input: &[u8]) -> Json {
        match serde_json::from_slice(input) {
            Ok(request) => process_document(self, request),
            Err(error) => json!({ "error": { "kind": "Bridge", "message": error.to_string() } }),
        }
    }
}

pub(crate) fn process_document(document: &mut Document, mut request: Request) -> Json {
    let old_scope = document.grid().scope;
    let first = document.sheets().next().map(|(id, _)| id);
    let mut sheet = request.sheet_id.or(first).unwrap_or(1);
    let checkpoint = request
        .action
        .records_history()
        .then(|| document.checkpoint(sheet));
    let mut mutation = true;
    let mut exported = None;
    let result = match &request.action {
        Action::Initialize { sheet_name } if first.is_none() => {
            let name = sheet_name.as_deref().unwrap_or("Sheet 1");
            Document::validate_name(name)
                .and_then(|()| demo())
                .map(|grid| {
                    *document = Document::from_single(grid, name.into());
                    sheet = document.grid().scope;
                })
        }
        Action::Initialize { .. } | Action::Inspect | Action::PrintSheet { .. } => {
            mutation = false;
            Ok(())
        }
        Action::NewWorkbook { name } => {
            let mut next = Document::default();
            next.create_sheet(name).map(|id| {
                next.revision = document.revision;
                *document = next;
                sheet = id;
            })
        }
        Action::CreateSheet { name } => document.create_sheet(name).map(|id| sheet = id),
        Action::RenameSheet { name } => {
            mutation = document
                .sheet(sheet)
                .is_none_or(|current| current.name() != name);
            document.rename_sheet(sheet, name)
        }
        Action::DeleteSheet => {
            if document.sheets().count() <= 1 {
                Err(Error::new(
                    ErrorKind::TypeError,
                    "keep at least one worksheet",
                ))
            } else {
                document.delete_sheet(sheet).map(|()| {
                    sheet = document.sheets().next().expect("remaining worksheet").0;
                })
            }
        }
        Action::CopySheet { name } => document.copy_sheet(sheet, name).map(|id| sheet = id),
        Action::MoveSheet { index } => {
            mutation = document
                .sheets()
                .nth(*index)
                .is_none_or(|(id, _)| id != sheet);
            document.move_sheet(sheet, *index)
        }
        Action::Undo | Action::Redo => {
            if !request.valid_view() || request.selected.contains(&0) {
                return invalid_view();
            }
            let restored = document.restore_history(matches!(request.action, Action::Redo));
            mutation = restored.is_some();
            if let Some(preferred) = restored {
                sheet = if document.sheet(preferred).is_some() {
                    preferred
                } else if document.sheet(sheet).is_some() {
                    sheet
                } else {
                    document.grid().scope
                };
            }
            Ok(())
        }
        Action::ExportWorkbook => {
            mutation = false;
            export_workbook(document).map(|text| exported = Some(text))
        }
        Action::ImportWorkbook { contents } => import_workbook(contents).map(|mut next| {
            next.revision = document.revision;
            *document = next;
            sheet = document.grid().scope;
        }),
        _ => {
            if document.sheet(sheet).is_none() {
                return json!({"error":describe_error(&Error::new(ErrorKind::InvalidCoordinate,"worksheet does not exist"))});
            }
            let grid = document.grid_mut();
            let previous_dirty = checkpoint
                .as_ref()
                .and_then(|_| grid.dirty.replace(Default::default()));
            grid.scope = sheet;
            let response = process(grid, request);
            grid.scope = old_scope;
            if let (Some(before), Some(previous)) = (checkpoint, previous_dirty) {
                let changed = grid
                    .dirty
                    .replace(previous)
                    .expect("active edit")
                    .into_inner();
                if !changed.is_empty() {
                    grid.dirty
                        .as_ref()
                        .expect("document tracks writes")
                        .borrow_mut()
                        .extend(changed);
                    document.remember(before, sheet);
                }
            }
            document.change_revision();
            return attach_document(response, document, sheet, None);
        }
    };
    if let Err(error) = result {
        return json!({"error":describe_error(&error)});
    }
    if let Some(before) = checkpoint.filter(|_| mutation) {
        document.remember(before, sheet);
    }
    let printing = matches!(request.action, Action::PrintSheet { .. });
    if !printing {
        request.action = Action::Inspect;
    }
    if document.sheet(sheet).is_none() {
        return json!({"error":describe_error(&Error::new(ErrorKind::InvalidCoordinate,"worksheet does not exist"))});
    }
    let grid = document.grid_mut();
    let scope = grid.scope;
    grid.scope = sheet;
    let response = process(grid, request);
    grid.scope = scope;
    if mutation {
        document.change_revision();
    }
    if printing {
        response
    } else {
        attach_document(response, document, sheet, exported)
    }
}

pub(crate) fn attach_document(
    mut response: Json,
    document: &Document,
    sheet: u32,
    exported: Option<String>,
) -> Json {
    response["sheet_id"] = json!(sheet);
    response["revision"] = json!(document.revision);
    response["can_undo"] = json!(document.can_undo());
    response["can_redo"] = json!(document.can_redo());
    response["sheets"] = json!(document
        .sheets()
        .map(|(id, sheet)| json!({ "id":id, "name":sheet.name() }))
        .collect::<Vec<_>>());
    if let Some(contents) = exported {
        response["contents"] = json!(contents);
    }
    response
}

pub(crate) fn process(book: &mut Workbook, request: Request) -> Json {
    if let Action::PrintSheet { areas } = &request.action {
        return match print_sheet(book, areas) {
            Ok(sheet) => json!({ "sheet": sheet }),
            Err(error) => json!({ "error": describe_error(&error) }),
        };
    }
    let [x, y] = request.selected;
    let [left, top] = request.origin;
    if !request.valid_view() {
        return invalid_view();
    }
    if matches!(request.action, Action::Initialize { .. }) {
        match demo() {
            Ok(demo) => *book = demo,
            Err(error) => return json!({ "error": describe_error(&error) }),
        }
    }
    let selected = match book.cell(x, y) {
        Ok(cell) => cell,
        Err(error) => return json!({ "error": describe_error(&error) }),
    };

    let include_events = !matches!(request.action, Action::Inspect | Action::Initialize { .. });
    if include_events {
        book.clear_run_events();
    }
    let error = match request.action {
        Action::Initialize { .. } | Action::Inspect => Ok(()),
        Action::ScheduleWave => {
            book.run_schedule_wave(256, &CancellationToken::default());
            Ok(())
        }
        Action::SetSchedulePaused { paused } => {
            if paused {
                book.pause_schedule();
            } else {
                book.resume_schedule();
            }
            Ok(())
        }
        Action::CancelRun => book.cancel_queued(selected).map(|_| ()),
        Action::NewWorkbook { .. }
        | Action::CreateSheet { .. }
        | Action::RenameSheet { .. }
        | Action::DeleteSheet
        | Action::CopySheet { .. }
        | Action::MoveSheet { .. }
        | Action::Undo
        | Action::Redo
        | Action::ImportWorkbook { .. }
        | Action::ExportWorkbook => Err(Error::new(
            ErrorKind::UnknownMethod,
            "document command needs a workbook session",
        )),
        Action::PrintSheet { .. } => unreachable!(),
        Action::Set { kind, text } => {
            input_value(kind, text).and_then(|value| book.set(selected, value))
        }
        Action::SetMany { edits } => {
            let prepared = edits
                .into_iter()
                .map(|edit| {
                    let [x, y] = edit.cell;
                    Ok((book.cell(x, y)?, input_value(edit.kind, edit.text)?))
                })
                .collect::<Result<Vec<_>>>();
            prepared.and_then(|writes| book.set_many(writes))
        }
        Action::SetColors { colors } => book.set_cell_colors(selected, colors),
        Action::SetFontSize { size, areas } => {
            let selection = if areas.is_empty() {
                Ok(Selection::single(selected))
            } else {
                areas
                    .into_iter()
                    .map(|[x1, y1, x2, y2]| book.range(x1, y1, x2, y2).map(Target::Rectangle))
                    .collect::<Result<Vec<_>>>()
                    .and_then(Selection::from_objects)
            };
            selection.and_then(|selection| book.set_font_sizes(&selection, size))
        }
        Action::ChangeKind { kind } => book.change_kind(selected, kind),
        Action::ClearProgram => book.clear_program(selected),
        Action::Create { source } => book.create_program(selected, &source),
        Action::Update { source } => book.replace_program_source(selected, &source),
        Action::Run => book.run(selected).map(|_| ()),
        Action::SetMode { reactive } => book.set_program_mode(
            selected,
            if reactive {
                ProgramMode::Reactive
            } else {
                ProgramMode::Manual
            },
        ),
    }
    .err();
    let mut cells = Vec::new();
    let mut row_font_sizes = std::collections::BTreeMap::new();
    let selection = book.program_selection(selected).ok();

    for row in top..=top + (request.height - 1) {
        if let Some(size) = book.row_font_size(row) {
            row_font_sizes.insert(row, size);
        }
        for column in left..=left + (request.width - 1) {
            let cell = book
                .cell(column, row)
                .expect("visible coordinates are positive");
            let value = book
                .get(cell)
                .expect("visible cell belongs to the workbook");
            let status = book.program_status(cell).ok();
            let is_program = status.is_some();
            let marked = selection.is_some_and(|selection| selection.contains(cell));
            let colors = book.cell_colors(cell);
            if value != Value::Null || is_program || marked || colors.is_some() {
                let has_result =
                    value == Value::Null && is_program && book.program_has_result(cell);
                cells.push(json!({
                    "x": column, "y": row, "kind": if is_program { "program" } else { value_kind(&value) },
                    "value": short_display(&value, has_result), "marked": marked, "status": status.map(ProgramStatus::as_str), "colors": colors
                }));
            }
        }
    }
    let events = if include_events {
        book.run_events()
            .iter()
            .map(|event| {
                json!({
                    "program": coordinate(event.program),
                    "triggers": coordinates(event.triggers.iter().copied()),
                    "changed": event.changed,
                    "cancelled": event.cancelled,
                    "error": event.error.as_ref().map(describe_error)
                })
            })
            .collect::<Vec<_>>()
    } else {
        Vec::new()
    };
    json!({
        "events": events,
        "queued_programs": book.queued_programs(),
        "schedule_paused": book.schedule_paused(),
        "cells": cells,
        "row_font_sizes": row_font_sizes,
        "selected": describe_selected(book, selected),
        "error": error.as_ref().map(describe_error)
    })
}

impl Request {
    fn valid_view(&self) -> bool {
        let [left, top] = self.origin;
        (1..=24).contains(&self.width)
            && (1..=64).contains(&self.height)
            && left > 0
            && top > 0
            && left.checked_add(self.width - 1).is_some()
            && top.checked_add(self.height - 1).is_some()
    }
}

fn invalid_view() -> Json {
    json!({ "error": { "kind": "InvalidCoordinate", "message": "invalid visible grid area" } })
}

fn print_sheet(book: &Workbook, areas: &[[u32; 4]]) -> Result<Json> {
    const MAX_CELLS: u64 = 20_000;
    const MAX_TEXT_BYTES: usize = 4 * 1024 * 1024;
    if areas
        .iter()
        .any(|&[x1, y1, x2, y2]| x1 == 0 || y1 == 0 || x1 > x2 || y1 > y2)
    {
        return Err(Error::new(ErrorKind::InvalidCoordinate, "无效的导出选区"));
    }
    let entire_sheet = areas.is_empty();
    let mut bounds = [u32::MAX, u32::MAX, 0, 0];
    let mut include = |[x1, y1, x2, y2]: [u32; 4]| {
        bounds = [
            bounds[0].min(x1),
            bounds[1].min(y1),
            bounds[2].max(x2),
            bounds[3].max(y2),
        ];
    };
    if entire_sheet {
        for (cell, _) in book
            .occupied_cells()
            .filter(|(c, _)| c.sheet() == book.scope)
        {
            include([cell.x(), cell.y(), cell.x(), cell.y()]);
        }
    } else {
        areas.iter().copied().for_each(include);
    }
    let [left, top, right, bottom] = bounds;
    if right == 0 {
        return Ok(json!({ "bounds": [1, 1, 1, 1], "cells": [] }));
    }
    if u64::from(right - left + 1) * u64::from(bottom - top + 1) > MAX_CELLS {
        return Err(Error::new(
            ErrorKind::ResourceLimit,
            "导出范围超过 20,000 格，请缩小选区",
        ));
    }
    let mut cells = Vec::new();
    let mut text_bytes = 0;
    for (cell, value) in book
        .occupied_cells()
        .filter(|(c, _)| c.sheet() == book.scope)
    {
        let x = cell.x();
        let y = cell.y();
        if !entire_sheet
            && !areas
                .iter()
                .any(|&[x1, y1, x2, y2]| x >= x1 && x <= x2 && y >= y1 && y <= y2)
        {
            continue;
        }
        let colors = book.cell_colors(cell);
        let text = match value {
            Value::Null if colors.is_some() => String::new(),
            Value::Null => continue,
            Value::Array(items) => format!("[…] · {}", items.len()),
            _ => value.to_string(),
        };
        text_bytes += text.len();
        if text_bytes > MAX_TEXT_BYTES {
            return Err(Error::new(
                ErrorKind::ResourceLimit,
                "导出内容超过 4 MiB，请缩小选区",
            ));
        }
        cells.push(json!([x, y, text, colors]));
    }
    Ok(json!({ "bounds": bounds, "cells": cells }))
}

fn describe_selected(book: &Workbook, cell: Cell) -> Json {
    let value = book
        .get(cell)
        .expect("selected cell belongs to the workbook");
    let program = book.program_status(cell).ok();
    let has_result = book.program_has_result(cell);
    let selection = book.program_selection(cell).ok();
    json!({
        "kind": if program.is_some() { "program" } else { value_kind(&value) },
        "value": short_display(&value, has_result),
        "has_result": has_result,
        "colors": book.cell_colors(cell),
        "input": input_text(&value),
        "source": book.program_source(cell).ok(),
        "status": program.map(ProgramStatus::as_str),
        "selection_size": selection.map(|selection| selection.size()),
        "selection_cells": selection.map(|selection| {
            let cells = selection.cells().take(24).map(coordinate).collect::<Vec<_>>();
            json!({ "remaining": selection.size() - cells.len(), "cells": cells })
        }),
        "mode": book.program_mode(cell).ok().map(ProgramMode::as_str),
        "dependencies": book.program_dependencies(cell).ok().map(coordinates),
        "dependents": book.program_dependents(cell).ok().map(coordinates),
        "triggers": book.program_triggers(cell).ok().map(|cells| coordinates(cells.iter().copied())),
        "program_error": book.program_error(cell).ok().flatten().map(describe_error),
    })
}

fn coordinate(cell: Cell) -> [u32; 2] {
    [cell.x(), cell.y()]
}

fn coordinates(cells: impl Iterator<Item = Cell>) -> Json {
    const DISPLAY_LIMIT: usize = 24;
    let mut cells = cells;
    let visible = cells.by_ref().take(DISPLAY_LIMIT).collect::<Vec<_>>();
    json!({ "cells": visible.iter().copied().map(coordinate).collect::<Vec<_>>(),
        "sheet_ids": visible.iter().map(|c| c.sheet()).collect::<Vec<_>>(), "remaining": cells.count() })
}

pub(crate) fn describe_error(error: &Error) -> Json {
    json!({
        "kind": format!("{:?}", error.kind),
        "message": error.message,
        "location": error.location,
    })
}

fn short_display(value: &Value, has_result: bool) -> String {
    match value {
        Value::Null if has_result => "null".into(),
        Value::Null => String::new(),
        Value::Text(text) if text.is_empty() => "\"\"".into(),
        Value::Array(items) => format!("[…] · {}", items.len()),
        Value::Text(text) => short_text(text),
        _ => short_text(&value.to_string()),
    }
}

fn short_text(text: &str) -> String {
    let mut chars = text.chars();
    let mut short: String = chars.by_ref().take(120).collect();
    if chars.next().is_some() {
        short.push('…');
    }
    short
}

fn input_text(value: &Value) -> Option<String> {
    match value {
        Value::Null => Some(String::new()),
        Value::Text(text) => Some(text.to_string()),
        Value::Number(_) | Value::Bool(_) => Some(value.to_string()),
        _ => None,
    }
}

fn value_kind(value: &Value) -> &'static str {
    match value {
        Value::Null => "empty",
        Value::Number(_) => "number",
        Value::Text(_) => "text",
        Value::Bool(_) => "bool",
        _ => "object",
    }
}

pub(crate) fn demo() -> Result<Workbook> {
    let mut book = Workbook::default();
    for (x, y, text) in [
        (2, 2, "样本"),
        (3, 2, "观测值"),
        (4, 2, "备注"),
        (6, 2, "分析结果"),
        (2, 3, "Alpha"),
        (2, 4, "Beta"),
        (2, 5, "Gamma"),
        (2, 6, "Delta"),
        (4, 3, "第一组"),
        (4, 4, "第二组"),
        (4, 5, "第三组"),
        (4, 6, "第四组"),
        (6, 3, "总和"),
        (6, 4, "平均值"),
    ] {
        book.set(book.cell(x, y)?, Value::Text(text.into()))?;
    }
    for (y, value) in [(3, 120), (4, 85), (5, 160), (6, 45)] {
        book.set(book.cell(3, y)?, value.into())?;
    }
    for (y, code) in [
        (3, "return math.sum(grid.select({[3, 3], [3, 6]}).values())"),
        (
            4,
            "readings = grid.select({[3, 3], [3, 6]})\nreturn grid.cell(7, 3).get() / readings.size()",
        ),
    ] {
        let cell = book.cell(7, y)?;
        book.create_program(cell, code)?;
        book.set_program_mode(cell, ProgramMode::Reactive)?;
    }
    Ok(book)
}
