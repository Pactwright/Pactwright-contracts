//! `record_verdict` validates the attestation against the pact, not just its signature. Every
//! rejection here is signed by the pact's own snapshotted verifier key over the bytes the
//! contract asked for, so nothing can pass or fail for a cryptographic accident — the only thing
//! that differs is the payload binding under test (ROADMAP C-34, #141).

use soroban_sdk::testutils::Events as _;

use super::*;
use crate::{Error, PactState, Verdict};

/// Reads the event buffer before anything else, because `events().all()` reports only the last
/// invocation and the state read below is itself one.
fn pact_events_published(f: &Fixture) -> usize {
    f.env
        .events()
        .all()
        .filter_by_contract(&f.pact.address)
        .events()
        .len()
}

/// Asserts a rejected call left the pact exactly as `open` wrote it: `Funded`, nothing allowed, no
/// envelope recorded, and no event published.
fn assert_untouched(f: &Fixture, pact_id: &BytesN<32>) {
    assert_eq!(
        pact_events_published(f),
        0,
        "a rejected verdict published an event"
    );
    let pact = f.pact.get_pact(pact_id);
    assert_eq!(pact.state, PactState::Funded);
    assert_eq!(pact.allowed_amount, 0);
    assert_eq!(pact.envelope_hash, None);
}

/// Submits `attestation` exactly as signed and expects the typed contract error `expected`.
fn refuse(f: &Fixture, pact_id: &BytesN<32>, attestation: &VerdictAttestation, expected: Error) {
    let signature = f.sign(attestation);
    assert_eq!(
        f.pact.try_record_verdict(pact_id, attestation, &signature),
        Err(Ok(expected)),
        "a {expected:?}-worthy attestation was accepted"
    );
    assert_untouched(f, pact_id);
}

/// Submits `attestation` under a signature that covers something else. The contract reads the
/// payload first, so a mismatch that survives payload validation dies in `ed25519_verify`, which
/// traps instead of returning: the observable result is an abort, never a state change.
fn trap(
    f: &Fixture,
    pact_id: &BytesN<32>,
    attestation: &VerdictAttestation,
    signature: &BytesN<64>,
) {
    assert!(
        matches!(
            f.pact.try_record_verdict(pact_id, attestation, signature),
            Err(Err(_))
        ),
        "a signature over other bytes was accepted"
    );
    assert_untouched(f, pact_id);
}

#[test]
fn a_matching_signed_attestation_is_accepted() {
    // The control: without this, every rejection below could be a broken fixture.
    let f = Fixture::new();
    let pact_id = f.open(1);
    let attestation = f.attestation(&pact_id, Verdict::Allow, CAP / 2);
    let signature = f.sign(&attestation);
    f.pact.record_verdict(&pact_id, &attestation, &signature);
    let published = pact_events_published(&f);

    let pact = f.pact.get_pact(&pact_id);
    assert_eq!(pact.state, PactState::Allowed);
    assert_eq!(pact.allowed_amount, CAP / 2);
    assert_eq!(pact.envelope_hash, Some(f.condition_hash(0xee)));
    assert_eq!(published, 1);
}

#[test]
fn an_attestation_signed_for_another_pact_is_refused() {
    // Same buyer, seller and condition, different nonce, so the two ids differ only by the
    // binding #126 added: Pact A's valid verdict must not fund Pact B.
    let f = Fixture::new();
    let pact_a = f.open(1);
    let pact_b = f.open(2);
    let attestation = f.attestation(&pact_a, Verdict::Allow, CAP);
    let signature = f.sign(&attestation);

    assert_eq!(
        f.pact.try_record_verdict(&pact_b, &attestation, &signature),
        Err(Ok(Error::AttestationMismatch)),
        "a verdict replayed onto another pact was accepted"
    );
    assert_untouched(&f, &pact_b);
    assert_untouched(&f, &pact_a);
}

#[test]
fn an_attestation_naming_another_condition_is_refused() {
    let f = Fixture::new();
    let pact_id = f.open(1);
    let mut attestation = f.attestation(&pact_id, Verdict::Allow, CAP / 2);
    attestation.condition_hash = f.condition_hash(2);

    refuse(&f, &pact_id, &attestation, Error::AttestationMismatch);
}

#[test]
fn an_envelope_hash_changed_after_signing_traps() {
    let f = Fixture::new();
    let pact_id = f.open(1);
    let attestation = f.attestation(&pact_id, Verdict::Allow, CAP / 2);
    let signature = f.sign(&attestation);
    let mut tampered = attestation.clone();
    tampered.envelope_hash = f.condition_hash(0xef);

    trap(&f, &pact_id, &tampered, &signature);
}

#[test]
fn a_verdict_enum_changed_after_signing_is_refused() {
    // Flipping ALLOW to DENY leaves `amount` non-zero, so the amount rule rejects before the
    // signature is consulted. Either way the seller cannot convert an ALLOW into a DENY.
    let f = Fixture::new();
    let pact_id = f.open(1);
    let allow = f.attestation(&pact_id, Verdict::Allow, CAP / 2);
    let signature = f.sign(&allow);
    let mut swapped = allow.clone();
    swapped.verdict = Verdict::Deny;

    assert_eq!(
        f.pact.try_record_verdict(&pact_id, &swapped, &signature),
        Err(Ok(Error::InvalidAmount)),
        "a verdict swap kept its amount and passed"
    );
    assert_untouched(&f, &pact_id);
}

#[test]
fn a_verdict_and_amount_swap_signed_as_allow_traps() {
    // The version of the swap that passes payload validation: DENY with `amount = 0` is
    // self-consistent, so only the digest still binds the verdict field.
    let f = Fixture::new();
    let pact_id = f.open(1);
    let allow = f.attestation(&pact_id, Verdict::Allow, CAP / 2);
    let signature = f.sign(&allow);
    let mut swapped = allow.clone();
    swapped.verdict = Verdict::Deny;
    swapped.amount = 0;

    trap(&f, &pact_id, &swapped, &signature);
}

