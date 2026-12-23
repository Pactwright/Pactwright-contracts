//! Cross-domain collision resistance for the Pactwright hash prefixes.
//!
//! `ARCHITECTURE_ESSENTIALS.md` §5 fixes four explicit domain prefixes:
//! `pactwright-verdict-v1:`, `pactwright-usage-v1:`, `pactwright-delivery-v1:`
//! and `pactwright-receipt-v1`. The fifth hash row in that section (the raw
//! `sha256` of a payload, with no domain prefix) must not collide with any of
//! them either. Two different domains over identical payload bytes must give
//! two different digests.

use super::std::{format, vec, vec::Vec};
use crate::hashing;
use soroban_sdk::{xdr::ToXdr, Bytes, BytesN, Env};

const ESSENTIALS: &str = include_str!("../../../../docs/ARCHITECTURE_ESSENTIALS.md");

fn sha256(env: &Env, data: &[u8]) -> [u8; 32] {
    env.crypto()
        .sha256(&Bytes::from_slice(env, data))
        .to_array()
}

fn domain_digest(env: &Env, domain: &[u8], payload: &[u8]) -> [u8; 32] {
    let mut data = Vec::with_capacity(domain.len() + payload.len());
    data.extend_from_slice(domain);
    data.extend_from_slice(payload);
    sha256(env, &data)
}

fn prefixes() -> [(&'static str, &'static [u8]); 4] {
    [
        ("pactwright-verdict-v1:", hashing::VERDICT_DOMAIN),
        ("pactwright-usage-v1:", hashing::USAGE_DOMAIN),
        ("pactwright-delivery-v1:", hashing::DELIVERY_DOMAIN),
        ("pactwright-receipt-v1", hashing::RECEIPT_DOMAIN),
    ]
}

#[test]
fn prefix_strings_match_architecture_essentials_verbatim() {
    for (literal, constant) in prefixes() {
        assert_eq!(
            constant,
            literal.as_bytes(),
            "hashing constant must equal `{literal}`"
        );
    }
    // Each prefix is quoted in §5 next to the formula it belongs to.
    let documented = [
        ("pactwright-verdict-v1:", "sha256(\"pactwright-verdict-v1:\" ‖ xdr(VerdictAttestation))"),
        ("pactwright-usage-v1:", "sha256(\"pactwright-usage-v1:\" ‖ xdr(UsageVoucher))"),
        ("pactwright-delivery-v1:", "sha256(\"pactwright-delivery-v1:\" ‖ pact_id ‖ sha256(body))"),
        ("pactwright-receipt-v1", "sha256(\"pactwright-receipt-v1\" ‖ pact_id ‖ transition ‖ to_seller ‖ to_buyer ‖ envelope_hash|0 ‖ ledger)"),
    ];
    for (prefix, formula) in documented {
        assert!(
            ESSENTIALS.contains(formula),
            "ARCHITECTURE_ESSENTIALS §5 must document `{formula}`"
        );
        assert!(
            formula.contains(&format!("\"{prefix}\"")),
            "§5 formula for `{prefix}` must quote the exact prefix"
        );
    }
}

#[test]
fn trailing_colon_presence_is_exact() {
    assert!(hashing::VERDICT_DOMAIN.ends_with(b":"));
    assert!(hashing::USAGE_DOMAIN.ends_with(b":"));
    assert!(hashing::DELIVERY_DOMAIN.ends_with(b":"));
    assert!(!hashing::RECEIPT_DOMAIN.ends_with(b":"));
    assert_eq!(hashing::RECEIPT_DOMAIN, b"pactwright-receipt-v1");
    // Adding a colon to the receipt prefix changes the digest: the omission is
    // part of the wire format, not a formatting detail.
    let env = Env::default();
    let payload = b"identical payload bytes";
    let with_colon = domain_digest(&env, b"pactwright-receipt-v1:", payload);
    let actual = domain_digest(&env, hashing::RECEIPT_DOMAIN, payload);
    assert_ne!(with_colon, actual);
}

