//! Every entrypoint × every reachable error (ROADMAP C-09).

use ed25519_dalek::Signer;
use soroban_sdk::BytesN;

use super::*;
use crate::{Error, PactState, Verdict};

// ---------------------------------------------------------------- open

#[test]
fn open_moves_cap_into_escrow() {
    let f = Fixture::new();
    let pact_id = f.open(1);

    assert_eq!(f.escrow_balance(), CAP);
    assert_eq!(f.balance(&f.buyer), FUNDS - CAP);
    let pact = f.pact.get_pact(&pact_id);
    assert_eq!(pact.state, PactState::Funded);
    assert_eq!(pact.cap, CAP);
    assert_eq!(pact.opened_ledger, START_LEDGER);
    assert_eq!(pact.verifier, public_key(&f.env, &f.verifier));
}

#[test]
fn open_requires_buyer_auth() {
    let f = Fixture::new();
    f.open(1);
    let auths = f.env.auths();
    assert_eq!(auths[0].0, f.buyer);
}

#[test]
fn open_returns_deterministic_pact_id() {
    let f = Fixture::new();
    let params = f.params(42);
    let expected = hashing::pact_id(
        &f.env,
        &f.pact.address,
        &params.buyer,
        &params.seller,
        params.nonce,
        &params.condition_hash,
    );
    assert_eq!(f.pact.open(&params), expected);
}

/// Audit finding H-02 (ADR-027): the same buyer, seller, nonce and condition on another
/// deployment (another instance, or another network, whose contract address differs) must not
/// produce the same `pact_id`, or a verdict signed for one could be replayed on the other.
#[test]
fn pact_id_differs_across_deployments() {
    let f = Fixture::new();
    let other = f.second_deployment();
    let params = f.params(42);
    let here = f.pact.open(&params);
    let there = other.open(&params);
    assert_ne!(here, there);
    assert_eq!(
        there,
        hashing::pact_id(
            &f.env,
            &other.address,
            &params.buyer,
            &params.seller,
            params.nonce,
            &params.condition_hash,
        )
    );
}

/// H-02: a verdict the verifier signed for one deployment is refused by another that holds a
/// pact with identical terms.
#[test]
fn verdict_cannot_be_replayed_on_another_deployment() {
    let f = Fixture::new();
    let other = f.second_deployment();
    let params = f.params(42);
    let here = f.pact.open(&params);
    let there = other.open(&params);

    let attestation = f.attestation(&here, Verdict::Deny, 0);
    let signature = f.sign(&attestation);
    // Under the replayed pact's own id the attestation names the wrong pact ...
    assert_eq!(
        other.try_record_verdict(&there, &attestation, &signature),
        Err(Ok(Error::AttestationMismatch))
    );
    // ... and under the original id the pact does not exist there.
    assert_eq!(
        other.try_record_verdict(&here, &attestation, &signature),
        Err(Ok(Error::PactNotFound))
    );
    // The original deployment still accepts it.
    f.pact.record_verdict(&here, &attestation, &signature);
}

/// Internal review M-03 (ADR-029): the admin rotating the verifier ahead of a pending `open`
/// makes that `open` fail instead of snapshotting a key the buyer never agreed to.
#[test]
fn open_rejects_a_verifier_other_than_the_configured_one() {
    let f = Fixture::new();
    let params = f.params(1);
    let attacker = public_key(&f.env, &signing_key(66));
    f.pact.set_verifier(&attacker);
    assert_eq!(f.pact.try_open(&params), Err(Ok(Error::VerifierMismatch)));
    assert_eq!(f.escrow_balance(), 0);

    // Opened with the key the buyer names, the pact snapshots exactly that key.
    let mut agreed = f.params(2);
    agreed.verifier = attacker.clone();
    let pact_id = f.pact.open(&agreed);
    assert_eq!(f.pact.get_pact(&pact_id).verifier, attacker);
}

#[test]
fn open_rejects_zero_cap() {
    let f = Fixture::new();
    let mut params = f.params(1);
    params.cap = 0;
    assert_eq!(f.pact.try_open(&params), Err(Ok(Error::InvalidAmount)));
}

#[test]
fn open_rejects_non_positive_unit_price() {
    let f = Fixture::new();
    let mut params = f.metered_params(1);
    if let Metering::Units(terms) = &mut params.meter {
        terms.unit_price = 0;
    }
    assert_eq!(f.pact.try_open(&params), Err(Ok(Error::InvalidAmount)));
}

