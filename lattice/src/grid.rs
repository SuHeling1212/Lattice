mod input;
pub(crate) mod snapshot;
mod workflow;
use input::convert_kind;
pub(crate) use input::{input_value, InputKind};
pub use workflow::{CancellationToken, ProgramMode, RunEvent, ScheduleState, ScheduleWave};

use crate::{language, Error, ErrorKind, Result, Value};
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
};

pub(crate) const MAX_SELECTION: usize = 100_000;
static NEXT_WORKBOOK: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Cell {
    workbook: u64,
    sheet: u32,
    y: u32,
    x: u32,
}

impl Cell {
    pub fn sheet(self) -> u32 {
        self.sheet
    }

    pub fn x(self) -> u32 {
        self.x
    }
    pub fn y(self) -> u32 {
        self.y
    }

    pub(crate) fn offset(self, dx: i64, dy: i64) -> Result<Self> {
        let shift = |coordinate, delta| {
            i64::from(coordinate)
                .checked_add(delta)
                .and_then(|value| u32::try_from(value).ok())
                .filter(|value| *value > 0)
                .ok_or_else(invalid_coordinate)
        };
        Ok(Self {
            x: shift(self.x, dx)?,
            y: shift(self.y, dy)?,
            ..self
        })
    }
}

fn invalid_coordinate() -> Error {
    Error::new(
        ErrorKind::InvalidCoordinate,
        "expected positive coordinates within the grid",
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Range {
    start: Cell,
    end: Cell,
}

impl Range {
    pub(crate) fn new(start: Cell, end: Cell) -> Self {
        let first = Cell {
            x: start.x.min(end.x),
            y: start.y.min(end.y),
            ..start
        };
        let last = Cell {
            x: start.x.max(end.x),
            y: start.y.max(end.y),
            ..start
        };
        Self {
            start: first,
            end: last,
        }
    }

    pub fn width(self) -> u32 {
        self.end.x - self.start.x + 1
    }
    pub fn height(self) -> u32 {
        self.end.y - self.start.y + 1
    }

    pub fn selection(self) -> Result<Selection> {
        if u64::from(self.width()) * u64::from(self.height()) > MAX_SELECTION as u64 {
            return Err(selection_limit());
        }
        Ok(Selection(SelectionShape::Rectangle(self), None))
    }

    pub(crate) fn corners(self) -> (Cell, Cell) {
        (self.start, self.end)
    }

    fn cell_at(self, index: usize) -> Cell {
        let width = self.width() as usize;
        Cell {
            x: self.start.x + (index % width) as u32,
            y: self.start.y + (index / width) as u32,
            ..self.start
        }
    }

    fn contains(self, cell: Cell) -> bool {
        cell.workbook == self.start.workbook
            && cell.sheet == self.start.sheet
            && (self.start.x..=self.end.x).contains(&cell.x)
            && (self.start.y..=self.end.y).contains(&cell.y)
    }
}

#[derive(Clone, Debug)]
pub struct Selection(SelectionShape, Option<Arc<[Target]>>);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Target {
    Cell(Cell),
    Rectangle(Range),
}

impl Target {
    fn offset(self, dx: i64, dy: i64) -> Result<Self> {
        match self {
            Self::Cell(cell) => Ok(Self::Cell(cell.offset(dx, dy)?)),
            Self::Rectangle(range) => Ok(Self::Rectangle(Range::new(
                range.start.offset(dx, dy)?,
                range.end.offset(dx, dy)?,
            ))),
        }
    }
}

#[derive(Clone, Debug)]
enum SelectionShape {
    Rectangle(Range),
    Cells(Arc<BTreeSet<Cell>>),
}

impl Default for Selection {
    fn default() -> Self {
        Self::from_cells(BTreeSet::new())
    }
}

impl PartialEq for Selection {
    fn eq(&self, other: &Self) -> bool {
        match (&self.1, &other.1) {
            (Some(left), Some(right)) => return Arc::ptr_eq(left, right) || left == right,
            (Some(_), None) | (None, Some(_)) => return false,
            (None, None) => {}
        }
        match (&self.0, &other.0) {
            (SelectionShape::Rectangle(left), SelectionShape::Rectangle(right)) => left == right,
            (SelectionShape::Cells(left), SelectionShape::Cells(right)) => {
                Arc::ptr_eq(left, right) || left == right
            }
            _ => self.size() == other.size() && self.cells().eq(other.cells()),
        }
    }
}

impl Eq for Selection {}

impl Selection {
    pub(crate) fn single(cell: Cell) -> Self {
        Self::from_cells(BTreeSet::from([cell]))
    }

    fn from_cells(cells: BTreeSet<Cell>) -> Self {
        Self(SelectionShape::Cells(Arc::new(cells)), None)
    }

    pub(crate) fn from_objects(objects: Vec<Target>) -> Result<Self> {
        if objects.len() > MAX_SELECTION {
            return Err(selection_limit());
        }
        match objects.as_slice() {
            [Target::Cell(cell)] => {
                let mut selection = Self::single(*cell);
                selection.1 = Some(objects.into());
                return Ok(selection);
            }
            [Target::Rectangle(range)] => {
                let mut selection = range.selection()?;
                selection.1 = Some(objects.into());
                return Ok(selection);
            }
            [] => return Ok(Self::default()),
            _ => {}
        }
        let mut cells = BTreeSet::new();
        let mut expanded = 0;
        for object in &objects {
            match *object {
                Target::Cell(cell) => {
                    cells.insert(cell);
                    expanded += 1;
                }
                Target::Rectangle(range) => {
                    let rectangle = range.selection()?;
                    expanded += rectangle.size();
                    if expanded > 10 * MAX_SELECTION {
                        return Err(Error::new(
                            ErrorKind::ResourceLimit,
                            "overlapping targets exceed selection work budget",
                        ));
                    }
                    cells.extend(rectangle.cells());
                }
            }
            if cells.len() > MAX_SELECTION {
                return Err(selection_limit());
            }
        }
        Ok(Self(
            SelectionShape::Cells(Arc::new(cells)),
            Some(objects.into()),
        ))
    }

    pub(crate) fn objects(&self) -> Box<dyn ExactSizeIterator<Item = Target> + '_> {
        if let Some(objects) = &self.1 {
            return Box::new(objects.iter().copied());
        }
        match &self.0 {
            SelectionShape::Rectangle(range) => {
                Box::new(std::iter::once(Target::Rectangle(*range)))
            }
            SelectionShape::Cells(cells) => Box::new(cells.iter().copied().map(Target::Cell)),
        }
    }

    pub fn size(&self) -> usize {
        match &self.0 {
            SelectionShape::Rectangle(range) => {
                (range.width() as usize) * (range.height() as usize)
            }
            SelectionShape::Cells(cells) => cells.len(),
        }
    }

    pub fn cells(&self) -> Box<dyn ExactSizeIterator<Item = Cell> + '_> {
        match &self.0 {
            SelectionShape::Rectangle(range) => {
                Box::new((0..self.size()).map(|i| range.cell_at(i)))
            }
            SelectionShape::Cells(cells) => Box::new(cells.iter().copied()),
        }
    }

    pub(crate) fn union(&self, other: &Self) -> Result<Self> {
        if self.1.is_some() || other.1.is_some() {
            return Self::from_objects(self.objects().chain(other.objects()).collect());
        }
        let mut cells: BTreeSet<_> = self.cells().collect();
        cells.extend(other.cells());
        if cells.len() > MAX_SELECTION {
            return Err(selection_limit());
        }
        Ok(Self::from_cells(cells))
    }

    pub(crate) fn intersection(&self, other: &Self) -> Self {
        Self::from_cells(self.cells().filter(|cell| other.contains(*cell)).collect())
    }

    pub(crate) fn difference(&self, other: &Self) -> Self {
        Self::from_cells(self.cells().filter(|cell| !other.contains(*cell)).collect())
    }

    pub fn contains(&self, cell: Cell) -> bool {
        match &self.0 {
            SelectionShape::Rectangle(range) => range.contains(cell),
            SelectionShape::Cells(cells) => cells.contains(&cell),
        }
    }

    pub(crate) fn range(&self) -> Option<Range> {
        match self.0 {
            SelectionShape::Rectangle(range) => Some(range),
            SelectionShape::Cells(_) => {
                let bounds = self.bounds()?;
                let area = u64::from(bounds.width()) * u64::from(bounds.height());
                (area == self.size() as u64).then_some(bounds)
            }
        }
    }

    pub(crate) fn bounds(&self) -> Option<Range> {
        if let SelectionShape::Rectangle(range) = self.0 {
            return Some(range);
        }
        let mut cells = self.cells();
        let first = cells.next()?;
        let (mut left, mut right, mut bottom) = (first.x, first.x, first.y);
        for cell in cells {
            if cell.sheet != first.sheet || cell.workbook != first.workbook {
                return None;
            }
            left = left.min(cell.x);
            right = right.max(cell.x);
            bottom = cell.y;
        }
        Some(Range::new(
            Cell { x: left, ..first },
            Cell {
                x: right,
                y: bottom,
                ..first
            },
        ))
    }

    pub(crate) fn offset(&self, dx: i64, dy: i64) -> Result<Self> {
        if self.1.is_none() {
            if let Some(range) = self.range() {
                return Range::new(range.start.offset(dx, dy)?, range.end.offset(dx, dy)?)
                    .selection();
            }
            return self
                .cells()
                .map(|cell| cell.offset(dx, dy))
                .collect::<Result<_>>()
                .map(Self::from_cells);
        }
        Self::from_objects(
            self.objects()
                .map(|target| target.offset(dx, dy))
                .collect::<Result<_>>()?,
        )
    }
}

