//! Maximum-batch Merkle test (ROADMAP C-57, issue #179).
//!
//! `ARCHITECTURE_ESSENTIALS` §10 caps `anchor_batch` at 1,000 leaves. This suite builds one
//! deterministic 1,000-leaf sorted-pair SHA-256 tree, checks inclusion proofs for the first,
//! middle and last leaves, and verifies those proofs against the vendored `receipt_anchor.wasm`.
//!
//! The odd level rule here is duplicate-last (an unpaired node is hashed with itself), so every
//! leaf has depth `ceil(log2(1000)) == 10`. The root and proofs are what the anchorer would pass
//! to `ReceiptAnchor::anchor_batch` / `verify_receipt`; the vendored WASM only re-folds the proof.

use soroban_sdk::testutils::Address as _;
use soroban_sdk::{Address, Bytes, BytesN, Env, Vec as SVec};

use super::std;
use std::{vec, vec::Vec};

mod receipt_anchor {
    soroban_sdk::contractimport!(file = "../../vendor/wasm/receipt_anchor.wasm");
}

const LEAF_COUNT: usize = 1_000;
const EXPECTED_DEPTH: usize = 10;
const SELECTED_LEAVES: [usize; 3] = [0, 499, 999];

fn hash_pair(env: &Env, a: &[u8; 32], b: &[u8; 32]) -> [u8; 32] {
    let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
    let mut data = Bytes::from_array(env, lo);
    data.extend_from_array(hi);
    env.crypto().sha256(&data).to_array()
}

/// Deterministic leaves: `sha256(index_u64_be)`.
fn leaves(env: &Env) -> Vec<[u8; 32]> {
    (0..LEAF_COUNT)
        .map(|i| {
            let mut input = [0u8; 8];
            input.copy_from_slice(&(i as u64).to_be_bytes());
            env.crypto()
                .sha256(&Bytes::from_array(env, &input))
                .to_array()
        })
        .collect()
}

/// Levels bottom-up: `levels[0]` is the leaves and `levels.last()` is the root.
fn build_tree(env: &Env, leaves: &[[u8; 32]]) -> Vec<Vec<[u8; 32]>> {
    let mut levels = vec![leaves.to_vec()];
    let mut nodes = leaves.to_vec();
    while nodes.len() > 1 {
        let mut next = Vec::with_capacity(nodes.len().div_ceil(2));
        let mut i = 0;
        while i < nodes.len() {
            let a = nodes[i];
            // Duplicate-last: an unpaired node is paired with itself, so every leaf gets a
            // sibling at every level and the proof depth is uniform.
            let b = if i + 1 < nodes.len() {
                nodes[i + 1]
            } else {
                nodes[i]
            };
            next.push(hash_pair(env, &a, &b));
            i += 2;
        }
        levels.push(next.clone());
        nodes = next;
    }
    levels
}

fn proof_for(levels: &[Vec<[u8; 32]>], leaf_index: usize) -> Vec<[u8; 32]> {
    let mut proof = Vec::new();
    let mut index = leaf_index;
    for level in &levels[..levels.len() - 1] {
        let sibling = if index.is_multiple_of(2) {
            if index + 1 < level.len() {
                level[index + 1]
            } else {
                level[index]
            }
        } else {
            level[index - 1]
        };
        proof.push(sibling);
        index /= 2;
    }
    proof
}

fn fold_proof(env: &Env, leaf: &[u8; 32], proof: &[[u8; 32]]) -> [u8; 32] {
    let mut current = *leaf;
    for sibling in proof {
        current = hash_pair(env, &current, sibling);
    }
    current
}

fn to_proof(env: &Env, proof: &[[u8; 32]]) -> SVec<BytesN<32>> {
    let mut out = SVec::new(env);
    for node in proof {
        out.push_back(BytesN::from_array(env, node));
    }
    out
}

fn anchor_root(env: &Env, root: &[u8; 32]) -> (receipt_anchor::Client<'static>, u64) {
    let anchorer = Address::generate(env);
    let id = env.register(receipt_anchor::WASM, ());
    let client = receipt_anchor::Client::new(env, &id);
    client.initialize(&anchorer);
    let batch_id =
        client.anchor_batch(&BytesN::from_array(env, root), &(LEAF_COUNT as u32), &0, &1);
    (client, batch_id)
}

