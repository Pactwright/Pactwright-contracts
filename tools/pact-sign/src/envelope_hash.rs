//! `pact-sign verify-envelope-hash`: check the SHA-256 of a canonical verdict-v1 envelope (#164).
//!
//! On-chain `VerdictAttestation` stores only a 32-byte `envelope_hash`. This command hashes a
//! downloaded envelope JSON file and compares it with the 64-hex digest recorded on-chain.
//!
//! The digest is over the **canonical** envelope JSON: object keys sorted, no insignificant
//! whitespace, compact separators. So a 1-byte whitespace change (or a key reorder) in the raw
//! file does not change the digest; only a change to a key name or value does. `--print-only`
//! prints the computed digest without comparing it. Exit codes: 0 match, 1 malformed input,
//! 2 digest mismatch, 3 the file could not be read.

use std::io::Read;

use serde_json::Value;

use crate::error::CliError;
use crate::merkle::sha256;

/// Maximum accepted envelope size: 256 KiB.
pub const MAX_ENVELOPE_BYTES: usize = 256 * 1024;

const USAGE: &str =
    "usage: pact-sign verify-envelope-hash --file <envelope.json> [--expected <64-hex>] [--print-only]";

fn read_envelope(path: &str) -> Result<String, CliError> {
    let mut buf = Vec::new();
    let limit = (MAX_ENVELOPE_BYTES + 1) as u64;
    let label = if path == "-" {
        std::io::stdin()
            .lock()
            .take(limit)
            .read_to_end(&mut buf)
            .map_err(|e| CliError::io(format!("could not read envelope from stdin: {e}")))?;
        "stdin".to_string()
    } else {
        std::fs::File::open(path)
            .and_then(|file| file.take(limit).read_to_end(&mut buf))
            .map_err(|e| CliError::io(format!("could not read envelope `{path}`: {e}")))?;
        format!("`{path}`")
    };
    if buf.len() > MAX_ENVELOPE_BYTES {
        return Err(CliError::usage(format!(
            "envelope {label} exceeds {} KiB",
            MAX_ENVELOPE_BYTES / 1024
        )));
    }
    String::from_utf8(buf).map_err(|_| CliError::usage(format!("envelope {label} is not UTF-8")))
}

/// Canonical JSON: object keys sorted bytewise, no whitespace, compact separators.
///
/// `serde_json` keeps numbers in their original text, so the canonical form of a document is
/// stable across whitespace and key-order changes but sensitive to any value change.
pub fn canonical_json(value: &Value) -> Result<String, String> {
    let mut out = String::new();
    write_canonical(value, &mut out)?;
    Ok(out)
}

fn write_canonical(value: &Value, out: &mut String) -> Result<(), String> {
    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(true) => out.push_str("true"),
        Value::Bool(false) => out.push_str("false"),
        Value::Number(number) => out.push_str(&number.to_string()),
        Value::String(text) => {
            let encoded = serde_json::to_string(text)
                .map_err(|e| format!("could not canonicalize string: {e}"))?;
            out.push_str(&encoded);
        }
        Value::Array(items) => {
            out.push('[');
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                write_canonical(item, out)?;
            }
            out.push(']');
        }
        Value::Object(map) => {
            // `serde_json::Map` is a `BTreeMap` (no `preserve_order` feature in this crate), so
            // iterating it yields keys in sorted bytewise order.
            out.push('{');
            for (index, (key, item)) in map.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                let encoded = serde_json::to_string(key)
                    .map_err(|e| format!("could not canonicalize key: {e}"))?;
                out.push_str(&encoded);
                out.push(':');
                write_canonical(item, out)?;
            }
            out.push('}');
        }
    }
    Ok(())
}

/// Parses an envelope file into a JSON object and returns its canonical form.
fn canonical_envelope(text: &str) -> Result<(String, String), CliError> {
    let value: Value = serde_json::from_str(text)
        .map_err(|e| CliError::usage(format!("invalid envelope JSON: {e}")))?;
    if !value.is_object() {
        return Err(CliError::usage("envelope must be a JSON object"));
    }
    let objects = match &value {
        Value::Object(map) => map,
        _ => unreachable!("checked above"),
    };
    if objects.is_empty() {
        return Err(CliError::usage("envelope JSON object is empty"));
    }
    let canonical = canonical_json(&value)
        .map_err(|e| CliError::usage(format!("invalid envelope JSON: {e}")))?;
    let digest = crate::hex(&sha256(canonical.as_bytes()));
    Ok((canonical, digest))
}

