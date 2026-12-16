//! Four real pacts reaching three different terminal transitions, anchored as one batch in the
//! vendored `ReceiptAnchor`, and verified back leaf by leaf (ROADMAP C-27, issue #138).
//!
//! This is the path Studio's anchorer takes: read the settled/released pact, compute the
//! `pactwright-receipt-v1` leaf, fold the leaves into a sorted-pair SHA-256 tree, anchor the root,
//! and prove a receipt against the on-chain batch. The leaf schema itself is pinned by
//! `vectors.rs`; what this suite pins is the composition — that four real terminal pacts yield four
//! provable leaves, and that the tree conventions the anchorer relies on (sorted pairs, promoting an
//! odd node) are the ones `vendor/wasm/receipt_anchor.wasm` v0.2.0 actually verifies.

use std::{vec, vec::Vec};

use soroban_sdk::testutils::Address as _;
use soroban_sdk::{BytesN, Env, Vec as SVec};

use super::*;
use crate::{hashing, Pact, PactState, Verdict};

mod receipt_anchor {
    soroban_sdk::contractimport!(file = "../../vendor/wasm/receipt_anchor.wasm");
}

/// Receipt transition codes (ARCHITECTURE §4.3): 1 Paid, 2 Settled, 3 Released, 4 Refunded.
const PAID: u32 = 1;
const SETTLED: u32 = 2;
const RELEASED: u32 = 3;
const REFUNDED: u32 = 4;

fn hash_pair(env: &Env, a: &[u8; 32], b: &[u8; 32]) -> [u8; 32] {
    let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
    let mut data = soroban_sdk::Bytes::from_array(env, lo);
    data.extend_from_array(hi);
    env.crypto().sha256(&data).to_array()
}

/// Sorted-pair SHA-256 tree over `leaves`, an odd node being promoted to the next level.
///
/// Returns the root and one bottom-up sibling path per leaf. Sorted-pair folding means a proof is
/// just a set of siblings, which is what `ReceiptAnchor::verify_receipt` re-folds; the promotion
/// step is the convention that makes an odd batch (3 leaves) have a root at all.
fn tree(env: &Env, leaves: &[[u8; 32]]) -> ([u8; 32], Vec<Vec<[u8; 32]>>) {
    let mut proofs: Vec<Vec<[u8; 32]>> = leaves.iter().map(|_| Vec::new()).collect();
    let mut nodes: Vec<[u8; 32]> = leaves.to_vec();
    // Which leaf indices sit under each node of the current level.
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

/// The transition code of a terminal pact.
fn transition_of(pact: &Pact) -> u32 {
    match pact.state {
        PactState::Settled => SETTLED,
        PactState::Released => RELEASED,
        state => panic!("pact is not terminal: {state:?}"),
    }
}

/// The receipt leaf of a terminal pact, exactly as the anchorer would compute it from the stored
/// record: amounts, the attestation envelope (absent for a metered close) and this ledger.
fn leaf_of(f: &Fixture, pact_id: &BytesN<32>) -> [u8; 32] {
    let pact = f.pact.get_pact(pact_id);
    hashing::receipt_leaf(
        &f.env,
        pact_id,
        transition_of(&pact),
        pact.paid_to_seller,
        pact.returned_to_buyer,
        pact.envelope_hash,
        f.now(),
    )
    .to_array()
}

/// A fresh `ReceiptAnchor` from the vendored WASM, initialized to `merchant`.
fn anchor(f: &Fixture) -> receipt_anchor::Client<'static> {
    let merchant = Address::generate(&f.env);
    let id = f.env.register(receipt_anchor::WASM, ());
    let client = receipt_anchor::Client::new(&f.env, &id);
    client.initialize(&merchant);
    client
}