#[test]
fn open_accepts_metered_pact() {
    let f = Fixture::new();
    let pact_id = f.pact.open(&f.metered_params(1));
    assert_eq!(f.escrow_balance(), CAP);
    assert!(matches!(
        f.pact.get_pact(&pact_id).meter,
        Metering::Units(_)
    ));
}

#[test]
fn open_rejects_self_dealing() {
    let f = Fixture::new();
    let mut params = f.params(1);
    params.seller = params.buyer.clone();
    assert_eq!(f.pact.try_open(&params), Err(Ok(Error::SelfDealing)));
}

#[test]
fn open_rejects_bad_deadlines() {
    let f = Fixture::new();
    let now = f.now();

    let mut past = f.params(1);
    past.verdict_deadline = now;
    assert_eq!(f.pact.try_open(&past), Err(Ok(Error::BadDeadlines)));

    let mut inverted = f.params(2);
    inverted.verdict_deadline = now + 100;
    inverted.settle_deadline = now + 99;
    assert_eq!(f.pact.try_open(&inverted), Err(Ok(Error::BadDeadlines)));

    let mut equal = f.params(3);
    equal.verdict_deadline = now + 100;
    equal.settle_deadline = now + 100;
    assert_eq!(f.pact.try_open(&equal), Err(Ok(Error::BadDeadlines)));

    let mut too_long = f.params(4);
    too_long.settle_deadline = now + MAX_PACT_LEDGERS + 1;
    assert_eq!(f.pact.try_open(&too_long), Err(Ok(Error::BadDeadlines)));
}

#[test]
#[should_panic(expected = "Error(Contract, #7)")]
fn constructor_rejects_zero_max_pact_ledgers() {
    let env = Env::default();
    env.mock_all_auths();
    let admin = Address::generate(&env);
    let token = Address::generate(&env);
    let verifier = public_key(&env, &signing_key(1));
    env.register(crate::PactContract, (admin, token, verifier, 0u32));
}

#[test]
fn open_rejects_reused_pact_id() {
    let f = Fixture::new();
    f.open(1);
    assert_eq!(f.pact.try_open(&f.params(1)), Err(Ok(Error::AlreadyExists)));
}

#[test]
fn open_fails_when_buyer_cannot_fund() {
    let f = Fixture::new();
    let mut params = f.params(1);
    params.cap = FUNDS + 1;
    assert!(f.pact.try_open(&params).is_err());
    assert_eq!(f.escrow_balance(), 0);
}

// ---------------------------------------------------------------- record_verdict

#[test]
fn record_verdict_allow_sets_allowed_amount() {
    let f = Fixture::new();
    let pact_id = f.open(1);
    f.verdict(&pact_id, Verdict::Allow, CAP / 2);

    let pact = f.pact.get_pact(&pact_id);
    assert_eq!(pact.state, PactState::Allowed);
    assert_eq!(pact.allowed_amount, CAP / 2);
    assert_eq!(
        pact.envelope_hash,
        Some(BytesN::from_array(&f.env, &[0xee; 32]))
    );
}

#[test]
fn record_verdict_deny_sets_denied() {
    let f = Fixture::new();
    let pact_id = f.open(1);
    f.verdict(&pact_id, Verdict::Deny, 0);
    assert_eq!(f.pact.get_pact(&pact_id).state, PactState::Denied);
}

#[test]
fn record_verdict_rejects_unknown_pact() {
    let f = Fixture::new();
    let pact_id = BytesN::from_array(&f.env, &[9; 32]);
    let attestation = f.attestation(&pact_id, Verdict::Allow, CAP);
    let signature = f.sign(&attestation);
    assert_eq!(
        f.pact
            .try_record_verdict(&pact_id, &attestation, &signature),
        Err(Ok(Error::PactNotFound))
    );
}

#[test]
fn record_verdict_rejects_wrong_pact_id() {
    let f = Fixture::new();
    let pact_id = f.open(1);
    let other = f.open(2);
    let attestation = f.attestation(&other, Verdict::Allow, CAP);
    let signature = f.sign(&attestation);
    assert_eq!(
        f.pact
            .try_record_verdict(&pact_id, &attestation, &signature),
        Err(Ok(Error::AttestationMismatch))
    );
}

