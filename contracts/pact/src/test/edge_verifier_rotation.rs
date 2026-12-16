//! Edge tests: verifier key rotation snapshot isolation across active pacts (#130).

use soroban_sdk::{
    testutils::{MockAuth, MockAuthInvoke},
    Address, BytesN, IntoVal,
};

use super::*;
use crate::{PactState, Verdict};

fn try_record_with(
    f: &Fixture,
    key: &SigningKey,
    pact_id: &BytesN<32>,
    verdict: Verdict,
    amount: i128,
) -> bool {
    let attestation = f.attestation(pact_id, verdict, amount);
    let signature = f.sign_with(key, &attestation);
    f.pact
        .try_record_verdict(pact_id, &attestation, &signature)
        .is_ok()
}

fn record_with(
    f: &Fixture,
    key: &SigningKey,
    pact_id: &BytesN<32>,
    verdict: Verdict,
    amount: i128,
) {
    let attestation = f.attestation(pact_id, verdict, amount);
    let signature = f.sign_with(key, &attestation);
    f.pact.record_verdict(pact_id, &attestation, &signature);
}

fn assert_wrong_keys_rejected(f: &Fixture, pacts: &[&BytesN<32>], wrong: &[&SigningKey]) {
    for pact_id in pacts {
        for key in wrong {
            for (verdict, amount) in [(Verdict::Allow, CAP), (Verdict::Deny, 0)] {
                assert!(!try_record_with(f, key, pact_id, verdict, amount));
                assert_eq!(f.pact.get_pact(pact_id).state, PactState::Funded);
            }
        }
    }
}

#[test]
fn rotation_isolates_active_pacts_across_three_verifier_keys() {
    let f = Fixture::new();
    let v1 = signing_key(7);
    let v2 = signing_key(10);
    let v3 = signing_key(11);
    let v1_pub = public_key(&f.env, &v1);
    let v2_pub = public_key(&f.env, &v2);
    let v3_pub = public_key(&f.env, &v3);

    // V1 era.
    let p1 = f.open(1);
    let p2 = f.open(2);
    assert_eq!(f.pact.get_config().verifier, v1_pub);
    assert_eq!(f.pact.get_pact(&p1).verifier, v1_pub);
    assert_eq!(f.pact.get_pact(&p2).verifier, v1_pub);

    // Rotate to V2.
    f.pact.set_verifier(&v2_pub);
    assert_eq!(f.pact.get_config().verifier, v2_pub);
    let p3 = f.open(3);
    let p4 = f.open(4);
    assert_eq!(f.pact.get_pact(&p3).verifier, v2_pub);
    assert_eq!(f.pact.get_pact(&p4).verifier, v2_pub);
    assert_eq!(f.pact.get_pact(&p1).verifier, v1_pub);
    assert_eq!(f.pact.get_pact(&p2).verifier, v1_pub);

    // Rotate to V3.
    f.pact.set_verifier(&v3_pub);
    assert_eq!(f.pact.get_config().verifier, v3_pub);
    let p5 = f.open(5);
    let p6 = f.open(6);
    assert_eq!(f.pact.get_pact(&p5).verifier, v3_pub);
    assert_eq!(f.pact.get_pact(&p6).verifier, v3_pub);

    // Earlier snapshots were untouched by later rotations.
    assert_eq!(f.pact.get_pact(&p1).verifier, v1_pub);
    assert_eq!(f.pact.get_pact(&p2).verifier, v1_pub);
    assert_eq!(f.pact.get_pact(&p3).verifier, v2_pub);
    assert_eq!(f.pact.get_pact(&p4).verifier, v2_pub);

    // Each era rejects every other key for ALLOW and DENY.
    assert_wrong_keys_rejected(&f, &[&p1, &p2], &[&v2, &v3]);
    assert_wrong_keys_rejected(&f, &[&p3, &p4], &[&v1, &v3]);
    assert_wrong_keys_rejected(&f, &[&p5, &p6], &[&v1, &v2]);

    // Each pact accepts only its snapshotted key.
    record_with(&f, &v1, &p1, Verdict::Allow, CAP);
    record_with(&f, &v1, &p2, Verdict::Deny, 0);
    record_with(&f, &v2, &p3, Verdict::Allow, CAP);
    record_with(&f, &v2, &p4, Verdict::Deny, 0);
    record_with(&f, &v3, &p5, Verdict::Allow, CAP);
    record_with(&f, &v3, &p6, Verdict::Deny, 0);

    assert_eq!(f.pact.get_pact(&p1).state, PactState::Allowed);
    assert_eq!(f.pact.get_pact(&p2).state, PactState::Denied);
    assert_eq!(f.pact.get_pact(&p3).state, PactState::Allowed);
    assert_eq!(f.pact.get_pact(&p4).state, PactState::Denied);
    assert_eq!(f.pact.get_pact(&p5).state, PactState::Allowed);
    assert_eq!(f.pact.get_pact(&p6).state, PactState::Denied);
    assert_eq!(f.escrow_balance(), 6 * CAP);
}

