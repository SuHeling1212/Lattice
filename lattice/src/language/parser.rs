use super::{
    lexer::{lex, Kind, Token},
    Binary, Class, Expr, ExprKind, Field, Function, Statement, StatementKind, Unary,
};
use crate::{parse_number, Error, ErrorKind, Result, Value};
use std::{collections::HashSet, sync::Arc};

const MAX_PARSE_DEPTH: usize = 64;

pub(super) fn parse(source: &str) -> Result<Vec<Statement>> {
    if source.len() > 65_536 {
        return Err(Error::new(
            ErrorKind::ResourceLimit,
            "Program source exceeds 64 KiB",
        ));
    }
    let code = Parser {
        tokens: lex(source)?,
        index: 0,
    }
    .statements(false, 0)?;
    validate_declarations(&code)?;
    Ok(code)
}

fn validate_declarations(code: &[Statement]) -> Result<()> {
    let mut functions = HashSet::new();
    let mut classes = HashSet::new();
    validate_statements(code, true, false)?;
    for statement in code {
        let duplicate = match &statement.kind {
            StatementKind::Function(function) => {
                !functions.insert((&function.name, function.parameters.len()))
            }
            StatementKind::Class(class) => !classes.insert(&class.name),
            _ => false,
        };
        if duplicate {
            return Err(
                Error::new(ErrorKind::Syntax, "duplicate Program declaration")
                    .at(statement.location),
            );
        }
    }
    Ok(())
}

fn validate_statements(code: &[Statement], top: bool, in_loop: bool) -> Result<()> {
    for statement in code {
        match &statement.kind {
            StatementKind::Function(_) | StatementKind::Class(_) if !top => {
                return Err(Error::new(
                    ErrorKind::Syntax,
                    "declaration is only allowed at Program scope",
                )
                .at(statement.location));
            }
            StatementKind::Break | StatementKind::Continue if !in_loop => {
                return Err(
                    Error::new(ErrorKind::Syntax, "break or continue outside a loop")
                        .at(statement.location),
                );
            }
            StatementKind::Function(function) => validate_statements(&function.body, false, false)?,
            StatementKind::Class(class) => {
                for method in &class.methods {
                    validate_statements(&method.body, false, false)?;
                }
            }
            StatementKind::If(_, left, right) | StatementKind::Try(left, _, right) => {
                validate_statements(left, false, in_loop)?;
                validate_statements(right, false, in_loop)?;
            }
            StatementKind::While(_, body) => validate_statements(body, false, true)?,
            _ => {}
        }
    }
    Ok(())
}

struct Parser {
    tokens: Vec<Token>,
    index: usize,
}

impl Parser {
    fn token(&self) -> &Token {
        &self.tokens[self.index]
    }

    fn take(&mut self) -> Token {
        let token = self.token().clone();
        if token.kind != Kind::End {
            self.index += 1;
        }
        token
    }

    fn accept(&mut self, kind: Kind) -> bool {
        if self.token().kind == kind {
            self.take();
            return true;
        }
        false
    }

    fn expect(&mut self, kind: Kind, message: &str) -> Result<()> {
        if self.accept(kind) {
            Ok(())
        } else {
            Err(self.error(message))
        }
    }

    fn word(&self, word: &str) -> bool {
        matches!(&self.token().kind, Kind::Name(name) if name == word)
    }

    fn separator(&self) -> bool {
        matches!(self.token().kind, Kind::Newline | Kind::Semicolon)
    }

    fn newlines(&mut self) {
        while self.accept(Kind::Newline) {}
    }

    fn error(&self, message: &str) -> Error {
        Error::new(ErrorKind::Syntax, message).at(self.token().location)
    }

    fn depth(&self, depth: usize) -> Result<()> {
        if depth >= MAX_PARSE_DEPTH {
            return Err(
                Error::new(ErrorKind::ResourceLimit, "Program nesting is too deep")
                    .at(self.token().location),
            );
        }
        Ok(())
    }

    fn statements(&mut self, in_block: bool, depth: usize) -> Result<Vec<Statement>> {
        self.depth(depth)?;
        let mut statements = Vec::new();
        loop {
            while self.separator() {
                self.take();
            }
            if in_block && self.accept(Kind::RightBrace) {
                return Ok(statements);
            }
            if self.token().kind == Kind::End {
                if in_block {
                    return Err(self.error("expected '}'"));
                }
                return Ok(statements);
            }
            statements.push(self.statement(depth)?);
            if !self.separator() && !matches!(self.token().kind, Kind::End | Kind::RightBrace) {
                return Err(self.error("expected a newline or ';' after the statement"));
            }
        }
    }

