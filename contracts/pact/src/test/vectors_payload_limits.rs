//! Bounded-size delivery payload tests (ROADMAP C-60, issue #186).
//!
//! Documents safe payload limits for integrators: SHA-256 hashing of delivery bodies from 1 B to
//! 64 KiB, the SHA-256 block boundaries (55, 56 and 64 bytes), delivery-message derivation and
//! Ed25519 verification. Every measured host call has its CPU and memory budget recorded in an
//! assertion so a regression in host cost is caught here.

use ed25519_dalek::Signer;
use soroban_sdk::{Bytes, BytesN, Env};

use super::signing_key;
use super::std;
use crate::hashing;
use std::{panic, string::String, vec::Vec};

const DELIVERY_SIZES: [usize; 4] = [1, 1_024, 16 * 1_024, 64 * 1_024];
const BLOCK_BOUNDARIES: [usize; 3] = [55, 56, 64];

// Measured host cost x 1.15, rounded up (budget.toml convention): (cpu, mem) per payload size.
// measured: 1 B 5_804/225, 1 KiB 62_110/1_248, 16 KiB 907_510/16_608, 64 KiB 3_612_790/65_760.
const HASH_LIMITS: [(u64, u64); 4] = [
    (7_000, 300),
    (72_000, 1_500),
    (1_050_000, 19_200),
    (4_200_000, 76_000),
];
// measured: ed25519 verification of the delivery digest is 422_258 cpu / 416 mem.
const VERIFY_CPU_LIMIT: u64 = 490_000;
const VERIFY_MEM_LIMIT: u64 = 500;

/// Deterministic body bytes `(i % 251) as u8`.
fn body_bytes(len: usize) -> Vec<u8> {
    (0..len).map(|i| (i % 251) as u8).collect()
}

fn host_sha256(env: &Env, body: &[u8]) -> BytesN<32> {
    env.crypto()
        .sha256(&Bytes::from_slice(env, body))
        .to_bytes()
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut out = String::new();
    for byte in bytes {
        write!(out, "{byte:02x}").unwrap();
    }
    out
}

fn measure<T>(env: &Env, call: impl FnOnce() -> T) -> (u64, u64, T) {
    env.cost_estimate().budget().reset_default();
    let value = call();
    let budget = env.cost_estimate().budget();
    (
        budget.cpu_instruction_cost(),
        budget.memory_bytes_cost(),
        value,
    )
}

#[test]
fn delivery_bodies_hash_correctly_from_one_byte_to_64_kib() {
    let env = Env::default();
    let expected = [
        "6e340b9cffb37a989ca544e6bb780a2c78901d3fb33738768511a30617afa01d",
        "2bce1ba628720664be4b9fdd77aae0678e5f0f3f02fc6ff641ec879094f6a404",
        "4348e3b98e8a327b34ced39c1da9e67cdb4cd5e48e4d7960607a3ae403d35f0c",
        "4b640d85ab3ba30fd02c9fc9db4a8928f416322ad27022ea58a65aaee68a4df2",
    ];

    for ((size, expected_hex), (cpu_limit, mem_limit)) in
        DELIVERY_SIZES.iter().zip(expected).zip(HASH_LIMITS)
    {
        let body = body_bytes(*size);
        let (cpu, mem, digest) = measure(&env, || host_sha256(&env, &body));
        assert_eq!(hex(&digest.to_array()), expected_hex, "sha256 for {size} B");
        assert!(cpu > 0 && cpu < cpu_limit, "{size} B hashing cpu {cpu}");
        assert!(mem > 0 && mem < mem_limit, "{size} B hashing mem {mem}");
    }
}

#[test]
fn sha256_block_boundaries_match_reference_digests() {
    let env = Env::default();
    let expected = [
        "463eb28e72f82e0a96c0a4cc53690c571281131f672aa229e0d45ae59b598b59",
        "da2ae4d6b36748f2a318f23e7ab1dfdf45acdc9d049bd80e59de82a60895f562",
        "fdeab9acf3710362bd2658cdc9a29e8f9c757fcf9811603a8c447cd1d9151108",
    ];

    for (len, expected_hex) in BLOCK_BOUNDARIES.iter().zip(expected) {
        let body = body_bytes(*len);
        let digest = host_sha256(&env, &body);
        assert_eq!(hex(&digest.to_array()), expected_hex, "boundary {len} B");
    }
}