fn selection_limit() -> Error {
    Error::new(ErrorKind::ResourceLimit, "selection exceeds 100,000 cells")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Selector(pub(crate) Cell);

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProgramStatus {
    Idle,
    Pending,
    Queued,
    Running,
    Waiting,
    Failed,
    Cancelled,
}

impl ProgramStatus {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Idle => "idle",
            Self::Pending => "pending",
            Self::Queued => "queued",
            Self::Running => "running",
            Self::Waiting => "waiting",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
        }
    }
}

#[derive(Clone)]
struct Program {
    source: String,
    code: Arc<[language::Statement]>,
    selection: Selection,
    result: Value,
    has_result: bool,
    status: ProgramStatus,
    mode: ProgramMode,
    reads: BTreeSet<Cell>,
    retry_reads: BTreeSet<Cell>,
    error: Option<Error>,
    triggers: Vec<Cell>,
}

impl Program {
    fn new(cell: Cell, source: &str) -> Result<Self> {
        Ok(Self {
            source: source.into(),
            code: language::parse(source)?.into(),
            selection: Selection::single(cell),
            result: Value::Null,
            has_result: false,
            status: ProgramStatus::Idle,
            mode: ProgramMode::Manual,
            reads: BTreeSet::new(),
            retry_reads: BTreeSet::new(),
            error: None,
            triggers: Vec::new(),
        })
    }

