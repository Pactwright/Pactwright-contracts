//! `sign-delivery` and `verify-delivery`: seller-signed delivery receipts (#150).
//!
//! The digest is `sha256("pactwright-delivery-v1:" || pact_id || sha256(body))`, computed with the
//! contract's own `pactwright_pact::hashing::delivery_message`, so a signature here matches the
//! one the verifier and `test-vectors/delivery_receipt.json` expect. The body is read as raw bytes
//! from `--body-file <path>` or stdin (`--stdin`, or `--body-file -`), so binary payloads with
//! null bytes or invalid UTF-8 are handled byte for byte.

use std::{fs, io::Read};

use ed25519_dalek::Signer;
use pactwright_pact::hashing;
use soroban_sdk::{BytesN, Env};

use crate::merkle::sha256;
use crate::verify_common::{decode_bytes, verify_ed25519, VerifyError};
use crate::{hex, parse_hex32, signer};

/// Maximum accepted body size: 16 MiB. Larger inputs are rejected before hashing.
pub const MAX_BODY_BYTES: usize = 16 * 1024 * 1024;

const USAGE_SIGN: &str = "usage: pact-sign sign-delivery <pact_id> (--body-file <path> | --stdin)";
const USAGE_VERIFY: &str = "usage: pact-sign verify-delivery <pact_id> <body-file|-> <signature> <public-key>\n       pact-sign verify-delivery --pact-id <hex> (--body-file <path> | --stdin) --signature <hex> --pubkey <hex>";

enum BodySource {
    Stdin,
    File(String),
}

struct Parsed {
    pact_id: Option<String>,
    body: Option<BodySource>,
    signature: Option<String>,
    public_key: Option<String>,
    positional: Vec<String>,
    help: bool,
}

fn parse(args: &[String], allow_verify_fields: bool) -> Result<Parsed, VerifyError> {
    let mut parsed = Parsed {
        pact_id: None,
        body: None,
        signature: None,
        public_key: None,
        positional: Vec::new(),
        help: false,
    };
    let mut index = 0;
    while index < args.len() {
        let arg = args[index].as_str();
        let value = |index: &mut usize, flag: &str| -> Result<String, VerifyError> {
            *index += 1;
            args.get(*index)
                .cloned()
                .ok_or_else(|| VerifyError::malformed(format!("missing value for {flag}")))
        };
        match arg {
            "--help" | "-h" => parsed.help = true,
            "--stdin" => {
                if parsed.body.is_some() {
                    return Err(VerifyError::malformed(
                        "body given more than once (use one of --body-file or --stdin)",
                    ));
                }
                parsed.body = Some(BodySource::Stdin);
            }
            "--body-file" => {
                let path = value(&mut index, "--body-file")?;
                if parsed.body.is_some() {
                    return Err(VerifyError::malformed(
                        "body given more than once (use one of --body-file or --stdin)",
                    ));
                }
                parsed.body = Some(if path == "-" {
                    BodySource::Stdin
                } else {
                    BodySource::File(path)
                });
            }
            "--pact-id" => {
                let text = value(&mut index, "--pact-id")?;
                if parsed.pact_id.replace(text).is_some() {
                    return Err(VerifyError::malformed("duplicate flag --pact-id"));
                }
            }
            "--signature" | "--sig" => {
                if !allow_verify_fields {
                    return Err(VerifyError::malformed(format!(
                        "unknown flag {arg} for sign-delivery"
                    )));
                }
                let text = value(&mut index, arg)?;
                if parsed.signature.replace(text).is_some() {
                    return Err(VerifyError::malformed(format!("duplicate flag {arg}")));
                }
            }
            "--pubkey" | "--public-key" | "--publickey" | "--key" => {
                if !allow_verify_fields {
                    return Err(VerifyError::malformed(format!(
                        "unknown flag {arg} for sign-delivery"
                    )));
                }
                let text = value(&mut index, arg)?;
                if parsed.public_key.replace(text).is_some() {
                    return Err(VerifyError::malformed(format!("duplicate flag {arg}")));
                }
            }
            _ if arg.starts_with("--body-file=") => {
                let path = arg["--body-file=".len()..].to_string();
                if path.is_empty() {
                    return Err(VerifyError::malformed("--body-file requires a path"));
                }
                if parsed.body.is_some() {
                    return Err(VerifyError::malformed(
                        "body given more than once (use one of --body-file or --stdin)",
                    ));
                }
                parsed.body = Some(if path == "-" {
                    BodySource::Stdin
                } else {
                    BodySource::File(path)
                });
            }
            _ if arg.starts_with("--pact-id=") => {
                let text = arg["--pact-id=".len()..].to_string();
                if parsed.pact_id.replace(text).is_some() {
                    return Err(VerifyError::malformed("duplicate flag --pact-id"));
                }
            }
            _ if arg.starts_with("--signature=") || arg.starts_with("--sig=") => {
                if !allow_verify_fields {
                    return Err(VerifyError::malformed(format!(
                        "unknown flag {arg} for sign-delivery"
                    )));
                }
                let text = arg.split_once('=').map(|(_, v)| v.to_string()).unwrap();
                if parsed.signature.replace(text).is_some() {
                    return Err(VerifyError::malformed("duplicate flag --signature"));
                }
            }
            _ if arg.starts_with("--pubkey=")
                || arg.starts_with("--public-key=")
                || arg.starts_with("--publickey=")
                || arg.starts_with("--key=") =>
            {
                if !allow_verify_fields {
                    return Err(VerifyError::malformed(format!(
                        "unknown flag {arg} for sign-delivery"
                    )));
                }
                let text = arg.split_once('=').map(|(_, v)| v.to_string()).unwrap();
                if parsed.public_key.replace(text).is_some() {
                    return Err(VerifyError::malformed("duplicate flag --pubkey"));
                }
            }
            other if other.starts_with('-') && other != "-" => {
                return Err(VerifyError::malformed(format!("unknown flag {other}")));
            }
            other => parsed.positional.push(other.to_string()),
        }
        index += 1;
    }
    Ok(parsed)
}

