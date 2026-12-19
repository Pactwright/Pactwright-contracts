//! `pact-sign verify-vectors --dir <path>`: verify all required test-vector files.

use std::{fs, path::PathBuf};

use ed25519_dalek::{Signer, SigningKey};
use pactwright_pact::{hashing, UsageVoucher, Verdict, VerdictAttestation};
use serde_json::Value;
use soroban_sdk::{xdr::ToXdr, Address, Bytes, BytesN, Env};

use crate::error::CliError;
use crate::parse_hex32;

/// The eight required vector files (issue #157).
pub const REQUIRED_FILES: [&str; 8] = [
    "nonce.json",
    "pact_id.json",
    "condition_hash.json",
    "verdict_attestation.json",
    "usage_voucher.json",
    "delivery_receipt.json",
    "receipt_leaf.json",
    "merkle.json",
];

struct Report {
    file: &'static str,
    cases: usize,
    error: Option<String>,
}

/// Run `verify-vectors`. A missing vector directory exits 3; any required file that is missing
/// or does not reproduce its expected outputs makes the set fail verification (exit 2), after the
/// full per-file table has been printed.
pub fn run(args: &[String]) -> Result<(), CliError> {
    let dir = parse_dir(args)?;
    if !dir.is_dir() {
        return Err(CliError::io(format!(
            "vector directory does not exist: {}",
            dir.display()
        )));
    }

    let mut reports = Vec::with_capacity(REQUIRED_FILES.len());
    for file in REQUIRED_FILES {
        let path = dir.join(file);
        let report = match fs::read_to_string(&path) {
            Ok(text) => match verify_file(file, &text) {
                Ok(cases) => Report {
                    file,
                    cases,
                    error: None,
                },
                Err(error) => Report {
                    file,
                    cases: 0,
                    error: Some(error),
                },
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Report {
                file,
                cases: 0,
                error: Some(format!("missing vector file {}", path.display())),
            },
            Err(e) => Report {
                file,
                cases: 0,
                error: Some(format!("could not read {}: {e}", path.display())),
            },
        };
        reports.push(report);
    }

    println!("verify-vectors: {}", dir.display());
    println!("{:<26} {:>5}  result", "file", "cases");
    for report in &reports {
        println!(
            "{:<26} {:>5}  {}",
            report.file,
            report.cases,
            if report.error.is_none() {
                "PASS"
            } else {
                "FAIL"
            }
        );
    }

    let failures: Vec<String> = reports
        .iter()
        .filter_map(|report| {
            report
                .error
                .as_ref()
                .map(|error| format!("{}: {error}", report.file))
        })
        .collect();
    if !failures.is_empty() {
        return Err(CliError::verify(format!(
            "verify-vectors: {} of {} files failed: {}",
            failures.len(),
            reports.len(),
            failures.join("; ")
        )));
    }
    Ok(())
}

fn parse_dir(args: &[String]) -> Result<PathBuf, String> {
    let mut dir: Option<String> = None;
    let mut i = 0;
    while i < args.len() {
        let arg = args[i].as_str();
        match arg {
            "--dir" => {
                i += 1;
                dir = Some(
                    args.get(i)
                        .ok_or_else(|| "--dir requires a path".to_string())?
                        .clone(),
                );
            }
            _ if arg.starts_with("--dir=") => {
                dir = Some(arg["--dir=".len()..].to_string());
            }
            "--help" | "-h" => {
                println!("usage: pact-sign verify-vectors --dir <path>");
                std::process::exit(0);
            }
            other => return Err(format!("unknown argument `{other}` for verify-vectors")),
        }
        i += 1;
    }
    Ok(PathBuf::from(
        dir.unwrap_or_else(|| "test-vectors".to_string()),
    ))
}

fn verify_file(file: &str, text: &str) -> Result<usize, String> {
    let root: Value = serde_json::from_str(text).map_err(|e| {
        format!(
            "invalid JSON at line {}, column {}: {e}",
            e.line(),
            e.column()
        )
    })?;
    let cases = root
        .get("cases")
        .and_then(Value::as_array)
        .ok_or_else(|| "missing `cases` array".to_string())?;
    if cases.is_empty() {
        return Err("no cases in vector file".to_string());
    }

    let mut failures = Vec::new();
    for (index, case) in cases.iter().enumerate() {
        let name = case
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("<unnamed>");
        let result = match file {
            "nonce.json" => verify_nonce(case),
            "pact_id.json" => verify_pact_id(case),
            "condition_hash.json" => verify_condition_hash(case),
            "verdict_attestation.json" => verify_verdict(case),
            "usage_voucher.json" => verify_usage(case),
            "delivery_receipt.json" => verify_delivery(case),
            "receipt_leaf.json" => verify_receipt_leaf(case),
            "merkle.json" => verify_merkle(case),
            other => Err(format!("unsupported vector file {other}")),
        };
        if let Err(error) = result {
            failures.push(format!("case {name:?} (#{}): {error}", index + 1));
        }
    }
    if failures.is_empty() {
        Ok(cases.len())
    } else {
        Err(failures.join("; "))
    }
}

fn input(case: &Value) -> Result<&Value, String> {
    case.get("input").ok_or_else(|| "missing input".to_string())
}

fn expected<'a>(case: &'a Value, key: &str) -> Result<&'a str, String> {
    case.get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("missing `{key}`"))
}