#[test]
fn delivery_signature_verifies_and_negative_inputs_fail_closed() {
    let env = Env::default();
    let pact_id = BytesN::from_array(&env, &[0x01; 32]);
    let key = signing_key(5);
    let public_key = key.verifying_key();

    for size in DELIVERY_SIZES {
        let body = body_bytes(size);
        let body_hash = host_sha256(&env, &body);
        let digest = hashing::delivery_message(&env, &pact_id, &body_hash);
        let signature = key.sign(&digest.to_array());

        let _ = measure(&env, || {
            env.crypto().ed25519_verify(
                &BytesN::from_array(&env, &public_key.to_bytes()),
                &hashing::message_bytes(&env, &digest),
                &BytesN::from_array(&env, &signature.to_bytes()),
            )
        });

        // Off-chain verifier rejects tampered bodies and signatures.
        assert!(public_key
            .verify_strict(&digest.to_array(), &signature)
            .is_ok());

        let mut tampered_body = body.clone();
        tampered_body[size / 2] ^= 0x01;
        let tampered_hash = host_sha256(&env, &tampered_body);
        assert_ne!(tampered_hash, body_hash, "tamper must change {size} B hash");
        let tampered_digest = hashing::delivery_message(&env, &pact_id, &tampered_hash);
        assert!(public_key
            .verify_strict(&tampered_digest.to_array(), &signature)
            .is_err());

        let other_pact = BytesN::from_array(&env, &[0x02; 32]);
        let other_digest = hashing::delivery_message(&env, &other_pact, &body_hash);
        assert!(public_key
            .verify_strict(&other_digest.to_array(), &signature)
            .is_err());

        let mut forged = signature.to_bytes();
        forged[0] ^= 0x80;
        assert!(public_key
            .verify_strict(
                &digest.to_array(),
                &ed25519_dalek::Signature::from_bytes(&forged)
            )
            .is_err());
    }
}

#[test]
fn delivery_hashing_and_verification_stay_within_budget_ceiling() {
    let env = Env::default();
    let pact_id = BytesN::from_array(&env, &[0x03; 32]);
    let key = signing_key(5);
    let public_key = key.verifying_key();

    let mut previous_hash_cpu = 0u64;
    for (size, (cpu_limit, mem_limit)) in DELIVERY_SIZES.into_iter().zip(HASH_LIMITS) {
        let body = body_bytes(size);
        let (hash_cpu, hash_mem, body_hash) = measure(&env, || host_sha256(&env, &body));
        let digest = hashing::delivery_message(&env, &pact_id, &body_hash);
        let signature = key.sign(&digest.to_array());

        let (verify_cpu, verify_mem, _) = measure(&env, || {
            env.crypto().ed25519_verify(
                &BytesN::from_array(&env, &public_key.to_bytes()),
                &hashing::message_bytes(&env, &digest),
                &BytesN::from_array(&env, &signature.to_bytes()),
            )
        });

        assert!(
            hash_cpu > previous_hash_cpu,
            "{size} B hash cpu {hash_cpu} did not grow past {previous_hash_cpu}"
        );
        assert!(
            hash_cpu > 0 && hash_cpu < cpu_limit,
            "{size} B hash budget cpu {hash_cpu}"
        );
        assert!(
            hash_mem > 0 && hash_mem < mem_limit,
            "{size} B hash budget mem {hash_mem}"
        );
        assert!(
            verify_cpu > 0 && verify_cpu < VERIFY_CPU_LIMIT,
            "{size} B verify cpu {verify_cpu}"
        );
        assert!(
            verify_mem > 0 && verify_mem < VERIFY_MEM_LIMIT,
            "{size} B verify mem {verify_mem}"
        );
        previous_hash_cpu = hash_cpu;
    }
}

#[test]
fn empty_and_invalid_delivery_inputs_fail_closed() {
    let env = Env::default();
    let pact_id = BytesN::from_array(&env, &[0x04; 32]);
    let key = signing_key(5);
    let public_key = key.verifying_key();

    // Empty body is hashable (not a delivery body failure); the signature binds it.
    let empty_hash = host_sha256(&env, &[]);
    assert_eq!(
        hex(&empty_hash.to_array()),
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
    let digest = hashing::delivery_message(&env, &pact_id, &empty_hash);
    let signature = key.sign(&digest.to_array());
    assert!(public_key
        .verify_strict(&digest.to_array(), &signature)
        .is_ok());

    // All-zero and all-0xff signatures are rejected by the host verifier.
    for raw in [[0u8; 64], [0xffu8; 64]] {
        let result = panic::catch_unwind(panic::AssertUnwindSafe(|| {
            env.crypto().ed25519_verify(
                &BytesN::from_array(&env, &public_key.to_bytes()),
                &hashing::message_bytes(&env, &digest),
                &BytesN::from_array(&env, &raw),
            )
        }));
        assert!(result.is_err(), "malformed delivery signature was accepted");
    }
}
