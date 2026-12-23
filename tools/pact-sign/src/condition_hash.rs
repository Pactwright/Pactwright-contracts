//! `pact-sign condition-hash`: canonical JSON SHA-256 of a condition (#159).
//!
//! Matches Witness `conditionHash()` and `test-vectors/condition_hash.json`: object keys are
//! sorted by code point, arrays keep their order, there is no whitespace, strings are UTF-8
//! (only quotes, backslashes and control characters are escaped), and the digest is the lowercase
//! hex SHA-256 of those bytes. The input is either the condition object itself or a wrapper
//! `{"condition": {...}}` such as a vector case's `input`.

use std::{fs, path::Path};

use serde_json::Value;

use crate::error::CliError;
use crate::io::MAX_STDIN_BYTES;
use crate::merkle::sha256;

/// Maximum accepted condition document size: 1 MiB, the same cap as `--stdin`.
pub const MAX_INPUT_BYTES: usize = MAX_STDIN_BYTES;

const USAGE: &str = "usage: pact-sign condition-hash (--file <path> | --stdin)";

enum Source {
    Stdin,
    File(String),
}

fn parse(args: &[String]) -> Result<Source, CliError> {
    let mut source: Option<Source> = None;
    let mut index = 0;
    while index < args.len() {
        let arg = args[index].as_str();
        match arg {
            "--stdin" => {
                if source.is_some() {
                    return Err(CliError::usage(
                        "input given more than once (use one of --file or --stdin)",
                    ));
                }
                source = Some(Source::Stdin);
            }
            "--file" => {
                index += 1;
                let path = args
                    .get(index)
                    .ok_or_else(|| CliError::usage("missing value for --file"))?;
                if source.is_some() {
                    return Err(CliError::usage(
                        "input given more than once (use one of --file or --stdin)",
                    ));
                }
                source = Some(Source::File(path.clone()));
            }
            _ if arg.starts_with("--file=") => {
                let path = &arg["--file=".len()..];
                if path.is_empty() {
                    return Err(CliError::usage("--file requires a path"));
                }
                if source.is_some() {
                    return Err(CliError::usage(
                        "input given more than once (use one of --file or --stdin)",
                    ));
                }
                source = Some(Source::File(path.to_string()));
            }
            other => {
                return Err(CliError::usage(format!(
                    "unknown argument `{other}` for condition-hash\n{USAGE}"
                )))
            }
        }
        index += 1;
    }
    source
        .ok_or_else(|| CliError::usage(format!("missing input (--file <path> | --stdin)\n{USAGE}")))
}

fn read_source(source: Source) -> Result<Value, CliError> {
    match source {
        Source::Stdin => crate::io::read_stdin_json(),
        Source::File(path) => {
            let bytes = fs::read(Path::new(&path))
                .map_err(|e| CliError::io(format!("could not read {path}: {e}")))?;
            if bytes.len() > MAX_INPUT_BYTES {
                return Err(CliError::usage(format!(
                    "{path} exceeds the maximum size of {MAX_INPUT_BYTES} bytes (1 MiB)"
                )));
            }
            serde_json::from_slice::<Value>(&bytes).map_err(|e| {
                CliError::usage(format!(
                    "invalid JSON in {path} at line {}, column {}: {e}",
                    e.line(),
                    e.column()
                ))
            })
        }
    }
}

/// The condition object of an input document, unwrapping a single-key `{"condition": ...}`.
pub fn condition_object(document: &Value) -> Result<&Value, String> {
    let object = document
        .as_object()
        .ok_or_else(|| "condition document must be a JSON object".to_string())?;
    let candidate = match object.get("condition") {
        Some(inner) if object.len() == 1 => inner,
        _ => document,
    };
    if !candidate.is_object() {
        return Err("condition must be a JSON object".to_string());
    }
    Ok(candidate)
}

/// Canonical JSON: sorted object keys, no whitespace, array order preserved.
pub fn canonical_json(value: &Value) -> String {
    let mut out = String::new();
    write_canonical(value, &mut out);
    out
}

fn write_canonical(value: &Value, out: &mut String) {
    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(true) => out.push_str("true"),
        Value::Bool(false) => out.push_str("false"),
        Value::Number(number) => out.push_str(&number.to_string()),
        Value::String(text) => {
            // serde_json escapes quotes, backslashes and control characters, and keeps
            // non-ASCII characters as UTF-8, which is what the vectors commit to.
            out.push_str(&serde_json::to_string(text).expect("a string always serializes"));
        }
        Value::Array(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_canonical(item, out);
            }
            out.push(']');
        }
        Value::Object(map) => {
            let mut entries: Vec<(&String, &Value)> = map.iter().collect();
            entries.sort_unstable_by_key(|(key, _)| *key);
            out.push('{');
            for (i, (key, item)) in entries.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                out.push_str(&serde_json::to_string(key).expect("a string always serializes"));
                out.push(':');
                write_canonical(item, out);
            }
            out.push('}');
        }
    }
}

/// Canonical JSON bytes and their SHA-256 digest for a condition document.
pub fn hash_document(document: &Value) -> Result<[u8; 32], String> {
    let condition = condition_object(document)?;
    Ok(sha256(canonical_json(condition).as_bytes()))
}

/// Run `condition-hash`.
pub fn run(args: &[String]) -> Result<(), CliError> {
    let source = parse(args)?;
    let document = read_source(source)?;
    let digest = hash_document(&document).map_err(CliError::usage)?;
    println!("{}", hex::encode(digest));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_json_sorts_keys_and_keeps_array_order_and_unicode() {
        let value: Value = serde_json::from_str(
            r#"{ "b": 1, "a": [3, 1, 2], "u": "electrodomésticos", "nested": { "z": true, "y": null } }"#,
        )
        .unwrap();
        assert_eq!(
            canonical_json(&value),
            r#"{"a":[3,1,2],"b":1,"nested":{"y":null,"z":true},"u":"electrodomésticos"}"#
        );
    }

    #[test]
    fn condition_object_unwraps_only_single_key_wrapper() {
        let wrapped: Value = serde_json::from_str(r#"{"condition":{"a":1}}"#).unwrap();
        assert_eq!(
            canonical_json(condition_object(&wrapped).unwrap()),
            r#"{"a":1}"#
        );
        let hashed = hash_document(&wrapped).unwrap();
        assert_eq!(
            hex::encode(hashed),
            "015abd7f5cc57a2dd94b7590f04ad8084273905ee33ec5cebeae62276a97f862"
        );
    }

    #[test]
    fn non_object_condition_is_rejected() {
        let array: Value = serde_json::from_str("[]").unwrap();
        assert!(condition_object(&array).is_err());
        let scalar: Value = serde_json::from_str("1").unwrap();
        assert!(condition_object(&scalar).is_err());
        let nested: Value = serde_json::from_str(r#"{"condition":[]}"#).unwrap();
        assert!(condition_object(&nested).is_err());
    }
}
