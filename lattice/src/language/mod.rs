mod builtins;
mod evaluator;
mod lexer;
mod parser;
mod runtime;

use crate::{grid::Execution, Result, Value};
use std::sync::Arc;

pub use runtime::Object;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Statement {
    location: (usize, usize),
    kind: StatementKind,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum StatementKind {
    Assign(Expr, Expr),
    Link(String, String),
    Function(Arc<Function>),
    Class(Arc<Class>),
    Try(Vec<Statement>, String, Vec<Statement>),
    Break,
    Continue,
    Return(Option<Expr>),
    Evaluate(Expr),
    If(Expr, Vec<Statement>, Vec<Statement>),
    While(Expr, Vec<Statement>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Expr {
    height: usize,
    location: (usize, usize),
    kind: ExprKind,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum ExprKind {
    Literal(Value),
    Name(String),
    Array(Vec<Expr>),
    Rectangle(Box<Expr>, Box<Expr>),
    Index(Box<Expr>, Box<Expr>),
    Method(Box<Expr>, String, Vec<Expr>),
    Member(Box<Expr>, String),
    Call(String, Vec<Expr>),
    New(String, Vec<Expr>),
    Update(Box<Expr>, i64),
    Unary(Unary, Box<Expr>),
    Binary(Binary, Box<Expr>, Box<Expr>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Unary {
    Negate,
    Positive,
    Not,
    Length,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Binary {
    Or,
    And,
    Equal,
    NotEqual,
    Less,
    LessEqual,
    Greater,
    GreaterEqual,
    Add,
    Subtract,
    Multiply,
    Divide,
    Remainder,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Function {
    name: String,
    parameters: Vec<String>,
    body: Vec<Statement>,
    private: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Class {
    name: String,
    parent: Option<String>,
    fields: Vec<Field>,
    methods: Vec<Arc<Function>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Field {
    name: String,
    initial: Expr,
    private: bool,
}

pub(crate) fn parse(source: &str) -> Result<Vec<Statement>> {
    parser::parse(source)
}

pub(crate) fn execute(code: &[Statement], execution: &mut Execution<'_>) -> Result<Value> {
    evaluator::execute(code, execution)
}