    fn replace_source(&mut self, source: &str) -> Result<()> {
        let code = language::parse(source)?;
        self.source = source.into();
        self.code = code.into();
        self.status = ProgramStatus::Pending;
        self.error = None;
        Ok(())
    }

    fn change_mode(&mut self, mode: ProgramMode) {
        self.mode = mode;
        self.retry_reads.clear();
        if mode == ProgramMode::Reactive {
            self.reads.clear();
        }
    }

    fn check_inactive(&self) -> Result<()> {
        if matches!(self.status, ProgramStatus::Running | ProgramStatus::Waiting) {
            return Err(Error::new(
                ErrorKind::InvalidProgramState,
                "Program is running",
            ));
        }
        Ok(())
    }

    fn unchanged_from(&self, old: &Self) -> bool {
        Arc::ptr_eq(&self.code, &old.code)
            && self.status == old.status
            && self.mode == old.mode
            && self.result == old.result
            && self.has_result == old.has_result
            && self.selection == old.selection
            && self.reads == old.reads
            && self.retry_reads == old.retry_reads
            && self.error == old.error
            && self.triggers == old.triggers
    }
}

#[derive(Clone, Default, PartialEq, serde::Deserialize, serde::Serialize)]
pub(crate) struct CellColors {
    pub(crate) background: Option<String>,
    pub(crate) foreground: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) font_size: Option<u8>,
}

impl CellColors {
    fn validate(&self) -> Result<()> {
        if self.font_size.is_some_and(|size| !(8..=72).contains(&size)) {
            return Err(Error::new(
                ErrorKind::TypeError,
                "font size must be between 8 and 72",
            ));
        }
        for color in [self.background.as_deref(), self.foreground.as_deref()]
            .into_iter()
            .flatten()
        {
            if color.len() != 7
                || !color.starts_with('#')
                || !color.as_bytes()[1..].iter().all(u8::is_ascii_hexdigit)
            {
                return Err(Error::new(
                    ErrorKind::TypeError,
                    "颜色必须使用 #RRGGBB 格式",
                ));
            }
        }
        Ok(())
    }
}

#[derive(Clone)]
pub struct Workbook {
    id: u64,
    pub(crate) sheets: BTreeSet<u32>,
    pub(crate) scope: u32,
    values: BTreeMap<Cell, Value>,
    colors: BTreeMap<Cell, CellColors>,
    programs: BTreeMap<Cell, Program>,
    watchers: BTreeMap<Cell, BTreeSet<Cell>>,
    events: Vec<RunEvent>,
    schedule: workflow::Schedule,
    pub(crate) dirty: Option<RefCell<BTreeSet<Cell>>>,
}

