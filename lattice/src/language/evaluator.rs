use super::{
    builtins,
    parser::assignable,
    runtime::{unknown_member, Binding, Environment, Object},
    Binary, Class, Expr, ExprKind, Function, Statement, StatementKind, Unary,
};
use crate::{clock::Deadline, grid::Execution, Error, ErrorKind, Result, Selector, Value};
use num_rational::BigRational;
use num_traits::{Signed, ToPrimitive, Zero};
use std::{
    cmp::Ordering,
    collections::{BTreeMap, HashSet},
    sync::Arc,
};

const MAX_STEPS: usize = 100_000;
pub(super) const MAX_NUMBER_BITS: u64 = 65_536;
const MAX_VALUE_NODES: usize = 250_000;
const MAX_VALUE_DEPTH: usize = 48;
const MAX_CALL_DEPTH: usize = 48;

enum Flow {
    Next,
    Return(Value),
    Break,
    Continue,
}

#[derive(Clone)]
struct Access {
    class: Arc<Class>,
    index: usize,
}

enum Part {
    Field(String),
    Index(usize),
}

struct Place {
    root: Binding,
    parts: Vec<Part>,
}

pub(super) fn execute(code: &[Statement], execution: &mut Execution<'_>) -> Result<Value> {
    let mut evaluator = Evaluator {
        env: Environment::new(),
        steps_left: MAX_STEPS,
        deadline: Deadline::start(),
        execution,
        call_depth: 0,
        access: None,
    };
    for statement in code {
        match &statement.kind {
            StatementKind::Function(function) => {
                evaluator.env.functions.insert(
                    (function.name.clone(), function.parameters.len()),
                    Arc::clone(function),
                );
            }
            StatementKind::Class(class) => {
                evaluator
                    .env
                    .classes
                    .insert(class.name.clone(), Arc::clone(class));
            }
            _ => {}
        }
    }
    let result = evaluator.statements(code)?.value();
    evaluator.execution.check_cancelled()?;
    check_deadline(evaluator.deadline)?;
    result
}

impl Flow {
    fn value(self) -> Result<Value> {
        match self {
            Self::Next => Ok(Value::Null),
            Self::Return(value) => Ok(value),
            _ => Err(Error::new(
                ErrorKind::Syntax,
                "break or continue outside a loop",
            )),
        }
    }
}

struct Evaluator<'a, 'b> {
    env: Environment,
    steps_left: usize,
    deadline: Deadline,
    execution: &'a mut Execution<'b>,
    call_depth: usize,
    access: Option<Access>,
}

impl Evaluator<'_, '_> {
    fn step(&mut self, location: (usize, usize)) -> Result<()> {
        self.execution
            .check_cancelled()
            .map_err(|error| error.at(location))?;
        self.steps_left = self.steps_left.checked_sub(1).ok_or_else(|| {
            Error::new(
                ErrorKind::ResourceLimit,
                "Program ran out of execution steps",
            )
            .at(location)
        })?;
        check_deadline(self.deadline).map_err(|error| error.at(location))
    }

    fn statements(&mut self, statements: &[Statement]) -> Result<Flow> {
        for statement in statements {
            self.step(statement.location)?;
            let flow = self
                .statement(&statement.kind)
                .map_err(|error| error.at(statement.location))?;
            if !matches!(flow, Flow::Next) {
                return Ok(flow);
            }
        }
        Ok(Flow::Next)
    }

