use super::{
    Cell, CellColors, Program, ProgramMode, ProgramStatus, Selection, Target, Workbook,
    MAX_SELECTION,
};
use crate::{Error, ErrorKind, Result, Value};
use num_bigint::BigInt;
use num_rational::BigRational;
use num_traits::Signed;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

type Point = [u32; 2];

#[derive(Serialize, Deserialize)]
#[serde(untagged)]
enum StoredRef {
    Local(Point),
    Across([u32; 3]),
}

impl StoredRef {
    fn capture(cell: Cell, sheet: u32) -> Self {
        if cell.sheet() == sheet {
            Self::Local(point(cell))
        } else {
            Self::Across([cell.sheet(), cell.x(), cell.y()])
        }
    }

    fn resolve(self, grid: &Workbook, sheet: u32) -> Result<Cell> {
        let [sheet, x, y] = match self {
            Self::Local([x, y]) => [sheet, x, y],
            Self::Across(address) => address,
        };
        grid.address(sheet, x, y)
    }
}

#[derive(Serialize, Deserialize)]
pub(crate) struct SheetSnapshot {
    cells: Vec<CellRecord>,
}

#[derive(Serialize, Deserialize)]
pub(crate) struct CellRecord {
    pub(crate) at: Point,
    style: Option<CellColors>,
    content: Content,
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "type", content = "data", rename_all = "snake_case")]
enum Content {
    Empty,
    Value(StoredValue),
    Program(Box<StoredProgram>),
}

#[derive(Serialize, Deserialize)]
struct StoredProgram {
    source: String,
    mode: ProgramMode,
    result: Option<StoredValue>,
    status: ProgramStatus,
    selection: Vec<StoredTarget>,
    reads: Vec<StoredRef>,
    retry_reads: Vec<StoredRef>,
    error: Option<Error>,
    triggers: Vec<StoredRef>,
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "type", content = "data", rename_all = "snake_case")]
enum StoredTarget {
    Cell(StoredRef),
    Rectangle(StoredRef, StoredRef),
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "type", content = "data", rename_all = "snake_case")]
enum StoredValue {
    Null,
    Bool(bool),
    Number(String, String),
    Text(String),
    Array(Vec<StoredValue>),
}

fn point(cell: Cell) -> Point {
    [cell.x(), cell.y()]
}

fn invalid(message: &str) -> Error {
    Error::new(ErrorKind::TypeError, message)
}

impl StoredValue {
    fn capture(value: &Value, depth: usize) -> Result<Self> {
        if depth > 48 {
            return Err(invalid("stored value nesting exceeds 48"));
        }
        Ok(match value {
            Value::Null => Self::Null,
            Value::Bool(value) => Self::Bool(*value),
            Value::Number(value) => {
                if value.numer().bits().max(value.denom().bits()) > 65_536 {
                    return Err(invalid("stored number exceeds the numeric budget"));
                }
                Self::Number(value.numer().to_string(), value.denom().to_string())
            }
            Value::Text(value) => Self::Text(value.to_string()),
            Value::Array(items) => Self::Array(
                items
                    .iter()
                    .map(|v| Self::capture(v, depth + 1))
                    .collect::<Result<_>>()?,
            ),
            _ => {
                return Err(invalid(
                    "SQLite v1 cannot save a runtime object, error value or grid handle",
                ))
            }
        })
    }

    fn restore(self, depth: usize) -> Result<Value> {
        if depth > 48 {
            return Err(invalid("stored value nesting exceeds 48"));
        }
        Ok(match self {
            Self::Null => Value::Null,
            Self::Bool(value) => Value::Bool(value),
            Self::Number(numerator, denominator) => {
                let parse = |value: &str| -> Result<BigInt> {
                    if value.len() > 19_730 {
                        return Err(invalid("stored number exceeds the numeric budget"));
                    }
                    let number = value
                        .parse::<BigInt>()
                        .map_err(|_| invalid("invalid stored integer"))?;
                    if number.bits() > 65_536 {
                        return Err(invalid("stored number exceeds the numeric budget"));
                    }
                    Ok(number)
                };
                let (numerator, denominator) = (parse(&numerator)?, parse(&denominator)?);
                if !denominator.is_positive() {
                    return Err(invalid("stored denominator must be positive"));
                }
                Value::Number(BigRational::new(numerator, denominator).into())
            }
            Self::Text(value) => Value::Text(value.into()),
            Self::Array(items) => Value::Array(
                items
                    .into_iter()
                    .map(|v| v.restore(depth + 1))
                    .collect::<Result<Vec<_>>>()?
                    .into(),
            ),
        })
    }
}

impl CellRecord {
    pub(crate) fn capture(grid: &Workbook, cell: Cell) -> Result<Option<Self>> {
        let sheet = cell.sheet();
        let style = grid.cell_colors(cell).cloned();
        let content = if let Some(program) = grid.programs.get(&cell) {
            program.check_inactive()?;
            let selection = program
                .selection
                .objects()
                .map(|target| match target {
                    Target::Cell(cell) => StoredTarget::Cell(StoredRef::capture(cell, sheet)),
                    Target::Rectangle(range) => {
                        let (a, b) = range.corners();
                        StoredTarget::Rectangle(
                            StoredRef::capture(a, sheet),
                            StoredRef::capture(b, sheet),
                        )
                    }
                })
                .collect();
            let refs = |cells: &BTreeSet<Cell>| {
                cells
                    .iter()
                    .map(|&c| StoredRef::capture(c, sheet))
                    .collect()
            };
            Content::Program(Box::new(StoredProgram {
                source: program.source.clone(),
                mode: program.mode,
                result: program
                    .has_result
                    .then(|| StoredValue::capture(&program.result, 0))
                    .transpose()?,
                status: program.status,
                selection,
                reads: refs(&program.reads),
                retry_reads: refs(&program.retry_reads),
                error: program.error.clone(),
                triggers: program
                    .triggers
                    .iter()
                    .map(|&c| StoredRef::capture(c, sheet))
                    .collect(),
            }))
        } else if let Some(value) = grid.values.get(&cell) {
            Content::Value(StoredValue::capture(value, 0)?)
        } else if style.is_some() {
            Content::Empty
        } else {
            return Ok(None);
        };
        Ok(Some(Self {
            at: point(cell),
            style,
            content,
        }))
    }