impl Default for Workbook {
    fn default() -> Self {
        Self {
            id: NEXT_WORKBOOK.fetch_add(1, Ordering::Relaxed),
            sheets: BTreeSet::from([1]),
            scope: 1,
            values: BTreeMap::new(),
            colors: BTreeMap::new(),
            programs: BTreeMap::new(),
            watchers: BTreeMap::new(),
            events: Vec::new(),
            schedule: workflow::Schedule::default(),
            dirty: None,
        }
    }
}

impl Workbook {
    pub(crate) fn history_weight(&self) -> usize {
        self.values.len()
            + self.colors.len()
            + self.watchers.len()
            + self
                .programs
                .values()
                .map(|program| {
                    1 + program.source.len() / 128 + program.reads.len() + program.retry_reads.len()
                })
                .sum::<usize>()
    }

    pub(crate) fn history_snapshot(&self) -> Self {
        let mut snapshot = self.clone();
        snapshot.events.clear();
        snapshot.dirty = None;
        for program in snapshot.programs.values_mut() {
            // A native host job cannot be resumed from a workbook checkpoint.
            if matches!(
                program.status,
                ProgramStatus::Running | ProgramStatus::Waiting
            ) {
                program.status = ProgramStatus::Pending;
            }
        }
        snapshot
    }

    pub(crate) fn restore_history(&mut self, mut snapshot: Self) {
        if let Some(dirty) = self.dirty.take() {
            let changed = self
                .occupied_cells()
                .chain(snapshot.occupied_cells())
                .filter_map(|(cell, _)| {
                    let program_changed =
                        match (self.programs.get(&cell), snapshot.programs.get(&cell)) {
                            (Some(before), Some(after)) => !after.unchanged_from(before),
                            (None, None) => false,
                            _ => true,
                        };
                    (program_changed
                        || self.values.get(&cell) != snapshot.values.get(&cell)
                        || self.colors.get(&cell) != snapshot.colors.get(&cell))
                    .then_some(cell)
                });
            dirty.borrow_mut().extend(changed);
            snapshot.dirty = Some(dirty);
        }
        if self.schedule_paused() {
            snapshot.pause_schedule();
        } else {
            snapshot.resume_schedule();
        }
        *self = snapshot;
    }

    pub fn cell(&self, x: u32, y: u32) -> Result<Cell> {
        self.cell_on(self.scope, x, y)
    }

    pub fn cell_on(&self, sheet: u32, x: u32, y: u32) -> Result<Cell> {
        let cell = self.address(sheet, x, y)?;
        self.check_cell(cell)?;
        Ok(cell)
    }

    fn address(&self, sheet: u32, x: u32, y: u32) -> Result<Cell> {
        if sheet == 0 || x == 0 || y == 0 {
            return Err(invalid_coordinate());
        }
        Ok(Cell {
            workbook: self.id,
            sheet,
            x,
            y,
        })
    }

    pub fn range(&self, x1: u32, y1: u32, x2: u32, y2: u32) -> Result<Range> {
        self.range_on(self.scope, x1, y1, x2, y2)
    }

    pub fn range_on(&self, sheet: u32, x1: u32, y1: u32, x2: u32, y2: u32) -> Result<Range> {
        Ok(Range::new(
            self.cell_on(sheet, x1, y1)?,
            self.cell_on(sheet, x2, y2)?,
        ))
    }

    fn mark_dirty(&self, cell: Cell) {
        if let Some(dirty) = &self.dirty {
            dirty.borrow_mut().insert(cell);
        }
    }

    pub(crate) fn remove_sheet(&mut self, sheet: u32) {
        self.events.clear();
        let changed = self
            .watchers
            .keys()
            .filter(|cell| cell.sheet == sheet)
            .copied()
            .collect();
        let programs: Vec<_> = self
            .programs
            .keys()
            .filter(|cell| cell.sheet == sheet)
            .copied()
            .collect();
        for cell in programs {
            self.unwatch(cell);
            self.programs.remove(&cell);
        }
        self.schedule.remove_sheet(sheet);
        self.values.retain(|cell, _| cell.sheet != sheet);
        self.colors.retain(|cell, _| cell.sheet != sheet);
        self.sheets.remove(&sheet);
        self.schedule(changed);
    }