#[test]
fn record_verdict_rejects_wrong_condition_hash() {
    let f = Fixture::new();
    let pact_id = f.open(1);
    let mut attestation = f.attestation(&pact_id, Verdict::Allow, CAP);
    attestation.condition_hash = f.condition_hash(2);
    let signature = f.sign(&attestation);
    assert_eq!(
        f.pact
            .try_record_verdict(&pact_id, &attestation, &signature),
        Err(Ok(Error::AttestationMismatch))
    );
}

#[test]
fn record_verdict_rejects_issued_ledger_outside_pact_life() {
    let f = Fixture::new();
    let pact_id = f.open(1);
    for issued in [START_LEDGER - 1, START_LEDGER + 1] {
        let mut attestation = f.attestation(&pact_id, Verdict::Allow, CAP);
        attestation.issued_ledger = issued;
        let signature = f.sign(&attestation);
        assert_eq!(
            f.pact
                .try_record_verdict(&pact_id, &attestation, &signature),
            Err(Ok(Error::AttestationMismatch))
        );
    }
}

#[test]
fn record_verdict_rejects_bad_amounts() {
    let f = Fixture::new();
    let pact_id = f.open(1);
    for (verdict, amount) in [
        (Verdict::Allow, 0),
        (Verdict::Allow, CAP + 1),
        (Verdict::Deny, 1),
    ] {
        let attestation = f.attestation(&pact_id, verdict, amount);
        let signature = f.sign(&attestation);
        assert_eq!(
            f.pact
                .try_record_verdict(&pact_id, &attestation, &signature),
            Err(Ok(Error::InvalidAmount))
        );
    }
}

#[test]
fn record_verdict_rejects_bad_signature() {
    let f = Fixture::new();
    let pact_id = f.open(1);
    let attestation = f.attestation(&pact_id, Verdict::Allow, CAP);
    let forged = f.sign_with(&signing_key(8), &attestation);
    assert!(f
        .pact
        .try_record_verdict(&pact_id, &attestation, &forged)
        .is_err());
    assert_eq!(f.pact.get_pact(&pact_id).state, PactState::Funded);
}

#[test]
fn record_verdict_rejects_tampered_attestation() {
    let f = Fixture::new();
    let pact_id = f.open(1);
    let attestation = f.attestation(&pact_id, Verdict::Allow, CAP / 2);
    let signature = f.sign(&attestation);
    let mut tampered = attestation.clone();
    tampered.amount = CAP;
    assert!(f
        .pact
        .try_record_verdict(&pact_id, &tampered, &signature)
        .is_err());
}

#[test]
fn record_verdict_rejects_metered_pact() {
    let f = Fixture::new();
    let pact_id = f.pact.open(&f.metered_params(1));
    let attestation = f.attestation(&pact_id, Verdict::Allow, CAP);
    let signature = f.sign(&attestation);
    assert_eq!(
        f.pact
            .try_record_verdict(&pact_id, &attestation, &signature),
        Err(Ok(Error::IsMetered))
    );
}

// ---------------------------------------------------------------- settle

#[test]
fn settle_pays_seller_and_returns_rest() {
    let f = Fixture::new();
    let pact_id = f.open(1);
    f.verdict(&pact_id, Verdict::Allow, CAP);
    f.pact.settle(&pact_id, &(CAP * 3 / 4));

    assert_eq!(f.balance(&f.seller), CAP * 3 / 4);
    assert_eq!(f.balance(&f.buyer), FUNDS - CAP * 3 / 4);
    assert_eq!(f.escrow_balance(), 0);
    let pact = f.pact.get_pact(&pact_id);
    assert_eq!(pact.state, PactState::Settled);
    assert_eq!(pact.paid_to_seller, CAP * 3 / 4);
    assert_eq!(pact.returned_to_buyer, CAP / 4);
}

#[test]
fn settle_requires_seller_auth() {
    let f = Fixture::new();
    let pact_id = f.open(1);
    f.verdict(&pact_id, Verdict::Allow, CAP);
    f.pact.settle(&pact_id, &CAP);
    assert_eq!(f.env.auths()[0].0, f.seller);
}

#[test]
fn settle_rejects_actual_above_allowed() {
    let f = Fixture::new();
    let pact_id = f.open(1);
    f.verdict(&pact_id, Verdict::Allow, CAP / 2);
    assert_eq!(
        f.pact.try_settle(&pact_id, &(CAP / 2 + 1)),
        Err(Ok(Error::InvalidAmount))
    );
    assert_eq!(
        f.pact.try_settle(&pact_id, &0),
        Err(Ok(Error::InvalidAmount))
    );
}

