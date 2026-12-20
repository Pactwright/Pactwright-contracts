//! `pact-sign condition-hash`: canonical JSON condition hashing matching Witness `conditionHash()`.
//!
//! Reads a JSON object from `--file <path>` (or `-` for stdin) or `--stdin`, serializes it in
//! canonical form (lexicographically sorted object keys at all nesting levels, preserved array
//! order, compact formatting without insignificant whitespace), and prints the lowercase 64-hex
//! SHA-256 digest.

use std::{fs, io::Read};

use serde_json::Value;

use crate::error::CliError;
use crate::merkle::sha256;

/// Maximum accepted condition JSON size: 1 MiB.
pub const MAX_CONDITION_BYTES: usize = 1024 * 1024;

const USAGE: &str = "usage: pact-sign condition-hash (--file <path> | --stdin)";

enum Source {
    Stdin,
    File(String),
}

fn parse_args(args: &[String]) -> Result<Option<Source>, CliError> {
    let mut source: Option<Source> = None;
    let mut i = 0;
    while i < args.len() {
        let arg = args[i].as_str();
        match arg {
            "--help" | "-h" => return Ok(None),
            "--stdin" => {
                if source.is_some() {
                    return Err(CliError::usage(
                        "input given more than once (use one of --file or --stdin)",
                    ));
                }
                source = Some(Source::Stdin);
            }
            "--file" => {
                i += 1;
                let path = args
                    .get(i)
                    .ok_or_else(|| CliError::usage("missing value for --file"))?;
                if source.is_some() {
                    return Err(CliError::usage(
                        "input given more than once (use one of --file or --stdin)",
                    ));
                }
                source = Some(if path == "-" {
                    Source::Stdin
                } else {
                    Source::File(path.clone())
                });
            }
            _ if arg.starts_with("--file=") => {
                let path = &arg["--file=".len()..];
                if path.is_empty() {
                    return Err(CliError::usage("missing value for --file"));
                }
                if source.is_some() {
                    return Err(CliError::usage(
                        "input given more than once (use one of --file or --stdin)",
                    ));
                }
                source = Some(if path == "-" {
                    Source::Stdin
                } else {
                    Source::File(path.to_string())
                });
            }
            other => {
                return Err(CliError::usage(format!(
                    "unknown argument `{other}` for condition-hash\n{USAGE}"
                )));
            }
        }
        i += 1;
    }

    match source {
        Some(src) => Ok(Some(src)),
        None => Err(CliError::usage(format!(
            "missing input source (--file <path> or --stdin)\n{USAGE}"
        ))),
    }
}

fn read_bytes(source: Source) -> Result<Vec<u8>, CliError> {
    let mut buf = Vec::new();
    let limit = (MAX_CONDITION_BYTES + 1) as u64;
    let label = match source {
        Source::Stdin => {
            std::io::stdin()
                .lock()
                .take(limit)
                .read_to_end(&mut buf)
                .map_err(|e| CliError::io(format!("could not read stdin: {e}")))?;
            "stdin".to_string()
        }
        Source::File(path) => {
            fs::File::open(&path)
                .and_then(|file| file.take(limit).read_to_end(&mut buf))
                .map_err(|e| {
                    CliError::io(format!("could not read condition file `{path}`: {e}"))
                })?;
            format!("file `{path}`")
        }
    };
    if buf.len() > MAX_CONDITION_BYTES {
        return Err(CliError::usage(format!(
            "{label} exceeds the maximum size of {MAX_CONDITION_BYTES} bytes (1 MiB)"
        )));
    }
    if buf.iter().all(|b| b.is_ascii_whitespace()) {
        return Err(CliError::usage(format!("{label} is empty")));
    }
    Ok(buf)
}

/// Canonicalize a condition JSON object and return its SHA-256 digest.
///
/// `serde_json::Value::Object` uses a `BTreeMap` (without `preserve_order`), so `to_string`
/// sorts object keys lexicographically at every nesting depth while preserving array order.
pub fn hash_condition_bytes(bytes: &[u8]) -> Result<[u8; 32], CliError> {
    let value: Value = serde_json::from_slice(bytes).map_err(|e| {
        CliError::usage(format!(
            "invalid condition JSON at line {}, column {}: {e}",
            e.line(),
            e.column()
        ))
    })?;
    if !value.is_object() {
        return Err(CliError::usage("condition JSON must be a JSON object"));
    }
    let canonical = serde_json::to_string(&value)
        .map_err(|e| CliError::usage(format!("could not canonicalize condition: {e}")))?;
    Ok(sha256(canonical.as_bytes()))
}

pub fn run(args: &[String]) -> Result<(), CliError> {
    let Some(source) = parse_args(args)? else {
        println!("{USAGE}");
        return Ok(());
    };
    let bytes = read_bytes(source)?;
    let digest = hash_condition_bytes(&bytes)?;
    println!("{}", hex::encode(digest));
    Ok(())
}
