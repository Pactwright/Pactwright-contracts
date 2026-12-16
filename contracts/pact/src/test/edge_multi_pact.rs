//! Edge tests: multi-pact concurrent lifecycle isolation for shared buyer and seller (#129).

use soroban_sdk::BytesN;

use super::*;
use crate::{Error, PactState, Silence, Verdict};

fn open_pact(
    f: &Fixture,
    nonce: u64,
    cap: i128,
    silence: Silence,
    verdict_deadline: u32,
    settle_deadline: u32,
) -> BytesN<32> {
    let mut params = f.params(nonce);
    params.cap = cap;
    params.silence = silence;
    params.verdict_deadline = verdict_deadline;
    params.settle_deadline = settle_deadline;
    f.pact.open(&params)
}

#[test]
fn concurrent_pacts_isolate_state_and_balances() {
    let f = Fixture::new();
    let base = f.now();

    let p1 = open_pact(&f, 1, CAP, Silence::Refund, base + 100, base + 500);
    let p2 = open_pact(&f, 2, 2 * CAP, Silence::Pay, base + 110, base + 600);
    let p3 = open_pact(&f, 3, 3 * CAP, Silence::Refund, base + 120, base + 700);
    let mut meter_params = f.metered_params(4);
    meter_params.cap = 4 * CAP;
    meter_params.verdict_deadline = base + 130;
    meter_params.settle_deadline = base + 800;
    let p4 = f.pact.open(&meter_params);
    let p5 = open_pact(&f, 5, 5 * CAP, Silence::Pay, base + 140, base + 4000);
    let p6 = open_pact(&f, 6, 6 * CAP, Silence::Refund, base + 150, base + 900);

    assert_eq!(f.escrow_balance(), 21 * CAP);
    assert_eq!(f.balance(&f.buyer), FUNDS - 21 * CAP);
    assert_eq!(f.balance(&f.seller), 0);

    // Pact 1: ALLOW verdict then partial settle.
    f.verdict(&p1, Verdict::Allow, CAP / 2);
    f.pact.settle(&p1, &(CAP / 2));
    let pact = f.pact.get_pact(&p1);
    assert_eq!(pact.state, PactState::Settled);
    assert_eq!(pact.paid_to_seller, CAP / 2);
    assert_eq!(pact.returned_to_buyer, CAP - CAP / 2);
    assert_eq!(f.escrow_balance(), 20 * CAP);
    assert_eq!(f.balance(&f.seller), CAP / 2);
    for id in [&p2, &p3, &p4, &p5, &p6] {
        assert_eq!(f.pact.get_pact(id).state, PactState::Funded);
    }

    // Pact 2: DENY verdict then release to the buyer.
    f.verdict(&p2, Verdict::Deny, 0);
    assert_eq!(f.pact.get_pact(&p2).state, PactState::Denied);
    for id in [&p1, &p3, &p4, &p5, &p6] {
        assert_ne!(f.pact.get_pact(id).state, PactState::Denied);
    }
    f.pact.release(&p2);
    let pact = f.pact.get_pact(&p2);
    assert_eq!(pact.state, PactState::Released);
    assert_eq!(pact.paid_to_seller, 0);
    assert_eq!(pact.returned_to_buyer, 2 * CAP);
    assert_eq!(f.escrow_balance(), 18 * CAP);
    assert_eq!(f.pact.get_pact(&p1).state, PactState::Settled);

    // Pact 4: metered pact settled with a signed usage voucher.
    let units = 500u32;
    let signature = f.sign_usage(&p4, units);
    f.pact.close_meter(&p4, &units, &signature);
    let pact = f.pact.get_pact(&p4);
    assert_eq!(pact.state, PactState::Settled);
    assert_eq!(pact.allowed_amount, 500_000);
    assert_eq!(pact.paid_to_seller, 500_000);
    assert_eq!(pact.returned_to_buyer, 4 * CAP - 500_000);
    assert_eq!(f.escrow_balance(), 14 * CAP);
    for id in [&p3, &p5, &p6] {
        assert_eq!(f.pact.get_pact(id).state, PactState::Funded);
    }

    // Past pact 6's verdict deadline: only pact 6 can be released by silence; pact 5
    // (Silence::Pay) is still not releasable and stays Funded.
    f.advance_to(base + 151);
    assert_eq!(f.pact.try_release(&p5), Err(Ok(Error::NotReleasable)));
    f.pact.release(&p6);
    let pact = f.pact.get_pact(&p6);
    assert_eq!(pact.state, PactState::Released);
    assert_eq!(pact.paid_to_seller, 0);
    assert_eq!(pact.returned_to_buyer, 6 * CAP);
    assert_eq!(f.pact.get_pact(&p3).state, PactState::Funded);
    assert_eq!(f.pact.get_pact(&p5).state, PactState::Funded);
    assert_eq!(f.escrow_balance(), 8 * CAP);

    // Past pact 3's settle deadline: release by deadline; pact 5 is still active.
    f.advance_to(base + 701);
    f.pact.release(&p3);
    let pact = f.pact.get_pact(&p3);
    assert_eq!(pact.state, PactState::Released);
    assert_eq!(pact.returned_to_buyer, 3 * CAP);
    assert_eq!(f.pact.get_pact(&p5).state, PactState::Funded);
    assert_eq!(f.pact.get_pact(&p5).paid_to_seller, 0);
    assert_eq!(f.pact.get_pact(&p5).returned_to_buyer, 0);
    assert_eq!(f.pact.try_release(&p5), Err(Ok(Error::NotReleasable)));
    assert_eq!(f.escrow_balance(), 5 * CAP);

    // Earlier terminal pacts were unaffected by later actions.
    assert_eq!(f.pact.get_pact(&p1).state, PactState::Settled);
    assert_eq!(f.pact.get_pact(&p2).state, PactState::Released);
    assert_eq!(f.pact.get_pact(&p4).state, PactState::Settled);

    // Escrowed balance equals the exact sum of caps over non-terminal pacts.
    let mut open_caps = 0i128;
    for id in [&p1, &p2, &p3, &p4, &p5, &p6] {
        let pact = f.pact.get_pact(id);
        if !pact.state.is_terminal() {
            open_caps += pact.cap;
        }
    }
    assert_eq!(open_caps, 5 * CAP);
    assert_eq!(f.escrow_balance(), open_caps);
    assert_eq!(
        f.balance(&f.buyer) + f.balance(&f.seller) + f.escrow_balance(),
        FUNDS
    );
}

