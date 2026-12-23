//! Bolero property tests for the sorted-pair Merkle tree against the vendored `ReceiptAnchor`
//! WASM (ROADMAP C-100, issue #203).
//!
//! Each iteration builds a random tree of 1..32 leaves, anchors its root with the real
//! `ReceiptAnchor` contract from `vendor/wasm/receipt_anchor.wasm`, and checks that every leaf
//! verifies with its proof while random tampered leaves and proofs fail closed. The edge case
//! `period_start == period_end` (a single-ledger batch) is exercised inside the property and by a
//! dedicated test.

use std::{vec, vec::Vec};

use soroban_sdk::testutils::Address as _;
use soroban_sdk::{Address, BytesN, Env, Vec as SVec};

use super::*;

mod receipt_anchor {
    soroban_sdk::contractimport!(file = "../../vendor/wasm/receipt_anchor.wasm");
}

/// Kept small so the whole module stays well under the 5 s test budget.
const ITERATIONS: usize = 16;
const MAX_LEAVES: usize = 32;

fn hash_pair(env: &Env, a: &[u8; 32], b: &[u8; 32]) -> [u8; 32] {
    let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
    let mut data = soroban_sdk::Bytes::from_array(env, lo);
    data.extend_from_array(hi);
    env.crypto().sha256(&data).to_array()
}

/// Sorted-pair SHA-256 tree: an odd node is promoted unchanged to the next level.
fn tree(env: &Env, leaves: &[[u8; 32]]) -> ([u8; 32], Vec<Vec<[u8; 32]>>) {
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

fn to_proof(env: &Env, proof: &[[u8; 32]]) -> SVec<BytesN<32>> {
    let mut out = SVec::new(env);
    for node in proof {
        out.push_back(BytesN::from_array(env, node));
    }
    out
}

/// A fresh `ReceiptAnchor` from the vendored WASM.
fn anchor(f: &Fixture) -> receipt_anchor::Client<'static> {
    let merchant = Address::generate(&f.env);
    let id = f.env.register(receipt_anchor::WASM, ());
    let client = receipt_anchor::Client::new(&f.env, &id);
    client.initialize(&merchant);
    client
}

/// Deterministic, distinct leaf material derived from a random seed, an index and a tag.
fn make_leaves(env: &Env, seed: &[u8; 32], count: usize, tag: u8) -> Vec<[u8; 32]> {
    (0..count)
        .map(|i| {
            let mut input = [0u8; 37];
            input[..32].copy_from_slice(seed);
            input[32..36].copy_from_slice(&(i as u32).to_be_bytes());
            input[36] = tag;
            let bytes = soroban_sdk::Bytes::from_array(env, &input);
            env.crypto().sha256(&bytes).to_array()
        })
        .collect()
}

/// Random leaf counts and periods: the root from our tree builder is anchored on the deployed
/// WASM, every leaf proves against it, and random leaf/proof tampering fails closed.
#[test]
fn fuzz_anchor_wasm_roots_proofs_and_tampering() {
    bolero::check!()
        .with_type::<(u8, [u8; 32], u64, u32, u8, u8, u8, u8)>()
        .with_iterations(ITERATIONS)
        .for_each(
            |&(count_raw, seed, period_raw, span_raw, index_raw, byte_raw, bit_raw, tag)| {
                let f = Fixture::new();
                let count = 1 + (count_raw as usize % MAX_LEAVES);
                let leaves = make_leaves(&f.env, &seed, count, tag);
                let (root, proofs) = tree(&f.env, &leaves);

                let period_start = period_raw % 10_000;
                let period_end = if span_raw % 5 == 0 {
                    period_start
                } else {
                    period_start.saturating_add(1 + u64::from(span_raw % 1_000))
                };

                let anchor = anchor(&f);
                let batch_id = anchor.anchor_batch(
                    &BytesN::from_array(&f.env, &root),
                    &(count as u32),
                    &period_start,
                    &period_end,
                );

                let batch = anchor.get_batch(&batch_id);
                assert_eq!(batch.root.to_array(), root);
                assert_eq!(batch.count, count as u32);
                assert_eq!(batch.period_start, period_start);
                assert_eq!(batch.period_end, period_end);

                for (i, (leaf, proof)) in leaves.iter().zip(proofs.iter()).enumerate() {
                    assert!(
                        anchor.verify_receipt(
                            &batch_id,
                            &BytesN::from_array(&f.env, leaf),
                            &to_proof(&f.env, proof),
                        ),
                        "leaf {i} of {count} does not verify"
                    );
                }

                let chosen = index_raw as usize % count;

                // A single-bit change in the chosen leaf must fail.
                let mut tampered_leaf = leaves[chosen];
                tampered_leaf[byte_raw as usize % 32] ^= 1 << (bit_raw % 8);
                assert_ne!(tampered_leaf, leaves[chosen]);
                assert!(!anchor.verify_receipt(
                    &batch_id,
                    &BytesN::from_array(&f.env, &tampered_leaf),
                    &to_proof(&f.env, &proofs[chosen]),
                ));

                // A tampered sibling in the chosen proof must fail.
                let mut tampered_proof = proofs[chosen].clone();
                let proof_len = tampered_proof.len();
                if proof_len > 0 {
                    let slot = byte_raw as usize % proof_len;
                    tampered_proof[slot][byte_raw as usize % 32] ^= 1 << (bit_raw % 8);
                    assert!(!anchor.verify_receipt(
                        &batch_id,
                        &BytesN::from_array(&f.env, &leaves[chosen]),
                        &to_proof(&f.env, &tampered_proof),
                    ));
                }

                // Another leaf's proof must fail for this leaf (tree has > 1 leaf).
                if count > 1 {
                    let other = (chosen + 1) % count;
                    assert!(!anchor.verify_receipt(
                        &batch_id,
                        &BytesN::from_array(&f.env, &leaves[chosen]),
                        &to_proof(&f.env, &proofs[other]),
                    ));
                }

                // A leaf from another tree must fail.
                let foreign = make_leaves(&f.env, &seed, 1, tag ^ 0xff)[0];
                if !leaves.contains(&foreign) {
                    assert!(!anchor.verify_receipt(
                        &batch_id,
                        &BytesN::from_array(&f.env, &foreign),
                        &to_proof(&f.env, &proofs[chosen]),
                    ));
                }
            },
        );
}

