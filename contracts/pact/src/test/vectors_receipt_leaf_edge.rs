//! Receipt leaf boundary tests (issue #173).
//!
//! Covers every terminal transition (`paid`, `settled`, `released`, `refunded`) with a present,
//! zeroed and absent `envelope_hash`, the 128-bit big-endian amount encoding above `i64::MAX`,
//! `ledger` at `0` and `u32::MAX`, and field-swap tamper detection.

use super::std;

use soroban_sdk::{Bytes, BytesN, Env};

use crate::hashing;

const PAID: u32 = 1;
const SETTLED: u32 = 2;
const RELEASED: u32 = 3;
const REFUNDED: u32 = 4;
const TRANSITIONS: [u32; 4] = [PAID, SETTLED, RELEASED, REFUNDED];

fn hex(bytes: &[u8]) -> std::string::String {
    use std::fmt::Write;
    let mut out = std::string::String::new();
    for b in bytes {
        write!(&mut out, "{b:02x}").unwrap();
    }
    out
}

fn b32(env: &Env, fill: u8) -> BytesN<32> {
    BytesN::from_array(env, &[fill; 32])
}

/// Independent byte assembly of the receipt leaf formula.
fn reference_leaf(
    env: &Env,
    pact_id: &BytesN<32>,
    transition: u32,
    to_seller: i128,
    to_buyer: i128,
    envelope: Option<[u8; 32]>,
    ledger: u32,
) -> [u8; 32] {
    let mut raw = Bytes::from_slice(env, b"pactwright-receipt-v1");
    raw.extend_from_array(&pact_id.to_array());
    raw.extend_from_array(&transition.to_be_bytes());
    raw.extend_from_array(&to_seller.to_be_bytes());
    raw.extend_from_array(&to_buyer.to_be_bytes());
    raw.extend_from_array(&envelope.unwrap_or([0u8; 32]));
    raw.extend_from_array(&ledger.to_be_bytes());
    env.crypto().sha256(&raw).to_array()
}

#[test]
fn all_transitions_with_present_and_zeroed_envelope() {
    let env = Env::default();
    let pact_id = b32(&env, 0x01);
    let present = Some(b32(&env, 0xaa));
    let zeroed = Some(b32(&env, 0x00));
    let (to_seller, to_buyer, ledger) = (7_500_000i128, 2_500_000i128, 600u32);

    let mut present_leaves = std::vec::Vec::new();
    let mut zeroed_leaves = std::vec::Vec::new();
    for transition in TRANSITIONS {
        let with_envelope = hashing::receipt_leaf(
            &env,
            &pact_id,
            transition,
            to_seller,
            to_buyer,
            present.clone(),
            ledger,
        )
        .to_array();
        let with_zero = hashing::receipt_leaf(
            &env,
            &pact_id,
            transition,
            to_seller,
            to_buyer,
            zeroed.clone(),
            ledger,
        )
        .to_array();
        let without = hashing::receipt_leaf(
            &env, &pact_id, transition, to_seller, to_buyer, None, ledger,
        )
        .to_array();

        assert_eq!(
            with_envelope,
            reference_leaf(
                &env,
                &pact_id,
                transition,
                to_seller,
                to_buyer,
                Some([0xaa; 32]),
                ledger
            ),
            "present envelope, transition={transition}"
        );
        assert_eq!(
            with_zero, without,
            "zeroed and absent envelope must match, transition={transition}"
        );
        assert_eq!(
            with_zero,
            reference_leaf(&env, &pact_id, transition, to_seller, to_buyer, None, ledger),
            "zeroed envelope, transition={transition}"
        );
        assert_ne!(with_envelope, with_zero, "transition={transition}");
        present_leaves.push(with_envelope);
        zeroed_leaves.push(with_zero);
    }

    // Identical amounts and ledger still produce four distinct leaves, one per transition.
    for i in 0..TRANSITIONS.len() {
        for j in (i + 1)..TRANSITIONS.len() {
            assert_ne!(present_leaves[i], present_leaves[j], "present {i} vs {j}");
            assert_ne!(zeroed_leaves[i], zeroed_leaves[j], "zeroed {i} vs {j}");
        }
    }
}

#[test]
fn to_seller_above_i64_max_uses_128_bit_big_endian() {
    let env = Env::default();
    let pact_id = b32(&env, 0x01);
    let to_seller = i64::MAX as i128 + 1;
    assert_eq!(
        to_seller.to_be_bytes(),
        [0, 0, 0, 0, 0, 0, 0, 0, 0x80, 0, 0, 0, 0, 0, 0, 0]
    );
    let leaf = hashing::receipt_leaf(
        &env,
        &pact_id,
        SETTLED,
        to_seller,
        0,
        Some(b32(&env, 0x03)),
        600,
    )
    .to_array();
    assert_eq!(
        leaf,
        reference_leaf(&env, &pact_id, SETTLED, to_seller, 0, Some([0x03; 32]), 600)
    );
    let at_i64_max = hashing::receipt_leaf(
        &env,
        &pact_id,
        SETTLED,
        i64::MAX as i128,
        0,
        Some(b32(&env, 0x03)),
        600,
    )
    .to_array();
    assert_ne!(leaf, at_i64_max, "the 128-bit high half must be committed");

    // A value above 2^64 also encodes into the high 64 bits.
    let high = 1i128 << 100;
    let high_leaf =
        hashing::receipt_leaf(&env, &pact_id, SETTLED, high, 0, Some(b32(&env, 0x03)), 600)
            .to_array();
    assert_eq!(
        high_leaf,
        reference_leaf(&env, &pact_id, SETTLED, high, 0, Some([0x03; 32]), 600)
    );
    assert_ne!(high_leaf, leaf);
}

