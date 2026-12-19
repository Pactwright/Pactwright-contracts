//! `pact-sign inspect-cert <file|->`: offline summary and check of a Pactwright certificate (#161).
//!
//! Reads the certificate JSON Studio serves and lets visitors download (`CertificateResponse` in
//! `pactwright-studio/apps/web/lib/certificates.ts`; camelCase keys, with snake_case accepted as
//! well), then:
//!
//! 1. recomputes the receipt leaf from `leafInput` with the contract's own
//!    `pactwright_pact::hashing::receipt_leaf`, and compares it with `leaf`;
//! 2. checks that the display amounts `toSeller`/`toBuyer` equal the stroop amounts the leaf was
//!    computed from (so an edited amount fails even where it does not feed the hash);
//! 3. for an `anchored` certificate, folds `proof` from `leaf` with sorted-pair SHA-256 and
//!    compares the result with `root`.
//!
//! Strictly offline: nothing here (or in this crate) opens a network connection, so the on-chain
//! `verify_receipt` half of Studio's check is out of scope. `shardId` (removed in ReceiptAnchor
//! v0.2.0, K-18) is neither required nor read. Exit codes: 0 every check that could run passed,
//! 1 malformed certificate, 2 a check failed, 3 the file could not be read.

use std::io::Read;

use pactwright_pact::hashing;
use serde_json::{json, Map, Value};
use soroban_sdk::{BytesN, Env};

use crate::error::CliError;
use crate::merkle::{fold_proof, parse_proof_value};
use crate::parse_hex32;
use crate::stroops::{decimal_to_stroops, parse_stroops, stroops_to_decimal};

/// A certificate is a leaf, a root and a few amounts; Studio's `/verify` caps files at 256 KiB.
pub const MAX_CERT_BYTES: usize = 256 * 1024;

const USAGE: &str = "usage: pact-sign inspect-cert <file|->";

fn read_certificate(path: &str) -> Result<String, CliError> {
    let mut buf = Vec::new();
    let limit = (MAX_CERT_BYTES + 1) as u64;
    let label = if path == "-" {
        std::io::stdin()
            .lock()
            .take(limit)
            .read_to_end(&mut buf)
            .map_err(|e| CliError::io(format!("could not read certificate from stdin: {e}")))?;
        "stdin".to_string()
    } else {
        std::fs::File::open(path)
            .and_then(|file| file.take(limit).read_to_end(&mut buf))
            .map_err(|e| CliError::io(format!("could not read certificate `{path}`: {e}")))?;
        format!("`{path}`")
    };
    if buf.len() > MAX_CERT_BYTES {
        return Err(CliError::usage(format!(
            "certificate {label} exceeds {} KiB",
            MAX_CERT_BYTES / 1024
        )));
    }
    String::from_utf8(buf).map_err(|_| CliError::usage(format!("certificate {label} is not UTF-8")))
}

/// The first present, non-null value under any of `keys`.
fn field<'a>(object: &'a Map<String, Value>, keys: &[&str]) -> Option<&'a Value> {
    keys.iter()
        .find_map(|key| object.get(*key).filter(|v| !v.is_null()))
}

fn text_of(value: &Value, name: &str) -> Result<String, CliError> {
    match value {
        Value::String(s) => Ok(s.clone()),
        Value::Number(n) => Ok(n.to_string()),
        _ => Err(CliError::usage(format!(
            "certificate field `{name}` must be a string"
        ))),
    }
}

fn hex32_field(object: &Map<String, Value>, keys: &[&str]) -> Result<Option<[u8; 32]>, CliError> {
    field(object, keys)
        .map(|value| {
            let text = text_of(value, keys[0])?;
            parse_hex32(&text)
                .map_err(|e| CliError::usage(format!("certificate `{}`: {e}", keys[0])))
        })
        .transpose()
}

fn transition_number(name: &str) -> Result<u32, CliError> {
    match name {
        "paid" | "1" => Ok(1),
        "settled" | "2" => Ok(2),
        "released" | "3" => Ok(3),
        "refunded" | "4" => Ok(4),
        other => Err(CliError::usage(format!(
            "certificate transition `{other}` is not paid, settled, released or refunded"
        ))),
    }
}

/// What `inspect-cert` found; printed as text or, with `--json`, as one JSON object.
struct Inspection {
    pact_id: String,
    status: String,
    transition: Option<String>,
    to_seller: Option<String>,
    to_buyer: Option<String>,
    to_seller_stroops: Option<i128>,
    to_buyer_stroops: Option<i128>,
    leaf: String,
    leaf_recomputed: Option<String>,
    root: Option<String>,
    computed_root: Option<String>,
    batch_id: Option<Value>,
    merkle_valid: Option<bool>,
    notes: Vec<String>,
    problems: Vec<String>,
}

