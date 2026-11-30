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
pub(crate) struct SheetSnapshot {
    cells: Vec<CellRecord>,
}

#[derive(Serialize, Deserialize)]
struct CellRecord {
    at: Point,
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
    reads: Vec<Point>,
    retry_reads: Vec<Point>,
    error: Option<Error>,
    triggers: Vec<Point>,
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "type", content = "data", rename_all = "snake_case")]
enum StoredTarget {
    Cell(Point),
    Rectangle(Point, Point),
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

impl SheetSnapshot {
    pub(crate) fn capture(grid: &Workbook) -> Result<Self> {
        if grid.queued_programs() != 0 {
            return Err(Error::new(
                ErrorKind::InvalidProgramState,
                "finish or cancel queued programs before saving",
            ));
        }
        let mut cells = Vec::new();
        for (cell, value) in grid.occupied_cells() {
            let content = if let Some(program) = grid.programs.get(&cell) {
                program.check_inactive()?;
                let selection = program
                    .selection
                    .objects()
                    .map(|target| match target {
                        Target::Cell(cell) => StoredTarget::Cell(point(cell)),
                        Target::Rectangle(range) => {
                            let (a, b) = range.corners();
                            StoredTarget::Rectangle(point(a), point(b))
                        }
                    })
                    .collect();
                Content::Program(Box::new(StoredProgram {
                    source: program.source.clone(),
                    mode: program.mode,
                    result: program
                        .has_result
                        .then(|| StoredValue::capture(&program.result, 0))
                        .transpose()?,
                    status: program.status,
                    selection,
                    reads: program.reads.iter().copied().map(point).collect(),
                    retry_reads: program.retry_reads.iter().copied().map(point).collect(),
                    error: program.error.clone(),
                    triggers: program.triggers.iter().copied().map(point).collect(),
                }))
            } else if value == &Value::Null {
                Content::Empty
            } else {
                Content::Value(StoredValue::capture(value, 0)?)
            };
            cells.push(CellRecord {
                at: point(cell),
                style: grid.cell_colors(cell).cloned(),
                content,
            });
        }
        Ok(Self { cells })
    }

    pub(crate) fn restore(self) -> Result<Workbook> {
        let mut grid = Workbook::default();
        let mut seen = BTreeSet::new();
        for record in self.cells {
            let cell = grid.cell(record.at[0], record.at[1])?;
            if !seen.insert(cell) {
                return Err(invalid("duplicate stored cell"));
            }
            if let Some(style) = record.style {
                grid.set_cell_colors(cell, style)?;
            }
            match record.content {
                Content::Empty => {}
                Content::Value(value) => grid.insert(cell, value.restore(0)?),
                Content::Program(stored) => {
                    let program = stored.restore(&grid, cell)?;
                    grid.programs.insert(cell, program);
                }
            }
        }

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
        Ok(grid)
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
        let resolve = |[x, y]: Point| grid.cell(x, y);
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
                    StoredTarget::Rectangle([x1, y1], [x2, y2]) => {
                        grid.range(x1, y1, x2, y2).map(Target::Rectangle)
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
