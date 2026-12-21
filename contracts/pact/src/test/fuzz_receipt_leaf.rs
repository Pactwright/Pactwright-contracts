//! Bolero fuzzer for `hashing::receipt_leaf` (ROADMAP C-57, #199).
//!
//! Every field of the leaf preimage — `pact_id`, `transition`, `to_seller`, `to_buyer`,
//! `envelope_hash` and `ledger` — must affect the 32-byte SHA-256 digest, so no two distinct
//! settlement records can share a leaf. The fuzzer builds a random leaf, then mutates one field
//! at a time and asserts the digest changes. It also replays the decimal seeds in
//! `fuzz/corpus/fuzz_receipt_leaf/`.

use soroban_sdk::{BytesN, Env};

use super::fuzz::seed_lines;
use super::*;
use crate::hashing;

const ITERATIONS: usize = 200;
const TRANSITIONS: [u32; 4] = [1, 2, 3, 4]; // paid, settled, released, refunded

fn fill(env: &Env, byte: u8) -> BytesN<32> {
    BytesN::from_array(env, &[byte; 32])
}

/// `envelope_selector == 0` encodes `None`; any other value encodes `Some([selector; 32])`.
fn envelope(env: &Env, selector: u8) -> Option<BytesN<32>> {
    if selector == 0 {
        None
    } else {
        Some(fill(env, selector))
    }
}

fn leaf(
    env: &Env,
    pact_id: &BytesN<32>,
    transition: u32,
    to_seller: i128,
    to_buyer: i128,
    envelope_hash: Option<BytesN<32>>,
    ledger: u32,
) -> [u8; 32] {
    hashing::receipt_leaf(
        env,
        pact_id,
        transition,
        to_seller,
        to_buyer,
        envelope_hash,
        ledger,
    )
    .to_array()
}

fn check_leaf(
    pact_fill: u8,
    transition_raw: u32,
    to_seller: i128,
    to_buyer: i128,
    envelope_selector: u8,
    ledger: u32,
) {
    let env = Env::default();
    let env = &env;
    let pact_id = fill(env, pact_fill);
    let transition = TRANSITIONS[(transition_raw % 4) as usize];
    let env_hash = envelope(env, envelope_selector);
    let base = leaf(
        env,
        &pact_id,
        transition,
        to_seller,
        to_buyer,
        env_hash.clone(),
        ledger,
    );

    // Determinism: the same tuple always gives the same leaf.
    assert_eq!(
        base,
        leaf(
            env,
            &pact_id,
            transition,
            to_seller,
            to_buyer,
            env_hash.clone(),
            ledger,
        )
    );

    // pact_id: any byte change changes the leaf.
    let mut changed_pact = pact_id.to_array();
    changed_pact[(transition_raw as usize) % 32] ^= 0x01;
    let changed_pact = BytesN::from_array(env, &changed_pact);
    assert_ne!(
        base,
        leaf(
            env,
            &changed_pact,
            transition,
            to_seller,
            to_buyer,
            env_hash.clone(),
            ledger,
        )
    );

    // transition: the other three valid transitions differ, and the invalid codes 0 and 5
    // are domain-separated from every valid one (fail closed).
    let mut valid_leaves = std::vec::Vec::new();
    for candidate in TRANSITIONS {
        let candidate_leaf = leaf(
            env,
            &pact_id,
            candidate,
            to_seller,
            to_buyer,
            env_hash.clone(),
            ledger,
        );
        if candidate != transition {
            assert_ne!(base, candidate_leaf, "transition {candidate} collided");
        }
        assert!(
            !valid_leaves.contains(&candidate_leaf),
            "two valid transitions share a leaf"
        );
        valid_leaves.push(candidate_leaf);
    }
    for invalid in [0u32, 5u32] {
        let invalid_leaf = leaf(
            env,
            &pact_id,
            invalid,
            to_seller,
            to_buyer,
            env_hash.clone(),
            ledger,
        );
        assert_ne!(base, invalid_leaf, "invalid transition {invalid} collided");
        for valid_leaf in &valid_leaves {
            assert_ne!(
                *valid_leaf, invalid_leaf,
                "invalid transition {invalid} matched a valid leaf"
            );
        }
    }

    // to_seller / to_buyer: one stroop (+1 or -1 at the i128 edge) changes the leaf.
    let seller_step = if to_seller == i128::MAX {
        to_seller - 1
    } else {
        to_seller + 1
    };
    assert_ne!(
        base,
        leaf(
            env,
            &pact_id,
            transition,
            seller_step,
            to_buyer,
            env_hash.clone(),
            ledger,
        ),
        "to_seller +1 collided"
    );
    let buyer_step = if to_buyer == i128::MAX {
        to_buyer - 1
    } else {
        to_buyer + 1
    };
    assert_ne!(
        base,
        leaf(
            env,
            &pact_id,
            transition,
            to_seller,
            buyer_step,
            env_hash.clone(),
            ledger,
        ),
        "to_buyer +1 collided"
    );

    // envelope_hash: flipping a present non-zero envelope or adding one changes the leaf.
    match &env_hash {
        Some(current) => {
            if current.to_array() == [0u8; 32] {
                // The protocol encodes `None` as 32 zero bytes, so these two forms are equal.
                assert_eq!(
                    base,
                    leaf(
                        env,
                        &pact_id,
                        transition,
                        to_seller,
                        to_buyer,
                        None,
                        ledger,
                    )
                );
                assert_ne!(
                    base,
                    leaf(
                        env,
                        &pact_id,
                        transition,
                        to_seller,
                        to_buyer,
                        Some(fill(env, 1)),
                        ledger,
                    )
                );
            } else {
                assert_ne!(
                    base,
                    leaf(
                        env,
                        &pact_id,
                        transition,
                        to_seller,
                        to_buyer,
                        None,
                        ledger,
                    ),
                    "dropping the envelope collided"
                );
                let mut flipped = current.to_array();
                flipped[(ledger as usize) % 32] ^= 0x01;
                let flipped = BytesN::from_array(env, &flipped);
                assert_ne!(
                    base,
                    leaf(
                        env,
                        &pact_id,
                        transition,
                        to_seller,
                        to_buyer,
                        Some(flipped),
                        ledger,
                    ),
                    "changing the envelope collided"
                );
            }
        }
        None => {
            assert_ne!(
                base,
                leaf(
                    env,
                    &pact_id,
                    transition,
                    to_seller,
                    to_buyer,
                    Some(fill(env, 1)),
                    ledger,
                ),
                "adding an envelope collided"
            );
            assert_eq!(
                base,
                leaf(
                    env,
                    &pact_id,
                    transition,
                    to_seller,
                    to_buyer,
                    Some(fill(env, 0)),
                    ledger,
                ),
                "None and 32 zero bytes must encode the same leaf"
            );
        }
    }

    // ledger: +1 (or -1 at u32::MAX) changes the leaf.
    let ledger_step = if ledger == u32::MAX { ledger - 1 } else { ledger + 1 };
    assert_ne!(
        base,
        leaf(
            env,
            &pact_id,
            transition,
            to_seller,
            to_buyer,
            env_hash.clone(),
            ledger_step,
        ),
        "ledger +1 collided"
    );
}