#[test]
fn all_five_hash_domains_are_pairwise_distinct_for_identical_payloads() {
    let env = Env::default();
    let payloads: [&[u8]; 5] = [
        b"",
        b"pactwright",
        &[0u8; 32],
        &[0xffu8; 64],
        b"{\"same\":\"bytes\",\"for\":\"every domain\"}",
    ];
    for payload in payloads {
        let mut digests: Vec<(&str, [u8; 32])> = prefixes()
            .iter()
            .map(|(name, prefix)| (*name, domain_digest(&env, prefix, payload)))
            .collect();
        digests.push(("unseparated sha256", sha256(&env, payload)));
        for i in 0..digests.len() {
            for j in (i + 1)..digests.len() {
                let (left_name, left) = digests[i];
                let (right_name, right) = digests[j];
                assert_ne!(
                    left, right,
                    "payload {payload:?} collided between `{left_name}` and `{right_name}`"
                );
            }
        }
    }
}

#[test]
fn public_hash_functions_use_their_documented_prefix() {
    let env = Env::default();
    let id = BytesN::from_array(&env, &[0x11; 32]);
    let body_hash = BytesN::from_array(&env, &[0x22; 32]);
    let delivery = hashing::delivery_message(&env, &id, &body_hash);
    let mut delivery_payload = Vec::new();
    delivery_payload.extend_from_slice(&[0x11; 32]);
    delivery_payload.extend_from_slice(&[0x22; 32]);
    assert_eq!(
        delivery.to_array(),
        domain_digest(&env, hashing::DELIVERY_DOMAIN, &delivery_payload)
    );

    let leaf = hashing::receipt_leaf(&env, &id, 2, 7, 3, Some(body_hash.clone()), 600);
    let mut leaf_payload = Vec::new();
    leaf_payload.extend_from_slice(&[0x11; 32]);
    leaf_payload.extend_from_slice(&2u32.to_be_bytes());
    leaf_payload.extend_from_slice(&7i128.to_be_bytes());
    leaf_payload.extend_from_slice(&3i128.to_be_bytes());
    leaf_payload.extend_from_slice(&[0x22; 32]);
    leaf_payload.extend_from_slice(&600u32.to_be_bytes());
    assert_eq!(
        leaf.to_array(),
        domain_digest(&env, hashing::RECEIPT_DOMAIN, &leaf_payload)
    );
    // The same payload under the verdict prefix is a different digest.
    assert_ne!(
        leaf.to_array(),
        domain_digest(&env, hashing::VERDICT_DOMAIN, &leaf_payload)
    );

    let attestation = crate::VerdictAttestation {
        pact_id: id,
        condition_hash: BytesN::from_array(&env, &[0x33; 32]),
        envelope_hash: body_hash,
        verdict: crate::Verdict::Allow,
        amount: 1,
        issued_ledger: 2,
    };
    let verdict_xdr = attestation.clone().to_xdr(&env);
    let mut verdict_bytes = vec![0u8; verdict_xdr.len() as usize];
    verdict_xdr.copy_into_slice(&mut verdict_bytes);
    assert_eq!(
        hashing::verdict_message(&env, &attestation).to_array(),
        domain_digest(&env, hashing::VERDICT_DOMAIN, &verdict_bytes)
    );

    let voucher = crate::UsageVoucher {
        pact_id: BytesN::from_array(&env, &[0x11; 32]),
        units: 9,
    };
    let voucher_xdr = voucher.clone().to_xdr(&env);
    let mut voucher_bytes = vec![0u8; voucher_xdr.len() as usize];
    voucher_xdr.copy_into_slice(&mut voucher_bytes);
    assert_eq!(
        hashing::usage_message(&env, &voucher).to_array(),
        domain_digest(&env, hashing::USAGE_DOMAIN, &voucher_bytes)
    );
}

#[test]
fn altered_or_empty_domains_change_the_digest() {
    let env = Env::default();
    let payload = b"same payload";
    let baseline = domain_digest(&env, hashing::VERDICT_DOMAIN, payload);
    let altered: [&[u8]; 6] = [
        b"",
        b"pactwright-verdict-v1",
        b"pactwright-verdict-v1::",
        b"pactwright-verdict-v2:",
        b"PACTWRIGHT-VERDICT-V1:",
        b"pactwright-verdict-v1:\0",
    ];
    for domain in altered {
        assert_ne!(
            baseline,
            domain_digest(&env, domain, payload),
            "altered domain {domain:?} must not equal the canonical domain digest"
        );
    }
    // Byte order and length matter: a prefix of the domain is not accepted.
    assert_ne!(
        domain_digest(&env, b"pactwright-verdict-", payload),
        baseline
    );
    let extended: Vec<u8> = [hashing::VERDICT_DOMAIN, b"extra".as_slice()].concat();
    assert_ne!(domain_digest(&env, &extended, payload), baseline);
}