/// One pact per terminal shape: full settle, partial settle, denied release, metered close.
/// Each ends on its own ledger so the four leaves differ in every committed field.
fn four_terminal_leaves(f: &Fixture) -> Vec<[u8; 32]> {
    let full = f.open(1);
    f.verdict(&full, Verdict::Allow, CAP);
    f.pact.settle(&full, &CAP);
    f.advance_to(START_LEDGER + 10);
    let full_leaf = leaf_of(f, &full);

    let partial = f.open(2);
    f.verdict(&partial, Verdict::Allow, CAP);
    f.pact.settle(&partial, &(CAP / 3));
    f.advance_to(START_LEDGER + 20);
    let partial_leaf = leaf_of(f, &partial);

    let denied = f.open(3);
    f.verdict(&denied, Verdict::Deny, 0);
    f.pact.release(&denied);
    f.advance_to(START_LEDGER + 30);
    let denied_leaf = leaf_of(f, &denied);

    let metered = f.pact.open(&f.metered_params(4));
    let units = (CAP / 4 / 1_000) as u32; // unit_price is 1_000 stroops (Fixture::metered_params)
    let signature = f.sign_usage(&metered, units);
    f.pact.close_meter(&metered, &units, &signature);
    f.advance_to(START_LEDGER + 40);
    let metered_leaf = leaf_of(f, &metered);

    vec![full_leaf, partial_leaf, denied_leaf, metered_leaf]
}

#[test]
fn four_mixed_terminal_leaves_anchor_and_verify() {
    let f = Fixture::new();
    let leaves = four_terminal_leaves(&f);
    let (root, proofs) = tree(&f.env, &leaves);

    let anchor = anchor(&f);
    let batch_id = anchor.anchor_batch(&BytesN::from_array(&f.env, &root), &4, &0, &1);

    for (leaf, proof) in leaves.iter().zip(proofs.iter()) {
        assert!(
            anchor.verify_receipt(
                &batch_id,
                &BytesN::from_array(&f.env, leaf),
                &to_proof(&f.env, proof)
            ),
            "leaf {leaf:?} does not verify under its own batch"
        );
    }

    // A 4-leaf tree is two levels deep, so a single-bit change anywhere fails closed.
    let forged = hash_pair(&f.env, &leaves[0], &leaves[1]);
    assert!(!anchor.verify_receipt(
        &batch_id,
        &BytesN::from_array(&f.env, &forged),
        &to_proof(&f.env, &proofs[3]),
    ));
}

#[test]
fn the_four_leaves_are_distinct_and_the_denied_and_metered_ones_differ_by_transition() {
    let f = Fixture::new();
    let leaves = four_terminal_leaves(&f);
    for i in 0..leaves.len() {
        for j in (i + 1)..leaves.len() {
            assert_ne!(leaves[i], leaves[j]);
        }
    }

    // The metered close returns the same amounts as the denied release would at the same ledger;
    // only the transition code and the envelope separate them, so both must be committed.
    let released = hashing::receipt_leaf(
        &f.env,
        &BytesN::from_array(&f.env, &[0x11; 32]),
        RELEASED,
        0,
        CAP,
        None,
        START_LEDGER + 40,
    );
    let settled = hashing::receipt_leaf(
        &f.env,
        &BytesN::from_array(&f.env, &[0x11; 32]),
        SETTLED,
        0,
        CAP,
        None,
        START_LEDGER + 40,
    );
    assert_ne!(released.to_array(), settled.to_array());
}

#[test]
fn anchored_batch_stores_the_root_count_and_period() {
    let f = Fixture::new();
    let leaves = four_terminal_leaves(&f);
    let (root, _) = tree(&f.env, &leaves);

    let anchor = anchor(&f);
    let batch_id = anchor.anchor_batch(&BytesN::from_array(&f.env, &root), &4, &1_010, &1_040);

    let batch = anchor.get_batch(&batch_id);
    assert_eq!(batch.root.to_array(), root);
    assert_eq!(batch.count, 4);
    assert_eq!(batch.period_start, 1_010);
    assert_eq!(batch.period_end, 1_040);
    assert_eq!(anchor.get_batch_count(), 1);
}

#[test]
fn a_leaf_with_a_tampered_amount_fails_verification() {
    let f = Fixture::new();
    let leaves = four_terminal_leaves(&f);
    let (root, proofs) = tree(&f.env, &leaves);
    let anchor = anchor(&f);
    let batch_id = anchor.anchor_batch(&BytesN::from_array(&f.env, &root), &4, &0, &1);

    // Re-derive the first leaf (a full settle) with one stroop more to the seller.
    let pact_id = hashing::pact_id(
        &f.env,
        &f.pact.address,
        &f.buyer,
        &f.seller,
        1,
        &f.condition_hash(1),
    );
    let pact = f.pact.get_pact(&pact_id);
    let tampered = hashing::receipt_leaf(
        &f.env,
        &pact_id,
        transition_of(&pact),
        pact.paid_to_seller + 1,
        pact.returned_to_buyer,
        pact.envelope_hash.clone(),
        START_LEDGER + 10,
    );

    assert_ne!(
        tampered.to_array(),
        leaves[0],
        "the tamper must change the leaf"
    );
    assert!(!anchor.verify_receipt(&batch_id, &tampered, &to_proof(&f.env, &proofs[0])));
    assert!(anchor.verify_receipt(
        &batch_id,
        &BytesN::from_array(&f.env, &leaves[0]),
        &to_proof(&f.env, &proofs[0])
    ));
}