#[test]
fn non_admin_cannot_rotate_verifier() {
    let f = Fixture::new();
    let before = f.pact.get_config().verifier;
    let outsider = Address::generate(&f.env);
    let attacker_key = public_key(&f.env, &signing_key(12));

    // No authorization at all fails closed.
    f.env.mock_auths(&[]);
    assert!(f.pact.try_set_verifier(&attacker_key).is_err());
    assert_eq!(f.pact.get_config().verifier, before);

    // Buyer, seller and an unrelated address are all rejected.
    for caller in [&f.buyer, &f.seller, &outsider] {
        f.env.mock_auths(&[MockAuth {
            address: caller,
            invoke: &MockAuthInvoke {
                contract: &f.pact.address,
                fn_name: "set_verifier",
                args: (attacker_key.clone(),).into_val(&f.env),
                sub_invokes: &[],
            },
        }]);
        assert!(f.pact.try_set_verifier(&attacker_key).is_err());
        assert_eq!(f.pact.get_config().verifier, before);
    }

    // The admin still can, and the recorded auth is the admin's.
    f.env.mock_all_auths();
    f.pact.set_verifier(&attacker_key);
    assert_eq!(f.env.auths()[0].0, f.admin);
    assert_eq!(f.pact.get_config().verifier, attacker_key);
}

#[test]
fn rotating_back_to_previous_key_only_affects_new_pacts() {
    let f = Fixture::new();
    let v1 = signing_key(7);
    let v2 = signing_key(10);
    let v3 = signing_key(11);
    let v1_pub = public_key(&f.env, &v1);
    let v2_pub = public_key(&f.env, &v2);
    let v3_pub = public_key(&f.env, &v3);

    let old_v1 = f.open(1);
    f.pact.set_verifier(&v2_pub);
    let on_v2 = f.open(2);
    f.pact.set_verifier(&v3_pub);
    let on_v3 = f.open(3);

    // Rotate back to a key that was already used.
    f.pact.set_verifier(&v1_pub);
    assert_eq!(f.pact.get_config().verifier, v1_pub);
    let new_v1 = f.open(4);
    assert_eq!(f.pact.get_pact(&new_v1).verifier, v1_pub);

    // New V1 pact rejects V2 and V3; V2/V3 pacts reject the now-current V1.
    assert_wrong_keys_rejected(&f, &[&new_v1], &[&v2, &v3]);
    assert_wrong_keys_rejected(&f, &[&on_v2, &on_v3], &[&v1]);
    // The original V1 pact still accepts V1 and rejects V2/V3.
    assert_wrong_keys_rejected(&f, &[&old_v1], &[&v2, &v3]);

    record_with(&f, &v1, &old_v1, Verdict::Allow, CAP);
    record_with(&f, &v2, &on_v2, Verdict::Allow, CAP);
    record_with(&f, &v3, &on_v3, Verdict::Allow, CAP);
    record_with(&f, &v1, &new_v1, Verdict::Allow, CAP);
    assert_eq!(f.pact.get_pact(&old_v1).state, PactState::Allowed);
    assert_eq!(f.pact.get_pact(&on_v2).state, PactState::Allowed);
    assert_eq!(f.pact.get_pact(&on_v3).state, PactState::Allowed);
    assert_eq!(f.pact.get_pact(&new_v1).state, PactState::Allowed);
    assert_eq!(f.escrow_balance(), 4 * CAP);
}

#[test]
fn set_verifier_with_same_key_is_noop_for_existing_pacts() {
    let f = Fixture::new();
    let v1_pub = public_key(&f.env, &f.verifier);
    let pact_id = f.open(1);
    let before = f.pact.get_pact(&pact_id);

    f.pact.set_verifier(&v1_pub);
    assert_eq!(f.env.auths()[0].0, f.admin);
    assert_eq!(f.pact.get_config().verifier, v1_pub);
    assert_eq!(f.pact.get_pact(&pact_id), before);

    f.verdict(&pact_id, Verdict::Allow, CAP);
    assert_eq!(f.pact.get_pact(&pact_id).state, PactState::Allowed);
}