/// Parses and case-normalises `--expected`, rejecting anything that is not 64 hex characters.
fn parse_expected(text: &str) -> Result<String, CliError> {
    let decoded = crate::parse_hex32(text)
        .map_err(|e| CliError::usage(format!("--expected: {e}: {text}")))?;
    Ok(crate::hex(&decoded))
}

/// Run `verify-envelope-hash`.
pub fn run(args: &[String]) -> Result<(), CliError> {
    let mut file: Option<String> = None;
    let mut expected: Option<String> = None;
    let mut print_only = false;
    let mut index = 0;
    while index < args.len() {
        let arg = args[index].as_str();
        let (flag, inline) = match arg.split_once('=') {
            Some((flag, value)) if flag.starts_with("--") => (flag, Some(value.to_string())),
            _ => (arg, None),
        };
        let value = |index: &mut usize, flag: &str| -> Result<String, CliError> {
            if let Some(inline) = inline.clone() {
                return Ok(inline);
            }
            *index += 1;
            args.get(*index)
                .cloned()
                .ok_or_else(|| CliError::usage(format!("missing value for {flag}\n{USAGE}")))
        };
        match flag {
            "--file" => {
                if file.is_some() {
                    return Err(CliError::usage(format!(
                        "--file given more than once\n{USAGE}"
                    )));
                }
                file = Some(value(&mut index, "--file")?);
            }
            "--expected" => {
                if expected.is_some() {
                    return Err(CliError::usage(format!(
                        "--expected given more than once\n{USAGE}"
                    )));
                }
                expected = Some(value(&mut index, "--expected")?);
            }
            "--print-only" => {
                if inline.is_some() {
                    return Err(CliError::usage(format!(
                        "--print-only takes no value\n{USAGE}"
                    )));
                }
                print_only = true;
            }
            "--help" | "-h" => {
                println!("{USAGE}");
                return Ok(());
            }
            other => {
                return Err(CliError::usage(format!(
                    "unknown argument `{other}` for verify-envelope-hash\n{USAGE}"
                )))
            }
        }
        index += 1;
    }

    let path = file.ok_or_else(|| CliError::usage(format!("missing --file\n{USAGE}")))?;
    let expected = expected.map(|text| parse_expected(&text)).transpose()?;
    if !print_only && expected.is_none() {
        return Err(CliError::usage(format!(
            "missing --expected <64-hex> (or use --print-only)\n{USAGE}"
        )));
    }

    let text = read_envelope(&path)?;
    let (_canonical, computed) = canonical_envelope(&text)?;
    if print_only {
        println!("{computed}");
    }
    match expected {
        Some(expected) if print_only => {
            if expected != computed {
                return Err(CliError::verify(format!(
                    "envelope hash mismatch: expected {expected}, computed {computed}"
                )));
            }
            Ok(())
        }
        Some(expected) => {
            if expected != computed {
                return Err(CliError::verify(format!(
                    "envelope hash mismatch: expected {expected}, computed {computed}"
                )));
            }
            println!("valid");
            Ok(())
        }
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_json_sorts_keys_recursively_and_drops_whitespace() {
        let a: Value =
            serde_json::from_str(r#"{ "b": 1, "a": { "z": [2, 3], "y": null } }"#).unwrap();
        let b: Value =
            serde_json::from_str("{\n  \"a\": {\"y\": null, \"z\": [2, 3]},\n  \"b\": 1\n}")
                .unwrap();
        let canonical = canonical_json(&a).unwrap();
        assert_eq!(canonical, r#"{"a":{"y":null,"z":[2,3]},"b":1}"#);
        assert_eq!(canonical, canonical_json(&b).unwrap());
        assert_eq!(
            crate::hex(&sha256(canonical.as_bytes())),
            crate::hex(&sha256(canonical_json(&b).unwrap().as_bytes()))
        );
    }

    #[test]
    fn canonical_json_changes_when_a_value_changes() {
        let a: Value = serde_json::from_str(r#"{"verdict":"allow","amount":"7500000"}"#).unwrap();
        let b: Value = serde_json::from_str(r#"{"verdict":"deny","amount":"7500000"}"#).unwrap();
        assert_ne!(canonical_json(&a).unwrap(), canonical_json(&b).unwrap());
    }

    #[test]
    fn expected_hex_is_checked_and_lowercased() {
        let upper = "AB".repeat(32);
        assert_eq!(parse_expected(&upper).unwrap(), "ab".repeat(32));
        for bad in [
            "",
            "ab",
            &"ab".repeat(31),
            &"ab".repeat(33),
            &"zz".repeat(32),
        ] {
            assert!(parse_expected(bad).is_err(), "accepted {bad:?}");
        }
    }
}