#[test]
fn a_leaf_with_a_tampered_ledger_fails_verification() {
    let f = Fixture::new();
    let leaves = four_terminal_leaves(&f);
    let (root, proofs) = tree(&f.env, &leaves);
    let anchor = anchor(&f);
    let batch_id = anchor.anchor_batch(&BytesN::from_array(&f.env, &root), &4, &0, &1);

    let pact_id = hashing::pact_id(
        &f.env,
        &f.pact.address,
        &f.buyer,
        &f.seller,
        2,
        &f.condition_hash(1),
    );
    let pact = f.pact.get_pact(&pact_id);
    for ledger in [START_LEDGER + 19, START_LEDGER + 21] {
        let tampered = hashing::receipt_leaf(
            &f.env,
            &pact_id,
            transition_of(&pact),
            pact.paid_to_seller,
            pact.returned_to_buyer,
            pact.envelope_hash.clone(),
            ledger,
        );
        assert_ne!(tampered.to_array(), leaves[1]);
        assert!(!anchor.verify_receipt(&batch_id, &tampered, &to_proof(&f.env, &proofs[1])));
    }
}

#[test]
fn a_valid_leaf_fails_against_a_batch_with_another_root() {
    let f = Fixture::new();
    let leaves = four_terminal_leaves(&f);
    let (root, proofs) = tree(&f.env, &leaves);
    let anchor = anchor(&f);
    let batch_id = anchor.anchor_batch(&BytesN::from_array(&f.env, &root), &4, &0, &1);

    // A second merchant anchors a batch whose second leaf reports a different split.
    let mut other = leaves.clone();
    other[1] = hash_pair(&f.env, &leaves[1], &leaves[2]);
    let (other_root, _) = tree(&f.env, &other);
    assert_ne!(other_root, root);
    let other_batch = anchor.anchor_batch(&BytesN::from_array(&f.env, &other_root), &4, &2, &3);

    for (leaf, proof) in leaves.iter().zip(proofs.iter()) {
        let leaf = BytesN::from_array(&f.env, leaf);
        assert!(anchor.verify_receipt(&batch_id, &leaf, &to_proof(&f.env, proof)));
        assert!(!anchor.verify_receipt(&other_batch, &leaf, &to_proof(&f.env, proof)));
    }
}

#[test]
fn an_odd_batch_of_three_leaves_anchors_and_verifies() {
    let f = Fixture::new();
    let leaves = four_terminal_leaves(&f);
    let three = &leaves[..3];
    let (root, proofs) = tree(&f.env, three);
    let anchor = anchor(&f);
    let batch_id = anchor.anchor_batch(&BytesN::from_array(&f.env, &root), &3, &0, &1);

    // The third leaf has no sibling at the first level: it is promoted, so its path is one node
    // shorter than the paired leaves'.
    assert_eq!(proofs[0].len(), 2);
    assert_eq!(proofs[1].len(), 2);
    assert_eq!(proofs[2].len(), 1);

    for (leaf, proof) in three.iter().zip(proofs.iter()) {
        assert!(
            anchor.verify_receipt(
                &batch_id,
                &BytesN::from_array(&f.env, leaf),
                &to_proof(&f.env, proof)
            ),
            "promoted leaf {leaf:?} does not verify"
        );
    }

    // The fourth leaf is not in this batch, and neither is a proof spliced from the 4-leaf tree.
    let (four_root, four_proofs) = tree(&f.env, &leaves);
    assert_ne!(four_root, root);
    assert!(!anchor.verify_receipt(
        &batch_id,
        &BytesN::from_array(&f.env, &leaves[3]),
        &to_proof(&f.env, &four_proofs[3]),
    ));
    assert!(!anchor.verify_receipt(
        &batch_id,
        &BytesN::from_array(&f.env, &three[0]),
        &to_proof(&f.env, &four_proofs[0]),
    ));
}