    fn block(&mut self, depth: usize) -> Result<Vec<Statement>> {
        self.newlines();
        self.expect(Kind::LeftBrace, "expected '{'")?;
        self.statements(true, depth)
    }

    fn if_statement(&mut self, depth: usize) -> Result<StatementKind> {
        self.depth(depth)?;
        self.take();
        let condition = self.expression(0, depth)?;
        let yes = self.block(depth + 1)?;
        let after_block = self.index;
        self.newlines();
        let no = if self.word("else") {
            self.take();
            self.newlines();
            if self.word("if") {
                let location = self.token().location;
                vec![Statement {
                    location,
                    kind: self.if_statement(depth + 1)?,
                }]
            } else {
                self.block(depth + 1)?
            }
        } else {
            self.index = after_block;
            Vec::new()
        };
        Ok(StatementKind::If(condition, yes, no))
    }

    fn statement(&mut self, depth: usize) -> Result<Statement> {
        let location = self.token().location;
        let kind = if self.word("return") {
            self.take();
            let value =
                if self.separator() || matches!(self.token().kind, Kind::End | Kind::RightBrace) {
                    None
                } else {
                    Some(self.expression(0, depth)?)
                };
            StatementKind::Return(value)
        } else if self.word("if") {
            self.if_statement(depth)?
        } else if self.word("while") {
            self.take();
            let condition = self.expression(0, depth)?;
            StatementKind::While(condition, self.block(depth + 1)?)
        } else if self.word("func") || self.word("public") || self.word("private") {
            let private = self.visibility();
            if !self.word("func") {
                return Err(self.error("expected 'func'"));
            }
            self.take();
            StatementKind::Function(self.function(private, false, depth)?)
        } else if self.word("class") {
            self.take();
            StatementKind::Class(self.class(depth)?)
        } else if self.word("try") {
            self.take();
            let body = self.block(depth + 1)?;
            self.newlines();
            if !self.word("catch") {
                return Err(self.error("expected 'catch' after try block"));
            }
            self.take();
            self.expect(Kind::LeftParen, "expected '(' after catch")?;
            let name = self.identifier("expected a catch variable")?;
            self.expect(Kind::RightParen, "expected ')' after catch variable")?;
            StatementKind::Try(body, name, self.block(depth + 1)?)
        } else if self.word("break") {
            self.take();
            StatementKind::Break
        } else if self.word("continue") {
            self.take();
            StatementKind::Continue
        } else {
            let target = self.expression(0, depth)?;
            if self.accept(Kind::Assign) {
                if !assignable(&target, true) {
                    return Err(
                        Error::new(ErrorKind::Syntax, "invalid assignment target").at(location)
                    );
                }
                self.newlines();
                StatementKind::Assign(target, self.expression(0, depth)?)
            } else if self.word("link") {
                let ExprKind::Name(name) = target.kind else {
                    return Err(self.error("link requires two variable names"));
                };
                if reserved(&name) {
                    return Err(
                        Error::new(ErrorKind::Syntax, "cannot link a reserved name").at(location)
                    );
                }
                self.take();
                StatementKind::Link(name, self.identifier("expected a link target")?)
            } else {
                StatementKind::Evaluate(target)
            }
        };
        Ok(Statement { location, kind })
    }

    fn visibility(&mut self) -> bool {
        let private = self.word("private");
        if private || self.word("public") {
            self.take();
        }
        private
    }

    fn identifier(&mut self, message: &str) -> Result<String> {
        let location = self.token().location;
        let name = self.name(message)?;
        if reserved(&name) {
            return Err(Error::new(ErrorKind::Syntax, "reserved identifier").at(location));
        }
        Ok(name)
    }

    fn function(
        &mut self,
        private: bool,
        constructor: bool,
        depth: usize,
    ) -> Result<Arc<Function>> {
        let name = if constructor {
            "init".into()
        } else {
            self.identifier("expected a function name")?
        };
        self.expect(Kind::LeftParen, "expected '(' before parameters")?;
        let mut parameters = Vec::new();
        self.newlines();
        if !self.accept(Kind::RightParen) {
            loop {
                let parameter = self.identifier("expected a parameter name")?;
                if parameters.contains(&parameter) {
                    return Err(self.error("duplicate parameter"));
                }
                parameters.push(parameter);
                self.newlines();
                if self.accept(Kind::RightParen) {
                    break;
                }
                self.expect(Kind::Comma, "expected ',' or ')' after parameter")?;
                self.newlines();
            }
        }
        Ok(Arc::new(Function {
            name,
            parameters,
            body: self.block(depth + 1)?,
            private,
        }))
    }

