use crate::props::{Position, ProtocolError};
use serde_json::{Map, Value};

type Result<T> = std::result::Result<T, ProtocolError>;

/// Typed access to a JSON object. Numbers and booleans may arrive as text.
pub(crate) struct Fields<'a>(pub &'a Map<String, Value>);

impl<'a> Fields<'a> {
    fn value(&self, key: &str) -> Option<&'a Value> {
        self.0.get(key).filter(|v| !v.is_null())
    }

    pub fn text(&self, key: &str) -> Result<Option<String>> {
        Ok(match self.value(key) {
            None => None,
            Some(Value::String(s)) => Some(s.clone()),
            Some(v @ (Value::Number(_) | Value::Bool(_))) => Some(v.to_string()),
            _ => return Err(ProtocolError(format!("{key} must be text"))),
        })
    }

    pub fn double(&self, key: &str) -> Result<Option<f64>> {
        let number = match self.value(key) {
            None => return Ok(None),
            Some(Value::Number(n)) => n.as_f64(),
            Some(Value::String(s)) => s.trim().parse().ok(),
            _ => None,
        };
        match number.filter(|n: &f64| n.is_finite()) {
            Some(n) => Ok(Some(n)),
            None => Err(ProtocolError(format!("{key} must be a number"))),
        }
    }

    pub fn int(&self, key: &str) -> Result<Option<i32>> {
        match self.double(key)? {
            Some(n) if n.abs() < f64::from(i32::MAX) => Ok(Some(n as i32)),
            Some(_) => Err(ProtocolError(format!("{key} is out of range"))),
            None => Ok(None),
        }
    }

    pub fn bool(&self, key: &str) -> Result<Option<bool>> {
        let on = match self.value(key) {
            None => return Ok(None),
            Some(Value::Bool(on)) => Some(*on),
            Some(Value::String(s)) => switch(s),
            _ => None,
        };
        on.map(Some).ok_or_else(|| ProtocolError(format!("{key} must be true or false")))
    }

    pub fn object(&self, key: &str) -> Result<Option<Fields<'a>>> {
        match self.value(key) {
            None => Ok(None),
            Some(Value::Object(o)) => Ok(Some(Fields(o))),
            _ => Err(ProtocolError(format!("{key} must be an object"))),
        }
    }

    pub fn objects(&self, key: &str) -> Result<Vec<Fields<'a>>> {
        match self.value(key) {
            None => Ok(vec![]),
            Some(Value::Array(list)) => {
                list.iter().map(|v| v.as_object().map(Fields).ok_or_else(|| ProtocolError(format!("{key} must hold objects")))).collect()
            }
            _ => Err(ProtocolError(format!("{key} must be a list"))),
        }
    }

    pub fn position(&self) -> Result<Option<Position>> {
        if let Some(Value::String(name)) = self.value("position")
            && let Some(p) = Position::ALL.into_iter().find(|p| p.name() == name)
        {
            return Ok(Some(p));
        }
        let Some(index) = self.int("position")? else { return Ok(None) };
        usize::try_from(index)
            .ok()
            .and_then(|i| Position::ALL.get(i).copied())
            .map(Some)
            .ok_or_else(|| ProtocolError(format!("unknown position {index}")))
    }
}

pub(crate) fn switch(text: &str) -> Option<bool> {
    match text.to_ascii_lowercase().as_str() {
        "true" | "1" | "on" => Some(true),
        "false" | "0" | "off" => Some(false),
        _ => None,
    }
}
