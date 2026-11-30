use super::evaluator::{
    absolute, array, check_deadline, checked_number, number, power, type_error, MAX_NUMBER_BITS,
};
use crate::clock::Deadline;
use crate::{
    grid::{Execution, Target},
    Cell, Error, ErrorKind, ProgramMode, Result, Selection, Selector, Value, Workbook,
};
use num_bigint::BigInt;
use num_rational::BigRational;
use num_traits::{One, ToPrimitive, Zero};

pub(super) fn namespace(
    execution: &mut Execution<'_>,
    namespace: &str,
    name: &str,
    args: &[Value],
    deadline: Deadline,
) -> Result<Value> {
    match (namespace, name, args) {
        ("workflow", "input", []) => Ok(execution.effects.map_or(Value::Null, |host| host.input())),
        ("workflow", "wait", [Value::Cell(cell)]) => execution.effects()?.wait(*cell),
        ("workflow", "wait", [x, y]) => {
            let cell = execution.workbook.cell_on(
                execution.owner.sheet(),
                coordinate(x)?,
                coordinate(y)?,
            )?;
            execution.effects()?.wait(cell)
        }
        ("workflow", "httpGet", [Value::Text(url)]) => execution.effects()?.http(url, None),
        ("workflow", "httpPost", [Value::Text(url), Value::Text(body)]) => {
            execution.effects()?.http(url, Some(body))
        }
        ("workflow", "json", [Value::Text(text), Value::Array(path)]) => json_lookup(text, path),
        ("grid", "cell", [x, y]) => Ok(Value::Cell(execution.workbook.cell_on(
            execution.owner.sheet(),
            coordinate(x)?,
            coordinate(y)?,
        )?)),
        ("grid", "cell", [x, y, sheet]) => Ok(Value::Cell(execution.workbook.cell_on(
            coordinate(sheet)?,
            coordinate(x)?,
            coordinate(y)?,
        )?)),
        ("grid", "sheetId", []) => Ok(Value::from(i64::from(execution.owner.sheet()))),
        ("grid", "range", [x1, y1, x2, y2]) => Ok(Value::Selection(
            execution
                .workbook
                .range_on(
                    execution.owner.sheet(),
                    coordinate(x1)?,
                    coordinate(y1)?,
                    coordinate(x2)?,
                    coordinate(y2)?,
                )?
                .selection()?,
        )),
        ("grid", "range", [x1, y1, x2, y2, sheet]) => Ok(Value::Selection(
            execution
                .workbook
                .range_on(
                    coordinate(sheet)?,
                    coordinate(x1)?,
                    coordinate(y1)?,
                    coordinate(x2)?,
                    coordinate(y2)?,
                )?
                .selection()?,
        )),
        ("grid", "select", [_, ..]) => {
            selector_method(execution, "select", args)?;
            Ok(Value::Selection(execution.selection.clone()))
        }
        ("grid", "selection", []) => Ok(Value::Selection(execution.selection.clone())),
        ("grid", "selector", []) => Ok(Value::Selector(Selector(execution.owner))),
        ("grid", "current", []) => selector_method(execution, "current", args),
        ("grid", "self", []) => Ok(Value::Cell(execution.owner)),
        ("math", "sum" | "product" | "average", [Value::Array(items)]) => {
            let average = name == "average";
            let mut count = 0;
            let product = name == "product";
            let mut result = if product {
                BigRational::one()
            } else {
                BigRational::zero()
            };
            for value in items.iter().filter(|value| **value != Value::Null) {
                check_deadline(deadline)?;
                if average && !matches!(value, Value::Number(_)) {
                    continue;
                }
                let value = number(value)?;
                count += 1;
                if product {
                    result *= value;
                } else {
                    result += value;
                }
                if result.numer().bits().max(result.denom().bits()) > MAX_NUMBER_BITS {
                    return Err(Error::new(
                        ErrorKind::ResourceLimit,
                        "aggregate exceeds the numeric budget",
                    ));
                }
            }
            if average {
                if count == 0 {
                    return Err(Error::new(
                        ErrorKind::DivisionByZero,
                        "average requires at least one number",
                    ));
                }
                result /= BigInt::from(count);
            }
            checked_number(result)
        }
        ("math", "sort", [Value::Array(items)]) => {
            let mut sorted = items.to_vec();
            if sorted.iter().all(|item| matches!(item, Value::Number(_))) {
                sorted.sort_by(|a, b| match (a, b) {
                    (Value::Number(a), Value::Number(b)) => a.cmp(b),
                    _ => unreachable!(),
                });
            } else if sorted.iter().all(|item| matches!(item, Value::Text(_))) {
                sorted.sort_by(|a, b| match (a, b) {
                    (Value::Text(a), Value::Text(b)) => a.cmp(b),
                    _ => unreachable!(),
                });
            } else {
                return Err(type_error("sort requires numbers only or text only"));
            }
            array(sorted)
        }
        ("math", "pow", [base, exponent]) => power(number(base)?, number(exponent)?),
        ("math", "abs", [value]) => absolute(value),
        ("math", "min" | "max", [left, right]) => {
            let order = number(left)?.cmp(number(right)?);
            Ok(
                if (name == "min" && order.is_le()) || (name == "max" && order.is_ge()) {
                    left.clone()
                } else {
                    right.clone()
                },
            )
        }
        ("math", "factorial", [value]) => {
            let value = number(value)?;
            if !value.is_integer() || value < &BigRational::zero() {
                return Err(type_error("factorial requires a nonnegative integer"));
            }
            let end = value
                .to_integer()
                .to_u32()
                .filter(|value| *value <= 8_192)
                .ok_or_else(|| {
                    Error::new(
                        ErrorKind::ResourceLimit,
                        "factorial exceeds the numeric budget",
                    )
                })?;
            let mut result = BigInt::one();
            for factor in 2..=end {
                result *= factor;
                if result.bits() > MAX_NUMBER_BITS {
                    return Err(Error::new(
                        ErrorKind::ResourceLimit,
                        "factorial exceeds the numeric budget",
                    ));
                }
            }
            checked_number(BigRational::from_integer(result))
        }
        _ => Err(unknown(name)),
    }
}