#[test]
fn settle_rejects_funded_without_verdict() {
    let f = Fixture::new();
    let pact_id = f.open(1);
    assert_eq!(
        f.pact.try_settle(&pact_id, &CAP),
        Err(Ok(Error::InvalidState))
    );
}

#[test]
fn settle_rejects_denied_pact() {
    let f = Fixture::new();
    let pact_id = f.open(1);
    f.verdict(&pact_id, Verdict::Deny, 0);
    assert_eq!(
        f.pact.try_settle(&pact_id, &CAP),
        Err(Ok(Error::InvalidState))
    );
}

#[test]
fn settle_rejects_metered_pact() {
    let f = Fixture::new();
    let pact_id = f.pact.open(&f.metered_params(1));
    assert_eq!(f.pact.try_settle(&pact_id, &CAP), Err(Ok(Error::IsMetered)));
}

#[test]
fn settle_rejects_unknown_pact() {
    let f = Fixture::new();
    let pact_id = BytesN::from_array(&f.env, &[9; 32]);
    assert_eq!(
        f.pact.try_settle(&pact_id, &CAP),
        Err(Ok(Error::PactNotFound))
    );
}

// ---------------------------------------------------------------- release

#[test]
fn release_returns_escrow_after_deny() {
    let f = Fixture::new();
    let pact_id = f.open(1);
    f.verdict(&pact_id, Verdict::Deny, 0);
    f.pact.release(&pact_id);

    assert_eq!(f.balance(&f.buyer), FUNDS);
    assert_eq!(f.escrow_balance(), 0);
    let pact = f.pact.get_pact(&pact_id);
    assert_eq!(pact.state, PactState::Released);
    assert_eq!(pact.returned_to_buyer, CAP);
}

#[test]
fn release_needs_no_auth() {
    let f = Fixture::new();
    let pact_id = f.open(1);
    f.verdict(&pact_id, Verdict::Deny, 0);
    f.pact.release(&pact_id);
    assert!(f.env.auths().is_empty());
}

#[test]
fn release_rejects_allowed_before_deadline() {
    let f = Fixture::new();
    let pact_id = f.open(1);
    f.verdict(&pact_id, Verdict::Allow, CAP);
    assert_eq!(f.pact.try_release(&pact_id), Err(Ok(Error::NotReleasable)));
}

#[test]
fn release_rejects_funded_inside_verdict_window() {
    let f = Fixture::new();
    let pact_id = f.open(1);
    assert_eq!(f.pact.try_release(&pact_id), Err(Ok(Error::NotReleasable)));
}

#[test]
fn release_rejects_terminal_pact() {
    let f = Fixture::new();
    let pact_id = f.open(1);
    f.verdict(&pact_id, Verdict::Deny, 0);
    f.pact.release(&pact_id);
    assert_eq!(f.pact.try_release(&pact_id), Err(Ok(Error::InvalidState)));
}

#[test]
fn release_rejects_unknown_pact() {
    let f = Fixture::new();
    let pact_id = BytesN::from_array(&f.env, &[9; 32]);
    assert_eq!(f.pact.try_release(&pact_id), Err(Ok(Error::PactNotFound)));
}

// ---------------------------------------------------------------- admin and reads

#[test]
fn set_verifier_requires_admin() {
    let f = Fixture::new();
    let key = public_key(&f.env, &signing_key(8));
    f.pact.set_verifier(&key);
    assert_eq!(f.env.auths()[0].0, f.admin);
    assert_eq!(f.pact.get_config().verifier, key);
}

#[test]
fn set_verifier_fails_without_admin_auth() {
    let f = Fixture::new();
    f.env.set_auths(&[]);
    let key = public_key(&f.env, &signing_key(8));
    assert!(f.pact.try_set_verifier(&key).is_err());
}

#[test]
fn get_config_returns_constructor_values() {
    let f = Fixture::new();
    let config = f.pact.get_config();
    assert_eq!(config.admin, f.admin);
    assert_eq!(config.token, f.token.address);
    assert_eq!(config.max_pact_ledgers, MAX_PACT_LEDGERS);
}

#[test]
fn get_pact_rejects_unknown_pact() {
    let f = Fixture::new();
    let pact_id = BytesN::from_array(&f.env, &[9; 32]);
    assert_eq!(f.pact.try_get_pact(&pact_id), Err(Ok(Error::PactNotFound)));
}