    fn statement(&mut self, statement: &StatementKind) -> Result<Flow> {
        match statement {
            StatementKind::Assign(target, expression) => {
                let place = self.place(target, false)?;
                let value = self.eval(expression)?;
                self.write_place(place, value)?;
            }
            StatementKind::Link(alias, target) => self.env.link(alias, target)?,
            StatementKind::Function(_) | StatementKind::Class(_) => {}
            StatementKind::Try(body, name, handler) => match self.statements(body) {
                Err(error)
                    if !matches!(
                        error.kind,
                        ErrorKind::ResourceLimit | ErrorKind::Syntax | ErrorKind::Cancelled
                    ) =>
                {
                    let prior = self.env.replace(name, Value::Caught(error.into()));
                    let result = self.statements(handler);
                    self.env.restore(name, prior);
                    return result;
                }
                result => return result,
            },
            StatementKind::Return(value) => {
                return Ok(Flow::Return(
                    value
                        .as_ref()
                        .map(|value| self.eval(value))
                        .transpose()?
                        .unwrap_or(Value::Null),
                ));
            }
            StatementKind::Break => return Ok(Flow::Break),
            StatementKind::Continue => return Ok(Flow::Continue),
            StatementKind::Evaluate(expression) => {
                self.eval(expression)?;
            }
            StatementKind::If(condition, yes, no) => {
                let branch = if truthy(&self.eval(condition)?) {
                    yes
                } else {
                    no
                };
                return self.statements(branch);
            }
            StatementKind::While(condition, body) => {
                while truthy(&self.eval(condition)?) {
                    match self.statements(body)? {
                        Flow::Break => break,
                        Flow::Next | Flow::Continue => {}
                        flow => return Ok(flow),
                    }
                }
            }
        }
        Ok(Flow::Next)
    }

    fn eval(&mut self, expression: &Expr) -> Result<Value> {
        self.step(expression.location)?;
        self.evaluate(expression)
            .map_err(|error| error.at(expression.location))
    }

    fn arguments(&mut self, expressions: &[Expr]) -> Result<Vec<Value>> {
        expressions.iter().map(|entry| self.eval(entry)).collect()
    }

    fn evaluate(&mut self, expression: &Expr) -> Result<Value> {
        match &expression.kind {
            ExprKind::Literal(value) => Ok(value.clone()),
            ExprKind::Name(name) => match name.as_str() {
                "__self__" => Ok(Value::Cell(self.execution.owner)),
                "__selector__" => Ok(Value::Selector(Selector(self.execution.owner))),
                "__selection__" => Ok(Value::Selection(self.execution.selection.clone())),
                "__current__" => {
                    let selection = &self.execution.selection;
                    Ok(if selection.size() == 1 {
                        Value::Cell(selection.cells().next().expect("one selected cell"))
                    } else {
                        Value::Null
                    })
                }
                _ => self.env.get(name),
            },
            ExprKind::Array(entries) => array(self.arguments(entries)?),
            ExprKind::Rectangle(start, end) => {
                let start = self.eval(start)?;
                let end = self.eval(end)?;
                let start = builtins::point(
                    self.execution.workbook,
                    self.execution.owner.sheet(),
                    &start,
                )?;
                let end =
                    builtins::point(self.execution.workbook, self.execution.owner.sheet(), &end)?;
                let range = crate::Range::new(start, end);
                range.selection()?;
                Ok(Value::Range(range))
            }
            ExprKind::Index(target, index) => {
                let target = self.eval(target)?;
                let index = array_index(&self.eval(index)?)?;
                get_index(&target, index)
            }
            ExprKind::Member(target, name) => {
                let target = self.eval(target)?;
                self.member(&target, name)
            }
            ExprKind::Call(name, entries) => {
                let arguments = self.arguments(entries)?;
                if name == "super" {
                    return self.call_super("init", arguments);
                }
                let function = self
                    .env
                    .functions
                    .get(&(name.clone(), arguments.len()))
                    .cloned()
                    .ok_or_else(|| unknown_member(name))?;
                self.invoke(&function, arguments, None)
                    .map(|(result, _)| result)
            }
            ExprKind::New(name, entries) => {
                let arguments = self.arguments(entries)?;
                self.construct(name, arguments)
            }
            ExprKind::Method(target, name, entries) => {
                if let ExprKind::Name(namespace) = &target.kind {
                    if matches!(namespace.as_str(), "grid" | "math" | "workflow") {
                        let arguments = self.arguments(entries)?;
                        #[cfg(not(target_arch = "wasm32"))]
                        let paused = std::time::Instant::now();
                        let result = builtins::namespace(
                            self.execution,
                            namespace,
                            name,
                            &arguments,
                            self.deadline,
                        );
                        #[cfg(not(target_arch = "wasm32"))]
                        if namespace == "workflow"
                            && matches!(name.as_str(), "wait" | "httpGet" | "httpPost")
                        {
                            self.deadline.extend(paused.elapsed());
                        }
                        return result;
                    }
                    if namespace == "super" {
                        let arguments = self.arguments(entries)?;
                        return self.call_super(name, arguments);
                    }
                }
                let place = assignable(target, false)
                    .then(|| self.place(target, true))
                    .transpose()?;
                let receiver = match &place {
                    Some(place) => self.read_place(place)?,
                    None => self.eval(target)?,
                };
                let arguments = self.arguments(entries)?;
                match receiver {
                    Value::Object(object) => {
                        if name == "init" {
                            return Err(unknown_member(name));
                        }
                        let (result, updated) =
                            self.method(object.clone(), object.lineage.len() - 1, name, arguments)?;
                        if let Some(place) = place {
                            self.write_place(place, Value::Object(updated))?;
                        }
                        Ok(result)
                    }
                    _ => builtins::method(self.execution, receiver, name, &arguments),
                }
            }
            ExprKind::Update(target, delta) => {
                let place = self.place(target, true)?;
                let current = self.read_place(&place)?;
                let value =
                    checked_number(number(&current)? + BigRational::from_integer((*delta).into()))?;
                self.write_place(place, value.clone())?;
                Ok(value)
            }
            ExprKind::Unary(operator, value) => unary(*operator, self.eval(value)?),
            ExprKind::Binary(operator, left, right) => {
                let left = self.eval(left)?;
                match operator {
                    Binary::And if !truthy(&left) => return Ok(Value::Bool(false)),
                    Binary::Or if truthy(&left) => return Ok(Value::Bool(true)),
                    _ => {}
                }
                binary(*operator, left, self.eval(right)?)
            }
        }
    }

