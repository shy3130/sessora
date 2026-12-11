use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine as _;
use rusqlite::types::ValueRef;
use rusqlite::Row;
use serde_json::{Map, Value};

use sessora_core::error::{Result, SessoraError};

pub fn sql_err(err: rusqlite::Error) -> SessoraError {
    match err {
        rusqlite::Error::SqliteFailure(inner, msg) => SessoraError::new(
            if inner.extended_code == 1555 || inner.extended_code == 2067 {
                "CONFLICT"
            } else {
                "DB_ERROR"
            },
            msg.unwrap_or_else(|| format!("SQLite error ({})", inner.extended_code)),
        ),
        other => SessoraError::new("DB_ERROR", other.to_string()),
    }
}

pub fn val_ref_to_json(val: ValueRef<'_>) -> Value {
    match val {
        ValueRef::Null => Value::Null,
        ValueRef::Integer(i) => Value::Number(i.into()),
        ValueRef::Real(f) => serde_json::Number::from_f64(f)
            .map(Value::Number)
            .unwrap_or(Value::Null),
        ValueRef::Text(bytes) => Value::String(String::from_utf8_lossy(bytes).into_owned()),
        ValueRef::Blob(bytes) => Value::String(URL_SAFE_NO_PAD.encode(bytes)),
    }
}

pub fn row_to_json(row: &Row<'_>, col_names: &[String]) -> Result<Value> {
    let mut map = Map::with_capacity(col_names.len());
    for (idx, name) in col_names.iter().enumerate() {
        let v = row.get_ref(idx).map_err(sql_err)?;
        map.insert(name.clone(), val_ref_to_json(v));
    }
    Ok(Value::Object(map))
}

pub fn encode_cursor(val: &Value) -> String {
    let raw = serde_json::to_vec(val).unwrap_or_default();
    URL_SAFE_NO_PAD.encode(raw)
}

pub fn decode_cursor(token: &str, error_msg: &str) -> Result<Value> {
    let bytes = URL_SAFE_NO_PAD
        .decode(token.as_bytes())
        .map_err(|_| SessoraError::new("INVALID_PARAMS", error_msg))?;
    serde_json::from_slice(&bytes)
        .map_err(|_| SessoraError::new("INVALID_PARAMS", error_msg))
}

pub fn limit_clamped(val: Option<&Value>, fallback: usize, max: usize) -> usize {
    let n = val
        .and_then(|v| v.as_i64())
        .unwrap_or(fallback as i64);
    if n < 1 {
        fallback.clamp(1, max)
    } else {
        (n as usize).min(max)
    }
}

pub fn escape_like(input: &str) -> String {
    let mut out = String::with_capacity(input.len() + 8);
    for ch in input.chars() {
        if matches!(ch, '\\' | '%' | '_') {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}

pub fn str_field<'a>(val: &'a Value, key: &str) -> Option<&'a str> {
    val.get(key).and_then(|v| v.as_str())
}

pub fn i64_field(val: &Value, key: &str) -> Option<i64> {
    val.get(key).and_then(|v| v.as_i64())
}

pub fn bool_field(val: &Value, key: &str) -> Option<bool> {
    val.get(key).and_then(|v| v.as_bool())
}