#[test]
fn a_deny_with_a_nonzero_amount_is_refused() {
    let f = Fixture::new();
    let pact_id = f.open(1);
    let attestation = f.attestation(&pact_id, Verdict::Deny, 1);

    refuse(&f, &pact_id, &attestation, Error::InvalidAmount);
}

#[test]
fn an_allow_above_the_cap_is_refused() {
    let f = Fixture::new();
    let pact_id = f.open(1);
    let attestation = f.attestation(&pact_id, Verdict::Allow, CAP + 1);

    refuse(&f, &pact_id, &attestation, Error::InvalidAmount);
}

#[test]
fn an_allow_at_exactly_the_cap_is_accepted() {
    let f = Fixture::new();
    let pact_id = f.open(1);
    let attestation = f.attestation(&pact_id, Verdict::Allow, CAP);

    f.pact
        .record_verdict(&pact_id, &attestation, &f.sign(&attestation));

    assert_eq!(f.pact.get_pact(&pact_id).allowed_amount, CAP);
}

#[test]
fn an_issued_ledger_before_the_pact_opened_is_refused() {
    let f = Fixture::new();
    let pact_id = f.open(1);
    let mut attestation = f.attestation(&pact_id, Verdict::Allow, CAP / 2);
    attestation.issued_ledger = START_LEDGER - 1;

    refuse(&f, &pact_id, &attestation, Error::AttestationMismatch);
}

#[test]
fn an_issued_ledger_in_the_future_is_refused() {
    let f = Fixture::new();
    let pact_id = f.open(1);
    let mut attestation = f.attestation(&pact_id, Verdict::Allow, CAP / 2);
    attestation.issued_ledger = f.now() + 1;

    refuse(&f, &pact_id, &attestation, Error::AttestationMismatch);
}

#[test]
fn an_issued_ledger_on_the_opening_ledger_is_accepted() {
    // The bound is inclusive on both ends: a verifier that ruled in the same ledger the escrow
    // landed in is legitimate.
    let f = Fixture::new();
    let pact_id = f.open(1);
    let mut attestation = f.attestation(&pact_id, Verdict::Allow, CAP / 2);
    attestation.issued_ledger = f.pact.get_pact(&pact_id).opened_ledger;

    f.pact
        .record_verdict(&pact_id, &attestation, &f.sign(&attestation));

    assert_eq!(f.pact.get_pact(&pact_id).state, PactState::Allowed);
}

#[test]
fn rejections_do_not_burn_the_single_attestation_slot() {
    // Invariant 5 allows one verdict per pact. Five refusals must leave that slot intact, or a
    // garbled replay could silently lock a buyer's escrow until the deadline.
    let f = Fixture::new();
    let pact_id = f.open(1);

    let mut wrong_condition = f.attestation(&pact_id, Verdict::Allow, CAP / 2);
    wrong_condition.condition_hash = f.condition_hash(2);
    refuse(&f, &pact_id, &wrong_condition, Error::AttestationMismatch);
    refuse(
        &f,
        &pact_id,
        &f.attestation(&pact_id, Verdict::Deny, 1),
        Error::InvalidAmount,
    );
    let mut stale = f.attestation(&pact_id, Verdict::Allow, CAP / 2);
    stale.issued_ledger = START_LEDGER - 1;
    refuse(&f, &pact_id, &stale, Error::AttestationMismatch);
    let forged = f.sign(&f.attestation(&f.condition_hash(0xbb), Verdict::Allow, CAP));
    trap(
        &f,
        &pact_id,
        &f.attestation(&pact_id, Verdict::Allow, CAP),
        &forged,
    );
    let other = f.attestation(&f.condition_hash(0xcc), Verdict::Allow, CAP);
    refuse(&f, &pact_id, &other, Error::AttestationMismatch);

    let good = f.attestation(&pact_id, Verdict::Allow, CAP / 4);
    f.pact.record_verdict(&pact_id, &good, &f.sign(&good));
    assert_eq!(f.pact.get_pact(&pact_id).allowed_amount, CAP / 4);
}

#[test]
fn a_second_verdict_after_an_accepted_one_is_refused() {
    let f = Fixture::new();
    let pact_id = f.open(1);
    f.verdict(&pact_id, Verdict::Allow, CAP / 2);
    let again = f.attestation(&pact_id, Verdict::Deny, 0);
    let signature = f.sign(&again);

    assert_eq!(
        f.pact.try_record_verdict(&pact_id, &again, &signature),
        Err(Ok(Error::InvalidState)),
        "a pact took two verdicts"
    );
    assert_eq!(pact_events_published(&f), 0);
    let pact = f.pact.get_pact(&pact_id);
    assert_eq!(pact.state, PactState::Allowed);
    assert_eq!(pact.allowed_amount, CAP / 2);
}

#[test]
fn a_rotated_verifier_key_does_not_revalidate_an_open_pact() {
    // The pact keeps the key snapshotted at open (invariant 6), so a verdict signed by the new
    // verifier still fails on an older pact even though the payload matches.
    let f = Fixture::new();
    let pact_id = f.open(1);
    let successor = signing_key(8);
    f.pact.set_verifier(&public_key(&f.env, &successor));
    let attestation = f.attestation(&pact_id, Verdict::Allow, CAP / 2);

    assert_eq!(
        pact_events_published(&f),
        1,
        "set_verifier emits verifier_set"
    );
    trap(
        &f,
        &pact_id,
        &attestation,
        &f.sign_with(&successor, &attestation),
    );
}