pub(super) fn method(
    execution: &mut Execution<'_>,
    receiver: Value,
    name: &str,
    args: &[Value],
) -> Result<Value> {
    match receiver {
        Value::Cell(cell) => cell_method(execution, cell, name, args),
        Value::Range(range) => selection_method(execution, &range.selection()?, name, args),
        Value::Selection(selection) => selection_method(execution, &selection, name, args),
        Value::Selector(selector) if selector.0 == execution.owner => {
            selector_method(execution, name, args)
        }
        _ => Err(type_error(
            "method requires a compatible object in the current Program",
        )),
    }
}

fn cell_method(
    execution: &mut Execution<'_>,
    cell: Cell,
    name: &str,
    args: &[Value],
) -> Result<Value> {
    match (name, args) {
        ("get", []) => execution.get(cell),
        ("fontSize", []) => {
            execution.workbook.check_cell(cell)?;
            Ok(execution
                .cell_colors(cell)
                .and_then(|style| style.font_size)
                .map_or(Value::Null, |size| Value::from(i64::from(size))))
        }
        ("setFontSize", [value]) => {
            let size = match value {
                Value::Null => None,
                Value::Number(number) if number.is_integer() => Some(
                    number
                        .to_integer()
                        .to_u8()
                        .filter(|size| (8..=72).contains(size))
                        .ok_or_else(|| type_error("expected a font size from 8 to 72"))?,
                ),
                _ => {
                    return Err(type_error(
                        "expected an integer font size from 8 to 72 or null",
                    ))
                }
            };
            execution.set_font_size(cell, size)?;
            Ok(Value::Null)
        }
        ("fillColor" | "textColor" | "source" | "status" | "mode", []) => {
            execution.workbook.check_cell(cell)?;
            let text = match name {
                "fillColor" => execution
                    .cell_colors(cell)
                    .and_then(|colors| colors.background.as_deref()),
                "textColor" => execution
                    .cell_colors(cell)
                    .and_then(|colors| colors.foreground.as_deref()),
                "source" => execution.cell_source(cell),
                "mode" => execution.cell_mode(cell).map(ProgramMode::as_str),
                _ => execution.cell_status(cell).map(|status| status.as_str()),
            };
            Ok(text.map_or(Value::Null, |text| Value::Text(text.into())))
        }
        ("setFillColor" | "setTextColor", [value]) => {
            let color = match value {
                Value::Null => None,
                Value::Text(color) => Some(color.as_ref()),
                _ => return Err(type_error("expected a #RRGGBB color or null")),
            };
            execution.set_color(cell, name == "setFillColor", color)?;
            Ok(Value::Null)
        }
        ("setType", [Value::Text(kind)]) => {
            execution.set_cell_type(cell, kind)?;
            Ok(Value::Null)
        }
        ("setSource", [Value::Text(source)]) => {
            execution.set_cell_source(cell, source)?;
            Ok(Value::Null)
        }
        ("setMode", [Value::Text(mode)]) => {
            let mode = match mode.as_ref() {
                "manual" => ProgramMode::Manual,
                "reactive" => ProgramMode::Reactive,
                _ => return Err(type_error("expected manual or reactive")),
            };
            execution.set_cell_mode(cell, mode)?;
            Ok(Value::Null)
        }
        ("sheetId", []) => Ok(Value::from(i64::from(cell.sheet()))),
        ("x", []) => Ok(Value::from(i64::from(cell.x()))),
        ("y", []) => Ok(Value::from(i64::from(cell.y()))),
        ("type", []) => Ok(Value::Text(execution.cell_type(cell)?.into())),
        ("empty", []) => Ok(Value::Bool(execution.cell_type(cell)? == "empty")),
        ("offset", [dx, dy]) => Ok(Value::Cell(cell.offset(offset(dx)?, offset(dy)?)?)),
        ("set", [value]) => {
            execution.write([(cell, value.clone())])?;
            Ok(Value::Null)
        }
        ("clear", []) => {
            execution.write([(cell, Value::Null)])?;
            Ok(Value::Null)
        }
        _ => Err(unknown(name)),
    }
}