    fn class(&mut self, depth: usize) -> Result<Arc<Class>> {
        let name = self.identifier("expected a class name")?;
        let parent = if self.word("extends") {
            self.take();
            Some(self.identifier("expected a parent class")?)
        } else {
            None
        };
        self.newlines();
        self.expect(Kind::LeftBrace, "expected '{' before class body")?;
        let mut fields = Vec::new();
        let mut methods = Vec::new();
        let mut field_names = HashSet::new();
        let mut signatures = HashSet::new();
        loop {
            while self.separator() {
                self.take();
            }
            if self.accept(Kind::RightBrace) {
                break;
            }
            let private = self.visibility();
            if self.word("func") || self.word("init") {
                let constructor = self.word("init");
                self.take();
                let function = self.function(private, constructor, depth + 1)?;
                if !signatures.insert((function.name.clone(), function.parameters.len())) {
                    return Err(self.error("duplicate method signature"));
                }
                methods.push(function);
            } else {
                let field = self.identifier("expected a class field or method")?;
                if !field_names.insert(field.clone()) {
                    return Err(self.error("duplicate field"));
                }
                self.expect(Kind::Assign, "expected '=' before field initializer")?;
                self.newlines();
                fields.push(Field {
                    name: field,
                    initial: self.expression(0, depth + 1)?,
                    private,
                });
            }
            if !self.separator() && self.token().kind != Kind::RightBrace {
                return Err(self.error("expected a newline or ';' after a class member"));
            }
        }
        Ok(Arc::new(Class {
            name,
            parent,
            fields,
            methods,
        }))
    }

    fn name(&mut self, message: &str) -> Result<String> {
        let token = self.take();
        match token.kind {
            Kind::Name(name) => Ok(name),
            _ => Err(Error::new(ErrorKind::Syntax, message).at(token.location)),
        }
    }

    fn list(&mut self, end: Kind, depth: usize) -> Result<Vec<Expr>> {
        let mut entries = Vec::new();
        self.newlines();
        if self.accept(end.clone()) {
            return Ok(entries);
        }
        loop {
            entries.push(self.expression(0, depth)?);
            self.newlines();
            if self.accept(end.clone()) {
                return Ok(entries);
            }
            self.expect(Kind::Comma, "expected ',' or a closing delimiter")?;
            self.newlines();
        }
    }

    fn expression(&mut self, precedence: u8, depth: usize) -> Result<Expr> {
        self.depth(depth)?;
        let head = self.take();
        let kind = match head.kind {
            Kind::Number(text) => ExprKind::Literal(Value::Number(
                parse_number(&text).map_err(|e| e.at(head.location))?.into(),
            )),
            Kind::Text(text) => ExprKind::Literal(Value::Text(text.into())),
            Kind::Name(name) if name == "null" => ExprKind::Literal(Value::Null),
            Kind::Name(name) if name == "true" => ExprKind::Literal(Value::Bool(true)),
            Kind::Name(name) if name == "false" => ExprKind::Literal(Value::Bool(false)),
            Kind::Name(name) if name == "new" => {
                let class = self.identifier("expected a class name after 'new'")?;
                self.expect(Kind::LeftParen, "expected '(' after class name")?;
                ExprKind::New(class, self.list(Kind::RightParen, depth + 1)?)
            }
            Kind::Name(name) if name == "not" => self.unary(Unary::Not, depth)?,
            Kind::Name(name) => ExprKind::Name(name),
            Kind::LeftBracket => ExprKind::Array(self.list(Kind::RightBracket, depth + 1)?),
            Kind::LeftBrace => {
                let coords = self.list(Kind::RightBrace, depth + 1)?;
                let [start, end] = <[Expr; 2]>::try_from(coords).map_err(|_| {
                    Error::new(
                        ErrorKind::Syntax,
                        "rectangle requires two coordinates: {[x1, y1], [x2, y2]}",
                    )
                    .at(head.location)
                })?;
                ExprKind::Rectangle(Box::new(start), Box::new(end))
            }
            Kind::LeftParen => {
                self.newlines();
                let nested = self.expression(0, depth + 1)?;
                self.newlines();
                self.expect(Kind::RightParen, "expected ')'")?;
                nested.kind
            }
            Kind::Minus => self.unary(Unary::Negate, depth)?,
            Kind::Plus => self.unary(Unary::Positive, depth)?,
            Kind::Bang => self.unary(Unary::Not, depth)?,
            Kind::Hash => self.unary(Unary::Length, depth)?,
            _ => {
                return Err(
                    Error::new(ErrorKind::Syntax, "expected an expression").at(head.location)
                )
            }
        };
        let mut left = expression_at(head.location, kind)?;
        loop {
            let location = self.token().location;
            let kind = match &self.token().kind {
                Kind::Dot => {
                    self.take();
                    let name = self.name("expected a method name")?;
                    if self.accept(Kind::LeftParen) {
                        ExprKind::Method(
                            Box::new(left),
                            name,
                            self.list(Kind::RightParen, depth + 1)?,
                        )
                    } else {
                        ExprKind::Member(Box::new(left), name)
                    }
                }
                Kind::LeftParen => {
                    let ExprKind::Name(name) = left.kind else {
                        return Err(self.error("expected a function name before '('"));
                    };
                    self.take();
                    ExprKind::Call(name, self.list(Kind::RightParen, depth + 1)?)
                }
                Kind::Increment | Kind::Decrement => {
                    let increment = self.take().kind == Kind::Increment;
                    if !assignable(&left, true) {
                        return Err(self.error("invalid update target"));
                    }
                    ExprKind::Update(Box::new(left), if increment { 1 } else { -1 })
                }
                Kind::LeftBracket => {
                    self.take();
                    self.newlines();
                    let index = self.expression(0, depth + 1)?;
                    self.newlines();
                    self.expect(Kind::RightBracket, "expected ']'")?;
                    ExprKind::Index(Box::new(left), Box::new(index))
                }
                token => {
                    let Some((weight, operator)) = binary(token) else {
                        break;
                    };
                    if weight < precedence {
                        break;
                    }
                    self.take();
                    self.newlines();
                    let right = self.expression(weight + 1, depth + 1)?;
                    ExprKind::Binary(operator, Box::new(left), Box::new(right))
                }
            };
            left = expression_at(location, kind)?;
        }
        Ok(left)
    }

