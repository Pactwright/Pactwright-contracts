//! Bolero property tests for sorted-pair SHA-256 Merkle proof verification and tamper
//! rejection (ROADMAP C-104, #192).
//!
//! Generates 1..=64 random 32-byte leaves, builds the sorted-pair SHA-256 tree (promoting an odd
//! node, matching `vendor/wasm/receipt_anchor.wasm` v0.2.0), verifies every leaf, and proves that
//! flipping a random bit in the leaf, root, or any proof sibling—as well as structural proof
//! tampering—fails closed.

use super::std::{vec, vec::Vec};

use soroban_sdk::testutils::Address as _;
use soroban_sdk::{Address, Bytes, BytesN, Env, Vec as SVec};

mod receipt_anchor {
    soroban_sdk::contractimport!(file = "../../vendor/wasm/receipt_anchor.wasm");
}

const ITERATIONS: usize = 200;

fn hash_pair(env: &Env, a: &[u8; 32], b: &[u8; 32]) -> [u8; 32] {
    let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
    let mut data = Bytes::from_array(env, lo);
    data.extend_from_array(hi);
    env.crypto().sha256(&data).to_array()
}

/// Sorted-pair SHA-256 Merkle tree over `leaves` (`!leaves.is_empty()`), promoting any odd node.
fn build_tree(env: &Env, leaves: &[[u8; 32]]) -> ([u8; 32], Vec<Vec<[u8; 32]>>) {
    assert!(!leaves.is_empty(), "merkle tree requires at least 1 leaf");
    let mut proofs: Vec<Vec<[u8; 32]>> = leaves.iter().map(|_| Vec::new()).collect();
    let mut nodes: Vec<[u8; 32]> = leaves.to_vec();
    let mut covers: Vec<Vec<usize>> = (0..nodes.len()).map(|i| vec![i]).collect();

    while nodes.len() > 1 {
        let mut next_nodes: Vec<[u8; 32]> = Vec::new();
        let mut next_covers: Vec<Vec<usize>> = Vec::new();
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

    (nodes[0], proofs)
}

fn verify_proof(env: &Env, leaf: &[u8; 32], proof: &[[u8; 32]], root: &[u8; 32]) -> bool {
    let mut current = *leaf;
    for sibling in proof {
        current = hash_pair(env, &current, sibling);
    }
    current == *root
}

fn to_soroban_proof(env: &Env, proof: &[[u8; 32]]) -> SVec<BytesN<32>> {
    let mut out = SVec::new(env);
    for node in proof {
        out.push_back(BytesN::from_array(env, node));
    }
    out
}

/// Derives `count` deterministic 32-byte leaves from a seed via SHA-256 so Bolero's input space
/// covers 1..=64 leaves with arbitrary bit patterns without shrinking to tiny vectors.
fn derive_leaves(env: &Env, seed: &[u8; 32], count: usize) -> Vec<[u8; 32]> {
    (0..count)
        .map(|i| {
            let mut preimage = Bytes::from_array(env, seed);
            preimage.extend_from_array(&(i as u32).to_be_bytes());
            env.crypto().sha256(&preimage).to_array()
        })
        .collect()
}

fn flip_bit(bytes: &mut [u8; 32], bit_pos: u8) {
    let idx = (bit_pos as usize) % 256;
    bytes[idx / 8] ^= 1u8 << (idx % 8);
}

/// Fuzzes 1..=64 random 32-byte leaves, verifies every leaf against the computed root, and
/// asserts that flipping a random bit in the leaf, root, or a proof sibling fails closed.
#[test]
fn fuzz_merkle_sorted_pair_verify_and_tamper_rejection() {
    bolero::check!()
        .with_type::<([u8; 32], u8, u8, u8, u8, u8)>()
        .with_iterations(ITERATIONS)
        .for_each(
            |&(seed, count_raw, target_raw, leaf_bit, root_bit, sib_bit)| {
                let env = Env::default();
                let count = 1 + (count_raw as usize % 64);
                let leaves = derive_leaves(&env, &seed, count);
                let (root, proofs) = build_tree(&env, &leaves);

                // Every leaf in 1..=64 must verify.
                for (leaf, proof) in leaves.iter().zip(proofs.iter()) {
                    assert!(
                        verify_proof(&env, leaf, proof, &root),
                        "valid leaf failed verification in {count}-leaf tree"
                    );
                }

                let target_idx = (target_raw as usize) % count;
                let target_leaf = leaves[target_idx];
                let target_proof = &proofs[target_idx];

                // 1. Flip a random bit in the leaf -> must fail.
                let mut bad_leaf = target_leaf;
                flip_bit(&mut bad_leaf, leaf_bit);
                assert!(
                    !verify_proof(&env, &bad_leaf, target_proof, &root),
                    "tampered leaf verified in {count}-leaf tree"
                );

                // 2. Flip a random bit in the root -> must fail.
                let mut bad_root = root;
                flip_bit(&mut bad_root, root_bit);
                assert!(
                    !verify_proof(&env, &target_leaf, target_proof, &bad_root),
                    "tampered root verified in {count}-leaf tree"
                );

                // 3. Flip a random bit in a proof sibling (or add a spurious sibling for 1-leaf) -> must fail.
                if !target_proof.is_empty() {
                    let sib_idx = (sib_bit as usize) % target_proof.len();
                    let mut bad_proof = target_proof.clone();
                    flip_bit(&mut bad_proof[sib_idx], sib_bit);
                    assert!(
                        !verify_proof(&env, &target_leaf, &bad_proof, &root),
                        "tampered proof sibling verified in {count}-leaf tree"
                    );

                    // Truncated proof -> must fail.
                    let truncated = &target_proof[..target_proof.len() - 1];
                    assert!(
                        !verify_proof(&env, &target_leaf, truncated, &root),
                        "truncated proof verified in {count}-leaf tree"
                    );
                } else {
                    // 1-leaf tree: empty proof is required; any sibling must fail.
                    assert!(!verify_proof(&env, &target_leaf, &[[0u8; 32]], &root));
                }

                // 4. Extra sibling appended -> must fail.
                let mut extended_proof = target_proof.clone();
                extended_proof.push(seed);
                assert!(
                    !verify_proof(&env, &target_leaf, &extended_proof, &root),
                    "extended proof verified in {count}-leaf tree"
                );
            },
        );
}

/// Deterministic edge cases cross-checked against the vendored `ReceiptAnchor` contract:
/// 1-leaf tree, 2-leaf tree with identical leaf values, and non-power-of-two trees (3, 7, 63, 64).
#[test]
fn fuzz_merkle_edge_cases_and_receipt_anchor_parity() {
    let env = Env::default();
    env.mock_all_auths();
    let merchant = Address::generate(&env);
    let anchor_id = env.register(receipt_anchor::WASM, ());
    let anchor = receipt_anchor::Client::new(&env, &anchor_id);
    anchor.initialize(&merchant);

    // 1. 1-leaf tree: root == leaf, empty proof verifies, bit-flip and non-empty proof fail.
    {
        let leaf = [0x42u8; 32];
        let (root, proofs) = build_tree(&env, &[leaf]);
        assert_eq!(root, leaf);
        assert!(proofs[0].is_empty());

        let batch_id = anchor.anchor_batch(&BytesN::from_array(&env, &root), &1, &0, &1);
        assert!(anchor.verify_receipt(
            &batch_id,
            &BytesN::from_array(&env, &leaf),
            &to_soroban_proof(&env, &proofs[0]),
        ));

        let mut flipped = leaf;
        flip_bit(&mut flipped, 7);
        assert!(!anchor.verify_receipt(
            &batch_id,
            &BytesN::from_array(&env, &flipped),
            &to_soroban_proof(&env, &proofs[0]),
        ));
        assert!(!anchor.verify_receipt(
            &batch_id,
            &BytesN::from_array(&env, &leaf),
            &to_soroban_proof(&env, &[[0u8; 32]]),
        ));
    }

    // 2. 2-leaf tree with identical leaf values: both verify, bit-flipped leaf or sibling fails.
    {
        let dup = [0xabu8; 32];
        let leaves = [dup, dup];
        let (root, proofs) = build_tree(&env, &leaves);
        assert_eq!(proofs[0], vec![dup]);
        assert_eq!(proofs[1], vec![dup]);

        let batch_id = anchor.anchor_batch(&BytesN::from_array(&env, &root), &2, &1, &2);
        for (leaf, proof) in leaves.iter().zip(proofs.iter()) {
            assert!(anchor.verify_receipt(
                &batch_id,
                &BytesN::from_array(&env, leaf),
                &to_soroban_proof(&env, proof),
            ));
        }

        let mut bad_leaf = dup;
        flip_bit(&mut bad_leaf, 0);
        assert!(!anchor.verify_receipt(
            &batch_id,
            &BytesN::from_array(&env, &bad_leaf),
            &to_soroban_proof(&env, &proofs[0]),
        ));

        let mut bad_sib = proofs[0][0];
        flip_bit(&mut bad_sib, 255);
        assert!(!anchor.verify_receipt(
            &batch_id,
            &BytesN::from_array(&env, &dup),
            &to_soroban_proof(&env, &[bad_sib]),
        ));
        assert!(!anchor.verify_receipt(
            &batch_id,
            &BytesN::from_array(&env, &dup),
            &to_soroban_proof(&env, &[]),
        ));
    }

    // 3. Unusual tree sizes (3, 7, 63, 64): every leaf verifies in `ReceiptAnchor`, and a bit flip fails.
    for count in [3usize, 7, 63, 64] {
        let leaves = derive_leaves(&env, &[count as u8; 32], count);
        let (root, proofs) = build_tree(&env, &leaves);
        let batch_id =
            anchor.anchor_batch(&BytesN::from_array(&env, &root), &(count as u32), &0, &1);

        for (i, (leaf, proof)) in leaves.iter().zip(proofs.iter()).enumerate() {
            assert!(
                anchor.verify_receipt(
                    &batch_id,
                    &BytesN::from_array(&env, leaf),
                    &to_soroban_proof(&env, proof),
                ),
                "ReceiptAnchor rejected valid leaf {i} in {count}-leaf tree"
            );
        }

        let mut bad_leaf = leaves[count / 2];
        flip_bit(&mut bad_leaf, 13);
        assert!(!anchor.verify_receipt(
            &batch_id,
            &BytesN::from_array(&env, &bad_leaf),
            &to_soroban_proof(&env, &proofs[count / 2]),
        ));
    }
}