fn inspect(text: &str) -> Result<Inspection, CliError> {
    let value: Value = serde_json::from_str(text)
        .map_err(|e| CliError::usage(format!("invalid certificate JSON: {e}")))?;
    let value = value.get("certificate").unwrap_or(&value);
    let object = value
        .as_object()
        .ok_or_else(|| CliError::usage("a certificate must be one JSON object"))?;

    let pact_id = hex32_field(object, &["pactId", "pact_id"])?
        .ok_or_else(|| CliError::usage("certificate is missing `pactId`"))?;
    let leaf = hex32_field(object, &["leaf", "receipt_leaf"])?
        .ok_or_else(|| CliError::usage("certificate is missing `leaf`"))?;
    let status = field(object, &["status"])
        .ok_or_else(|| CliError::usage("certificate is missing `status`"))
        .and_then(|v| text_of(v, "status"))?;
    if status != "pending" && status != "anchored" {
        return Err(CliError::usage(format!(
            "certificate status `{status}` is neither pending nor anchored"
        )));
    }

    let mut found = Inspection {
        pact_id: hex::encode(pact_id),
        status: status.clone(),
        transition: field(object, &["transition"])
            .map(|v| text_of(v, "transition"))
            .transpose()?,
        to_seller: field(object, &["toSeller", "to_seller"])
            .map(|v| text_of(v, "toSeller"))
            .transpose()?,
        to_buyer: field(object, &["toBuyer", "to_buyer"])
            .map(|v| text_of(v, "toBuyer"))
            .transpose()?,
        to_seller_stroops: None,
        to_buyer_stroops: None,
        leaf: hex::encode(leaf),
        leaf_recomputed: None,
        root: None,
        computed_root: None,
        batch_id: field(object, &["batchId", "batch_id"]).cloned(),
        merkle_valid: None,
        notes: Vec::new(),
        problems: Vec::new(),
    };

    // 1. Recompute the leaf from its inputs.
    match field(object, &["leafInput", "leaf_input"]) {
        Some(Value::Object(input)) => {
            let transition = field(input, &["transition"])
                .map(|v| text_of(v, "leafInput.transition"))
                .transpose()?
                .or_else(|| found.transition.clone())
                .ok_or_else(|| CliError::usage("certificate `leafInput` has no `transition`"))?;
            if let Some(top) = &found.transition {
                if *top != transition {
                    found.problems.push(format!(
                        "transition `{top}` does not match leafInput.transition `{transition}`"
                    ));
                }
            }
            found.transition.get_or_insert(transition.clone());
            let seller = field(input, &["toSellerStroops", "to_seller_stroops"])
                .ok_or_else(|| CliError::usage("certificate `leafInput` has no `toSellerStroops`"))
                .and_then(|v| text_of(v, "leafInput.toSellerStroops"))?;
            let buyer = field(input, &["toBuyerStroops", "to_buyer_stroops"])
                .ok_or_else(|| CliError::usage("certificate `leafInput` has no `toBuyerStroops`"))
                .and_then(|v| text_of(v, "leafInput.toBuyerStroops"))?;
            let seller =
                parse_stroops(&seller).map_err(|e| format!("leafInput.toSellerStroops: {e}"))?;
            let buyer =
                parse_stroops(&buyer).map_err(|e| format!("leafInput.toBuyerStroops: {e}"))?;
            found.to_seller_stroops = Some(seller);
            found.to_buyer_stroops = Some(buyer);
            let envelope = hex32_field(input, &["envelopeHash", "envelope_hash"])?;
            match field(input, &["ledger"]) {
                Some(ledger) => {
                    let ledger: u32 =
                        text_of(ledger, "leafInput.ledger")?.parse().map_err(|_| {
                            CliError::usage("certificate `leafInput.ledger` is not a u32")
                        })?;
                    let env = Env::default();
                    let recomputed = hashing::receipt_leaf(
                        &env,
                        &BytesN::from_array(&env, &pact_id),
                        transition_number(&transition)?,
                        seller,
                        buyer,
                        envelope.map(|e| BytesN::from_array(&env, &e)),
                        ledger,
                    )
                    .to_array();
                    found.leaf_recomputed = Some(hex::encode(recomputed));
                    if recomputed != leaf {
                        found.problems.push(format!(
                            "leaf {} does not match the leaf its inputs hash to ({})",
                            hex::encode(leaf),
                            hex::encode(recomputed)
                        ));
                    }
                }
                None => found
                    .notes
                    .push("leafInput.ledger is null: leaf not recomputed".to_string()),
            }
        }
        Some(_) => return Err(CliError::usage("certificate `leafInput` must be an object")),
        None => found
            .notes
            .push("no leafInput: leaf not recomputed".to_string()),
    }

    // 2. Display amounts must equal the stroop amounts the leaf commits to.
    for (label, display, stroops) in [
        ("toSeller", &found.to_seller, found.to_seller_stroops),
        ("toBuyer", &found.to_buyer, found.to_buyer_stroops),
    ] {
        if let (Some(display), Some(stroops)) = (display, stroops) {
            match decimal_to_stroops(display) {
                Ok(parsed) if parsed == stroops => {}
                Ok(parsed) => found.problems.push(format!(
                    "{label} {display} is {parsed} stroops, but the leaf commits to {stroops}"
                )),
                Err(e) => return Err(CliError::usage(format!("certificate `{label}`: {e}"))),
            }
        }
    }

    // 3. Merkle proof, for anchored certificates.
    let root = hex32_field(object, &["root", "merkle_root"])?;
    found.root = root.map(hex::encode);
    if status == "anchored" {
        let proof = field(object, &["proof", "merkle_proof"])
            .map(|value| {
                parse_proof_value(value)
                    .map_err(|e| CliError::usage(format!("certificate proof: {e}")))
            })
            .transpose()?;
        match (root, proof) {
            (Some(root), Some(proof)) => {
                let computed = fold_proof(&leaf, &proof);
                found.computed_root = Some(hex::encode(computed));
                found.merkle_valid = Some(computed == root);
                if computed != root {
                    found.problems.push(format!(
                        "Merkle proof leads to {}, not the anchored root {}",
                        hex::encode(computed),
                        hex::encode(root)
                    ));
                }
            }
            _ => {
                found.merkle_valid = Some(false);
                found
                    .problems
                    .push("certificate is anchored but has no root or proof".to_string());
            }
        }
    }
    Ok(found)
}