    pub(crate) fn restore(self, grid: &mut Workbook, sheet: u32) -> Result<()> {
        let cell = grid.cell_on(sheet, self.at[0], self.at[1])?;
        if let Some(style) = self.style {
            grid.set_cell_colors(cell, style)?;
        }
        match self.content {
            Content::Empty => {}
            Content::Value(value) => grid.insert(cell, value.restore(0)?),
            Content::Program(stored) => {
                let program = stored.restore(grid, cell)?;
                grid.programs.insert(cell, program);
            }
        }
        Ok(())
    }
}

impl SheetSnapshot {
    pub(crate) fn ensure_saveable(grid: &Workbook) -> Result<()> {
        if grid.queued_programs() != 0 {
            return Err(Error::new(
                ErrorKind::InvalidProgramState,
                "finish or cancel queued programs before saving",
            ));
        }
        for program in grid.programs.values() {
            program.check_inactive()?;
        }
        Ok(())
    }

    pub(crate) fn capture(grid: &Workbook, sheet: u32) -> Result<Self> {
        let mut cells = Vec::new();
        for (cell, _) in grid
            .occupied_cells()
            .filter(|(cell, _)| cell.sheet() == sheet)
        {
            if let Some(record) = CellRecord::capture(grid, cell)? {
                cells.push(record);
            }
        }
        Ok(Self { cells })
    }

    pub(crate) fn restore_into(self, grid: &mut Workbook, sheet: u32) -> Result<()> {
        let mut seen = BTreeSet::new();
        for record in self.cells {
            if !seen.insert(record.at) {
                return Err(invalid("duplicate stored cell"));
            }
            record.restore(grid, sheet)?;
        }
        Ok(())
    }

    pub(crate) fn finish_restore(grid: &mut Workbook) -> Result<()> {
        let programs: Vec<_> = grid.programs.keys().copied().collect();
        for &cell in &programs {
            grid.watch(cell);
        }
        // Validate committed automatic edges in one topological pass.
        let mut incoming: BTreeMap<_, _> = grid
            .programs
            .iter()
            .filter_map(|(&cell, program)| {
                (program.mode == ProgramMode::Reactive).then(|| {
                    (
                        cell,
                        program
                            .reads
                            .iter()
                            .filter(|dependency| {
                                grid.programs
                                    .get(dependency)
                                    .is_some_and(|p| p.mode == ProgramMode::Reactive)
                            })
                            .count(),
                    )
                })
            })
            .collect();
        let mut ready: Vec<_> = incoming
            .iter()
            .filter_map(|(&cell, &count)| (count == 0).then_some(cell))
            .collect();
        let mut visited = 0;
        while let Some(cell) = ready.pop() {
            visited += 1;
            for target in grid.watchers.get(&cell).into_iter().flatten() {
                if grid.programs[target].reads.contains(&cell) {
                    if let Some(count) = incoming.get_mut(target) {
                        *count -= 1;
                        if *count == 0 {
                            ready.push(*target);
                        }
                    }
                }
            }
        }
        if visited != incoming.len() {
            return Err(Error::new(
                ErrorKind::DependencyCycle,
                "stored automatic dependency cycle",
            ));
        }
        Ok(())
    }
}

impl StoredProgram {
    fn restore(self, grid: &Workbook, cell: Cell) -> Result<Program> {
        if matches!(
            self.status,
            ProgramStatus::Running | ProgramStatus::Waiting | ProgramStatus::Queued
        ) || self.reads.len() > MAX_SELECTION
            || self.retry_reads.len() > MAX_SELECTION
        {
            return Err(invalid("invalid stored Program state"));
        }
        let resolve = |address: StoredRef| address.resolve(grid, cell.sheet());
        let mut program = Program::new(cell, &self.source)?;
        program.mode = self.mode;
        program.status = self.status;
        program.has_result = self.result.is_some();
        program.result = self
            .result
            .map(|value| value.restore(0))
            .transpose()?
            .unwrap_or(Value::Null);
        program.selection = Selection::from_objects(
            self.selection
                .into_iter()
                .map(|target| match target {
                    StoredTarget::Cell(at) => resolve(at).map(Target::Cell),
                    StoredTarget::Rectangle(a, b) => {
                        let (a, b) = (resolve(a)?, resolve(b)?);
                        if a.sheet() != b.sheet() {
                            return Err(invalid("stored rectangle spans multiple sheets"));
                        }
                        Ok(Target::Rectangle(super::Range::new(a, b)))
                    }
                })
                .collect::<Result<_>>()?,
        )?;
        program.reads = self.reads.into_iter().map(resolve).collect::<Result<_>>()?;
        program.retry_reads = self
            .retry_reads
            .into_iter()
            .map(resolve)
            .collect::<Result<_>>()?;
        program.error = self.error;
        program.triggers = self
            .triggers
            .into_iter()
            .map(resolve)
            .collect::<Result<_>>()?;
        Ok(program)
    }
}
