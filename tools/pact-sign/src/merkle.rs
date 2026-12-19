//! Offline verification of sorted-pair SHA-256 Merkle inclusion proofs.
//!
//! A node is `sha256(min(a, b) || max(a, b))` with bytewise comparison, matching Accensa
//! `ReceiptAnchor` / `verifyReceipt()` and ARCHITECTURE_ESSENTIALS.md §5.

use std::{fs, path::Path};

use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::error::CliError;
use crate::parse_hex32;

/// SHA-256 of `data`.
pub fn sha256(data: &[u8]) -> [u8; 32] {
    Sha256::digest(data).into()
}

/// Sorted-pair node hash: `sha256(min(a, b) || max(a, b))`.
pub fn hash_pair(a: &[u8; 32], b: &[u8; 32]) -> [u8; 32] {
    let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
    let mut buf = [0u8; 64];
    buf[..32].copy_from_slice(lo);
    buf[32..].copy_from_slice(hi);
    sha256(&buf)
}

/// Build the root for a list of leaves. An unpaired node is promoted unchanged.
pub fn root_from_leaves(leaves: &[[u8; 32]]) -> Result<[u8; 32], String> {
    if leaves.is_empty() {
        return Err("cannot build a Merkle tree with no leaves".to_string());
    }
    let mut level = leaves.to_vec();
    while level.len() > 1 {
        let mut next = Vec::with_capacity(level.len().div_ceil(2));
        let mut i = 0;
        while i < level.len() {
            if i + 1 < level.len() {
                next.push(hash_pair(&level[i], &level[i + 1]));
            } else {
                next.push(level[i]);
            }
            i += 2;
        }
        level = next;
    }
    Ok(level[0])
}

/// Parse a JSON array of 32-byte hexadecimal hashes.
pub fn parse_proof_json(text: &str) -> Result<Vec<[u8; 32]>, String> {
    let value: Value =
        serde_json::from_str(text).map_err(|e| format!("invalid proof JSON: {e}"))?;
    parse_proof_value(&value)
}

pub fn parse_proof_value(value: &Value) -> Result<Vec<[u8; 32]>, String> {
    let array = value
        .as_array()
        .ok_or_else(|| "proof must be a JSON array of 32-byte hex hashes".to_string())?;
    let mut proof = Vec::with_capacity(array.len());
    for (i, item) in array.iter().enumerate() {
        let text = item
            .as_str()
            .ok_or_else(|| format!("proof[{i}] must be a hex string"))?;
        proof.push(parse_hex32(text).map_err(|e| format!("proof[{i}]: {e}"))?);
    }
    Ok(proof)
}

/// Fold `leaf` with each sibling using sorted-pair SHA-256.
pub fn fold_proof(leaf: &[u8; 32], proof: &[[u8; 32]]) -> [u8; 32] {
    let mut current = *leaf;
    for sibling in proof {
        current = hash_pair(&current, sibling);
    }
    current
}

fn certificate_field<'a>(value: &'a Value, keys: &[&str]) -> Option<&'a Value> {
    let object = value.get("certificate").unwrap_or(value);
    keys.iter().find_map(|key| object.get(*key))
}

fn proof_from_arg(arg: &str) -> Result<Vec<[u8; 32]>, CliError> {
    let trimmed = arg.trim();
    if !trimmed.starts_with('[') && Path::new(trimmed).is_file() {
        let text = fs::read_to_string(trimmed)
            .map_err(|e| CliError::io(format!("could not read proof file: {e}")))?;
        Ok(parse_proof_json(&text)?)
    } else {
        Ok(parse_proof_json(trimmed)?)
    }
}