/// Edge case: `period_start == period_end` (a single-ledger batch) anchors and verifies, and a
/// tampered leaf still fails.
#[test]
fn fuzz_anchor_wasm_single_ledger_period_batch() {
    let f = Fixture::new();
    for count in 1..=MAX_LEAVES {
        let seed = [count as u8; 32];
        let leaves = make_leaves(&f.env, &seed, count, 1);
        let (root, proofs) = tree(&f.env, &leaves);
        let anchor = anchor(&f);
        let ledger = 7_777u64;
        let batch_id = anchor.anchor_batch(
            &BytesN::from_array(&f.env, &root),
            &(count as u32),
            &ledger,
            &ledger,
        );
        let batch = anchor.get_batch(&batch_id);
        assert_eq!(batch.period_start, ledger);
        assert_eq!(batch.period_end, ledger);

        let last = count - 1;
        assert!(anchor.verify_receipt(
            &batch_id,
            &BytesN::from_array(&f.env, &leaves[last]),
            &to_proof(&f.env, &proofs[last]),
        ));

        let mut tampered = leaves[last];
        tampered[0] ^= 0x01;
        assert!(!anchor.verify_receipt(
            &batch_id,
            &BytesN::from_array(&f.env, &tampered),
            &to_proof(&f.env, &proofs[last]),
        ));
    }
}

/// Negative cases: truncated, extended, replaced and foreign proofs, and leaves from a different
/// root, all fail closed on the WASM verifier.
#[test]
fn fuzz_anchor_wasm_invalid_proofs_fail_closed() {
    let f = Fixture::new();
    let leaves = make_leaves(&f.env, &[0x42; 32], 7, 3);
    let (root, proofs) = tree(&f.env, &leaves);
    let other_leaves = make_leaves(&f.env, &[0x99; 32], 7, 4);
    let (other_root, other_proofs) = tree(&f.env, &other_leaves);

    let anchor = anchor(&f);
    let batch_id = anchor.anchor_batch(&BytesN::from_array(&f.env, &root), &7, &0, &0);
    let other_batch = anchor.anchor_batch(&BytesN::from_array(&f.env, &other_root), &7, &0, &0);

    let leaf = BytesN::from_array(&f.env, &leaves[3]);
    assert!(anchor.verify_receipt(&batch_id, &leaf, &to_proof(&f.env, &proofs[3])));

    // Truncated proof (drop the last sibling).
    let mut truncated = proofs[3].clone();
    truncated.pop();
    assert!(!anchor.verify_receipt(&batch_id, &leaf, &to_proof(&f.env, &truncated)));

    // Extended proof (append a zero sibling).
    let mut extended = proofs[3].clone();
    extended.push([0u8; 32]);
    assert!(!anchor.verify_receipt(&batch_id, &leaf, &to_proof(&f.env, &extended)));

    // Proof with a zeroed sibling.
    let mut zeroed = proofs[3].clone();
    zeroed[0] = [0u8; 32];
    assert!(!anchor.verify_receipt(&batch_id, &leaf, &to_proof(&f.env, &zeroed)));

    // Valid leaf and proof against another batch fail.
    assert!(!anchor.verify_receipt(&other_batch, &leaf, &to_proof(&f.env, &proofs[3])));

    // A leaf from the other tree with its own proof fails against this batch.
    assert!(!anchor.verify_receipt(
        &batch_id,
        &BytesN::from_array(&f.env, &other_leaves[3]),
        &to_proof(&f.env, &other_proofs[3]),
    ));

    // A one-leaf batch accepts only its exact leaf with an empty proof.
    let single = &leaves[..1];
    let (single_root, single_proofs) = tree(&f.env, single);
    let single_batch = anchor.anchor_batch(&BytesN::from_array(&f.env, &single_root), &1, &5, &5);
    assert!(anchor.verify_receipt(
        &single_batch,
        &BytesN::from_array(&f.env, &single[0]),
        &to_proof(&f.env, &single_proofs[0]),
    ));
    assert!(!anchor.verify_receipt(
        &single_batch,
        &BytesN::from_array(&f.env, &single[0]),
        &to_proof(&f.env, &proofs[0]),
    ));
}
