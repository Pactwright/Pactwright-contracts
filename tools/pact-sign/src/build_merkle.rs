//! Build sorted-pair SHA-256 Merkle trees and inclusion proofs for `ReceiptAnchor` batches.
//!
//! The tree, pairing rule and node hash match `verify-merkle` and `merkle.rs`:
//! `node = sha256(min(a, b) || max(a, b))`, and an unpaired node is promoted unchanged.
//! Input leaves are 64-hex strings, one per line or as a JSON array. A batch accepts 1 to
//! 1000 leaves (`ARCHITECTURE_ESSENTIALS.md` §10).

use std::fs;

use serde_json::Value;

use crate::error::CliError;
use crate::merkle::{hash_pair, root_from_leaves};
use crate::parse_hex32;

/// Maximum leaves per batch (ARCHITECTURE_ESSENTIALS §10).
pub const MAX_LEAVES: usize = 1000;

/// A leaf hash and its inclusion proof (sibling hashes from the leaf level up).
pub struct LeafProof {
    pub leaf: [u8; 32],
    pub proof: Vec<[u8; 32]>,
}

/// Build the root and one inclusion proof for every leaf, in input order.
///
/// Duplicate leaves keep their input positions, so the output is deterministic. Every proof
/// folds back to `root`.
pub fn build_proofs(leaves: &[[u8; 32]]) -> Result<([u8; 32], Vec<LeafProof>), String> {
    if leaves.is_empty() {
        return Err(
            "cannot build a Merkle tree with no leaves (0 leaves; minimum is 1)".to_string(),
        );
    }
    if leaves.len() > MAX_LEAVES {
        return Err(format!(
            "too many leaves: {} (maximum is {MAX_LEAVES})",
            leaves.len()
        ));
    }
    let root = root_from_leaves(leaves)?;
    let mut proofs: Vec<Vec<[u8; 32]>> = vec![Vec::new(); leaves.len()];
    // Each level node carries the original leaf positions it covers and its hash.
    let mut level: Vec<(Vec<usize>, [u8; 32])> = leaves
        .iter()
        .enumerate()
        .map(|(i, leaf)| (vec![i], *leaf))
        .collect();
    while level.len() > 1 {
        let mut next: Vec<(Vec<usize>, [u8; 32])> = Vec::with_capacity(level.len().div_ceil(2));
        let mut i = 0;
        while i < level.len() {
            if i + 1 < level.len() {
                let (left_indices, left_hash) = &level[i];
                let (right_indices, right_hash) = &level[i + 1];
                for index in left_indices {
                    proofs[*index].push(*right_hash);
                }
                for index in right_indices {
                    proofs[*index].push(*left_hash);
                }
                let mut covered = left_indices.clone();
                covered.extend(right_indices.iter().copied());
                next.push((covered, hash_pair(left_hash, right_hash)));
            } else {
                next.push(level[i].clone());
            }
            i += 2;
        }
        level = next;
    }
    let proofs = leaves
        .iter()
        .zip(proofs)
        .map(|(leaf, proof)| LeafProof { leaf: *leaf, proof })
        .collect();
    Ok((root, proofs))
}

/// Parse leaves from a JSON array of hex strings, or one 64-hex hash per line.
pub fn parse_leaves(text: &str) -> Result<Vec<[u8; 32]>, String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Ok(Vec::new());
    }
    if trimmed.starts_with('[') {
        let value: Value =
            serde_json::from_str(trimmed).map_err(|e| format!("invalid leaves JSON: {e}"))?;
        let array = value
            .as_array()
            .ok_or_else(|| "leaves JSON must be an array of 32-byte hex strings".to_string())?;
        let mut leaves = Vec::with_capacity(array.len());
        for (i, item) in array.iter().enumerate() {
            let hex = item
                .as_str()
                .ok_or_else(|| format!("leaves[{i}] must be a hex string"))?;
            leaves.push(parse_hex32(hex).map_err(|e| format!("leaves[{i}]: {e}"))?);
        }
        return Ok(leaves);
    }
    let mut leaves = Vec::new();
    for (i, line) in trimmed.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        leaves.push(parse_hex32(line).map_err(|e| format!("line {}: {e}", i + 1))?);
    }
    Ok(leaves)
}

