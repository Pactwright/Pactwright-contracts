//! One attestation per pact, across every verdict permutation (ARCHITECTURE.md §4.5 inv. 5, #133).
//!
//! Every second attestation here is freshly signed by the pact's own verifier and carries a
//! valid amount, so the rejection can only come from the pact's state, not from the signature.

use super::*;
use crate::{Error, Pact, PactState, Verdict};

/// Submits a second, fully valid-looking attestation and proves nothing changed.
fn reject_second_attestation(f: &Fixture, pact_id: &BytesN<32>, verdict: Verdict, amount: i128) {
    let before = f.pact.get_pact(pact_id);
    let buyer = f.balance(&f.buyer);
    let seller = f.balance(&f.seller);
    let escrow = f.escrow_balance();

    let attestation = f.attestation(pact_id, verdict, amount);
    let signature = f.sign(&attestation);
    assert_eq!(
        f.pact.try_record_verdict(pact_id, &attestation, &signature),
        Err(Ok(Error::InvalidState))
    );
    assert_eq!(f.pact.get_pact(pact_id), before);
    assert_eq!(f.balance(&f.buyer), buyer);
    assert_eq!(f.balance(&f.seller), seller);
    assert_eq!(f.escrow_balance(), escrow);
}

/// ALLOW → ALLOW and ALLOW → DENY.
#[test]
fn second_attestation_after_allow_is_rejected_for_both_verdicts() {
    let f = Fixture::new();
    let pact_id = f.open(1);
    f.verdict(&pact_id, Verdict::Allow, CAP);

    reject_second_attestation(&f, &pact_id, Verdict::Allow, CAP);
    reject_second_attestation(&f, &pact_id, Verdict::Deny, 0);
    assert_eq!(f.pact.get_pact(&pact_id).state, PactState::Allowed);
}

/// DENY → ALLOW and DENY → DENY.
#[test]
fn second_attestation_after_deny_is_rejected_for_both_verdicts() {
    let f = Fixture::new();
    let pact_id = f.open(1);
    f.verdict(&pact_id, Verdict::Deny, 0);

    reject_second_attestation(&f, &pact_id, Verdict::Allow, CAP);
    reject_second_attestation(&f, &pact_id, Verdict::Deny, 0);
    assert_eq!(f.pact.get_pact(&pact_id).state, PactState::Denied);
}

/// The exact same attestation and signature, presented twice, is not a second verdict.
#[test]
fn identical_allow_attestation_replay_is_rejected() {
    let f = Fixture::new();
    let pact_id = f.open(1);
    let attestation = f.attestation(&pact_id, Verdict::Allow, CAP / 2);
    let signature = f.sign(&attestation);
    f.pact.record_verdict(&pact_id, &attestation, &signature);

    let before = f.pact.get_pact(&pact_id);
    assert_eq!(
        f.pact
            .try_record_verdict(&pact_id, &attestation, &signature),
        Err(Ok(Error::InvalidState))
    );
    assert_eq!(f.pact.get_pact(&pact_id), before);
    assert_eq!(f.escrow_balance(), CAP);
}

/// A different `envelope_hash` does not make the second attestation a new verdict.
#[test]
fn deny_with_another_envelope_hash_after_allow_is_rejected() {
    let f = Fixture::new();
    let pact_id = f.open(1);
    f.verdict(&pact_id, Verdict::Allow, CAP);

    let mut attestation = f.attestation(&pact_id, Verdict::Deny, 0);
    attestation.envelope_hash = f.condition_hash(0x5a);
    let signature = f.sign(&attestation);
    assert_eq!(
        f.pact
            .try_record_verdict(&pact_id, &attestation, &signature),
        Err(Ok(Error::InvalidState))
    );
    let pact = f.pact.get_pact(&pact_id);
    assert_eq!(pact.state, PactState::Allowed);
    assert_eq!(pact.allowed_amount, CAP);
}

/// A settled pact is terminal: the verifier cannot reopen it with a fresh attestation.
#[test]
fn attestation_after_settled_is_rejected() {
    let f = Fixture::new();
    let pact_id = f.open(1);
    f.verdict(&pact_id, Verdict::Allow, CAP);
    f.pact.settle(&pact_id, &CAP);

    reject_second_attestation(&f, &pact_id, Verdict::Allow, CAP);
    reject_second_attestation(&f, &pact_id, Verdict::Deny, 0);
    assert_eq!(f.pact.get_pact(&pact_id).state, PactState::Settled);
    assert_eq!(f.escrow_balance(), 0);
}

/// A released pact is terminal too, and the refund stands.
#[test]
fn attestation_after_released_is_rejected() {
    let f = Fixture::new();
    let pact_id = f.open(1);
    f.verdict(&pact_id, Verdict::Deny, 0);
    f.pact.release(&pact_id);

    reject_second_attestation(&f, &pact_id, Verdict::Allow, CAP);
    reject_second_attestation(&f, &pact_id, Verdict::Deny, 0);
    assert_eq!(f.pact.get_pact(&pact_id).state, PactState::Released);
    assert_eq!(f.balance(&f.buyer), FUNDS);
}

/// A metered pact has no verdict channel at all (invariant 8), and stays funded.
#[test]
fn attestation_on_a_metered_pact_is_rejected() {
    let f = Fixture::new();
    let pact_id = f.pact.open(&f.metered_params(1));
    let before = f.pact.get_pact(&pact_id);

    for (verdict, amount) in [(Verdict::Allow, CAP), (Verdict::Deny, 0)] {
        let attestation = f.attestation(&pact_id, verdict, amount);
        let signature = f.sign(&attestation);
        assert_eq!(
            f.pact
                .try_record_verdict(&pact_id, &attestation, &signature),
            Err(Ok(Error::IsMetered))
        );
    }
    assert_eq!(f.pact.get_pact(&pact_id), before);
    assert_eq!(f.escrow_balance(), CAP);
}

/// The rejected attempts above leave a pact that still settles normally, so the failures were
/// rejections rather than a broken contract.
#[test]
fn a_pact_survives_rejected_attestations_and_still_settles() {
    let f = Fixture::new();
    let pact_id = f.open(1);
    let mut wrong = f.attestation(&pact_id, Verdict::Allow, CAP + 1);
    let signature = f.sign(&wrong);
    assert_eq!(
        f.pact.try_record_verdict(&pact_id, &wrong, &signature),
        Err(Ok(Error::InvalidAmount))
    );
    let before: Pact = f.pact.get_pact(&pact_id);
    assert_eq!(before.state, PactState::Funded);

    wrong = f.attestation(&pact_id, Verdict::Allow, CAP / 4);
    let signature = f.sign(&wrong);
    f.pact.record_verdict(&pact_id, &wrong, &signature);
    f.pact.settle(&pact_id, &(CAP / 4));
    assert_eq!(f.balance(&f.seller), CAP / 4);
    assert_eq!(f.balance(&f.buyer), FUNDS - CAP / 4);
    assert_eq!(f.escrow_balance(), 0);
}
