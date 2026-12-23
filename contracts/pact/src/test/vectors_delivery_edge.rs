//! Delivery receipt digest boundary tests (issue #172).
//!
//! Sellers sign `sha256("pactwright-delivery-v1:" || pact_id || sha256(body))`. These tests pin
//! that the body is hashed as raw bytes — never re-encoded as UTF-8 text — across empty, binary
//! and large responses, and that ed25519 sign + verify round-trips on every case.

use super::std;

use ed25519_dalek::Signer;
use soroban_sdk::{Bytes, BytesN, Env};

use super::signing_key;
use crate::hashing;

fn body_hash(env: &Env, body: &[u8]) -> BytesN<32> {
    env.crypto()
        .sha256(&Bytes::from_slice(env, body))
        .to_bytes()
}

fn reference_delivery(env: &Env, pact_id: &BytesN<32>, body: &[u8]) -> ([u8; 32], [u8; 32]) {
    let body_sha = env
        .crypto()
        .sha256(&Bytes::from_slice(env, body))
        .to_array();
    let mut raw = Bytes::from_slice(env, b"pactwright-delivery-v1:");
    raw.append(&Bytes::from_array(env, &pact_id.to_array()));
    raw.extend_from_array(&body_sha);
    (body_sha, env.crypto().sha256(&raw).to_array())
}

#[test]
fn empty_binary_and_large_bodies_roundtrip() {
    let env = Env::default();
    let pact_id = BytesN::from_array(&env, &[0x01; 32]);
    let key = signing_key(5);
    let cases: [(&str, std::vec::Vec<u8>); 4] = [
        ("empty", std::vec::Vec::new()),
        ("single zero byte", std::vec![0x00]),
        (
            "invalid utf-8 binary",
            std::vec![0xff, 0xfe, 0xfd, 0x80, 0x00, 0x0a],
        ),
        ("64 KiB", std::vec![0xa5; 64 * 1024]),
    ];

    for (name, body) in cases.iter() {
        let sha = body_hash(&env, body);
        let digest = hashing::delivery_message(&env, &pact_id, &sha).to_array();
        let (ref_sha, ref_digest) = reference_delivery(&env, &pact_id, body);
        assert_eq!(sha.to_array(), ref_sha, "{name}");
        assert_eq!(digest, ref_digest, "{name}");

        let sig = key.sign(&digest);
        key.verifying_key().verify_strict(&digest, &sig).unwrap();

        // Changing one byte of the body changes both hashes and invalidates the signature.
        let mut changed = body.to_vec();
        if changed.is_empty() {
            changed.push(0x01);
        } else {
            changed[0] ^= 0x01;
        }
        let changed_sha = body_hash(&env, &changed);
        let changed_digest = hashing::delivery_message(&env, &pact_id, &changed_sha).to_array();
        assert_ne!(sha.to_array(), changed_sha.to_array(), "{name}");
        assert_ne!(digest, changed_digest, "{name}");
        assert!(
            key.verifying_key()
                .verify_strict(&changed_digest, &sig)
                .is_err(),
            "{name}"
        );

        // The signature does not verify under another key or for another pact.
        let wrong_key = signing_key(6).sign(&digest);
        assert!(key
            .verifying_key()
            .verify_strict(&digest, &wrong_key)
            .is_err());
        let foreign_digest =
            hashing::delivery_message(&env, &BytesN::from_array(&env, &[0x02; 32]), &sha)
                .to_array();
        assert_ne!(digest, foreign_digest, "{name}");
        assert!(key
            .verifying_key()
            .verify_strict(&foreign_digest, &sig)
            .is_err());
    }
}

#[test]
fn trailing_newline_produces_distinct_digest() {
    let env = Env::default();
    let pact_id = BytesN::from_array(&env, &[0x01; 32]);
    let key = signing_key(5);
    let without = body_hash(&env, b"ok");
    let with = body_hash(&env, b"ok\n");
    assert_ne!(without.to_array(), with.to_array());

    let d_without = hashing::delivery_message(&env, &pact_id, &without).to_array();
    let d_with = hashing::delivery_message(&env, &pact_id, &with).to_array();
    assert_ne!(d_without, d_with);

    let sig = key.sign(&d_without);
    assert!(key.verifying_key().verify_strict(&d_without, &sig).is_ok());
    assert!(key.verifying_key().verify_strict(&d_with, &sig).is_err());
}

#[test]
fn binary_bodies_are_never_lossily_reencoded() {
    let env = Env::default();
    let pact_id = BytesN::from_array(&env, &[0x01; 32]);
    // Two distinct binary payloads that would collapse to the same replacement characters if
    // the body were decoded as lossy UTF-8.
    let a = [0xff, 0xfe];
    let b = [0xff, 0xfd];
    let da = hashing::delivery_message(&env, &pact_id, &body_hash(&env, &a)).to_array();
    let db = hashing::delivery_message(&env, &pact_id, &body_hash(&env, &b)).to_array();
    assert_ne!(da, db);
    let (_, ref_a) = reference_delivery(&env, &pact_id, &a);
    let (_, ref_b) = reference_delivery(&env, &pact_id, &b);
    assert_eq!(da, ref_a);
    assert_eq!(db, ref_b);
}