    fn place(&mut self, expression: &Expr, nested: bool) -> Result<Place> {
        let mut place = match &expression.kind {
            ExprKind::Name(name) => {
                return Ok(Place {
                    root: self.env.assignment(name, nested)?,
                    parts: Vec::new(),
                })
            }
            ExprKind::Member(receiver, _) | ExprKind::Index(receiver, _) => {
                self.place(receiver, true)?
            }
            _ => return Err(type_error("invalid assignment target")),
        };
        let part = match &expression.kind {
            ExprKind::Member(_, name) => Part::Field(name.clone()),
            ExprKind::Index(_, index) => Part::Index(array_index(&self.eval(index)?)?),
            _ => unreachable!(),
        };
        place.parts.push(part);
        Ok(place)
    }

    fn read_place(&self, place: &Place) -> Result<Value> {
        let mut value = self.env.load(&place.root)?;
        for part in &place.parts {
            value = match part {
                Part::Field(name) => self.member(&value, name)?,
                Part::Index(index) => get_index(&value, *index)?,
            };
        }
        Ok(value)
    }

    fn write_place(&mut self, place: Place, value: Value) -> Result<()> {
        let value = if place.parts.is_empty() {
            value
        } else {
            self.replace_part(self.env.load(&place.root)?, &place.parts, value)?
        };
        let mut remaining = MAX_VALUE_NODES;
        validate_value(&value, 0, &mut remaining)?;
        self.env.store(place.root, value);
        Ok(())
    }

    fn replace_part(&self, root: Value, parts: &[Part], value: Value) -> Result<Value> {
        let Some((part, tail)) = parts.split_first() else {
            return Ok(value);
        };
        match (part, root) {
            (Part::Field(name), Value::Object(mut object)) => {
                object.field(name, self.access_class())?;
                let child = object.values.get(name).cloned().unwrap_or(Value::Null);
                let updated = self.replace_part(child, tail, value)?;
                Arc::make_mut(&mut object)
                    .values
                    .insert(name.clone(), updated);
                Ok(Value::Object(object))
            }
            (Part::Index(index), Value::Array(mut items)) => {
                let entry = Arc::make_mut(&mut items)
                    .get_mut(*index)
                    .ok_or_else(|| type_error("array index is out of bounds"))?;
                *entry = self.replace_part(entry.clone(), tail, value)?;
                Ok(Value::Array(items))
            }
            _ => Err(type_error("member is not writable")),
        }
    }