#[test]
fn fuzz_receipt_leaf_changes_on_every_field_mutation() {
    // Committed boundary and regression seeds.
    for seed in seed_lines("fuzz_receipt_leaf", 6) {
        check_leaf(
            seed[0] as u8,
            seed[1] as u32,
            seed[2],
            seed[3],
            seed[4] as u8,
            seed[5] as u32,
        );
    }

    bolero::check!()
        .with_type::<(u8, u32, i128, i128, u8, u32)>()
        .with_iterations(ITERATIONS)
        .for_each(|&(pact_fill, transition_raw, to_seller, to_buyer, envelope_selector, ledger)| {
            check_leaf(
                pact_fill,
                transition_raw,
                to_seller,
                to_buyer,
                envelope_selector,
                ledger,
            );
        });
}

/// All four transition types produce different leaves for the same amounts and ledger.
#[test]
fn receipt_leaf_covers_all_four_transitions() {
    let env = Env::default();
    let pact_id = fill(&env, 0x11);
    let env_hash = Some(fill(&env, 0x03));
    let mut leaves = std::vec::Vec::new();
    for transition in TRANSITIONS {
        let leaf = hashing::receipt_leaf(
            &env,
            &pact_id,
            transition,
            7_500_000,
            2_500_000,
            env_hash.clone(),
            600,
        )
        .to_array();
        assert!(!leaves.contains(&leaf), "transition {transition} collided");
        leaves.push(leaf);
    }
    assert_eq!(leaves.len(), 4);
}

/// Negative inputs: unknown transition codes 0 and 5 and empty/zero fields still hash
/// deterministically but never match a valid transition leaf.
#[test]
fn receipt_leaf_invalid_transition_fails_closed() {
    let env = Env::default();
    let pact_id = fill(&env, 0);
    let valid: std::vec::Vec<[u8; 32]> = TRANSITIONS
        .iter()
        .map(|&t| {
            hashing::receipt_leaf(&env, &pact_id, t, 0, 0, None, 0).to_array()
        })
        .collect();
    for invalid in [0u32, 5u32, u32::MAX] {
        let first = hashing::receipt_leaf(&env, &pact_id, invalid, 0, 0, None, 0).to_array();
        let second = hashing::receipt_leaf(&env, &pact_id, invalid, 0, 0, None, 0).to_array();
        assert_eq!(first, second, "invalid transition must still be deterministic");
        assert!(
            !valid.contains(&first),
            "invalid transition {invalid} collided with a valid leaf"
        );
    }
}
