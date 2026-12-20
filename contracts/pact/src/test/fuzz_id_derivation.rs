//! Bolero property tests for `nonce_from_key` and `pact_id` collision resistance (#195).

use std::vec::Vec;

use soroban_sdk::{testutils::Address as _, Address, Bytes, BytesN, Env};

use super::*;
use crate::{hashing, Error};

const ITERATIONS: usize = 200;

fn clamp_len(mut bytes: Vec<u8>, max_len: usize) -> Vec<u8> {
    bytes.truncate(max_len);
    bytes
}

/// Arbitrary byte slices of length `0..512` and distinct 32-byte condition hashes never panic,
/// are deterministic, and produce distinct `nonce` and `pact_id` outputs for distinct inputs.
#[test]
fn fuzz_nonce_and_pact_id_collision_resistance() {
    bolero::check!()
        .with_type::<(Vec<u8>, Vec<u8>, [u8; 32], [u8; 32], u8)>()
        .with_iterations(ITERATIONS)
        .for_each(|(raw_a, raw_b, cond_a_raw, cond_b_raw, tweak)| {
            let env = Env::default();
            let key_a = clamp_len(raw_a.clone(), 512);
            let mut key_b = clamp_len(raw_b.clone(), 512);
            if key_a == key_b {
                if key_b.len() < 512 {
                    key_b.push(tweak ^ 0x55);
                } else {
                    let idx = (*tweak as usize) % key_b.len();
                    key_b[idx] ^= 1;
                }
            }

            let bytes_a = Bytes::from_slice(&env, &key_a);
            let bytes_b = Bytes::from_slice(&env, &key_b);
            let nonce_a = hashing::nonce_from_key(&env, &bytes_a);
            let nonce_b = hashing::nonce_from_key(&env, &bytes_b);

            // Determinism.
            assert_eq!(nonce_a, hashing::nonce_from_key(&env, &bytes_a));
            assert_eq!(nonce_b, hashing::nonce_from_key(&env, &bytes_b));
            assert_ne!(nonce_a, nonce_b);

            let mut cond_b_arr = *cond_b_raw;
            if *cond_a_raw == cond_b_arr {
                cond_b_arr[(tweak % 32) as usize] ^= 1u8 << (tweak % 8);
            }
            let cond_a = BytesN::from_array(&env, cond_a_raw);
            let cond_b = BytesN::from_array(&env, &cond_b_arr);

            let contract = Address::generate(&env);
            let other_contract = Address::generate(&env);
            let buyer = Address::generate(&env);
            let seller = Address::generate(&env);

            let id_a = hashing::pact_id(&env, &contract, &buyer, &seller, nonce_a, &cond_a);
            // Determinism.
            assert_eq!(
                id_a,
                hashing::pact_id(&env, &contract, &buyer, &seller, nonce_a, &cond_a)
            );

            // Distinct condition_hash -> distinct pact_id.
            assert_ne!(
                hashing::pact_id(&env, &contract, &buyer, &seller, nonce_a, &cond_b),
                id_a
            );
            // Distinct nonce -> distinct pact_id.
            assert_ne!(
                hashing::pact_id(&env, &contract, &buyer, &seller, nonce_b, &cond_a),
                id_a
            );
            // Swapped buyer/seller -> distinct pact_id.
            assert_ne!(
                hashing::pact_id(&env, &contract, &seller, &buyer, nonce_a, &cond_a),
                id_a
            );
            // Distinct contract deployment -> distinct pact_id (ADR-027).
            assert_ne!(
                hashing::pact_id(&env, &other_contract, &buyer, &seller, nonce_a, &cond_a),
                id_a
            );
        });
}

/// Edge cases (prefix-related keys `"abc"` vs `"abcd"`, null-delimited keys `"a\0b"` vs `"ab"`,
/// empty vs 512-byte keys) and negative failure-mode checks (reusing the same derived `pact_id`
/// on-chain fails closed with `Error::AlreadyExists`).
#[test]
fn fuzz_id_derivation_edge_cases_and_negative_controls() {
    let f = Fixture::new();
    let cond = f.condition_hash(0x11);
    let max_key = [0xab; 512];

    let pairs: [(&[u8], &[u8]); 4] = [
        (b"abc", b"abcd"),
        (b"a\0b", b"ab"),
        (b"", b"\0"),
        (b"", &max_key),
    ];

    for (a, b) in pairs {
        let na = hashing::nonce_from_key(&f.env, &Bytes::from_slice(&f.env, a));
        let nb = hashing::nonce_from_key(&f.env, &Bytes::from_slice(&f.env, b));
        assert_ne!(na, nb);

        let id_a = hashing::pact_id(&f.env, &f.pact.address, &f.buyer, &f.seller, na, &cond);
        let id_b = hashing::pact_id(&f.env, &f.pact.address, &f.buyer, &f.seller, nb, &cond);
        assert_ne!(id_a, id_b);
    }

    // Negative control: opening a second pact with the same (nonce, condition_hash) fails closed.
    let nonce = hashing::nonce_from_key(&f.env, &Bytes::from_slice(&f.env, b"a\0b"));
    let params = f.params(nonce);
    f.pact.open(&params);
    assert_eq!(f.pact.try_open(&params), Err(Ok(Error::AlreadyExists)));
}