    fn access_class(&self) -> Option<&Class> {
        self.access.as_ref().map(|access| access.class.as_ref())
    }

    fn member(&self, target: &Value, name: &str) -> Result<Value> {
        match target {
            Value::Object(object) => {
                object.field(name, self.access_class())?;
                Ok(object.values.get(name).cloned().unwrap_or(Value::Null))
            }
            Value::Caught(error) => Ok(match name {
                "type" => Value::Text(format!("{:?}", error.kind).into()),
                "message" => Value::Text(error.message.clone().into()),
                "line" => error
                    .location
                    .map_or(Value::Null, |(line, _)| Value::from(line as i64)),
                "column" => error
                    .location
                    .map_or(Value::Null, |(_, column)| Value::from(column as i64)),
                _ => return Err(unknown_member(name)),
            }),
            _ => Err(unknown_member(name)),
        }
    }

    fn invoke(
        &mut self,
        function: &Function,
        arguments: Vec<Value>,
        method: Option<(usize, Arc<Object>)>,
    ) -> Result<(Value, Option<Arc<Object>>)> {
        if self.call_depth >= MAX_CALL_DEPTH {
            return Err(Error::new(
                ErrorKind::ResourceLimit,
                "function call depth exceeded",
            ));
        }
        self.env.enter();
        self.call_depth += 1;
        let mut access = method.as_ref().map(|(index, object)| Access {
            class: Arc::clone(&object.lineage[*index]),
            index: *index,
        });
        std::mem::swap(&mut access, &mut self.access);
        if let Some((_, receiver)) = method {
            self.env.bind("this", Value::Object(receiver));
        }
        for (parameter, argument) in function.parameters.iter().zip(arguments) {
            self.env.bind(parameter, argument);
        }
        let result = self.statements(&function.body).and_then(Flow::value);
        let receiver = match self.env.get("this") {
            Ok(Value::Object(receiver)) => Some(receiver),
            _ => None,
        };
        self.access = access;
        self.call_depth -= 1;
        self.env.leave();
        result.map(|value| (value, receiver))
    }

    fn method(
        &mut self,
        receiver: Arc<Object>,
        start: usize,
        name: &str,
        arguments: Vec<Value>,
    ) -> Result<(Value, Arc<Object>)> {
        let (index, function) = receiver
            .method(start, name, arguments.len(), self.access_class())?
            .ok_or_else(|| unknown_member(name))?;
        let (result, object) = self.invoke(&function, arguments, Some((index, receiver)))?;
        Ok((result, object.expect("method frame has a receiver")))
    }

    fn call_super(&mut self, name: &str, arguments: Vec<Value>) -> Result<Value> {
        let parent = self
            .access
            .as_ref()
            .and_then(|access| access.index.checked_sub(1))
            .ok_or_else(|| unknown_member("super"))?;
        let Value::Object(receiver) = self.env.get("this")? else {
            return Err(type_error("super requires an instance"));
        };
        if name == "init"
            && arguments.is_empty()
            && !receiver
                .lineage
                .iter()
                .take(parent + 1)
                .any(|class| class.methods.iter().any(|method| method.name == "init"))
        {
            return Ok(Value::Null);
        }
        let (value, receiver) = self.method(receiver, parent, name, arguments)?;
        self.env.bind("this", Value::Object(receiver));
        Ok(value)
    }