fn text_field(value: &Value, key: &str) -> Result<String, String> {
    match value.get(key) {
        Some(Value::String(s)) => Ok(s.clone()),
        Some(Value::Number(n)) => Ok(n.to_string()),
        None => Err(format!("missing input field `{key}`")),
        Some(_) => Err(format!("input field `{key}` must be a string or number")),
    }
}

fn num_field<T: std::str::FromStr>(value: &Value, key: &str) -> Result<T, String> {
    let text = text_field(value, key)?;
    text.parse()
        .map_err(|_| format!("input field `{key}` is not a valid number"))
}

fn hash_field(env: &Env, value: &Value, key: &str) -> Result<BytesN<32>, String> {
    let text = text_field(value, key)?;
    let bytes = parse_hex32(&text).map_err(|e| format!("input field `{key}`: {e}"))?;
    Ok(BytesN::from_array(env, &bytes))
}

fn check_eq(what: &str, actual: &str, expected: &str) -> Result<(), String> {
    if actual == expected {
        Ok(())
    } else {
        Err(format!(
            "{what} mismatch: expected {expected}, computed {actual}"
        ))
    }
}

fn bytes_hex(bytes: &Bytes) -> String {
    let mut out = vec![0u8; bytes.len() as usize];
    bytes.copy_into_slice(&mut out);
    hex::encode(out)
}

fn verify_signer(case: &Value, digest: &[u8; 32]) -> Result<(), String> {
    let seed_text = case
        .get("signer_seed")
        .and_then(Value::as_str)
        .ok_or_else(|| "missing `signer_seed`".to_string())?;
    let seed = parse_hex32(seed_text).map_err(|e| format!("signer_seed: {e}"))?;
    let key = SigningKey::from_bytes(&seed);
    if let Some(expected_pub) = case.get("signer_public_key").and_then(Value::as_str) {
        let computed = hex::encode(key.verifying_key().to_bytes());
        check_eq("signer_public_key", &computed, expected_pub)?;
    }
    if let Some(expected_sig) = case.get("signature").and_then(Value::as_str) {
        let computed = hex::encode(key.sign(digest).to_bytes());
        check_eq("signature", &computed, expected_sig)?;
    }
    Ok(())
}

fn verify_nonce(case: &Value) -> Result<(), String> {
    let env = Env::default();
    let value = input(case)?;
    let key = text_field(value, "idempotency_key")?;
    let computed = hashing::nonce_from_key(&env, &Bytes::from_slice(&env, key.as_bytes()));
    check_eq("output", &computed.to_string(), expected(case, "output")?)
}

fn verify_pact_id(case: &Value) -> Result<(), String> {
    let env = Env::default();
    let value = input(case)?;
    let contract = text_field(value, "contract")?;
    let buyer = text_field(value, "buyer")?;
    let seller = text_field(value, "seller")?;
    let nonce: u64 = num_field(value, "nonce")?;
    let condition = hash_field(&env, value, "condition_hash")?;
    let contract = Address::from_str(&env, &contract);
    let buyer = Address::from_str(&env, &buyer);
    let seller = Address::from_str(&env, &seller);
    let id = hashing::pact_id(&env, &contract, &buyer, &seller, nonce, &condition);
    check_eq(
        "output",
        &hex::encode(id.to_array()),
        expected(case, "output")?,
    )?;
    if let Some(expected_preimage) = case.get("preimage").and_then(Value::as_str) {
        let preimage =
            hashing::pact_id_preimage(&env, &contract, &buyer, &seller, nonce, &condition);
        check_eq("preimage", &bytes_hex(&preimage), expected_preimage)?;
    }
    Ok(())
}

fn verify_condition_hash(case: &Value) -> Result<(), String> {
    let value = input(case)?;
    let condition = value
        .get("condition")
        .ok_or_else(|| "missing input field `condition`".to_string())?;
    let canonical = expected(case, "canonical")?;
    let normalized = serde_json::to_string(condition)
        .map_err(|e| format!("could not canonicalize condition: {e}"))?;
    check_eq("canonical", &normalized, canonical)?;
    let digest = hex::encode(crate::merkle::sha256(canonical.as_bytes()));
    check_eq("output", &digest, expected(case, "output")?)
}

