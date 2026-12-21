//! Ed25519 edge-case rejection tests (ROADMAP C-58, issue #180).
//!
//! Locks in how the Soroban host and the `pact` entrypoints reject malformed signatures and
//! degenerate public keys. Every invalid input must fail closed: the call is rejected, the pact
//! stays `Funded`, no funds move and no event is emitted.

use soroban_sdk::{BytesN, Env};

use super::*;
use crate::{MeterTerms, Metering, PactContract, PactContractClient, PactState, Verdict};

/// Ed25519 group order `L` in little-endian bytes.
const L_LE: [u8; 32] = [
    0xed, 0xd3, 0xf5, 0x5c, 0x1a, 0x63, 0x12, 0x58, 0xd6, 0x9c, 0xf7, 0xa2, 0xde, 0xf9, 0xde, 0x14,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x10,
];

/// Return `(R, S + L)` from a valid `(R, S)` signature, keeping `R` unchanged.
fn add_l_to_s(signature: &[u8; 64]) -> [u8; 64] {
    let mut mutated = *signature;
    let mut carry: u16 = 0;
    for i in 0..32 {
        let sum = u16::from(mutated[32 + i]) + u16::from(L_LE[i]) + carry;
        mutated[32 + i] = sum as u8;
        carry = sum >> 8;
    }
    assert_eq!(carry, 0, "S + L must fit in 32 bytes");
    mutated
}

fn all_zero_key(env: &Env) -> BytesN<32> {
    BytesN::from_array(env, &[0u8; 32])
}

/// The Ed25519 identity point encoding: `y = 1`, sign bit 0.
fn identity_key(env: &Env) -> BytesN<32> {
    let mut bytes = [0u8; 32];
    bytes[0] = 0x01;
    BytesN::from_array(env, &bytes)
}

fn no_events(f: &Fixture, contract: &soroban_sdk::Address) -> bool {
    use soroban_sdk::testutils::Events as _;
    f.env
        .events()
        .all()
        .filter_by_contract(contract)
        .events()
        .is_empty()
}

// ---------------------------------------------------------------- record_verdict

#[test]
fn record_verdict_rejects_all_zero_and_all_ff_signatures() {
    for (label, raw) in [("all-zero", [0u8; 64]), ("all-0xff", [0xffu8; 64])] {
        let f = Fixture::new();
        let pact_id = f.open(1);
        let attestation = f.attestation(&pact_id, Verdict::Allow, CAP);
        let signature = BytesN::from_array(&f.env, &raw);

        assert!(
            f.pact
                .try_record_verdict(&pact_id, &attestation, &signature)
                .is_err(),
            "{label} signature was accepted"
        );
        assert!(no_events(&f, &f.pact.address));
        assert_eq!(f.pact.get_pact(&pact_id).state, PactState::Funded);
        assert_eq!(f.escrow_balance(), CAP);
    }
}

#[test]
fn record_verdict_rejects_non_canonical_s_plus_l_signature() {
    let f = Fixture::new();
    let pact_id = f.open(1);
    let attestation = f.attestation(&pact_id, Verdict::Allow, CAP);
    let valid = f.sign(&attestation);
    let mutated = BytesN::from_array(&f.env, &add_l_to_s(&valid.to_array()));

    assert_ne!(valid, mutated);
    assert!(
        f.pact
            .try_record_verdict(&pact_id, &attestation, &mutated)
            .is_err(),
        "non-canonical S + L signature was accepted"
    );
    assert!(no_events(&f, &f.pact.address));
    assert_eq!(f.pact.get_pact(&pact_id).state, PactState::Funded);
    assert_eq!(f.escrow_balance(), CAP);

    // Positive control: the original (R, S) is accepted on a fresh pact.
    let g = Fixture::new();
    let other_id = g.open(1);
    let other_attestation = g.attestation(&other_id, Verdict::Allow, CAP);
    let other_signature = g.sign(&other_attestation);
    g.pact
        .record_verdict(&other_id, &other_attestation, &other_signature);
    assert_eq!(g.pact.get_pact(&other_id).state, PactState::Allowed);
}

