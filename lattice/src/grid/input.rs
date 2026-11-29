use crate::{parse_number, Error, ErrorKind, Result, Value};
use serde::Deserialize;

const VALUE_LIMIT: usize = 64 * 1024;

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum InputKind {
    Empty,
    Number,
    Text,
    Bool,
}

pub(super) fn convert_kind(current: Value, kind: InputKind) -> Result<Value> {
    Ok(match (kind, &current) {
        (InputKind::Empty, _) => Value::Null,
        (InputKind::Text, Value::Null) => Value::Text("".into()),
        (InputKind::Text, value) => Value::Text(value.to_string().into()),
        (InputKind::Number, Value::Null) => Value::from(0),
        (InputKind::Number, Value::Number(_)) | (InputKind::Bool, Value::Bool(_)) => current,
        (InputKind::Bool, Value::Null) => Value::Bool(false),
        (InputKind::Number, Value::Bool(value)) => Value::from(i64::from(*value)),
        (InputKind::Bool, Value::Number(value)) => {
            Value::Bool(!num_traits::Zero::is_zero(value.as_ref()))
        }
        (kind, Value::Text(text)) => input_value(kind, text.to_string())?,
        _ => {
            return Err(Error::new(
                ErrorKind::TypeError,
                "当前内容无法转换为所选类型",
            ))
        }
    })
}

pub(crate) fn input_value(kind: InputKind, text: String) -> Result<Value> {
    if text.len() > VALUE_LIMIT {
        return Err(Error::new(
            ErrorKind::ResourceLimit,
            "cell input exceeds 64 KiB",
        ));
    }
    match kind {
        InputKind::Empty => Ok(Value::Null),
        InputKind::Text => Ok(Value::Text(text.into())),
        InputKind::Bool => match text.trim() {
            "true" => Ok(Value::Bool(true)),
            "false" => Ok(Value::Bool(false)),
            _ => Err(Error::new(ErrorKind::TypeError, "布尔值填写 true 或 false")),
        },
        InputKind::Number => {
            let text = text.trim();
            if let Some((a, b)) = text.split_once('/') {
                let a = parse_number(a.trim())?;
                let b = parse_number(b.trim())?;
                if num_traits::Zero::is_zero(&b) {
                    return Err(Error::new(ErrorKind::DivisionByZero, "分母不能为 0"));
                }
                Ok(Value::Number((a / b).into()))
            } else {
                Ok(Value::Number(parse_number(text)?.into()))
            }
        }
    }
}