#[test]
fn a_single_leaf_batch_verifies_with_an_empty_proof() {
    let f = Fixture::new();
    let leaves = four_terminal_leaves(&f);
    let (root, proofs) = tree(&f.env, &leaves[..1]);
    assert_eq!(root, leaves[0], "a one-leaf tree is the leaf itself");
    assert!(proofs[0].is_empty());

    let anchor = anchor(&f);
    let batch_id = anchor.anchor_batch(&BytesN::from_array(&f.env, &root), &1, &0, &1);
    assert!(anchor.verify_receipt(
        &batch_id,
        &BytesN::from_array(&f.env, &leaves[0]),
        &to_proof(&f.env, &proofs[0])
    ));

    // Another terminal receipt, treated as its own one-leaf tree, is not this batch's root.
    let (other_root, other_proofs) = tree(&f.env, &leaves[1..2]);
    assert_eq!(other_root, leaves[1]);
    assert!(!anchor.verify_receipt(
        &batch_id,
        &BytesN::from_array(&f.env, &leaves[1]),
        &to_proof(&f.env, &other_proofs[0])
    ));
}

/// The metered close has no verdict envelope, and `receipt_leaf` commits 32 zero bytes for it, so
/// its leaf is the all-zero-envelope leaf — there is no presence flag in the domain.
#[test]
fn the_metered_close_leaf_has_a_zero_envelope() {
    let f = Fixture::new();
    let leaves = four_terminal_leaves(&f);
    let metered_id = hashing::pact_id(
        &f.env,
        &f.pact.address,
        &f.buyer,
        &f.seller,
        4,
        &f.condition_hash(1),
    );
    let pact = f.pact.get_pact(&metered_id);
    assert_eq!(pact.state, PactState::Settled);
    assert_eq!(pact.envelope_hash, None);

    let zero = BytesN::from_array(&f.env, &[0u8; 32]);
    let as_zero = hashing::receipt_leaf(
        &f.env,
        &metered_id,
        SETTLED,
        pact.paid_to_seller,
        pact.returned_to_buyer,
        Some(zero.clone()),
        START_LEDGER + 40,
    );
    assert_eq!(as_zero.to_array(), leaves[3]);

    // Any non-zero envelope separates them: the anchorer can tell a metered close from a verdict
    // settle by this field alone.
    let nonzero = hashing::receipt_leaf(
        &f.env,
        &metered_id,
        SETTLED,
        pact.paid_to_seller,
        pact.returned_to_buyer,
        Some(BytesN::from_array(&f.env, &[0xee; 32])),
        START_LEDGER + 40,
    );
    assert_ne!(nonzero.to_array(), leaves[3]);
}

#[test]
fn leaves_from_a_different_pact_never_verify_and_the_transitions_are_bounded() {
    let f = Fixture::new();
    let leaves = four_terminal_leaves(&f);
    let (root, proofs) = tree(&f.env, &leaves);
    let anchor = anchor(&f);
    let batch_id = anchor.anchor_batch(&BytesN::from_array(&f.env, &root), &4, &0, &1);

    // Another deployment (another `pact_id`, H-02) produces a leaf outside this tree.
    let foreign = hashing::receipt_leaf(
        &f.env,
        &hashing::pact_id(
            &f.env,
            &f.second_deployment().address,
            &f.buyer,
            &f.seller,
            1,
            &f.condition_hash(1),
        ),
        SETTLED,
        CAP,
        0,
        Some(BytesN::from_array(&f.env, &[0xee; 32])),
        START_LEDGER + 10,
    );
    assert!(!anchor.verify_receipt(&batch_id, &foreign, &to_proof(&f.env, &proofs[0])));

    // The four codes the anchorer can emit are four different commitments.
    let base = [0x77u8; 32];
    let ids: Vec<[u8; 32]> = [PAID, SETTLED, RELEASED, REFUNDED]
        .iter()
        .map(|t| {
            hashing::receipt_leaf(
                &f.env,
                &BytesN::from_array(&f.env, &base),
                *t,
                CAP,
                0,
                None,
                START_LEDGER,
            )
            .to_array()
        })
        .collect();
    for (i, a) in ids.iter().enumerate() {
        for b in &ids[i + 1..] {
            assert_ne!(a, b, "transition codes collide");
        }
        assert!(!anchor.verify_receipt(
            &batch_id,
            &BytesN::from_array(&f.env, a),
            &to_proof(&f.env, &proofs[0])
        ));
    }
}