fn amount(display: &Option<String>, stroops: Option<i128>) -> String {
    match (display, stroops) {
        (Some(d), Some(s)) => format!("{d} ({s} stroops)"),
        (Some(d), None) => d.clone(),
        (None, Some(s)) => format!(
            "{} ({s} stroops)",
            stroops_to_decimal(s).unwrap_or_else(|_| s.to_string())
        ),
        (None, None) => "-".to_string(),
    }
}

fn print_text(found: &Inspection) {
    println!("pact_id:    {}", found.pact_id);
    println!("status:     {}", found.status);
    println!("transition: {}", found.transition.as_deref().unwrap_or("-"));
    println!(
        "to_seller:  {}",
        amount(&found.to_seller, found.to_seller_stroops)
    );
    println!(
        "to_buyer:   {}",
        amount(&found.to_buyer, found.to_buyer_stroops)
    );
    let leaf_check = match &found.leaf_recomputed {
        Some(r) if *r == found.leaf => "recomputed, matches",
        Some(_) => "recomputed, MISMATCH",
        None => "not recomputed",
    };
    println!("leaf:       {} ({leaf_check})", found.leaf);
    match (&found.root, found.merkle_valid) {
        (Some(root), Some(true)) => println!("merkle:     valid, root {root}"),
        (Some(root), Some(false)) => println!("merkle:     INVALID against root {root}"),
        (None, Some(false)) => println!("merkle:     INVALID, no root or proof"),
        _ => println!("merkle:     not anchored yet"),
    }
    if let Some(batch) = &found.batch_id {
        println!("batch_id:   {batch}");
    }
    for note in &found.notes {
        println!("note:       {note}");
    }
    println!(
        "result:     {}",
        if found.problems.is_empty() {
            "valid"
        } else {
            "invalid"
        }
    );
}

fn print_json(found: &Inspection) {
    let leaf_match = found.leaf_recomputed.as_ref().map(|r| *r == found.leaf);
    println!(
        "{}",
        json!({
            "ok": found.problems.is_empty(),
            "pact_id": found.pact_id,
            "status": found.status,
            "anchored": found.status == "anchored",
            "transition": found.transition,
            "to_seller": found.to_seller,
            "to_buyer": found.to_buyer,
            "to_seller_stroops": found.to_seller_stroops.map(|s| s.to_string()),
            "to_buyer_stroops": found.to_buyer_stroops.map(|s| s.to_string()),
            "leaf": found.leaf,
            "leaf_recomputed": found.leaf_recomputed,
            "leaf_match": leaf_match,
            "root": found.root,
            "computed_root": found.computed_root,
            "merkle_valid": found.merkle_valid,
            "batch_id": found.batch_id,
            "notes": found.notes,
            "problems": found.problems,
        })
    );
}

/// Run `inspect-cert`. The summary is printed even when a check fails, so a pipeline can read
/// it from stdout while branching on the exit code (2) and the error on stderr.
pub fn run(args: &[String], json: bool) -> Result<(), CliError> {
    let path = match args {
        [path] if !path.starts_with("--") || path == "-" => path,
        [] => {
            return Err(CliError::usage(format!(
                "missing certificate file\n{USAGE}"
            )))
        }
        _ => {
            return Err(CliError::usage(format!(
                "inspect-cert takes exactly one certificate file\n{USAGE}"
            )))
        }
    };
    let found = inspect(&read_certificate(path)?)?;
    if json {
        print_json(&found);
    } else {
        print_text(&found);
    }
    if found.problems.is_empty() {
        Ok(())
    } else {
        Err(CliError::verify(format!(
            "certificate check failed: {}",
            found.problems.join("; ")
        )))
    }
}