fn deployment_with_verifier(f: &Fixture, verifier: &BytesN<32>) -> PactContractClient<'static> {
    let id = f.env.register(
        PactContract,
        (
            f.admin.clone(),
            f.token.address.clone(),
            verifier.clone(),
            MAX_PACT_LEDGERS,
        ),
    );
    PactContractClient::new(&f.env, &id)
}

#[test]
fn record_verdict_rejects_all_zero_and_identity_verifier_keys() {
    for (label, key) in [("all-zero", 0u8), ("identity", 1u8)] {
        let f = Fixture::new();
        let verifier = if key == 0 {
            all_zero_key(&f.env)
        } else {
            identity_key(&f.env)
        };
        let pact = deployment_with_verifier(&f, &verifier);
        let pact_id = pact.open(&f.params(1));
        let attestation = f.attestation(&pact_id, Verdict::Allow, CAP);
        let signature = f.sign(&attestation);

        assert!(
            pact.try_record_verdict(&pact_id, &attestation, &signature)
                .is_err(),
            "{label} public key accepted a verdict"
        );
        assert_eq!(pact.get_pact(&pact_id).state, PactState::Funded);
        assert_eq!(f.token.balance(&pact.address), CAP);
    }
}

// ---------------------------------------------------------------- close_meter

#[test]
fn close_meter_rejects_all_zero_and_all_ff_signatures() {
    for (label, raw) in [("all-zero", [0u8; 64]), ("all-0xff", [0xffu8; 64])] {
        let f = Fixture::new();
        let pact_id = f.pact.open(&f.metered_params(1));
        let signature = BytesN::from_array(&f.env, &raw);

        assert!(
            f.pact.try_close_meter(&pact_id, &500, &signature).is_err(),
            "{label} signature was accepted"
        );
        assert!(no_events(&f, &f.pact.address));
        assert_eq!(f.pact.get_pact(&pact_id).state, PactState::Funded);
        assert_eq!(f.escrow_balance(), CAP);
        assert_eq!(f.balance(&f.seller), 0);
    }
}

#[test]
fn close_meter_rejects_non_canonical_s_plus_l_signature() {
    let f = Fixture::new();
    let pact_id = f.pact.open(&f.metered_params(1));
    let valid = f.sign_usage(&pact_id, 500);
    let mutated = BytesN::from_array(&f.env, &add_l_to_s(&valid.to_array()));

    assert_ne!(valid, mutated);
    assert!(
        f.pact.try_close_meter(&pact_id, &500, &mutated).is_err(),
        "non-canonical S + L usage signature was accepted"
    );
    assert!(no_events(&f, &f.pact.address));
    assert_eq!(f.pact.get_pact(&pact_id).state, PactState::Funded);
    assert_eq!(f.escrow_balance(), CAP);
    assert_eq!(f.balance(&f.seller), 0);

    // Positive control: the original (R, S) settles on a fresh pact.
    let g = Fixture::new();
    let other_id = g.pact.open(&g.metered_params(1));
    let other_signature = g.sign_usage(&other_id, 500);
    g.pact.close_meter(&other_id, &500, &other_signature);
    assert_eq!(g.pact.get_pact(&other_id).state, PactState::Settled);
}

#[test]
fn close_meter_rejects_all_zero_and_identity_meter_keys() {
    for (label, kind) in [("all-zero", 0u8), ("identity", 1u8)] {
        let f = Fixture::new();
        let key = if kind == 0 {
            all_zero_key(&f.env)
        } else {
            identity_key(&f.env)
        };
        let mut params = f.metered_params(1);
        if let Metering::Units(terms) = &mut params.meter {
            *terms = MeterTerms {
                unit_price: 1_000,
                meter_key: key,
            };
        }
        let pact_id = f.pact.open(&params);
        let signature = f.sign_usage(&pact_id, 500);

        assert!(
            f.pact.try_close_meter(&pact_id, &500, &signature).is_err(),
            "{label} meter key accepted a usage voucher"
        );
        assert!(no_events(&f, &f.pact.address));
        assert_eq!(f.pact.get_pact(&pact_id).state, PactState::Funded);
        assert_eq!(f.escrow_balance(), CAP);
        assert_eq!(f.balance(&f.seller), 0);
    }
}