fn read_body(source: &BodySource) -> Result<Vec<u8>, VerifyError> {
    match source {
        BodySource::Stdin => read_limited(std::io::stdin().lock(), "stdin"),
        BodySource::File(path) => {
            let file = fs::File::open(path).map_err(|error| {
                VerifyError::malformed(format!("cannot read body file {path}: {error}"))
            })?;
            read_limited(file, &format!("body file {path}"))
        }
    }
}

fn read_limited<R: Read>(reader: R, label: &str) -> Result<Vec<u8>, VerifyError> {
    let mut buf = Vec::new();
    reader
        .take((MAX_BODY_BYTES as u64) + 1)
        .read_to_end(&mut buf)
        .map_err(|error| VerifyError::malformed(format!("could not read {label}: {error}")))?;
    if buf.len() > MAX_BODY_BYTES {
        return Err(VerifyError::malformed(format!(
            "{label} exceeds the maximum body size of {MAX_BODY_BYTES} bytes (16 MiB)"
        )));
    }
    Ok(buf)
}

fn parse_pact_id(text: &str) -> Result<[u8; 32], VerifyError> {
    parse_hex32(text).map_err(|error| VerifyError::malformed(format!("pact_id: {error}")))
}

fn digest(env: &Env, pact_id: &[u8; 32], body: &[u8]) -> [u8; 32] {
    let body_hash = sha256(body);
    let pact_id = BytesN::from_array(env, pact_id);
    let body_hash = BytesN::from_array(env, &body_hash);
    hashing::delivery_message(env, &pact_id, &body_hash).to_array()
}

/// `pact-sign sign-delivery <pact_id> (--body-file <path> | --stdin)`
///
/// Prints the 64-byte Ed25519 signature as hex over the delivery-receipt digest.
pub fn run_sign(args: &[String]) -> Result<(), VerifyError> {
    let mut parsed = parse(args, false)?;
    if parsed.help {
        println!("{USAGE_SIGN}");
        return Ok(());
    }
    if !parsed.positional.is_empty() {
        if parsed.pact_id.is_some() || parsed.positional.len() > 1 {
            return Err(VerifyError::malformed(format!(
                "unexpected argument `{}`\n{USAGE_SIGN}",
                parsed.positional[0]
            )));
        }
        parsed.pact_id = Some(parsed.positional.remove(0));
    }
    let pact_id_text = parsed
        .pact_id
        .ok_or_else(|| VerifyError::malformed(format!("missing pact_id\n{USAGE_SIGN}")))?;
    let body_source = parsed
        .body
        .ok_or_else(|| VerifyError::malformed(format!("missing body\n{USAGE_SIGN}")))?;
    let pact_id = parse_pact_id(&pact_id_text)?;
    let body = read_body(&body_source)?;
    let env = Env::default();
    let digest = digest(&env, &pact_id, &body);
    let key = signer();
    println!("{}", hex(&key.sign(&digest).to_bytes()));
    Ok(())
}

/// `pact-sign verify-delivery <pact_id> <body-file|-> <signature> <public-key>` or the named form.
///
/// Exits 1 for malformed input and 2 for a cryptographic mismatch (via the caller).
pub fn run_verify(args: &[String]) -> Result<(), VerifyError> {
    let mut parsed = parse(args, true)?;
    if parsed.help {
        println!("{USAGE_VERIFY}");
        return Ok(());
    }
    // Positional slots, in order: pact_id, body file (or `-`), signature, public key. Named
    // flags fill any slot they name; positionals fill the remaining slots in this order.
    let mut positional = parsed.positional.into_iter().peekable();
    if parsed.pact_id.is_none() {
        parsed.pact_id = positional.next();
    }
    if parsed.body.is_none() {
        if let Some(path) = positional.next() {
            parsed.body = Some(if path == "-" {
                BodySource::Stdin
            } else {
                BodySource::File(path)
            });
        }
    }
    if parsed.signature.is_none() {
        parsed.signature = positional.next();
    }
    if parsed.public_key.is_none() {
        parsed.public_key = positional.next();
    }
    if let Some(extra) = positional.next() {
        return Err(VerifyError::malformed(format!(
            "unexpected argument `{extra}`\n{USAGE_VERIFY}"
        )));
    }
    let pact_id_text = parsed
        .pact_id
        .ok_or_else(|| VerifyError::malformed(format!("missing pact_id\n{USAGE_VERIFY}")))?;
    let body_source = parsed
        .body
        .ok_or_else(|| VerifyError::malformed(format!("missing body\n{USAGE_VERIFY}")))?;
    let signature = parsed
        .signature
        .ok_or_else(|| VerifyError::malformed(format!("missing signature\n{USAGE_VERIFY}")))?;
    let public_key = parsed
        .public_key
        .ok_or_else(|| VerifyError::malformed(format!("missing public key\n{USAGE_VERIFY}")))?;
    let pact_id = parse_pact_id(&pact_id_text)?;
    // Validate the signature and key shape before reading the body so a bad hex argument fails
    // fast; verify_ed25519 repeats these checks once the digest is known.
    let _ = decode_bytes::<64>("signature", &signature)?;
    let _ = decode_bytes::<32>("public key", &public_key)?;
    let body = read_body(&body_source)?;
    let env = Env::default();
    let digest = digest(&env, &pact_id, &body);
    verify_ed25519("delivery", &public_key, &signature, &digest)
}
