//! `pact-sign decode-xdr`: turns the raw ScVal XDR an RPC log prints into readable JSON.
//!
//! ```text
//! pact-sign decode-xdr --type verdict|usage|open-params (--xdr <base64|hex> | --file <path>)
//!     [--encoding auto|hex|base64]
//! ```
//!
//! Hex may carry a `0x` prefix; base64 may be padded or not, in the standard or URL-safe
//! alphabet. Whitespace (line breaks from a copied log) is ignored. `auto` reads the input as
//! hex when it is made only of hex digits and as base64 otherwise; a struct's XDR always starts
//! with the map tag `00000011`, whose base64 form (`AAAAEQ`) is never pure hex.
//!
//! The bytes are parsed as an `ScVal` with the XDR library, which rejects truncated input and
//! trailing bytes, then converted to the contract type. Any failure exits 1. Hashes and keys
//! print as lowercase hex, stroop amounts and nonces as decimal strings, addresses as StrKeys.

use pactwright_pact::{Metering, OpenParams, Silence, UsageVoucher, Verdict, VerdictAttestation};
use serde_json::{json, Value};
use soroban_sdk::{
    xdr::{Limits, ReadXdr, ScVal},
    Address, BytesN, Env, TryFromVal, Val,
};

use crate::{flags::Flags, hex, verify_common::decode_hex};

const USAGE: &str = "usage: pact-sign decode-xdr --type verdict|usage|open-params \
(--xdr <base64|hex> | --file <path>) [--encoding auto|hex|base64]";

pub fn run(args: &[String]) -> Result<(), String> {
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        println!("{USAGE}");
        return Ok(());
    }
    let flags = Flags::parse(args, &["--type", "--xdr", "--file", "--encoding"], &[])?;
    let kind = flags.required("--type")?;
    let text = match (flags.get("--xdr"), flags.get("--file")) {
        (Some(text), None) => text.to_string(),
        (None, Some(path)) => std::fs::read_to_string(path)
            .map_err(|error| format!("--file: cannot read {path}: {error}"))?,
        (Some(_), Some(_)) => return Err("give either --xdr or --file, not both".to_string()),
        (None, None) => return Err("missing --xdr or --file".to_string()),
    };
    let raw = decode_input(&text, flags.get("--encoding").unwrap_or("auto"))?;
    let scval = ScVal::from_xdr(&raw, Limits::none())
        .map_err(|error| format!("not a valid ScVal XDR ({} bytes): {error}", raw.len()))?;

    let env = Env::default();
    let val = Val::try_from_val(&env, &scval)
        .map_err(|_| "the ScVal cannot be represented as a contract value".to_string())?;
    let output = match kind {
        "verdict" => verdict_json(&env, &val)?,
        "usage" => usage_json(&env, &val)?,
        "open-params" => open_params_json(&env, &val)?,
        other => {
            return Err(format!(
                "--type: expected verdict, usage or open-params, got {other:?}"
            ))
        }
    };
    let text = serde_json::to_string_pretty(&output)
        .map_err(|error| format!("could not encode JSON: {error}"))?;
    println!("{text}");
    Ok(())
}

/// Decodes hex or base64 text to bytes.
pub fn decode_input(text: &str, encoding: &str) -> Result<Vec<u8>, String> {
    let compact: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    if compact.is_empty() {
        return Err("the XDR input is empty".to_string());
    }
    let has_prefix = compact.starts_with("0x") || compact.starts_with("0X");
    let use_hex = match encoding {
        "hex" => true,
        "base64" => false,
        "auto" => has_prefix || compact.bytes().all(|byte| byte.is_ascii_hexdigit()),
        other => {
            return Err(format!(
                "--encoding: expected auto, hex or base64, got {other:?}"
            ))
        }
    };
    if use_hex {
        decode_hex("hex XDR", &compact).map_err(|error| error.to_string())
    } else {
        decode_base64(&compact)
    }
}

/// Standard or URL-safe base64, padded or not.
pub fn decode_base64(text: &str) -> Result<Vec<u8>, String> {
    let body = text.trim_end_matches('=');
    let padding = text.len() - body.len();
    if padding > 2 || (padding > 0 && !text.len().is_multiple_of(4)) {
        return Err("base64 XDR: malformed padding".to_string());
    }
    if body.len() % 4 == 1 {
        return Err(format!(
            "base64 XDR: {} characters cannot encode whole bytes",
            body.len()
        ));
    }
    let mut out = Vec::with_capacity(body.len() * 3 / 4);
    let mut buffer = 0u32;
    let mut bits = 0u32;
    for (position, byte) in body.bytes().enumerate() {
        let value = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            _ => {
                return Err(format!(
                    "base64 XDR: invalid character {:?} at position {position}",
                    byte as char
                ))
            }
        };
        buffer = (buffer << 6) | u32::from(value);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buffer >> bits) as u8);
            buffer &= (1 << bits) - 1;
        }
    }
    Ok(out)
}

fn convert<T: TryFromVal<Env, Val>>(env: &Env, val: &Val, label: &str) -> Result<T, String> {
    T::try_from_val(env, val)
        .map_err(|_| format!("the XDR does not decode as a {label}: wrong fields or types"))
}

fn verdict_json(env: &Env, val: &Val) -> Result<Value, String> {
    let attestation: VerdictAttestation = convert(env, val, "VerdictAttestation")?;
    Ok(json!({
        "type": "VerdictAttestation",
        "pact_id": hash(&attestation.pact_id),
        "condition_hash": hash(&attestation.condition_hash),
        "envelope_hash": hash(&attestation.envelope_hash),
        "verdict": match attestation.verdict {
            Verdict::Allow => "allow",
            Verdict::Deny => "deny",
        },
        "amount": attestation.amount.to_string(),
        "issued_ledger": attestation.issued_ledger,
    }))
}

fn usage_json(env: &Env, val: &Val) -> Result<Value, String> {
    let voucher: UsageVoucher = convert(env, val, "UsageVoucher")?;
    Ok(json!({
        "type": "UsageVoucher",
        "pact_id": hash(&voucher.pact_id),
        "units": voucher.units,
    }))
}

fn open_params_json(env: &Env, val: &Val) -> Result<Value, String> {
    let params: OpenParams = convert(env, val, "OpenParams")?;
    let meter = match &params.meter {
        Metering::None => json!({ "kind": "none" }),
        Metering::Units(terms) => json!({
            "kind": "units",
            "unit_price": terms.unit_price.to_string(),
            "meter_key": hash(&terms.meter_key),
        }),
    };
    Ok(json!({
        "type": "OpenParams",
        "buyer": strkey(env, &params.buyer)?,
        "seller": strkey(env, &params.seller)?,
        "cap": params.cap.to_string(),
        "nonce": params.nonce.to_string(),
        "condition_hash": hash(&params.condition_hash),
        "meter": meter,
        "silence": match params.silence {
            Silence::Refund => "refund",
            Silence::Pay => "pay",
        },
        "verdict_deadline": params.verdict_deadline,
        "settle_deadline": params.settle_deadline,
    }))
}

fn hash(value: &BytesN<32>) -> String {
    hex(&value.to_array())
}

fn strkey(env: &Env, address: &Address) -> Result<String, String> {
    match ScVal::try_from_val(env, &address.to_val()) {
        Ok(ScVal::Address(address)) => Ok(address.to_string()),
        _ => Err("an address field could not be rendered".to_string()),
    }
}