fn selection_method(
    execution: &mut Execution<'_>,
    selection: &Selection,
    name: &str,
    args: &[Value],
) -> Result<Value> {
    match (name, args) {
        ("size", []) => Ok(Value::from(selection.size() as i64)),
        ("empty", []) => Ok(Value::Bool(selection.size() == 0)),
        ("objects", []) => array(
            selection
                .objects()
                .map(|object| match object {
                    Target::Cell(cell) => Value::Cell(cell),
                    Target::Rectangle(range) => Value::Range(range),
                })
                .collect(),
        ),
        ("cells", []) => array(selection.cells().map(Value::Cell).collect()),
        ("values", []) => array(
            selection
                .cells()
                .map(|cell| execution.get(cell))
                .collect::<Result<_>>()?,
        ),
        ("contains", [Value::Cell(cell)]) => Ok(Value::Bool(selection.contains(*cell))),
        ("union" | "intersection" | "difference", [other]) => {
            let range;
            let other = match other {
                Value::Selection(other) => other,
                Value::Range(value) => {
                    range = value.selection()?;
                    &range
                }
                _ => return Err(type_error("expected a rectangle or a selection")),
            };
            Ok(Value::Selection(match name {
                "union" => selection.union(other)?,
                "intersection" => selection.intersection(other),
                _ => selection.difference(other),
            }))
        }
        ("offset", [dx, dy]) => Ok(Value::Selection(
            selection.offset(offset(dx)?, offset(dy)?)?,
        )),
        ("bounds", []) => selection
            .bounds()
            .map(|range| range.selection().map(Value::Selection))
            .transpose()
            .map(|range| range.unwrap_or(Value::Null)),
        ("fill", [value]) => write_selection(execution, selection, value),
        ("clear", []) => write_selection(execution, selection, &Value::Null),
        ("width" | "height", []) => {
            let range = selection
                .range()
                .ok_or_else(|| type_error("method requires a rectangular Range"))?;
            Ok(Value::from(i64::from(if name == "width" {
                range.width()
            } else {
                range.height()
            })))
        }
        ("matrix", []) => {
            let range = selection
                .range()
                .ok_or_else(|| type_error("matrix requires a rectangular Range"))?;
            let mut cells = selection.cells();
            let rows = (0..range.height())
                .map(|_| {
                    let values = cells
                        .by_ref()
                        .take(range.width() as usize)
                        .map(|cell| execution.get(cell))
                        .collect::<Result<_>>()?;
                    array(values)
                })
                .collect::<Result<_>>()?;
            array(rows)
        }
        ("setMatrix", [Value::Array(rows)]) => {
            let range = selection
                .range()
                .ok_or_else(|| type_error("setMatrix requires a rectangular Range"))?;
            if rows.len() != range.height() as usize {
                return Err(type_error("matrix must match the dimensions of the Range"));
            }
            let mut data = Vec::with_capacity(selection.size());
            for row in rows.iter() {
                match row {
                    Value::Array(values) if values.len() == range.width() as usize => {
                        data.extend(values.iter().cloned())
                    }
                    _ => return Err(type_error("matrix must match the dimensions of the Range")),
                }
            }
            execution.write(selection.cells().zip(data))?;
            Ok(Value::Null)
        }
        _ => Err(unknown(name)),
    }
}