    pub(crate) fn copy_sheet(&mut self, source: u32, destination: u32) -> Result<()> {
        let values: Vec<_> = self
            .values
            .iter()
            .filter(|(cell, _)| cell.sheet == source)
            .map(|(cell, value)| {
                (
                    Cell {
                        sheet: destination,
                        ..*cell
                    },
                    value.clone(),
                )
            })
            .collect();
        let colors: Vec<_> = self
            .colors
            .iter()
            .filter(|(cell, _)| cell.sheet == source)
            .map(|(cell, style)| {
                (
                    Cell {
                        sheet: destination,
                        ..*cell
                    },
                    style.clone(),
                )
            })
            .collect();
        let programs = self
            .programs
            .iter()
            .filter(|(cell, _)| cell.sheet == source)
            .map(|(cell, old)| {
                let cell = Cell {
                    sheet: destination,
                    ..*cell
                };
                let mut program = Program::new(cell, &old.source)?;
                program.mode = old.mode;
                Ok((cell, program))
            })
            .collect::<Result<Vec<_>>>()?;
        self.events.clear();
        for (cell, _) in &values {
            self.mark_dirty(*cell);
        }
        for (cell, _) in &colors {
            self.mark_dirty(*cell);
        }
        self.values.extend(values);
        self.colors.extend(colors);
        self.initialize_copies(programs);
        Ok(())
    }

    pub(crate) fn move_values(&mut self, range: Range, destination: Cell) -> Result<()> {
        self.check_cell(destination)?;
        self.check_cell(range.start)?;
        let mut moves = Vec::new();
        for source in range.selection()?.cells() {
            let target = destination.offset(
                i64::from(source.x - range.start.x),
                i64::from(source.y - range.start.y),
            )?;
            self.check_writable(source)?;
            self.check_writable(target)?;
            moves.push((
                source,
                target,
                self.get_ref(source).clone(),
                self.colors.get(&source).cloned(),
            ));
        }
        self.events.clear();
        let mut values = BTreeMap::new();
        for (source, _, _, _) in &moves {
            values.insert(*source, Value::Null);
        }
        for (_, target, value, _) in &moves {
            values.insert(*target, value.clone());
        }
        if values.len() > MAX_SELECTION {
            return Err(selection_limit());
        }
        for (source, _, _, _) in &moves {
            self.store_cell_colors(*source, CellColors::default());
        }
        for (_, target, _, style) in moves {
            self.store_cell_colors(target, style.unwrap_or_default());
        }
        self.set_many(values)
    }

    pub(crate) fn cell_colors(&self, cell: Cell) -> Option<&CellColors> {
        self.colors.get(&cell)
    }

    pub(crate) fn row_font_size(&self, row: u32) -> Option<u8> {
        let first = self.address(self.scope, 1, row).ok()?;
        let last = Cell {
            x: u32::MAX,
            ..first
        };
        self.colors
            .range(first..=last)
            .filter_map(|(_, style)| style.font_size)
            .max()
    }

    pub(crate) fn set_font_sizes(&mut self, selection: &Selection, size: Option<u8>) -> Result<()> {
        CellColors {
            font_size: size,
            ..CellColors::default()
        }
        .validate()?;
        for cell in selection.cells() {
            self.check_cell(cell)?;
        }
        for cell in selection.cells() {
            let mut style = self.cell_colors(cell).cloned().unwrap_or_default();
            if style.font_size != size {
                style.font_size = size;
                self.store_cell_colors(cell, style);
            }
        }
        Ok(())
    }

    pub(crate) fn set_cell_colors(&mut self, cell: Cell, colors: CellColors) -> Result<()> {
        self.check_cell(cell)?;
        colors.validate()?;
        if self.cell_colors(cell).cloned().unwrap_or_default() != colors {
            self.store_cell_colors(cell, colors);
        }
        Ok(())
    }

    fn store_cell_colors(&mut self, cell: Cell, colors: CellColors) {
        self.mark_dirty(cell);
        if colors.background.is_none() && colors.foreground.is_none() && colors.font_size.is_none()
        {
            self.colors.remove(&cell);
        } else {
            self.colors.insert(cell, colors);
        }
    }

    pub(crate) fn occupied_cells(&self) -> impl Iterator<Item = (Cell, &Value)> {
        self.values
            .iter()
            .map(|(&cell, value)| (cell, value))
            .chain(
                self.programs
                    .iter()
                    .map(|(&cell, program)| (cell, &program.result)),
            )
            .chain(
                self.colors
                    .keys()
                    .copied()
                    .filter(|cell| {
                        !self.values.contains_key(cell) && !self.programs.contains_key(cell)
                    })
                    .map(|cell| (cell, &Value::Null)),
            )
    }

