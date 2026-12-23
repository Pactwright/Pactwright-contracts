//! Sorted-pair Merkle tree parity tests across odd and power-of-two batch sizes (issue #174).
//!
//! Builds trees of 1, 2, 3, 5, 7, 8, 15 and 16 leaves with the Accensa ReceiptAnchor rule
//! (`sha256(min(a, b) || max(a, b))`, an odd node promoted to the next level), pins each root,
//! and proves every leaf while rejecting every flipped leaf or sibling bit.

use super::std;

use soroban_sdk::{Bytes, Env};

fn hex(bytes: &[u8]) -> std::string::String {
    use std::fmt::Write;
    let mut out = std::string::String::new();
    for b in bytes {
        write!(&mut out, "{b:02x}").unwrap();
    }
    out
}

fn hash_pair(env: &Env, a: &[u8; 32], b: &[u8; 32]) -> [u8; 32] {
    let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
    let mut data = Bytes::from_array(env, lo);
    data.extend_from_array(hi);
    env.crypto().sha256(&data).to_array()
}

type Proof = std::vec::Vec<[u8; 32]>;
type Tree = ([u8; 32], std::vec::Vec<Proof>);

/// Builds the tree and one bottom-up sibling proof per leaf. Returns `None` for an empty batch.
fn build_tree(env: &Env, leaves: &[[u8; 32]]) -> Option<Tree> {
    if leaves.is_empty() {
        return None;
    }
    let mut proofs: std::vec::Vec<Proof> = leaves.iter().map(|_| std::vec::Vec::new()).collect();
    let mut nodes: std::vec::Vec<[u8; 32]> = leaves.to_vec();
    let mut covers: std::vec::Vec<std::vec::Vec<usize>> =
        (0..leaves.len()).map(|i| std::vec![i]).collect();

    while nodes.len() > 1 {
        let mut next_nodes = std::vec::Vec::new();
        let mut next_covers = std::vec::Vec::new();
        let mut i = 0;
        while i < nodes.len() {
            if i + 1 < nodes.len() {
                let (a, b) = (nodes[i], nodes[i + 1]);
                for leaf in &covers[i] {
                    proofs[*leaf].push(b);
                }
                for leaf in &covers[i + 1] {
                    proofs[*leaf].push(a);
                }
                let mut merged = covers[i].clone();
                merged.extend(covers[i + 1].iter());
                next_covers.push(merged);
                next_nodes.push(hash_pair(env, &a, &b));
                i += 2;
            } else {
                next_covers.push(covers[i].clone());
                next_nodes.push(nodes[i]);
                i += 1;
            }
        }
        nodes = next_nodes;
        covers = next_covers;
    }

    Some((nodes[0], proofs))
}

fn verify_proof(env: &Env, leaf: &[u8; 32], proof: &[[u8; 32]], root: &[u8; 32]) -> bool {
    let mut current = *leaf;
    for sibling in proof {
        current = hash_pair(env, &current, sibling);
    }
    current == *root
}

fn leaves(n: usize) -> std::vec::Vec<[u8; 32]> {
    (0..n).map(|i| [(i + 1) as u8; 32]).collect()
}

#[test]
fn every_size_produces_verifiable_proofs() {
    let env = Env::default();
    let expected: [(usize, &str); 8] = [
        (
            1,
            "0101010101010101010101010101010101010101010101010101010101010101",
        ),
        (
            2,
            "f818afd37a6dc3bc92fb44731011277006db4efa6e9023cd7468c02335d22a4d",
        ),
        (
            3,
            "60457daa082476d6d1c02c1581a36bb4fad5dac0c5e6bdd0ee4adc5cd0425c21",
        ),
        (
            5,
            "81288b8038659c780de9d7616edb6e9943aaf5cf9e82fc0cb28eb3dc2c1edc04",
        ),
        (
            7,
            "f0a1032f2504830bc8e3f02962af5b612621dccc87f6c1c082a8e7cd35d3d5f0",
        ),
        (
            8,
            "011bfec12b2b7993a9f8a3c9a479b31153bf0e0abbfc4f2f9bf930e3c38cc783",
        ),
        (
            15,
            "92a46355013ff7571fc0fd6ca530a62255997edb1419b1e63cfffd60cce7d9e5",
        ),
        (
            16,
            "fbeda6141a3a5c9d019118e5b01b87e20dcb738a1ddeaad0d7926d981487ccc5",
        ),
    ];

    for (n, root_hex) in expected {
        let leaves = leaves(n);
        let (root, proofs) = build_tree(&env, &leaves).expect("non-empty batch");
        assert_eq!(hex(&root), root_hex, "root for size {n}");
        assert_eq!(proofs.len(), n);
        for (i, proof) in proofs.iter().enumerate() {
            assert!(
                verify_proof(&env, &leaves[i], proof, &root),
                "proof for leaf {i} of {n}"
            );
        }
    }
}