/// Render `{ root, count, proofs: [{ leaf, proof }] }` as pretty JSON.
pub fn render_json(root: &[u8; 32], proofs: &[LeafProof]) -> String {
    let escaped: String = proofs
        .iter()
        .map(|entry| {
            let siblings = entry
                .proof
                .iter()
                .map(|sibling| format!("\"{}\"", hex::encode(sibling)))
                .collect::<Vec<_>>()
                .join(", ");
            format!(
                "    {{\"leaf\": \"{}\", \"proof\": [{}]}}",
                hex::encode(entry.leaf),
                siblings
            )
        })
        .collect::<Vec<_>>()
        .join(",\n");
    format!(
        "{{\n  \"root\": \"{}\",\n  \"count\": {},\n  \"proofs\": [\n{}\n  ]\n}}\n",
        hex::encode(root),
        proofs.len(),
        escaped
    )
}

/// Run `build-merkle --leaves <file>`. Empty or oversized batches, bad hex and missing
/// arguments exit 1; an unreadable leaf file exits 3.
pub fn run(args: &[String]) -> Result<(), CliError> {
    let mut leaves_arg: Option<String> = None;
    let mut i = 0;
    while i < args.len() {
        let arg = args[i].as_str();
        match arg {
            "--leaves" => {
                i += 1;
                leaves_arg = Some(
                    args.get(i)
                        .ok_or_else(|| "--leaves requires a path".to_string())?
                        .clone(),
                );
            }
            "--help" | "-h" => {
                println!("usage: pact-sign build-merkle --leaves <file>");
                return Ok(());
            }
            _ if arg.starts_with("--leaves=") => {
                leaves_arg = Some(arg["--leaves=".len()..].to_string());
            }
            other => return Err(format!("unknown argument `{other}` for build-merkle").into()),
        }
        i += 1;
    }
    let path = leaves_arg.ok_or("missing --leaves <file>")?;
    let text = fs::read_to_string(&path)
        .map_err(|e| CliError::io(format!("could not read leaves file `{path}`: {e}")))?;
    let leaves = parse_leaves(&text)?;
    let (root, proofs) = build_proofs(&leaves)?;
    print!("{}", render_json(&root, &proofs));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn leaf(fill: u8) -> [u8; 32] {
        [fill; 32]
    }

    #[test]
    fn single_leaf_tree_has_empty_proof() {
        let (root, proofs) = build_proofs(&[leaf(1)]).unwrap();
        assert_eq!(root, leaf(1));
        assert_eq!(proofs.len(), 1);
        assert!(proofs[0].proof.is_empty());
    }

    #[test]
    fn proof_folds_back_to_root_for_odd_and_even_counts() {
        for count in [1usize, 2, 3, 4, 7, 16] {
            let leaves: Vec<[u8; 32]> = (1..=count).map(|i| leaf(i as u8)).collect();
            let (root, proofs) = build_proofs(&leaves).unwrap();
            for entry in &proofs {
                let mut current = entry.leaf;
                for sibling in &entry.proof {
                    current = hash_pair(&current, sibling);
                }
                assert_eq!(current, root, "count {count}");
            }
        }
    }

    #[test]
    fn empty_and_oversized_batches_fail_closed() {
        assert!(build_proofs(&[]).is_err());
        let too_many: Vec<[u8; 32]> = (0..=MAX_LEAVES).map(|i| leaf((i % 251) as u8)).collect();
        assert!(build_proofs(&too_many).is_err());
        let max: Vec<[u8; 32]> = (0..MAX_LEAVES).map(|i| leaf((i % 251) as u8)).collect();
        assert!(build_proofs(&max).is_ok());
    }

    #[test]
    fn parse_leaves_accepts_json_array_and_line_list() {
        let hex = hex::encode(leaf(1));
        assert_eq!(parse_leaves(&hex).unwrap(), vec![leaf(1)]);
        let json = format!("[\"{hex}\", \"{}\"]", hex::encode(leaf(2)));
        assert_eq!(parse_leaves(&json).unwrap(), vec![leaf(1), leaf(2)]);
        assert!(parse_leaves("").unwrap().is_empty());
        assert!(parse_leaves("zz").is_err());
    }
}
