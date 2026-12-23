//! UsageVoucher digest boundary tests (issue #171).
//!
//! `UsageVoucher.units` is `u32` in this ABI, so the reachable borders are `0`, `1`, `i32::MAX`,
//! `2^31` and `u32::MAX`. Each digest is pinned to a literal and also checked against an
//! independent byte assembly, so a change to `hashing::usage_message` or to the XDR layout of
//! `UsageVoucher` fails here.

use super::std;

use ed25519_dalek::Signer;
use soroban_sdk::{xdr::ToXdr, Bytes, BytesN, Env};

use super::signing_key;
use crate::{hashing, UsageVoucher};

fn hex(bytes: &[u8]) -> std::string::String {
    use std::fmt::Write;
    let mut out = std::string::String::new();
    for b in bytes {
        write!(&mut out, "{b:02x}").unwrap();
    }
    out
}

fn voucher(env: &Env, pact_fill: u8, units: u32) -> UsageVoucher {
    UsageVoucher {
        pact_id: BytesN::from_array(env, &[pact_fill; 32]),
        units,
    }
}

fn reference_digest(env: &Env, domain: &[u8], value: &UsageVoucher) -> [u8; 32] {
    let mut raw = Bytes::from_slice(env, domain);
    raw.append(&value.clone().to_xdr(env));
    env.crypto().sha256(&raw).to_array()
}

#[test]
fn usage_digests_at_integer_boundaries() {
    let env = Env::default();
    let cases: [(u32, &str); 5] = [
        (
            0,
            "871c9e1fd22cf800f3f3cae25f1f32651e11c3d418387c9d72eb6b4d4b7a0fda",
        ),
        (
            1,
            "e33c164b24ca31e4414ecc3a99604c932609bd6503e9fb35a52508b9d365d9eb",
        ),
        (
            i32::MAX as u32,
            "1f2dad863808bd131e4b87e0e2711eba2e27445671958015a3dd5b178a8fba0b",
        ),
        (
            1u32 << 31,
            "950c3b181a03906670f89290f5600e22ea48899f3a589c8fabd72e328790a09a",
        ),
        (
            u32::MAX,
            "37026af1421f08248282e3f5c2aed4e4323a5a099a8342becf44ab03453880b8",
        ),
    ];
    for (units, expected) in cases {
        let v = voucher(&env, 0x01, units);
        let digest = hashing::usage_message(&env, &v).to_array();
        assert_eq!(hex(&digest), expected, "units={units}");
        assert_eq!(
            digest,
            reference_digest(&env, hashing::USAGE_DOMAIN, &v),
            "independent reference for units={units}"
        );
        // The unit count is the trailing 4 bytes of the XDR, big-endian.
        let xdr = v.clone().to_xdr(&env);
        let mut bytes = std::vec![0u8; xdr.len() as usize];
        xdr.copy_into_slice(&mut bytes);
        assert_eq!(&bytes[bytes.len() - 4..], &units.to_be_bytes());
    }
}

#[test]
fn usage_digest_is_domain_separated_from_verdict() {
    let env = Env::default();
    let v = voucher(&env, 0x01, 1);
    let usage = hashing::usage_message(&env, &v).to_array();
    let under_verdict_domain = reference_digest(&env, hashing::VERDICT_DOMAIN, &v);
    assert_eq!(hashing::USAGE_DOMAIN, b"pactwright-usage-v1:");
    assert_eq!(hashing::VERDICT_DOMAIN, b"pactwright-verdict-v1:");
    assert_ne!(usage, under_verdict_domain);

    // A signature over the verdict-domain bytes cannot be replayed as a usage signature.
    let key = signing_key(9);
    let verdict_sig = key.sign(&under_verdict_domain);
    assert!(key
        .verifying_key()
        .verify_strict(&usage, &verdict_sig)
        .is_err());
}

#[test]
fn swapping_units_between_pacts_changes_both_digests() {
    let env = Env::default();
    let a = voucher(&env, 0x01, 7);
    let b = voucher(&env, 0x02, 3);
    let a_swapped = voucher(&env, 0x01, 3);
    let b_swapped = voucher(&env, 0x02, 7);
    let da = hashing::usage_message(&env, &a).to_array();
    let db = hashing::usage_message(&env, &b).to_array();
    let da2 = hashing::usage_message(&env, &a_swapped).to_array();
    let db2 = hashing::usage_message(&env, &b_swapped).to_array();
    assert_ne!(da, db);
    assert_ne!(da, da2);
    assert_ne!(db, db2);
    assert_ne!(da, db2);
    assert_ne!(db, da2);
}

#[test]
fn usage_signatures_roundtrip_and_fail_closed() {
    let env = Env::default();
    let key = signing_key(9);
    let v = voucher(&env, 0x01, 1);
    let digest = hashing::usage_message(&env, &v).to_array();
    let sig = key.sign(&digest);
    key.verifying_key().verify_strict(&digest, &sig).unwrap();

    // Wrong key, tampered units, flipped digest bit and foreign pact all fail verification.
    let wrong_key = signing_key(10);
    assert!(wrong_key
        .verifying_key()
        .verify_strict(&digest, &sig)
        .is_err());

    let other_units = voucher(&env, 0x01, 2);
    let d_units = hashing::usage_message(&env, &other_units).to_array();
    assert_ne!(digest, d_units);
    assert!(key.verifying_key().verify_strict(&d_units, &sig).is_err());

    let mut flipped = digest;
    flipped[0] ^= 1;
    assert!(key.verifying_key().verify_strict(&flipped, &sig).is_err());

    let foreign = voucher(&env, 0x02, 1);
    let d_foreign = hashing::usage_message(&env, &foreign).to_array();
    assert_ne!(digest, d_foreign);
    assert!(key.verifying_key().verify_strict(&d_foreign, &sig).is_err());
}