fn write_selection(
    execution: &mut Execution<'_>,
    selection: &Selection,
    value: &Value,
) -> Result<Value> {
    execution.write(selection.cells().map(|cell| (cell, value.clone())))?;
    Ok(Value::Null)
}

fn selector_method(execution: &mut Execution<'_>, name: &str, args: &[Value]) -> Result<Value> {
    match (name, args) {
        ("selection", []) => return Ok(Value::Selection(execution.selection.clone())),
        ("current", []) => {
            return Ok(if execution.selection.size() == 1 {
                Value::Cell(
                    execution
                        .selection
                        .cells()
                        .next()
                        .expect("one selected cell"),
                )
            } else {
                Value::Null
            });
        }
        ("clear", []) => execution.selection = Selection::default(),
        ("move", [dx, dy]) => {
            execution.selection = execution.selection.offset(offset(dx)?, offset(dy)?)?
        }
        ("select" | "add" | "remove", args) => {
            let target = select_objects(execution.workbook, execution.owner.sheet(), args)?;
            execution.selection = match name {
                "select" => target,
                "add" => execution.selection.union(&target)?,
                _ => execution.selection.difference(&target),
            };
        }
        _ => return Err(unknown(name)),
    }
    Ok(Value::Null)
}

fn select_objects(book: &Workbook, sheet: u32, args: &[Value]) -> Result<Selection> {
    // Keep the numeric overloads for existing Programs.
    if args.iter().all(|value| matches!(value, Value::Number(_))) {
        return match args {
            [x, y] => Ok(Selection::single(book.cell_on(
                sheet,
                coordinate(x)?,
                coordinate(y)?,
            )?)),
            [x1, y1, x2, y2] => book
                .range_on(
                    sheet,
                    coordinate(x1)?,
                    coordinate(y1)?,
                    coordinate(x2)?,
                    coordinate(y2)?,
                )?
                .selection(),
            _ => Err(type_error(
                "provide one or more [x, y] cells or {[x1, y1], [x2, y2]} rectangles",
            )),
        };
    }

    let mut targets = Vec::new();
    for value in args {
        match value {
            Value::Array(_) => targets.push(Target::Cell(point(book, sheet, value)?)),
            Value::Cell(cell) => {
                book.check_cell(*cell)?;
                targets.push(Target::Cell(*cell));
            }
            Value::Range(range) => {
                book.check_cell(range.corners().0)?;
                targets.push(Target::Rectangle(*range));
            }
            Value::Selection(selection) => {
                if targets.len() + selection.objects().len() > crate::grid::MAX_SELECTION {
                    return Err(Error::new(
                        ErrorKind::ResourceLimit,
                        "too many target objects",
                    ));
                }
                for object in selection.objects() {
                    book.check_cell(match object {
                        Target::Cell(cell) => cell,
                        Target::Rectangle(range) => range.corners().0,
                    })?;
                    targets.push(object);
                }
            }
            _ => return Err(type_error("expected a cell, rectangle, or selection")),
        }
    }
    Selection::from_objects(targets)
}

