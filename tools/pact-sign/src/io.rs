//! Shared input helpers for `pact-sign`, including bounded JSON input from stdin.

use std::{io::Read, str::FromStr};

use pactwright_pact::Verdict;
use serde_json::Value;

use crate::error::CliError;

/// Maximum accepted stdin payload: 1 MiB.
pub const MAX_STDIN_BYTES: usize = 1024 * 1024;

/// Read one JSON value from stdin, with a hard 1 MiB cap.
///
/// Empty input, oversized input and malformed JSON are usage errors (exit 1) with a clear
/// message instead of blocking or panicking; JSON syntax errors include the line and column. A
/// failed read of stdin itself is an I/O error (exit 3).
pub fn read_stdin_json() -> Result<Value, CliError> {
    let mut buf = Vec::new();
    let limit = (MAX_STDIN_BYTES + 1) as u64;
    std::io::stdin()
        .lock()
        .take(limit)
        .read_to_end(&mut buf)
        .map_err(|e| CliError::io(format!("could not read stdin: {e}")))?;
    if buf.len() > MAX_STDIN_BYTES {
        return Err(CliError::usage(format!(
            "stdin exceeds the maximum size of {MAX_STDIN_BYTES} bytes (1 MiB)"
        )));
    }
    if buf.iter().all(|b| b.is_ascii_whitespace()) {
        return Err(CliError::usage("stdin is empty"));
    }
    serde_json::from_slice::<Value>(&buf).map_err(|e| {
        CliError::usage(format!(
            "invalid JSON on stdin at line {}, column {}: {e}",
            e.line(),
            e.column()
        ))
    })
}

/// Read a string or number field from a JSON object as a string.
pub fn string_field(value: &Value, key: &str) -> Result<String, String> {
    match value.get(key) {
        Some(Value::String(s)) => Ok(s.clone()),
        Some(Value::Number(n)) => Ok(n.to_string()),
        Some(Value::Null) | None => Err(format!("missing field `{key}`")),
        Some(_) => Err(format!("field `{key}` must be a string or number")),
    }
}

/// Read a number field from a JSON object, accepting JSON numbers and numeric strings.
pub fn parse_field<T: FromStr>(value: &Value, key: &str) -> Result<T, String> {
    let text = string_field(value, key)?;
    text.parse()
        .map_err(|_| format!("field `{key}` is not a valid number"))
}

/// Read a verdict field (`allow`/`deny`, case-insensitive).
pub fn verdict_field(value: &Value, key: &str) -> Result<Verdict, String> {
    match value.get(key) {
        Some(Value::String(s)) if s.eq_ignore_ascii_case("allow") => Ok(Verdict::Allow),
        Some(Value::String(s)) if s.eq_ignore_ascii_case("deny") => Ok(Verdict::Deny),
        Some(_) => Err(format!("field `{key}` must be allow or deny")),
        None => Err(format!("missing field `{key}`")),
    }
}