    pub fn get(&self, cell: Cell) -> Result<Value> {
        self.check_cell(cell)?;
        Ok(self.get_ref(cell).clone())
    }

    fn get_ref(&self, cell: Cell) -> &Value {
        if let Some(program) = self.programs.get(&cell) {
            return &program.result;
        }
        self.values.get(&cell).unwrap_or(&Value::Null)
    }

    pub fn set(&mut self, cell: Cell, value: Value) -> Result<()> {
        self.set_many([(cell, value)])
    }

    /// Apply validated ordinary writes together, then recalculate once.
    pub fn set_many(&mut self, edits: impl IntoIterator<Item = (Cell, Value)>) -> Result<()> {
        self.set_many_deferred(edits)?;
        self.advance_schedule(workflow::MAX_WAVE_RUNS, None);
        Ok(())
    }

    /// Commit inputs and merge their causes into the queue without running it.
    pub fn set_many_deferred(
        &mut self,
        edits: impl IntoIterator<Item = (Cell, Value)>,
    ) -> Result<()> {
        self.events.clear();
        let mut staged = BTreeMap::new();
        for (cell, value) in edits {
            self.check_writable(cell)?;
            staged.insert(cell, value);
            if staged.len() > MAX_SELECTION {
                return Err(Error::new(ErrorKind::ResourceLimit, "too many cell writes"));
            }
        }
        let mut changed = Vec::new();
        for (cell, value) in staged {
            if self.get_ref(cell) != &value {
                self.insert(cell, value);
                changed.push(cell);
            }
        }
        self.enqueue(changed);
        Ok(())
    }

    fn insert(&mut self, cell: Cell, value: Value) {
        self.mark_dirty(cell);
        if value == Value::Null {
            self.values.remove(&cell);
        } else {
            self.values.insert(cell, value);
        }
    }

    pub fn create_program(&mut self, cell: Cell, source: &str) -> Result<()> {
        self.events.clear();
        self.check_writable(cell)?;
        if self.values.contains_key(&cell) {
            return Err(Error::new(
                ErrorKind::InvalidProgramState,
                "a Program requires an empty cell",
            ));
        }
        self.programs.insert(cell, Program::new(cell, source)?);
        self.mark_dirty(cell);
        self.schedule(vec![cell]);
        Ok(())
    }

    pub fn program_source(&self, cell: Cell) -> Result<&str> {
        Ok(&self.program(cell)?.source)
    }

    pub fn program_status(&self, cell: Cell) -> Result<ProgramStatus> {
        Ok(self.program(cell)?.status)
    }

    pub(crate) fn program_has_result(&self, cell: Cell) -> bool {
        self.program(cell).is_ok_and(|program| program.has_result)
    }

    pub fn program_selection(&self, cell: Cell) -> Result<&Selection> {
        Ok(&self.program(cell)?.selection)
    }

    pub fn replace_program_source(&mut self, cell: Cell, source: &str) -> Result<()> {
        self.events.clear();
        self.program(cell)?.check_inactive()?;
        let program = self
            .programs
            .get_mut(&cell)
            .expect("program validated above");
        program.replace_source(source)?;
        if self.schedule.is_queued(cell) {
            program.status = ProgramStatus::Queued;
        }
        self.mark_dirty(cell);
        Ok(())
    }

    pub(crate) fn change_kind(&mut self, cell: Cell, kind: InputKind) -> Result<()> {
        let value = convert_kind(self.get(cell)?, kind)?;
        self.replace_with_value(cell, value)
    }

    fn program(&self, cell: Cell) -> Result<&Program> {
        self.check_cell(cell)?;
        self.programs
            .get(&cell)
            .ok_or_else(|| Error::new(ErrorKind::InvalidProgramState, "cell has no Program"))
    }

    pub(crate) fn check_cell(&self, cell: Cell) -> Result<()> {
        if cell.workbook != self.id {
            return Err(Error::new(
                ErrorKind::InvalidCoordinate,
                "cell belongs to a different workbook",
            ));
        }
        if !self.sheets.contains(&cell.sheet) {
            return Err(Error::new(
                ErrorKind::InvalidCoordinate,
                format!("worksheet {} does not exist", cell.sheet),
            ));
        }
        Ok(())
    }

    fn check_writable(&self, cell: Cell) -> Result<()> {
        self.check_cell(cell)?;
        if self.programs.contains_key(&cell) {
            return Err(Error::new(
                ErrorKind::ProtectedProgram,
                "ordinary writes cannot replace a Program",
            ));
        }
        Ok(())
    }
}

