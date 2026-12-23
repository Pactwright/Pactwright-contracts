//! `pact-sign batch-verify`: verifies an NDJSON export of verdict attestations or usage vouchers
//! in one run and prints a JSON summary.
//!
//! ```text
//! pact-sign batch-verify --kind verdict|usage --input <file | ->
//! ```
//!
//! Each non-blank line is one JSON record holding the signed payload and its signature:
//!
//! ```text
//! {"attestation": {...}, "signature": "<hex>", "public_key": "<hex>"}
//! ```
//!
//! The payload may also sit under `voucher`, `payload` or `input` (so a test-vector case is a
//! valid record), or be given flat beside the signature. The key may be named `public_key`,
//! `pubkey` or `signer_public_key`. Digests are recomputed with the contract's own hashing, as
//! in `verify-verdict` and `verify-usage`.
//!
//! The file is read one line at a time and never held in memory whole; a line over 1 MiB is a
//! failure for that line only. A malformed line is recorded in `failures` with its 1-based line
//! number and checking carries on. Blank lines are skipped and not counted.
//!
//! Exit codes: 0 when every record verifies, 2 when at least one does not (the summary is still
//! printed), 1 for bad flags, 3 when the input cannot be read.

use std::{
    fs::File,
    io::{self, BufRead, BufReader, Read},
};

use pactwright_pact::hashing;
use serde_json::json;
use soroban_sdk::Env;

use crate::{
    error::CliError,
    flags::Flags,
    verify_common::{parse_json, verify_ed25519, Json},
    verify_usage::parse_voucher,
    verify_verdict::parse_attestation,
};

/// Longest accepted record, matching the 1 MiB stdin cap of the signing commands.
pub const MAX_LINE_BYTES: usize = 1024 * 1024;

#[derive(Clone, Copy)]
enum Kind {
    Verdict,
    Usage,
}

/// Runs the command. A record that does not verify is a `Verify` error after the summary.
pub fn run(args: &[String]) -> Result<(), CliError> {
    let flags = Flags::parse(args, &["--kind", "--input"], &[])?;
    let kind = match flags.required("--kind")? {
        "verdict" => Kind::Verdict,
        "usage" => Kind::Usage,
        other => {
            return Err(CliError::usage(format!(
                "--kind: expected verdict or usage, got {other:?}"
            )))
        }
    };
    let input = flags.required("--input")?;
    let reader: Box<dyn BufRead> = if input == "-" {
        Box::new(BufReader::new(io::stdin().lock()))
    } else {
        let file = File::open(input)
            .map_err(|error| CliError::io(format!("--input: cannot open {input}: {error}")))?;
        Box::new(BufReader::new(file))
    };

    let summary = verify_stream(reader, kind)?;
    let failures: Vec<_> = summary
        .failures
        .iter()
        .map(|(line, reason)| json!({ "line": line, "reason": reason }))
        .collect();
    let output = json!({
        "kind": match kind {
            Kind::Verdict => "verdict",
            Kind::Usage => "usage",
        },
        "total": summary.total,
        "valid": summary.valid,
        "invalid": summary.failures.len(),
        "failures": failures,
    });
    let text = serde_json::to_string_pretty(&output)
        .map_err(|error| format!("could not encode JSON: {error}"))?;
    println!("{text}");
    if summary.failures.is_empty() {
        Ok(())
    } else {
        Err(CliError::verify(format!(
            "{} of {} records did not verify",
            summary.failures.len(),
            summary.total
        )))
    }
}

struct Summary {
    total: usize,
    valid: usize,
    failures: Vec<(usize, String)>,
}

fn verify_stream(mut reader: Box<dyn BufRead>, kind: Kind) -> Result<Summary, CliError> {
    let env = Env::default();
    let mut summary = Summary {
        total: 0,
        valid: 0,
        failures: Vec::new(),
    };
    let mut line_number = 0;
    let mut buffer = Vec::new();
    loop {
        buffer.clear();
        let read = (&mut reader)
            .take(MAX_LINE_BYTES as u64 + 1)
            .read_until(b'\n', &mut buffer)
            .map_err(|error| {
                CliError::io(format!(
                    "--input: read error after line {line_number}: {error}"
                ))
            })?;
        if read == 0 {
            break;
        }
        line_number += 1;
        if buffer.len() > MAX_LINE_BYTES && buffer.last() != Some(&b'\n') {
            // Drain the rest of the oversized line without holding it.
            skip_line(&mut reader).map_err(|error| {
                CliError::io(format!(
                    "--input: read error on line {line_number}: {error}"
                ))
            })?;
            summary.total += 1;
            summary.failures.push((
                line_number,
                format!("record exceeds the maximum line length of {MAX_LINE_BYTES} bytes"),
            ));
            continue;
        }
        if buffer.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        summary.total += 1;
        match verify_record(&env, &buffer, kind) {
            Ok(()) => summary.valid += 1,
            Err(reason) => summary.failures.push((line_number, reason)),
        }
    }
    Ok(summary)
}

fn skip_line(reader: &mut Box<dyn BufRead>) -> io::Result<()> {
    loop {
        let chunk = reader.fill_buf()?;
        if chunk.is_empty() {
            return Ok(());
        }
        match chunk.iter().position(|byte| *byte == b'\n') {
            Some(end) => {
                reader.consume(end + 1);
                return Ok(());
            }
            None => {
                let len = chunk.len();
                reader.consume(len);
            }
        }
    }
}

fn verify_record(env: &Env, line: &[u8], kind: Kind) -> Result<(), String> {
    let text = std::str::from_utf8(line).map_err(|_| "record is not valid UTF-8".to_string())?;
    let record = parse_json(text).map_err(describe)?;
    if !matches!(record, Json::Object(_)) {
        return Err("record must be a JSON object".to_string());
    }
    let signature = field(&record, &["signature", "sig"], "signature")?;
    let public_key = field(
        &record,
        &["public_key", "pubkey", "signer_public_key"],
        "public_key",
    )?;
    let payload = ["attestation", "voucher", "payload", "input"]
        .iter()
        .find_map(|key| match record.get(key) {
            Some(inner @ Json::Object(_)) => Some(inner),
            _ => None,
        })
        .unwrap_or(&record);
    let result = match kind {
        Kind::Verdict => parse_attestation(env, payload).and_then(|attestation| {
            let digest = hashing::verdict_message(env, &attestation).to_array();
            verify_ed25519("verdict", public_key, signature, &digest)
        }),
        Kind::Usage => parse_voucher(env, payload).and_then(|voucher| {
            let digest = hashing::usage_message(env, &voucher).to_array();
            verify_ed25519("usage", public_key, signature, &digest)
        }),
    };
    result.map_err(describe)
}

fn field<'a>(record: &'a Json, keys: &[&str], label: &str) -> Result<&'a str, String> {
    keys.iter()
        .find_map(|key| record.get(key).and_then(Json::as_text))
        .ok_or_else(|| format!("malformed: missing field {label:?}"))
}

fn describe(error: CliError) -> String {
    match error {
        CliError::Usage(message) | CliError::Io(message) => format!("malformed: {message}"),
        CliError::Verify(message) => format!("invalid signature: {message}"),
    }
}