fn verify_verdict(case: &Value) -> Result<(), String> {
    let env = Env::default();
    let value = input(case)?;
    let verdict = match text_field(value, "verdict")?.to_ascii_lowercase().as_str() {
        "allow" => Verdict::Allow,
        "deny" => Verdict::Deny,
        _ => return Err("input field `verdict` must be allow or deny".to_string()),
    };
    let attestation = VerdictAttestation {
        pact_id: hash_field(&env, value, "pact_id")?,
        condition_hash: hash_field(&env, value, "condition_hash")?,
        envelope_hash: hash_field(&env, value, "envelope_hash")?,
        verdict,
        amount: num_field(value, "amount")?,
        issued_ledger: num_field(value, "issued_ledger")?,
    };
    let digest = hashing::verdict_message(&env, &attestation).to_array();
    check_eq("output", &hex::encode(digest), expected(case, "output")?)?;
    if let Some(expected_xdr) = case.get("xdr").and_then(Value::as_str) {
        let xdr = bytes_hex(&attestation.clone().to_xdr(&env));
        check_eq("xdr", &xdr, expected_xdr)?;
    }
    verify_signer(case, &digest)
}

fn verify_usage(case: &Value) -> Result<(), String> {
    let env = Env::default();
    let value = input(case)?;
    let voucher = UsageVoucher {
        pact_id: hash_field(&env, value, "pact_id")?,
        units: num_field(value, "units")?,
    };
    let digest = hashing::usage_message(&env, &voucher).to_array();
    check_eq("output", &hex::encode(digest), expected(case, "output")?)?;
    if let Some(expected_xdr) = case.get("xdr").and_then(Value::as_str) {
        let xdr = bytes_hex(&voucher.clone().to_xdr(&env));
        check_eq("xdr", &xdr, expected_xdr)?;
    }
    verify_signer(case, &digest)
}

fn verify_delivery(case: &Value) -> Result<(), String> {
    let env = Env::default();
    let value = input(case)?;
    let pact_id = hash_field(&env, value, "pact_id")?;
    let body = text_field(value, "body_utf8")?;
    let body_hash = crate::merkle::sha256(body.as_bytes());
    if let Some(expected_body_hash) = value.get("body_sha256").and_then(Value::as_str) {
        check_eq("body_sha256", &hex::encode(body_hash), expected_body_hash)?;
    }
    let digest =
        hashing::delivery_message(&env, &pact_id, &BytesN::from_array(&env, &body_hash)).to_array();
    check_eq("output", &hex::encode(digest), expected(case, "output")?)?;
    verify_signer(case, &digest)
}

fn verify_receipt_leaf(case: &Value) -> Result<(), String> {
    let env = Env::default();
    let value = input(case)?;
    let envelope_hash = match value.get("envelope_hash") {
        Some(Value::Null) | None => None,
        Some(Value::String(text)) => {
            let bytes =
                parse_hex32(text).map_err(|e| format!("input field `envelope_hash`: {e}"))?;
            Some(BytesN::from_array(&env, &bytes))
        }
        Some(_) => return Err("input field `envelope_hash` must be hex or null".to_string()),
    };
    let leaf = hashing::receipt_leaf(
        &env,
        &hash_field(&env, value, "pact_id")?,
        num_field(value, "transition")?,
        num_field(value, "to_seller")?,
        num_field(value, "to_buyer")?,
        envelope_hash,
        num_field(value, "ledger")?,
    );
    check_eq(
        "output",
        &hex::encode(leaf.to_array()),
        expected(case, "output")?,
    )
}

fn verify_merkle(case: &Value) -> Result<(), String> {
    let value = input(case)?;
    let output = expected(case, "output")?;
    if let Some(leaves_value) = value.get("leaves") {
        let leaves_array = leaves_value
            .as_array()
            .ok_or_else(|| "input field `leaves` must be an array".to_string())?;
        let mut leaves = Vec::with_capacity(leaves_array.len());
        for (i, leaf) in leaves_array.iter().enumerate() {
            let text = leaf
                .as_str()
                .ok_or_else(|| format!("input leaves[{i}] must be a hex string"))?;
            leaves.push(parse_hex32(text).map_err(|e| format!("input leaves[{i}]: {e}"))?);
        }
        let root = crate::merkle::root_from_leaves(&leaves)?;
        check_eq("output", &hex::encode(root), output)?;

        if let Some(object) = case.as_object() {
            for (key, proof_value) in object {
                if let Some(index_text) = key.strip_prefix("proof_for_leaf_") {
                    let index: usize = index_text
                        .parse()
                        .map_err(|_| format!("bad proof index in `{key}`"))?;
                    let leaf = leaves
                        .get(index)
                        .ok_or_else(|| format!("`{key}` points past the leaves"))?;
                    let proof = crate::merkle::parse_proof_value(proof_value)
                        .map_err(|e| format!("`{key}`: {e}"))?;
                    let computed = crate::merkle::fold_proof(leaf, &proof);
                    check_eq(key, &hex::encode(computed), output)?;
                }
            }
        }
        Ok(())
    } else {
        let a =
            parse_hex32(&text_field(value, "a")?).map_err(|e| format!("input field `a`: {e}"))?;
        let b =
            parse_hex32(&text_field(value, "b")?).map_err(|e| format!("input field `b`: {e}"))?;
        let computed = crate::merkle::hash_pair(&a, &b);
        check_eq("output", &hex::encode(computed), output)
    }
}
