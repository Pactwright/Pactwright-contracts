//! `pact-sign compute-receipt-leaf`: recomputes the `pactwright-receipt-v1` leaf of a terminal
//! transition, so an on-chain event can be reconciled with an anchored certificate.
//!
//! ```text
//! pact-sign compute-receipt-leaf --pact-id <hex> --transition paid|settled|released|refunded
//!     --to-seller <stroops> --to-buyer <stroops> [--envelope-hash <hex>] --ledger <u32> [--json]
//! pact-sign compute-receipt-leaf --input <json | @file> [--json]
//! ```
//!
//! The leaf is `sha256("pactwright-receipt-v1" || pact_id || transition_u32 || to_seller_i128 ||
//! to_buyer_i128 || (envelope_hash or 32 zero bytes) || ledger_u32)`, computed by
//! `pactwright_pact::hashing::receipt_leaf`. `--input` takes the `input` object of a
//! `test-vectors/receipt_leaf.json` case (or the whole case). Invalid input exits 1.

use pactwright_pact::hashing;
use serde_json::{json, Value};
use soroban_sdk::{BytesN, Env};

use crate::{flags::Flags, hex, parse_hex32};

const USAGE: &str = "usage: pact-sign compute-receipt-leaf (--pact-id <hex> --transition \
paid|settled|released|refunded --to-seller <stroops> --to-buyer <stroops> [--envelope-hash <hex>] \
--ledger <u32> | --input <json|@file>) [--json]";

const FIELD_FLAGS: [&str; 6] = [
    "--pact-id",
    "--transition",
    "--to-seller",
    "--to-buyer",
    "--envelope-hash",
    "--ledger",
];

/// The four terminal transitions and their on-chain codes.
const TRANSITIONS: [(&str, u32); 4] = [
    ("paid", 1),
    ("settled", 2),
    ("released", 3),
    ("refunded", 4),
];

struct Leaf {
    pact_id: [u8; 32],
    transition: (&'static str, u32),
    to_seller: i128,
    to_buyer: i128,
    envelope_hash: Option<[u8; 32]>,
    ledger: u32,
}

pub fn run(args: &[String]) -> Result<(), String> {
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        println!("{USAGE}");
        return Ok(());
    }
    let mut value_flags = FIELD_FLAGS.to_vec();
    value_flags.push("--input");
    let flags = Flags::parse(args, &value_flags, &["--json"])?;

    let leaf = match flags.get("--input") {
        Some(input) => {
            if let Some(flag) = FIELD_FLAGS.iter().find(|flag| flags.get(flag).is_some()) {
                return Err(format!("--input cannot be combined with {flag}"));
            }
            from_json(&load(input)?)?
        }
        None => from_flags(&flags)?,
    };

    let env = Env::default();
    let digest = hashing::receipt_leaf(
        &env,
        &BytesN::from_array(&env, &leaf.pact_id),
        leaf.transition.1,
        leaf.to_seller,
        leaf.to_buyer,
        leaf.envelope_hash
            .map(|hash| BytesN::from_array(&env, &hash)),
        leaf.ledger,
    )
    .to_array();

    if flags.has("--json") {
        let output = json!({
            "pact_id": hex(&leaf.pact_id),
            "transition": leaf.transition.0,
            "transition_code": leaf.transition.1,
            "to_seller": leaf.to_seller.to_string(),
            "to_buyer": leaf.to_buyer.to_string(),
            "envelope_hash": leaf.envelope_hash.map(|hash| hex(&hash)),
            "ledger": leaf.ledger,
            "leaf": hex(&digest),
        });
        let text = serde_json::to_string_pretty(&output)
            .map_err(|error| format!("could not encode JSON: {error}"))?;
        println!("{text}");
    } else {
        println!("{}", hex(&digest));
    }
    Ok(())
}

fn from_flags(flags: &Flags) -> Result<Leaf, String> {
    Ok(Leaf {
        pact_id: hash32("--pact-id", flags.required("--pact-id")?)?,
        transition: transition(flags.required("--transition")?)?,
        to_seller: stroops("--to-seller", flags.required("--to-seller")?)?,
        to_buyer: stroops("--to-buyer", flags.required("--to-buyer")?)?,
        envelope_hash: flags
            .get("--envelope-hash")
            .map(|text| hash32("--envelope-hash", text))
            .transpose()?,
        ledger: ledger("--ledger", flags.required("--ledger")?)?,
    })
}

fn from_json(root: &Value) -> Result<Leaf, String> {
    let object = match root.get("input") {
        Some(inner) if inner.is_object() => inner,
        _ => root,
    };
    if !object.is_object() {
        return Err("--input: expected a JSON object".to_string());
    }
    let text = |key: &str| -> Result<String, String> {
        match object.get(key) {
            Some(Value::String(text)) => Ok(text.clone()),
            Some(Value::Number(number)) => Ok(number.to_string()),
            Some(Value::Null) | None => Err(format!("--input: missing field `{key}`")),
            Some(_) => Err(format!("--input: field `{key}` must be a string or number")),
        }
    };
    let envelope_hash = match object.get("envelope_hash") {
        None | Some(Value::Null) => None,
        Some(Value::String(hash)) => Some(hash32("envelope_hash", hash)?),
        Some(_) => {
            return Err("--input: field `envelope_hash` must be a hex string or null".into())
        }
    };
    Ok(Leaf {
        pact_id: hash32("pact_id", &text("pact_id")?)?,
        transition: transition(&text("transition")?)?,
        to_seller: stroops("to_seller", &text("to_seller")?)?,
        to_buyer: stroops("to_buyer", &text("to_buyer")?)?,
        envelope_hash,
        ledger: ledger("ledger", &text("ledger")?)?,
    })
}

fn load(input: &str) -> Result<Value, String> {
    let text = match input.trim().strip_prefix('@') {
        Some(path) => std::fs::read_to_string(path)
            .map_err(|error| format!("--input: cannot read {path}: {error}"))?,
        None => input.to_string(),
    };
    serde_json::from_str(&text).map_err(|error| format!("--input: invalid JSON: {error}"))
}

/// A transition by name (`paid`, `settled`, `released`, `refunded`, any case) or code (1-4).
fn transition(text: &str) -> Result<(&'static str, u32), String> {
    let wanted = text.trim();
    TRANSITIONS
        .iter()
        .find(|(name, code)| name.eq_ignore_ascii_case(wanted) || code.to_string() == wanted)
        .copied()
        .ok_or_else(|| {
            format!(
                "transition: expected paid, settled, released or refunded (or 1-4), got {wanted:?}"
            )
        })
}

/// A non-negative `i128` stroop amount in plain decimal.
fn stroops(label: &str, text: &str) -> Result<i128, String> {
    if text.starts_with('-') {
        return Err(format!("{label}: stroop amounts cannot be negative"));
    }
    if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(format!(
            "{label}: expected a decimal stroop amount, got {text:?}"
        ));
    }
    text.parse()
        .map_err(|_| format!("{label}: {text} does not fit in an i128"))
}

fn ledger(label: &str, text: &str) -> Result<u32, String> {
    if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(format!(
            "{label}: expected an unsigned ledger number, got {text:?}"
        ));
    }
    text.parse()
        .map_err(|_| format!("{label}: {text} does not fit in a u32"))
}

fn hash32(label: &str, text: &str) -> Result<[u8; 32], String> {
    parse_hex32(text).map_err(|error| format!("{label}: {error}"))
}