    fn construct(&mut self, name: &str, arguments: Vec<Value>) -> Result<Value> {
        if self.call_depth >= MAX_CALL_DEPTH {
            return Err(Error::new(
                ErrorKind::ResourceLimit,
                "constructor nesting is too deep",
            ));
        }
        let mut lineage = Vec::new();
        let mut visited = HashSet::new();
        let mut next = Some(name);
        while let Some(name) = next {
            if !visited.insert(name) || lineage.len() >= MAX_CALL_DEPTH {
                return Err(type_error("invalid class inheritance chain"));
            }
            let class = self.env.classes.get(name).ok_or_else(|| {
                Error::new(ErrorKind::UnknownName, format!("unknown class {name}"))
            })?;
            lineage.push(Arc::clone(class));
            next = class.parent.as_deref();
        }
        lineage.reverse();
        let classes: Arc<[_]> = lineage.into();
        let mut values = BTreeMap::new();
        for field in classes.iter().flat_map(|class| &class.fields) {
            if values.insert(field.name.clone(), Value::Null).is_some() {
                return Err(type_error("an inherited field cannot be redeclared"));
            }
        }
        let mut object = Arc::new(Object {
            lineage: Arc::clone(&classes),
            values,
        });
        self.call_depth += 1;
        self.env.enter();
        let access = self.access.take();
        let result: Result<()> = (|| {
            for (index, class) in classes.iter().enumerate() {
                self.access = Some(Access {
                    class: Arc::clone(class),
                    index,
                });
                for field in &class.fields {
                    self.env.bind("this", Value::Object(Arc::clone(&object)));
                    let value = self.eval(&field.initial)?;
                    let Value::Object(updated) = self.env.get("this")? else {
                        unreachable!("field initializer frame has a receiver");
                    };
                    object = updated;
                    Arc::make_mut(&mut object)
                        .values
                        .insert(field.name.clone(), value);
                }
            }
            Ok(())
        })();
        self.access = access;
        self.env.leave();
        self.call_depth -= 1;
        result?;
        if let Some((index, constructor)) = object.method(
            classes.len() - 1,
            "init",
            arguments.len(),
            self.access_class(),
        )? {
            let (_, initialized) = self.invoke(&constructor, arguments, Some((index, object)))?;
            object = initialized.expect("constructor frame has a receiver");
        } else if !arguments.is_empty()
            || classes
                .iter()
                .any(|class| class.methods.iter().any(|method| method.name == "init"))
        {
            return Err(unknown_member("init"));
        }
        let value = Value::Object(object);
        let mut remaining = MAX_VALUE_NODES;
        validate_value(&value, 0, &mut remaining)?;
        Ok(value)
    }
}

fn array_index(value: &Value) -> Result<usize> {
    let value = number(value)?;
    if value.is_integer() {
        if let Some(index) = value.numer().to_usize() {
            return Ok(index);
        }
    }
    Err(type_error("expected a nonnegative integer index"))
}

fn get_index(value: &Value, index: usize) -> Result<Value> {
    let Value::Array(values) = value else {
        return Err(type_error("indexing requires an array"));
    };
    values
        .get(index)
        .cloned()
        .ok_or_else(|| type_error("array index is out of bounds"))
}

fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(value) => *value,
        Value::Number(value) => !value.is_zero(),
        Value::Text(value) => !value.is_empty(),
        Value::Array(value) => !value.is_empty(),
        _ => true,
    }
}

fn unary(operator: Unary, value: Value) -> Result<Value> {
    match operator {
        Unary::Negate => checked_number(-number(&value)?.clone()),
        Unary::Positive => {
            number(&value)?;
            Ok(value)
        }
        Unary::Not => Ok(Value::Bool(!truthy(&value))),
        Unary::Length => {
            let size = match value {
                Value::Array(items) => items.len(),
                Value::Text(text) => text.encode_utf16().count(),
                _ => return Err(type_error("length requires an array or a string")),
            };
            Ok(Value::from(size as i64))
        }
    }
}