#[test]
fn flipping_any_leaf_or_sibling_bit_fails_every_proof() {
    let env = Env::default();
    for n in [1usize, 2, 3, 5, 7, 8, 15, 16] {
        let leaves = leaves(n);
        let (root, proofs) = build_tree(&env, &leaves).unwrap();
        for (i, proof) in proofs.iter().enumerate() {
            assert!(verify_proof(&env, &leaves[i], proof, &root));

            // Flip one bit of the leaf itself.
            let mut bad_leaf = leaves[i];
            bad_leaf[0] ^= 0x01;
            assert!(
                !verify_proof(&env, &bad_leaf, proof, &root),
                "size {n} leaf {i}: leaf flip accepted"
            );

            // Flip one bit of each sibling, one at a time.
            for level in 0..proof.len() {
                let mut bad_proof = proof.clone();
                bad_proof[level][0] ^= 0x01;
                assert!(
                    !verify_proof(&env, &leaves[i], &bad_proof, &root),
                    "size {n} leaf {i}: sibling {level} flip accepted"
                );
                let mut bad_proof = proof.clone();
                let last = bad_proof[level].len() - 1;
                bad_proof[level][last] ^= 0x80;
                assert!(
                    !verify_proof(&env, &leaves[i], &bad_proof, &root),
                    "size {n} leaf {i}: sibling {level} high bit flip accepted"
                );
            }

            // A tampered root fails too.
            let mut bad_root = root;
            bad_root[31] ^= 0x01;
            assert!(
                !verify_proof(&env, &leaves[i], proof, &bad_root),
                "size {n} leaf {i}: root flip accepted"
            );
        }
    }
}

#[test]
fn two_identical_leaves_still_verify() {
    let env = Env::default();
    let leaf = [0x42u8; 32];
    let leaves = std::vec![leaf, leaf];
    let (root, proofs) = build_tree(&env, &leaves).unwrap();
    assert_eq!(root, hash_pair(&env, &leaf, &leaf));
    assert_eq!(proofs.len(), 2);
    for proof in &proofs {
        assert_eq!(proof, &std::vec![leaf]);
        assert!(verify_proof(&env, &leaf, proof, &root));
    }

    let mut bad_leaf = leaf;
    bad_leaf[0] ^= 0x01;
    assert!(!verify_proof(&env, &bad_leaf, &proofs[0], &root));
    let mut bad_proof = proofs[0].clone();
    bad_proof[0][0] ^= 0x01;
    assert!(!verify_proof(&env, &leaf, &bad_proof, &root));
}

#[test]
fn invalid_trees_and_proofs_fail_closed() {
    let env = Env::default();
    assert!(build_tree(&env, &[]).is_none());

    // Single-leaf tree: the root is the leaf and the proof is empty.
    let single = leaves(1);
    let (root, proofs) = build_tree(&env, &single).unwrap();
    assert_eq!(root, single[0]);
    assert!(proofs[0].is_empty());
    assert!(verify_proof(&env, &single[0], &proofs[0], &root));
    let other = [0x99u8; 32];
    assert!(!verify_proof(&env, &other, &proofs[0], &root));
    assert!(!verify_proof(&env, &single[0], &[other], &root));

    // A proof from one leaf does not verify another leaf in the same tree, and truncated or
    // extended proofs fail.
    let batch = leaves(5);
    let (root, proofs) = build_tree(&env, &batch).unwrap();
    assert!(!verify_proof(&env, &batch[1], &proofs[0], &root));
    let mut truncated = proofs[0].clone();
    truncated.pop();
    assert!(!verify_proof(&env, &batch[0], &truncated, &root));
    let mut extended = proofs[0].clone();
    extended.push([0x77u8; 32]);
    assert!(!verify_proof(&env, &batch[0], &extended, &root));
}