#[test]
fn max_batch_merkle_root_verifies_first_middle_and_last_leaves() {
    let env = Env::default();
    env.mock_all_auths();
    let leaves = leaves(&env);
    let levels = build_tree(&env, &leaves);
    let root = levels.last().unwrap()[0];
    let (anchor, batch_id) = anchor_root(&env, &root);

    assert_eq!(anchor.get_batch(&batch_id).root.to_array(), root);
    assert_eq!(anchor.get_batch(&batch_id).count, LEAF_COUNT as u32);

    for index in SELECTED_LEAVES {
        let proof = proof_for(&levels, index);
        assert_eq!(
            fold_proof(&env, &leaves[index], &proof),
            root,
            "local fold failed for leaf {index}"
        );
        assert!(
            anchor.verify_receipt(
                &batch_id,
                &BytesN::from_array(&env, &leaves[index]),
                &to_proof(&env, &proof)
            ),
            "vendored ReceiptAnchor rejected leaf {index}"
        );
    }
}

#[test]
fn proof_depth_equals_ceil_log2_of_max_batch() {
    let env = Env::default();
    env.mock_all_auths();
    let leaves = leaves(&env);
    let levels = build_tree(&env, &leaves);

    assert_eq!(levels.len(), EXPECTED_DEPTH + 1);
    assert_eq!(levels.last().unwrap().len(), 1);
    for index in SELECTED_LEAVES {
        assert_eq!(
            proof_for(&levels, index).len(),
            EXPECTED_DEPTH,
            "leaf {index} proof depth"
        );
    }
}

#[test]
fn tampered_leaf_proof_swap_truncation_and_foreign_root_fail_verification() {
    let env = Env::default();
    env.mock_all_auths();
    let leaves = leaves(&env);
    let levels = build_tree(&env, &leaves);
    let root = levels.last().unwrap()[0];
    let (anchor, batch_id) = anchor_root(&env, &root);

    let proof_0 = proof_for(&levels, 0);
    let proof_998 = proof_for(&levels, 998);
    let proof_999 = proof_for(&levels, 999);

    // Positive control: the untampered leaf verifies.
    assert!(anchor.verify_receipt(
        &batch_id,
        &BytesN::from_array(&env, &leaves[0]),
        &to_proof(&env, &proof_0)
    ));

    // A tampered leaf fails.
    let mut tampered = leaves[0];
    tampered[0] ^= 0x01;
    assert!(!anchor.verify_receipt(
        &batch_id,
        &BytesN::from_array(&env, &tampered),
        &to_proof(&env, &proof_0)
    ));

    // Swapping leaf 999's proof with leaf 998's proof fails.
    assert_ne!(
        anchor.verify_receipt(
            &batch_id,
            &BytesN::from_array(&env, &leaves[999]),
            &to_proof(&env, &proof_999)
        ),
        anchor.verify_receipt(
            &batch_id,
            &BytesN::from_array(&env, &leaves[999]),
            &to_proof(&env, &proof_998)
        )
    );
    assert!(!anchor.verify_receipt(
        &batch_id,
        &BytesN::from_array(&env, &leaves[999]),
        &to_proof(&env, &proof_998)
    ));

    // A truncated proof fails closed.
    let short = &proof_999[..proof_999.len() - 1];
    assert!(!anchor.verify_receipt(
        &batch_id,
        &BytesN::from_array(&env, &leaves[999]),
        &to_proof(&env, short)
    ));

    // A valid leaf and proof against another anchored root fails.
    let mut other_leaves = leaves.clone();
    other_leaves[0][0] ^= 0xff;
    let other_root = build_tree(&env, &other_leaves).last().unwrap()[0];
    assert_ne!(other_root, root);
    let (other_anchor, other_batch) = anchor_root(&env, &other_root);
    assert!(!other_anchor.verify_receipt(
        &other_batch,
        &BytesN::from_array(&env, &leaves[0]),
        &to_proof(&env, &proof_0)
    ));
}