#[test]
fn extend_pact_ttl_works_until_terminal() {
    let f = Fixture::new();
    let pact_id = f.open(1);
    f.pact.extend_pact_ttl(&pact_id);
    f.verdict(&pact_id, Verdict::Deny, 0);
    f.pact.release(&pact_id);
    assert_eq!(
        f.pact.try_extend_pact_ttl(&pact_id),
        Err(Ok(Error::InvalidState))
    );
}

// ---------------------------------------------------------------- close_meter (P7-01)

#[test]
fn close_meter_pays_units_and_returns_rest() {
    let f = Fixture::new();
    let pact_id = f.pact.open(&f.metered_params(1));
    let units = 2_500u32; // × unit_price 1_000 = 2_500_000
    f.pact
        .close_meter(&pact_id, &units, &f.sign_usage(&pact_id, units));

    assert_eq!(f.balance(&f.seller), 2_500_000);
    assert_eq!(f.balance(&f.buyer), FUNDS - 2_500_000);
    assert_eq!(f.escrow_balance(), 0);
    let pact = f.pact.get_pact(&pact_id);
    assert_eq!(pact.state, PactState::Settled);
    assert_eq!(pact.paid_to_seller + pact.returned_to_buyer, CAP);
}

#[test]
fn close_meter_with_zero_units_refunds_everything() {
    let f = Fixture::new();
    let pact_id = f.pact.open(&f.metered_params(1));
    f.pact.close_meter(&pact_id, &0, &f.sign_usage(&pact_id, 0));
    assert_eq!(f.balance(&f.buyer), FUNDS);
}

#[test]
fn close_meter_requires_seller_auth() {
    let f = Fixture::new();
    let pact_id = f.pact.open(&f.metered_params(1));
    f.pact.close_meter(&pact_id, &1, &f.sign_usage(&pact_id, 1));
    assert_eq!(f.env.auths()[0].0, f.seller);
}

#[test]
fn close_meter_rejects_bad_signature() {
    let f = Fixture::new();
    let pact_id = f.pact.open(&f.metered_params(1));
    let wrong_units = f.sign_usage(&pact_id, 5);
    assert!(f.pact.try_close_meter(&pact_id, &6, &wrong_units).is_err());
    let random = BytesN::from_array(&f.env, &[7; 64]);
    assert!(f.pact.try_close_meter(&pact_id, &5, &random).is_err());
    assert_eq!(f.escrow_balance(), CAP);
}

#[test]
fn close_meter_rejects_usage_above_cap() {
    let f = Fixture::new();
    let pact_id = f.pact.open(&f.metered_params(1));
    let units = (CAP / 1_000) as u32 + 1;
    assert_eq!(
        f.pact
            .try_close_meter(&pact_id, &units, &f.sign_usage(&pact_id, units)),
        Err(Ok(Error::InvalidAmount))
    );
}

#[test]
fn close_meter_rejects_verdict_pact() {
    let f = Fixture::new();
    let pact_id = f.open(1);
    assert_eq!(
        f.pact
            .try_close_meter(&pact_id, &1, &f.sign_usage(&pact_id, 1)),
        Err(Ok(Error::NotMetered))
    );
}

#[test]
fn close_meter_rejects_terminal_pact() {
    let f = Fixture::new();
    let pact_id = f.pact.open(&f.metered_params(1));
    f.pact.close_meter(&pact_id, &1, &f.sign_usage(&pact_id, 1));
    assert_eq!(
        f.pact
            .try_close_meter(&pact_id, &2, &f.sign_usage(&pact_id, 2)),
        Err(Ok(Error::InvalidState))
    );
}

#[test]
fn close_meter_rejects_after_settle_deadline() {
    let f = Fixture::new();
    let pact_id = f.pact.open(&f.metered_params(1));
    f.advance_to(START_LEDGER + SETTLE_LEDGERS + 1);
    assert_eq!(
        f.pact
            .try_close_meter(&pact_id, &1, &f.sign_usage(&pact_id, 1)),
        Err(Ok(Error::SettleWindowClosed))
    );
}

#[test]
fn usage_voucher_vector_signature_verifies_on_chain() {
    // The usage_voucher.json signer (seed 9) is the fixture's meter key; a voucher signed the
    // way the vectors describe settles on-chain.
    let f = Fixture::new();
    let pact_id = f.pact.open(&f.metered_params(1));
    let digest = hashing::usage_message(
        &f.env,
        &crate::UsageVoucher {
            pact_id: pact_id.clone(),
            units: 12,
        },
    );
    let signature = BytesN::from_array(&f.env, &signing_key(9).sign(&digest.to_array()).to_bytes());
    f.pact.close_meter(&pact_id, &12, &signature);
    assert_eq!(f.balance(&f.seller), 12_000);
}