/// Run `verify-merkle`. Malformed hex, JSON or arguments exit 1, an unreadable certificate or
/// proof file exits 3, and a proof that does not lead from the leaf to the root exits 2.
pub fn run(args: &[String]) -> Result<(), CliError> {
    let mut leaf_arg: Option<String> = None;
    let mut root_arg: Option<String> = None;
    let mut proof_arg: Option<String> = None;
    let mut certificate_arg: Option<String> = None;
    let mut verbose = false;

    let mut i = 0;
    while i < args.len() {
        let arg = args[i].as_str();
        match arg {
            "--leaf" => {
                i += 1;
                leaf_arg = Some(
                    args.get(i)
                        .ok_or_else(|| "--leaf requires a 32-byte hex value".to_string())?
                        .clone(),
                );
            }
            "--root" => {
                i += 1;
                root_arg = Some(
                    args.get(i)
                        .ok_or_else(|| "--root requires a 32-byte hex value".to_string())?
                        .clone(),
                );
            }
            "--proof" => {
                i += 1;
                proof_arg = Some(
                    args.get(i)
                        .ok_or_else(|| {
                            "--proof requires a JSON array of 32-byte hex hashes".to_string()
                        })?
                        .clone(),
                );
            }
            "--certificate" | "--certificate-file" | "--file" | "--cert" => {
                i += 1;
                certificate_arg = Some(
                    args.get(i)
                        .ok_or_else(|| format!("{arg} requires a path"))?
                        .clone(),
                );
            }
            "--verbose" | "-v" => verbose = true,
            "--help" | "-h" => {
                println!(
                    "usage: pact-sign verify-merkle (--leaf <hex> --root <hex> --proof '<json array>' | --certificate <path>) [--verbose]"
                );
                return Ok(());
            }
            _ if arg.starts_with("--leaf=") => {
                leaf_arg = Some(arg["--leaf=".len()..].to_string());
            }
            _ if arg.starts_with("--root=") => {
                root_arg = Some(arg["--root=".len()..].to_string());
            }
            _ if arg.starts_with("--proof=") => {
                proof_arg = Some(arg["--proof=".len()..].to_string());
            }
            _ if arg.starts_with("--certificate=") => {
                certificate_arg = Some(arg["--certificate=".len()..].to_string());
            }
            other => return Err(format!("unknown argument `{other}` for verify-merkle").into()),
        }
        i += 1;
    }

    let certificate = match certificate_arg {
        Some(path) => {
            let text = if path == "-" {
                let mut text = String::new();
                use std::io::Read;
                std::io::stdin()
                    .lock()
                    .take((crate::io::MAX_STDIN_BYTES + 1) as u64)
                    .read_to_string(&mut text)
                    .map_err(|e| {
                        CliError::io(format!("could not read certificate from stdin: {e}"))
                    })?;
                if text.len() > crate::io::MAX_STDIN_BYTES {
                    return Err("certificate stdin exceeds the 1 MiB limit".into());
                }
                text
            } else {
                fs::read_to_string(&path).map_err(|e| {
                    CliError::io(format!("could not read certificate `{path}`: {e}"))
                })?
            };
            let value: Value = serde_json::from_str(&text)
                .map_err(|e| format!("invalid certificate JSON: {e}"))?;
            Some(value)
        }
        None => None,
    };

    if let Some(cert) = &certificate {
        if leaf_arg.is_none() {
            leaf_arg = certificate_field(cert, &["leaf", "receipt_leaf", "leaf_hash"])
                .and_then(Value::as_str)
                .map(str::to_string);
        }
        if root_arg.is_none() {
            root_arg = certificate_field(cert, &["root", "merkle_root", "batch_root"])
                .and_then(Value::as_str)
                .map(str::to_string);
        }
        if proof_arg.is_none() {
            if let Some(value) =
                certificate_field(cert, &["proof", "merkle_proof", "inclusion_proof"])
            {
                let proof =
                    parse_proof_value(value).map_err(|e| format!("certificate proof: {e}"))?;
                proof_arg = Some(
                    serde_json::to_string(&proof.iter().map(hex::encode).collect::<Vec<String>>())
                        .expect("serializing strings cannot fail"),
                );
            }
        }
    }

    let leaf_text = leaf_arg.ok_or("missing --leaf (or a certificate with `leaf`)")?;
    let root_text = root_arg.ok_or("missing --root (or a certificate with `root`)")?;
    let proof_text = proof_arg.ok_or("missing --proof (or a certificate with `proof`)")?;

    let leaf = parse_hex32(&leaf_text).map_err(|e| format!("--leaf: {e}"))?;
    let root = parse_hex32(&root_text).map_err(|e| format!("--root: {e}"))?;
    let proof = proof_from_arg(&proof_text)?;

    let valid = verify_and_trace(&leaf, &proof, &root, verbose);
    if !valid {
        return Err(CliError::verify(format!(
            "Merkle proof invalid: computed root {}, expected {}",
            hex::encode(fold_proof(&leaf, &proof)),
            hex::encode(root)
        )));
    }
    println!("valid: Merkle proof verified (root {})", hex::encode(root));
    Ok(())
}

fn verify_and_trace(leaf: &[u8; 32], proof: &[[u8; 32]], root: &[u8; 32], verbose: bool) -> bool {
    let mut current = *leaf;
    if verbose {
        println!("start: leaf = {}", hex::encode(current));
    }
    for (i, sibling) in proof.iter().enumerate() {
        let next = hash_pair(&current, sibling);
        if verbose {
            println!(
                "step {}: current={} sibling={} -> next={}",
                i + 1,
                hex::encode(current),
                hex::encode(sibling),
                hex::encode(next)
            );
        }
        current = next;
    }
    let valid = current == *root;
    if verbose {
        println!("computed root = {}", hex::encode(current));
        println!("expected root = {}", hex::encode(root));
        println!("result = {}", if valid { "valid" } else { "invalid" });
    }
    valid
}