#[test]
fn reusing_pact_identity_fails_while_active_and_after_terminal() {
    let f = Fixture::new();
    let params = f.params(42);
    let pact_id = f.pact.open(&params);
    assert_eq!(f.pact.try_open(&params), Err(Ok(Error::AlreadyExists)));

    let mut changed = params.clone();
    changed.cap = 2 * CAP;
    changed.silence = Silence::Pay;
    assert_eq!(f.pact.try_open(&changed), Err(Ok(Error::AlreadyExists)));

    // After the pact reaches a terminal state the identity is still consumed.
    f.verdict(&pact_id, Verdict::Allow, CAP);
    f.pact.settle(&pact_id, &CAP);
    assert_eq!(f.pact.get_pact(&pact_id).state, PactState::Settled);
    assert_eq!(f.pact.try_open(&params), Err(Ok(Error::AlreadyExists)));
    assert_eq!(f.escrow_balance(), 0);

    // A different condition hash or nonce yields a distinct pact.
    let mut other_condition = params.clone();
    other_condition.condition_hash = f.condition_hash(2);
    let other_cond_id = f.pact.open(&other_condition);
    assert_ne!(other_cond_id, pact_id);
    let other_nonce_id = f.open(43);
    assert_ne!(other_nonce_id, pact_id);
    assert_eq!(f.escrow_balance(), 2 * CAP);
}

#[test]
fn interleaved_set_verifier_keeps_existing_pacts_pinned() {
    let f = Fixture::new();
    let base = f.now();
    let v2 = signing_key(10);
    let v2_pub = public_key(&f.env, &v2);
    let v1_pub = public_key(&f.env, &f.verifier);

    let before = open_pact(&f, 1, CAP, Silence::Refund, base + 120, base + 720);
    f.pact.set_verifier(&v2_pub);
    let after = open_pact(&f, 2, CAP, Silence::Pay, base + 120, base + 720);

    assert_eq!(f.pact.get_config().verifier, v2_pub);
    assert_eq!(f.pact.get_pact(&before).verifier, v1_pub);
    assert_eq!(f.pact.get_pact(&after).verifier, v2_pub);

    // V2 cannot decide the pact opened before rotation, for ALLOW or DENY.
    for (verdict, amount) in [(Verdict::Allow, CAP), (Verdict::Deny, 0)] {
        let attestation = f.attestation(&before, verdict, amount);
        let signature = f.sign_with(&v2, &attestation);
        assert!(f
            .pact
            .try_record_verdict(&before, &attestation, &signature)
            .is_err());
        assert_eq!(f.pact.get_pact(&before).state, PactState::Funded);
    }
    f.verdict(&before, Verdict::Allow, CAP);
    assert_eq!(f.pact.get_pact(&before).state, PactState::Allowed);

    // V1 cannot decide the pact opened after rotation.
    for (verdict, amount) in [(Verdict::Allow, CAP), (Verdict::Deny, 0)] {
        let attestation = f.attestation(&after, verdict, amount);
        let signature = f.sign(&attestation);
        assert!(f
            .pact
            .try_record_verdict(&after, &attestation, &signature)
            .is_err());
        assert_eq!(f.pact.get_pact(&after).state, PactState::Funded);
    }
    let deny = f.attestation(&after, Verdict::Deny, 0);
    let new_sig = f.sign_with(&v2, &deny);
    f.pact.record_verdict(&after, &deny, &new_sig);
    assert_eq!(f.pact.get_pact(&after).state, PactState::Denied);
    assert_eq!(f.pact.get_pact(&before).state, PactState::Allowed);
    assert_eq!(f.escrow_balance(), 2 * CAP);
}