/// Makes transfers to the buyer fail, as a buyer that removed its USDC trustline would.
fn block_buyer(f: &Fixture, blocked: bool) {
    use soroban_sdk::{testutils::IssuerFlags, token::StellarAssetClient};
    f.sac.issuer().set_flag(IssuerFlags::RevocableFlag);
    StellarAssetClient::new(&f.env, &f.token.address).set_authorized(&f.buyer, &!blocked);
}

/// ADR-028 (internal review 2026-12-05): a buyer that cannot receive the token used to make
/// `settle` fail, wait out the settle deadline, then `release` the whole cap. Now the seller is
/// paid, the buyer's share is held, and the pact is terminal.
#[test]
fn settle_pays_seller_and_holds_refund_when_buyer_cannot_receive() {
    let f = Fixture::new();
    let pact_id = f.open(1);
    f.verdict(&pact_id, Verdict::Allow, CAP / 2);
    let seller_before = f.balance(&f.seller);
    block_buyer(&f, true);

    f.pact.settle(&pact_id, &(CAP / 2));
    assert_eq!(f.balance(&f.seller), seller_before + CAP / 2);
    assert_eq!(f.pact.get_refund_owed(&pact_id), CAP / 2);
    assert_eq!(f.escrow_balance(), CAP / 2);
    let pact = f.pact.get_pact(&pact_id);
    assert_eq!(pact.state, PactState::Settled);
    assert_eq!(pact.paid_to_seller + pact.returned_to_buyer, CAP);

    // The old attack: past the deadline, release finds a terminal pact.
    f.advance_to(f.now() + SETTLE_LEDGERS + 1);
    block_buyer(&f, false);
    assert_eq!(f.pact.try_release(&pact_id), Err(Ok(Error::InvalidState)));

    // The buyer still gets exactly its share, once.
    let buyer_before = f.balance(&f.buyer);
    f.pact.claim_refund(&pact_id);
    assert_eq!(f.balance(&f.buyer), buyer_before + CAP / 2);
    assert_eq!(f.pact.get_refund_owed(&pact_id), 0);
    assert_eq!(f.escrow_balance(), 0);
    assert_eq!(
        f.pact.try_claim_refund(&pact_id),
        Err(Ok(Error::NothingToClaim))
    );
}

#[test]
fn close_meter_pays_seller_and_holds_refund_when_buyer_cannot_receive() {
    let f = Fixture::new();
    let pact_id = f.pact.open(&f.metered_params(1));
    let signature = f.sign_usage(&pact_id, 500);
    block_buyer(&f, true);
    f.pact.close_meter(&pact_id, &500, &signature);
    let to_seller = 500 * 1_000;
    assert_eq!(f.pact.get_refund_owed(&pact_id), CAP - to_seller);
    assert_eq!(f.pact.get_pact(&pact_id).state, PactState::Settled);
    assert_eq!(f.pact.try_release(&pact_id), Err(Ok(Error::InvalidState)));
    // Claiming while the buyer still can't receive fails and keeps the refund held.
    assert!(f.pact.try_claim_refund(&pact_id).is_err());
    assert_eq!(f.pact.get_refund_owed(&pact_id), CAP - to_seller);
    block_buyer(&f, false);
    f.pact.claim_refund(&pact_id);
    assert_eq!(f.escrow_balance(), 0);
}

#[test]
fn claim_refund_rejects_a_pact_with_nothing_held() {
    let f = Fixture::new();
    let pact_id = f.open(1);
    assert_eq!(
        f.pact.try_claim_refund(&pact_id),
        Err(Ok(Error::NothingToClaim))
    );
    f.verdict(&pact_id, Verdict::Allow, CAP / 2);
    f.pact.settle(&pact_id, &(CAP / 2));
    assert_eq!(f.pact.get_refund_owed(&pact_id), 0);
    assert_eq!(
        f.pact.try_claim_refund(&pact_id),
        Err(Ok(Error::NothingToClaim))
    );
    let missing = BytesN::from_array(&f.env, &[9; 32]);
    assert_eq!(
        f.pact.try_claim_refund(&missing),
        Err(Ok(Error::PactNotFound))
    );
}