fn binary(operator: Binary, left: Value, right: Value) -> Result<Value> {
    use Binary::*;

    match operator {
        And | Or => return Ok(Value::Bool(truthy(&right))),
        Equal => return Ok(Value::Bool(left == right)),
        NotEqual => return Ok(Value::Bool(left != right)),
        _ => {}
    }
    if matches!(operator, Less | LessEqual | Greater | GreaterEqual) {
        let order = match (&left, &right) {
            (Value::Number(left), Value::Number(right)) => left.cmp(right),
            (Value::Text(left), Value::Text(right)) => {
                left.encode_utf16().cmp(right.encode_utf16())
            }
            _ => return Err(type_error("ordering requires two numbers or two strings")),
        };
        return Ok(Value::Bool(match operator {
            Less => order == Ordering::Less,
            LessEqual => order != Ordering::Greater,
            Greater => order == Ordering::Greater,
            GreaterEqual => order != Ordering::Less,
            _ => unreachable!(),
        }));
    }
    let (left, right) = (number(&left)?, number(&right)?);
    if matches!(operator, Divide | Remainder) && right.is_zero() {
        return Err(Error::new(
            ErrorKind::DivisionByZero,
            "cannot divide by zero",
        ));
    }
    checked_number(match operator {
        Add => left + right,
        Subtract => left - right,
        Multiply => left * right,
        Divide => left / right,
        Remainder => left - BigRational::from_integer((left / right).to_integer()) * right,
        _ => unreachable!(),
    })
}

pub(super) fn type_error(message: &str) -> Error {
    Error::new(ErrorKind::TypeError, message)
}

pub(super) fn number(value: &Value) -> Result<&BigRational> {
    match value {
        Value::Number(value) => Ok(value),
        _ => Err(type_error("expected a number")),
    }
}

pub(super) fn checked_number(value: BigRational) -> Result<Value> {
    if value.numer().bits().max(value.denom().bits()) > MAX_NUMBER_BITS {
        return Err(Error::new(
            ErrorKind::ResourceLimit,
            "number exceeds 65,536 bits",
        ));
    }
    Ok(Value::Number(value.into()))
}

pub(super) fn array(values: Vec<Value>) -> Result<Value> {
    let value = Value::Array(values.into());
    let mut remaining = MAX_VALUE_NODES;
    validate_value(&value, 0, &mut remaining)?;
    Ok(value)
}

fn validate_value(value: &Value, depth: usize, remaining: &mut usize) -> Result<()> {
    if depth > MAX_VALUE_DEPTH || *remaining == 0 {
        return Err(Error::new(
            ErrorKind::ResourceLimit,
            "value is too large or too deeply nested",
        ));
    }
    *remaining -= 1;
    match value {
        Value::Array(items) => {
            for item in items.iter() {
                validate_value(item, depth + 1, remaining)?;
            }
        }
        Value::Object(object) => {
            for item in object.values.values() {
                validate_value(item, depth + 1, remaining)?;
            }
        }
        _ => {}
    }
    Ok(())
}

pub(super) fn power(base: &BigRational, exponent: &BigRational) -> Result<Value> {
    if !exponent.is_integer() {
        return Err(type_error("this prototype requires an integer exponent"));
    }
    let exponent = exponent
        .to_integer()
        .to_i32()
        .filter(|value| value.unsigned_abs() <= MAX_NUMBER_BITS as u32)
        .ok_or_else(|| Error::new(ErrorKind::ResourceLimit, "exponent is out of range"))?;
    if base.is_zero() && exponent < 0 {
        return Err(Error::new(
            ErrorKind::DivisionByZero,
            "zero raised to a negative power",
        ));
    }
    let minimum_bits = base
        .numer()
        .bits()
        .max(base.denom().bits())
        .saturating_sub(1)
        * u64::from(exponent.unsigned_abs());
    if minimum_bits >= MAX_NUMBER_BITS {
        return Err(Error::new(
            ErrorKind::ResourceLimit,
            "power exceeds the numeric budget",
        ));
    }
    checked_number(base.pow(exponent))
}

pub(super) fn absolute(value: &Value) -> Result<Value> {
    checked_number(number(value)?.abs())
}

pub(super) fn check_deadline(deadline: Deadline) -> Result<()> {
    if deadline.expired() {
        return Err(Error::new(
            ErrorKind::ResourceLimit,
            "Program exceeded its time budget",
        ));
    }
    Ok(())
}