    fn unary(&mut self, operator: Unary, depth: usize) -> Result<ExprKind> {
        Ok(ExprKind::Unary(
            operator,
            Box::new(self.expression(7, depth + 1)?),
        ))
    }
}

fn binary(token: &Kind) -> Option<(u8, Binary)> {
    use Binary::*;
    Some(match token {
        Kind::Name(name) if name == "or" => (1, Or),
        Kind::Name(name) if name == "and" => (2, And),
        Kind::Equal => (3, Equal),
        Kind::NotEqual => (3, NotEqual),
        Kind::Less => (4, Less),
        Kind::LessEqual => (4, LessEqual),
        Kind::Greater => (4, Greater),
        Kind::GreaterEqual => (4, GreaterEqual),
        Kind::Plus => (5, Add),
        Kind::Minus => (5, Subtract),
        Kind::Star => (6, Multiply),
        Kind::Slash => (6, Divide),
        Kind::Percent => (6, Remainder),
        _ => return None,
    })
}

fn expression_at(location: (usize, usize), kind: ExprKind) -> Result<Expr> {
    let list_height = |items: &[Expr]| items.iter().map(|item| item.height).max().unwrap_or(0);
    let height = 1 + match &kind {
        ExprKind::Literal(_) | ExprKind::Name(_) => 0,
        ExprKind::Array(items) | ExprKind::Call(_, items) | ExprKind::New(_, items) => {
            list_height(items)
        }
        ExprKind::Rectangle(left, right)
        | ExprKind::Index(left, right)
        | ExprKind::Binary(_, left, right) => left.height.max(right.height),
        ExprKind::Method(receiver, _, arguments) => receiver.height.max(list_height(arguments)),
        ExprKind::Unary(_, operand)
        | ExprKind::Member(operand, _)
        | ExprKind::Update(operand, _) => operand.height,
    };
    if height > MAX_PARSE_DEPTH {
        return Err(
            Error::new(ErrorKind::ResourceLimit, "expression is too deeply nested").at(location),
        );
    }
    Ok(Expr {
        height,
        location,
        kind,
    })
}

fn reserved(name: &str) -> bool {
    name.starts_with("__")
        || matches!(
            name,
            "null"
                | "true"
                | "false"
                | "and"
                | "or"
                | "not"
                | "if"
                | "else"
                | "while"
                | "return"
                | "func"
                | "class"
                | "extends"
                | "new"
                | "init"
                | "this"
                | "super"
                | "try"
                | "catch"
                | "break"
                | "continue"
                | "link"
                | "public"
                | "private"
                | "grid"
                | "math"
                | "workflow"
        )
}

pub(super) fn assignable(expression: &Expr, top: bool) -> bool {
    match &expression.kind {
        ExprKind::Name(name) => !reserved(name) || (!top && name == "this"),
        ExprKind::Member(receiver, _) | ExprKind::Index(receiver, _) => assignable(receiver, false),
        _ => false,
    }
}
