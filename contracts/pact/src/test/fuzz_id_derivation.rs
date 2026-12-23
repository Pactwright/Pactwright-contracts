//! Bolero property tests for `nonce_from_key` and `pact_id` (ROADMAP C-50): both are total over
//! arbitrary input, deterministic, and give distinct outputs for distinct inputs.
//!
//! `hashing.rs` is only read here, never changed.

use std::vec::Vec;

use soroban_sdk::{testutils::Address as _, Address, Bytes, BytesN};

use super::*;
use crate::{hashing, Error};

const ITERATIONS: usize = 200;
/// Idempotency keys are fuzzed from empty up to this many bytes.
const MAX_KEY_LEN: usize = 512;

fn key(env: &Env, bytes: &[u8]) -> Bytes {
    Bytes::from_slice(env, bytes)
}

fn clipped(mut bytes: Vec<u8>) -> Vec<u8> {
    bytes.truncate(MAX_KEY_LEN);
    bytes
}

/// `nonce_from_key` never panics, is a pure function of the key, and two different keys give
/// two different nonces (the nonce is 8 bytes of a SHA-256, so a collision here is a bug in
/// the derivation, not bad luck, at this sample size).
#[test]
fn fuzz_nonce_is_deterministic_and_distinct() {
    bolero::check!()
        .with_type::<(Vec<u8>, Vec<u8>)>()
        .with_iterations(ITERATIONS)
        .for_each(|(a, b)| {
            let env = Env::default();
            let (a, b) = (clipped(a.clone()), clipped(b.clone()));

            let first = hashing::nonce_from_key(&env, &key(&env, &a));
            assert_eq!(first, hashing::nonce_from_key(&env, &key(&env, &a)));

            if a != b {
                assert_ne!(first, hashing::nonce_from_key(&env, &key(&env, &b)));
            }
        });
}

/// Keys that differ only by a prefix or an embedded NUL byte must not be confused.
#[test]
fn nonce_separates_prefix_and_nul_delimited_keys() {
    let env = Env::default();
    let pairs: [(&[u8], &[u8]); 8] = [
        (b"abc", b"abcd"),
        (b"abcd", b"abc"),
        (b"a\0b", b"ab"),
        (b"a\0b", b"a\0\0b"),
        (b"", b"\0"),
        (b"\0", b"\0\0"),
        (b"a\0", b"a"),
        (b"\0a", b"a"),
    ];
    for (a, b) in pairs {
        assert_ne!(
            hashing::nonce_from_key(&env, &key(&env, a)),
            hashing::nonce_from_key(&env, &key(&env, b)),
            "{a:?} and {b:?} must derive different nonces"
        );
    }
    // The empty key is a valid input with a stable nonce.
    assert_eq!(
        hashing::nonce_from_key(&env, &key(&env, b"")),
        hashing::nonce_from_key(&env, &key(&env, b""))
    );
}

/// A key's length is not truncated: every length from 0 to the bound derives its own nonce.
#[test]
fn nonce_distinguishes_every_key_length() {
    let env = Env::default();
    let mut seen = std::collections::BTreeSet::new();
    for len in 0..=MAX_KEY_LEN {
        let zeros = std::vec![0u8; len];
        assert!(
            seen.insert(hashing::nonce_from_key(&env, &key(&env, &zeros))),
            "length {len} collided with a shorter all-zero key"
        );
    }
}

/// `pact_id` is deterministic, and changing any single input (condition, nonce, buyer, seller or
/// the deployment it is bound to) changes it.
#[test]
fn fuzz_pact_id_is_deterministic_and_distinct() {
    bolero::check!()
        .with_type::<([u8; 32], [u8; 32], u64, u64)>()
        .with_iterations(ITERATIONS)
        .for_each(|&(cond_a, cond_b, nonce_a, nonce_b)| {
            let env = Env::default();
            let contract = Address::generate(&env);
            let other_contract = Address::generate(&env);
            let buyer = Address::generate(&env);
            let seller = Address::generate(&env);
            let cond_a = BytesN::from_array(&env, &cond_a);
            let cond_b = BytesN::from_array(&env, &cond_b);

            let id = hashing::pact_id(&env, &contract, &buyer, &seller, nonce_a, &cond_a);
            assert_eq!(
                id,
                hashing::pact_id(&env, &contract, &buyer, &seller, nonce_a, &cond_a)
            );

            if cond_a != cond_b {
                assert_ne!(
                    id,
                    hashing::pact_id(&env, &contract, &buyer, &seller, nonce_a, &cond_b)
                );
            }
            if nonce_a != nonce_b {
                assert_ne!(
                    id,
                    hashing::pact_id(&env, &contract, &buyer, &seller, nonce_b, &cond_a)
                );
            }
            // Swapping the parties, or moving to another deployment, is a different pact.
            assert_ne!(
                id,
                hashing::pact_id(&env, &contract, &seller, &buyer, nonce_a, &cond_a)
            );
            assert_ne!(
                id,
                hashing::pact_id(&env, &other_contract, &buyer, &seller, nonce_a, &cond_a)
            );
        });
}

/// Distinct condition hashes give distinct pact ids on-chain, and the id `open` returns is
/// exactly the documented derivation (so off-chain clients can compute it).
#[test]
fn fuzz_open_returns_the_derived_id_for_distinct_conditions() {
    bolero::check!()
        .with_type::<([u8; 32], [u8; 32], Vec<u8>)>()
        .with_iterations(ITERATIONS)
        .for_each(|(cond_a, cond_b, idempotency_key)| {
            let f = Fixture::new();
            let nonce =
                hashing::nonce_from_key(&f.env, &key(&f.env, &clipped(idempotency_key.clone())));

            let mut params = f.params(nonce);
            params.condition_hash = BytesN::from_array(&f.env, cond_a);
            let id_a = f.pact.open(&params);
            assert_eq!(
                id_a,
                hashing::pact_id(
                    &f.env,
                    &f.pact.address,
                    &f.buyer,
                    &f.seller,
                    nonce,
                    &params.condition_hash
                )
            );

            if cond_a != cond_b {
                params.condition_hash = BytesN::from_array(&f.env, cond_b);
                let id_b = f.pact.open(&params);
                assert_ne!(id_a, id_b);
                assert_eq!(f.escrow_balance(), 2 * CAP);
            }
        });
}

/// Fail closed: opening the same `(buyer, seller, nonce, condition)` twice is rejected with a
/// typed error and escrows nothing more, so a retry with the same idempotency key never
/// double-funds.
#[test]
fn fuzz_reopening_the_same_pact_fails_closed() {
    bolero::check!()
        .with_type::<(Vec<u8>, [u8; 32])>()
        .with_iterations(ITERATIONS)
        .for_each(|(idempotency_key, cond)| {
            let f = Fixture::new();
            let nonce =
                hashing::nonce_from_key(&f.env, &key(&f.env, &clipped(idempotency_key.clone())));
            let mut params = f.params(nonce);
            params.condition_hash = BytesN::from_array(&f.env, cond);

            let pact_id = f.pact.open(&params);
            let before = f.pact.get_pact(&pact_id);
            assert_eq!(f.pact.try_open(&params), Err(Ok(Error::AlreadyExists)));
            assert_eq!(f.pact.get_pact(&pact_id), before);
            assert_eq!(f.escrow_balance(), CAP);
            assert_eq!(f.balance(&f.buyer), FUNDS - CAP);
        });
}