#[test]
fn ledger_zero_and_u32_max_are_distinct_and_big_endian() {
    let env = Env::default();
    let pact_id = b32(&env, 0x01);
    let leaf = |ledger: u32| {
        hashing::receipt_leaf(&env, &pact_id, PAID, 10_000_000, 0, None, ledger).to_array()
    };
    let zero = leaf(0);
    let one = leaf(1);
    let max = leaf(u32::MAX);
    assert_eq!(
        zero,
        reference_leaf(&env, &pact_id, PAID, 10_000_000, 0, None, 0)
    );
    assert_eq!(
        one,
        reference_leaf(&env, &pact_id, PAID, 10_000_000, 0, None, 1)
    );
    assert_eq!(
        max,
        reference_leaf(&env, &pact_id, PAID, 10_000_000, 0, None, u32::MAX)
    );
    assert_ne!(zero, one);
    assert_ne!(zero, max);
    assert_ne!(one, max);
}

#[test]
fn swapping_to_seller_and_to_buyer_changes_leaf() {
    let env = Env::default();
    let pact_id = b32(&env, 0x01);
    let forward = hashing::receipt_leaf(&env, &pact_id, SETTLED, 1_000, 2_000, None, 42).to_array();
    let swapped = hashing::receipt_leaf(&env, &pact_id, SETTLED, 2_000, 1_000, None, 42).to_array();
    assert_ne!(forward, swapped);
    assert_eq!(
        forward,
        reference_leaf(&env, &pact_id, SETTLED, 1_000, 2_000, None, 42)
    );
    assert_eq!(
        swapped,
        reference_leaf(&env, &pact_id, SETTLED, 2_000, 1_000, None, 42)
    );
}

#[test]
fn tampered_fields_and_unknown_transitions_do_not_collide() {
    let env = Env::default();
    let pact_id = b32(&env, 0x01);
    let base = hashing::receipt_leaf(&env, &pact_id, PAID, 10_000_000, 0, None, 500).to_array();
    let tampered = [
        hashing::receipt_leaf(&env, &b32(&env, 0x02), PAID, 10_000_000, 0, None, 500).to_array(),
        hashing::receipt_leaf(&env, &pact_id, SETTLED, 10_000_000, 0, None, 500).to_array(),
        hashing::receipt_leaf(&env, &pact_id, PAID, 10_000_001, 0, None, 500).to_array(),
        hashing::receipt_leaf(&env, &pact_id, PAID, 10_000_000, 1, None, 500).to_array(),
        hashing::receipt_leaf(
            &env,
            &pact_id,
            PAID,
            10_000_000,
            0,
            Some(b32(&env, 0x01)),
            500,
        )
        .to_array(),
        hashing::receipt_leaf(&env, &pact_id, PAID, 10_000_000, 0, None, 501).to_array(),
    ];
    for (i, leaf) in tampered.iter().enumerate() {
        assert_ne!(base, *leaf, "tampered field {i}");
        assert_eq!(hex(leaf).len(), 64);
    }

    // Receipt hashes are domain-separated from usage and verdict messages.
    let under_usage_domain = {
        let mut raw = Bytes::from_slice(&env, hashing::USAGE_DOMAIN);
        raw.extend_from_array(&pact_id.to_array());
        raw.extend_from_array(&PAID.to_be_bytes());
        raw.extend_from_array(&10_000_000i128.to_be_bytes());
        raw.extend_from_array(&0i128.to_be_bytes());
        raw.extend_from_array(&[0u8; 32]);
        raw.extend_from_array(&500u32.to_be_bytes());
        env.crypto().sha256(&raw).to_array()
    };
    assert_ne!(base, under_usage_domain);

    // Unknown transition codes hash but never equal any of the four valid transitions.
    let valid: std::vec::Vec<[u8; 32]> = TRANSITIONS
        .iter()
        .map(|t| hashing::receipt_leaf(&env, &pact_id, *t, 10_000_000, 0, None, 500).to_array())
        .collect();
    for unknown in [0u32, 5u32] {
        let leaf =
            hashing::receipt_leaf(&env, &pact_id, unknown, 10_000_000, 0, None, 500).to_array();
        for known in &valid {
            assert_ne!(leaf, *known, "unknown transition {unknown}");
        }
    }
}