enum PendingContent {
    Value(Value),
    Program(Box<Program>),
}

#[derive(Default)]
struct CellEdit {
    content: Option<PendingContent>,
    colors: Option<CellColors>,
    initialize_reactive: bool,
}

pub(crate) struct Execution<'a> {
    pub workbook: &'a Workbook,
    pub owner: Cell,
    pub selection: Selection,
    edits: BTreeMap<Cell, CellEdit>,
    reads: BTreeSet<Cell>,
    reactive: bool,
    pub effects: Option<&'a dyn WorkflowEffects>,
    cancellation: Option<&'a CancellationToken>,
}

pub(crate) trait WorkflowEffects {
    fn input(&self) -> Value;
    fn wait(&self, cell: Cell) -> Result<Value>;
    fn http(&self, url: &str, body: Option<&str>) -> Result<Value>;
}

impl Execution<'_> {
    pub(crate) fn check_cancelled(&self) -> Result<()> {
        if self
            .cancellation
            .is_some_and(CancellationToken::is_cancelled)
        {
            return Err(Error::new(
                ErrorKind::Cancelled,
                "Program execution cancelled",
            ));
        }
        Ok(())
    }

    pub fn effects(&self) -> Result<&dyn WorkflowEffects> {
        self.effects.ok_or_else(|| {
            Error::new(
                ErrorKind::HostUnavailable,
                "workflow effects require a manual run in the native host",
            )
        })
    }
}

