//! Edge cases for nonce derivation: `u64_be(sha256(utf8(idempotency_key))[0..8])`.
//!
//! These pin the bytes Rust and TypeScript must agree on for empty, whitespace-only,
//! 1 KiB, multi-byte UTF-8 and high-bit-set (MSB = 1) nonce inputs. Expected values were
//! computed independently with SHA-256 and big-endian unsigned `u64` decoding.

use soroban_sdk::{Bytes, Env};

use crate::hashing;

fn nonce(env: &Env, key: &str) -> u64 {
    hashing::nonce_from_key(env, &Bytes::from_slice(env, key.as_bytes()))
}

#[test]
fn nonce_edge_vectors_match_pinned_values() {
    let env = Env::default();
    let kib = "a".repeat(1024);
    let cases: [(&str, u64); 8] = [
        ("", 16406829232824261652),
        (" ", 3938934374763561727),
        (kib.as_str(), 3376741394271046068),
        ("é", 5375421630974772051),
        ("日本語", 8606672379249086371),
        ("🚀", 16986464162855727679),
        ("msb-0", 10374740167671872865),
        ("order-1", 842140288160000396),
    ];
    for (key, expected) in cases {
        let actual = nonce(&env, key);
        assert_eq!(
            actual,
            expected,
            "nonce mismatch for key bytes {:?}",
            key.as_bytes()
        );
    }
}

#[test]
fn nonce_uses_unsigned_big_endian_first_eight_bytes() {
    let env = Env::default();
    let key = "msb-0";
    let digest = env
        .crypto()
        .sha256(&Bytes::from_slice(&env, key.as_bytes()))
        .to_bytes()
        .to_array();
    let first = digest[..8].to_vec();
    let actual = nonce(&env, key);
    assert_eq!(
        actual,
        u64::from_be_bytes(first.clone().try_into().unwrap())
    );
    assert!(
        actual >= (1u64 << 63),
        "msb-0 must pin a nonce with the high bit set"
    );
    assert!(first[0] >= 0x80, "the pinned key must have MSB = 1");
    // Big-endian, not little-endian: byte-swapping the same slice gives a different nonce.
    let mut reversed = first;
    reversed.reverse();
    assert_ne!(actual, u64::from_be_bytes(reversed.try_into().unwrap()));
    // Unsigned interpretation: the same bits are negative as an i64.
    assert!((actual as i64) < 0);
    assert!(actual > i64::MAX as u64);
}

#[test]
fn nonce_depends_on_every_input_byte() {
    let env = Env::default();
    assert_ne!(nonce(&env, ""), nonce(&env, " "));
    assert_ne!(nonce(&env, "é"), nonce(&env, "e"));
    assert_ne!(nonce(&env, "日本語"), nonce(&env, "日本"));
    assert_ne!(nonce(&env, "🚀"), nonce(&env, "🚁"));

    // Non-UTF-8 bytes are hashed as raw bytes, never lossily converted.
    let raw = Bytes::from_array(&env, &[0xff, 0xfe, 0xfd]);
    let raw_nonce = hashing::nonce_from_key(&env, &raw);
    let replacement = nonce(&env, "\u{fffd}\u{fffd}\u{fffd}");
    assert_ne!(raw_nonce, replacement);
}

#[test]
fn nonce_ignores_trailing_digest_bytes() {
    let env = Env::default();
    // Two keys whose SHA-256 digests share the first 8 bytes are different strings; the
    // function is a pure prefix read, so comparing against the full digest is not valid.
    let digest = env
        .crypto()
        .sha256(&Bytes::from_slice(&env, b"order-1"))
        .to_bytes()
        .to_array();
    let from_full = u64::from_be_bytes(digest[..8].try_into().unwrap());
    assert_eq!(nonce(&env, "order-1"), from_full);
    assert_ne!(
        from_full,
        u64::from_be_bytes(digest[8..16].try_into().unwrap())
    );
}