pub(super) fn point(book: &Workbook, sheet: u32, value: &Value) -> Result<Cell> {
    if let Value::Array(items) = value {
        if let [x, y] = items.as_ref() {
            return book.cell_on(sheet, coordinate(x)?, coordinate(y)?);
        }
    }
    Err(type_error("expected a coordinate pair [x, y]"))
}

fn coordinate(value: &Value) -> Result<u32> {
    if let Value::Number(value) = value {
        if let Some(coordinate) = value
            .is_integer()
            .then(|| value.numer().to_u32())
            .flatten()
            .filter(|value| *value > 0)
        {
            return Ok(coordinate);
        }
    }
    Err(Error::new(
        ErrorKind::InvalidCoordinate,
        "expected a positive integer coordinate",
    ))
}

fn offset(value: &Value) -> Result<i64> {
    if let Value::Number(value) = value {
        if let Some(offset) = value.is_integer().then(|| value.numer().to_i64()).flatten() {
            return Ok(offset);
        }
    }
    Err(Error::new(
        ErrorKind::InvalidCoordinate,
        "expected an integer offset",
    ))
}

fn unknown(name: &str) -> Error {
    Error::new(
        ErrorKind::UnknownMethod,
        format!("unknown method or unsupported arguments: {name}"),
    )
}

fn json_lookup(text: &str, path: &[Value]) -> Result<Value> {
    if text.len() > 65_536 {
        return Err(Error::new(
            ErrorKind::ResourceLimit,
            "JSON input exceeds 64 KiB",
        ));
    }
    let document: serde_json::Value = serde_json::from_str(text)
        .map_err(|error| Error::new(ErrorKind::InvalidJson, error.to_string()))?;
    let mut value = &document;
    for segment in path {
        let next = match segment {
            Value::Text(key) => value.get(key.as_ref()),
            Value::Number(index) if index.is_integer() => index
                .to_integer()
                .to_usize()
                .and_then(|index| value.get(index)),
            _ => {
                return Err(type_error(
                    "JSON path segments must be keys or zero-based integer indices",
                ))
            }
        };
        let Some(next) = next else {
            return Ok(Value::Null);
        };
        value = next;
    }
    json_value(value)
}

fn json_value(value: &serde_json::Value) -> Result<Value> {
    use serde_json::Value as Json;
    match value {
        Json::Null => Ok(Value::Null),
        Json::Bool(value) => Ok(Value::Bool(*value)),
        Json::String(text) => Ok(Value::Text(text.as_str().into())),
        Json::Array(items) => array(items.iter().map(json_value).collect::<Result<_>>()?),
        Json::Object(_) => Ok(Value::Text(value.to_string().into())),
        Json::Number(number) => {
            let text = number.to_string();
            let (mantissa, exponent) = match text.split_once(['e', 'E']) {
                Some((mantissa, exponent)) => (
                    mantissa,
                    exponent
                        .parse::<i32>()
                        .ok()
                        .filter(|value| value.unsigned_abs() <= 8192)
                        .ok_or_else(|| {
                            Error::new(
                                ErrorKind::ResourceLimit,
                                "JSON exponent exceeds the numeric budget",
                            )
                        })?,
                ),
                None => (text.as_str(), 0),
            };
            let (digits, negative) = mantissa
                .strip_prefix('-')
                .map_or((mantissa, false), |text| (text, true));
            let mut value =
                crate::parse_number(digits)? * BigRational::from_integer(10.into()).pow(exponent);
            if negative {
                value = -value;
            }
            checked_number(value)
        }
    }
}
