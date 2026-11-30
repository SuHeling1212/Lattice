mod clock;
mod document;
mod grid;
mod gui;
#[cfg(not(target_arch = "wasm32"))]
pub mod host;
mod language;
#[cfg(not(target_arch = "wasm32"))]
pub mod persistence;

pub use document::{Document, Sheet, SheetId};
pub use grid::{
    CancellationToken, Cell, ProgramMode, ProgramStatus, Range, RunEvent, ScheduleState,
    ScheduleWave, Selection, Selector, Workbook,
};
pub use language::Object;
use num_rational::BigRational;
use std::{error::Error as StdError, fmt, sync::Arc};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Value {
    Null,
    Bool(bool),
    Number(Arc<BigRational>),
    Text(Arc<str>),
    Array(Arc<[Value]>),
    Object(Arc<Object>),
    Caught(Arc<Error>),
    Cell(Cell),
    Range(Range),
    Selection(Selection),
    Selector(Selector),
}

impl From<i64> for Value {
    fn from(value: i64) -> Self {
        Self::Number(BigRational::from_integer(value.into()).into())
    }
}

impl fmt::Display for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Null => write!(f, "null"),
            Self::Bool(value) => write!(f, "{value}"),
            Self::Number(value) => write!(f, "{value}"),
            Self::Text(value) => write!(f, "{value}"),
            Self::Array(values) => {
                write!(f, "[")?;
                for (index, value) in values.iter().enumerate() {
                    if index > 0 {
                        write!(f, ", ")?;
                    }
                    write!(f, "{value}")?;
                }
                write!(f, "]")
            }
            Self::Caught(error) => write!(f, "{error}"),
            Self::Object(object) => write!(f, "{}", object.name()),
            Self::Cell(cell) => write!(f, "Cell({}, {})", cell.x(), cell.y()),
            Self::Range(range) => {
                let (start, end) = range.corners();
                write!(
                    f,
                    "{{[{}, {}], [{}, {}]}}",
                    start.x(),
                    start.y(),
                    end.x(),
                    end.y()
                )
            }
            Self::Selection(selection) => write!(f, "Selection({})", selection.size()),
            Self::Selector(_) => write!(f, "Selector"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum ErrorKind {
    Syntax,
    UnknownName,
    UnknownMethod,
    TypeError,
    InvalidCoordinate,
    DivisionByZero,
    ProtectedProgram,
    InvalidProgramState,
    ResourceLimit,
    Cancelled,
    DependencyCycle,
    ReactiveWrite,
    LinkCycle,
    PrivateMember,
    HostUnavailable,
    WorkflowTimeout,
    WorkflowDeadlock,
    WorkflowConflict,
    Network,
    InvalidJson,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Error {
    pub kind: ErrorKind,
    pub message: String,
    pub location: Option<(usize, usize)>,
}

impl Error {
    pub fn new(kind: ErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
            location: None,
        }
    }

    fn at(mut self, location: (usize, usize)) -> Self {
        self.location.get_or_insert(location);
        self
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some((line, column)) = self.location {
            write!(f, "{line}:{column}: ")?;
        }
        write!(f, "{:?}: {}", self.kind, self.message)
    }
}

impl StdError for Error {}

pub type Result<T> = std::result::Result<T, Error>;

pub fn parse_number(text: &str) -> Result<BigRational> {
    use num_bigint::BigInt;

    if text.len() > 10_000 {
        return Err(Error::new(
            ErrorKind::ResourceLimit,
            "numeric literal is too long",
        ));
    }
    let (integer, fractional) = text.split_once('.').unwrap_or((text, ""));
    let digits = integer
        .strip_prefix('-')
        .or_else(|| integer.strip_prefix('+'))
        .unwrap_or(integer);
    if digits.is_empty()
        || !digits.bytes().all(|byte| byte.is_ascii_digit())
        || (text.contains('.') && fractional.is_empty())
        || !fractional.bytes().all(|byte| byte.is_ascii_digit())
    {
        return Err(Error::new(ErrorKind::Syntax, "invalid decimal literal"));
    }
    let numerator = format!("{integer}{fractional}")
        .parse::<BigInt>()
        .map_err(|_| Error::new(ErrorKind::Syntax, "invalid decimal literal"))?;
    Ok(BigRational::new(
        numerator,
        BigInt::from(10).pow(fractional.len() as u32),
    ))
}