impl Execution<'_> {
    fn pending_content(&self, cell: Cell) -> Option<&PendingContent> {
        self.edits.get(&cell)?.content.as_ref()
    }

    fn current_program(&self, cell: Cell) -> Option<&Program> {
        match self.pending_content(cell) {
            Some(PendingContent::Program(program)) => Some(program),
            Some(PendingContent::Value(_)) => None,
            None => self.workbook.programs.get(&cell),
        }
    }

    fn current_value(&self, cell: Cell) -> &Value {
        match self.pending_content(cell) {
            Some(PendingContent::Value(value)) => value,
            Some(PendingContent::Program(program)) => &program.result,
            None => self.workbook.get_ref(cell),
        }
    }

    pub fn get(&mut self, cell: Cell) -> Result<Value> {
        self.workbook.check_cell(cell)?;
        workflow::record_read(&mut self.reads, cell)?;
        Ok(self.current_value(cell).clone())
    }

    fn check_manual_write(&self) -> Result<()> {
        if self.reactive {
            return Err(Error::new(
                ErrorKind::ReactiveWrite,
                "reactive Programs can write only through their own return value",
            ));
        }
        Ok(())
    }

    fn check_edit_budget(&self, new_cells: usize) -> Result<()> {
        if self.edits.len() + new_cells > MAX_SELECTION {
            return Err(Error::new(
                ErrorKind::ResourceLimit,
                "too many writes in one Program run",
            ));
        }
        Ok(())
    }

    fn stage(&mut self, cell: Cell) -> Result<&mut CellEdit> {
        self.check_edit_budget(usize::from(!self.edits.contains_key(&cell)))?;
        Ok(self.edits.entry(cell).or_default())
    }

    pub fn write(&mut self, cells: impl IntoIterator<Item = (Cell, Value)>) -> Result<()> {
        self.check_manual_write()?;
        let batch: BTreeMap<_, _> = cells.into_iter().collect();
        for &cell in batch.keys() {
            self.workbook.check_cell(cell)?;
            if self.current_program(cell).is_some() {
                return Err(Error::new(
                    ErrorKind::ProtectedProgram,
                    "ordinary writes cannot replace a Program",
                ));
            }
        }
        self.check_edit_budget(
            batch
                .keys()
                .filter(|cell| !self.edits.contains_key(cell))
                .count(),
        )?;
        for (cell, value) in batch {
            self.edits.entry(cell).or_default().content = Some(PendingContent::Value(value));
        }
        Ok(())
    }

    pub(crate) fn cell_colors(&self, cell: Cell) -> Option<&CellColors> {
        self.edits
            .get(&cell)
            .and_then(|edit| edit.colors.as_ref())
            .or_else(|| self.workbook.cell_colors(cell))
    }

    pub(crate) fn set_color(&mut self, cell: Cell, fill: bool, color: Option<&str>) -> Result<()> {
        self.check_manual_write()?;
        self.workbook.check_cell(cell)?;
        let mut colors = self.cell_colors(cell).cloned().unwrap_or_default();
        let channel = if fill {
            &mut colors.background
        } else {
            &mut colors.foreground
        };
        *channel = color.map(str::to_owned);
        colors.validate()?;
        self.stage(cell)?.colors = Some(colors);
        Ok(())
    }

    pub(crate) fn set_font_size(&mut self, cell: Cell, size: Option<u8>) -> Result<()> {
        self.check_manual_write()?;
        self.workbook.check_cell(cell)?;
        let mut colors = self.cell_colors(cell).cloned().unwrap_or_default();
        colors.font_size = size;
        colors.validate()?;
        self.stage(cell)?.colors = Some(colors);
        Ok(())
    }

    pub(crate) fn cell_source(&self, cell: Cell) -> Option<&str> {
        self.current_program(cell)
            .map(|program| program.source.as_str())
    }

    pub(crate) fn cell_status(&self, cell: Cell) -> Option<ProgramStatus> {
        if cell == self.owner {
            Some(ProgramStatus::Running)
        } else {
            self.current_program(cell).map(|program| program.status)
        }
    }

    fn check_program_edit(&self, cell: Cell, program: &Program) -> Result<()> {
        if self.owner == cell {
            return Err(Error::new(
                ErrorKind::InvalidProgramState,
                "cannot replace the running Program",
            ));
        }
        program.check_inactive()
    }

    fn program_for_edit(&self, cell: Cell) -> Result<&Program> {
        self.check_manual_write()?;
        self.workbook.check_cell(cell)?;
        let program = self
            .current_program(cell)
            .ok_or_else(|| Error::new(ErrorKind::InvalidProgramState, "cell has no Program"))?;
        self.check_program_edit(cell, program)?;
        Ok(program)
    }

    pub(crate) fn cell_mode(&self, cell: Cell) -> Option<ProgramMode> {
        self.current_program(cell).map(|program| program.mode)
    }

    pub(crate) fn set_cell_mode(&mut self, cell: Cell, mode: ProgramMode) -> Result<()> {
        let program = self.program_for_edit(cell)?;
        if program.mode != mode {
            let mut updated = program.clone();
            updated.change_mode(mode);
            let edit = self.stage(cell)?;
            edit.content = Some(PendingContent::Program(Box::new(updated)));
            edit.initialize_reactive = mode == ProgramMode::Reactive;
        }
        Ok(())
    }

    pub(crate) fn set_cell_source(&mut self, cell: Cell, source: &str) -> Result<()> {
        let program = self.program_for_edit(cell)?;
        let mut updated = program.clone();
        updated.replace_source(source)?;
        self.stage(cell)?.content = Some(PendingContent::Program(Box::new(updated)));
        Ok(())
    }

    pub(crate) fn set_cell_type(&mut self, cell: Cell, kind: &str) -> Result<()> {
        self.check_manual_write()?;
        self.workbook.check_cell(cell)?;
        let program = self.current_program(cell);
        let value = self.current_value(cell);
        let edit = if kind == "program" {
            if program.is_some() {
                return Ok(());
            }
            if value != &Value::Null {
                return Err(Error::new(
                    ErrorKind::InvalidProgramState,
                    "a Program requires an empty cell",
                ));
            }
            PendingContent::Program(Box::new(Program::new(cell, "return 0")?))
        } else {
            if let Some(program) = program {
                self.check_program_edit(cell, program)?;
            }
            let kind = match kind {
                "empty" => InputKind::Empty,
                "number" => InputKind::Number,
                "text" | "string" => InputKind::Text,
                "bool" => InputKind::Bool,
                _ => {
                    return Err(Error::new(
                        ErrorKind::TypeError,
                        "expected empty, number, string, bool, or program",
                    ))
                }
            };
            PendingContent::Value(convert_kind(value.clone(), kind)?)
        };
        let staged = self.stage(cell)?;
        staged.content = Some(edit);
        staged.initialize_reactive = false;
        Ok(())
    }

    pub fn cell_type(&mut self, cell: Cell) -> Result<&'static str> {
        self.workbook.check_cell(cell)?;
        if cell != self.owner {
            workflow::record_read(&mut self.reads, cell)?;
        }
        if self.current_program(cell).is_some() {
            return Ok("program");
        }
        Ok(match self.current_value(cell) {
            Value::Null => "empty",
            Value::Bool(_) => "bool",
            Value::Number(_) => "number",
            Value::Text(_) => "string",
            Value::Array(_) => "array",
            _ => "object",
        })
    }
}
