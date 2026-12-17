//! Partial verdict amount boundary matrix (0, 1, cap - 1, cap, cap + 1, negative) across
//! `record_verdict` and `settle` (ROADMAP C-40, #128).
//!
//! Contract note: `verdict.rs` enforces `0 < amount <= cap` for `Verdict::Allow` and
//! `amount == 0` for `Verdict::Deny`; `lifecycle.rs` enforces `0 < actual <= allowed_amount`
//! for `settle`. Accordingly, `amount == 0` on `Verdict::Allow` and `actual == 0` on `settle`
//! fail closed with `Error::InvalidAmount`, while the zero-to-seller / full-refund-to-buyer
//! path is `Verdict::Deny` (`amount == 0`) followed by `release`.

use soroban_sdk::testutils::Events as _;
use soroban_sdk::token::StellarAssetClient;
use soroban_sdk::xdr::{ContractEvent, ContractEventBody, ScVal};
use soroban_sdk::BytesN;

use super::*;
use crate::{Error, PactState, Verdict};

const SMALL_CAP: i128 = 10; // 10 stroops
const LARGE_CAP: i128 = 100_000_000_000; // 10,000 USDC in stroops

fn sym_name(value: &ScVal) -> std::string::String {
    let ScVal::Symbol(symbol) = value else {
        panic!("expected symbol ScVal, got {value:?}");
    };
    std::string::String::from_utf8(symbol.0.to_vec()).expect("symbol is utf-8")
}

fn event_body(ev: &ContractEvent) -> &soroban_sdk::xdr::ContractEventV0 {
    let ContractEventBody::V0(body) = &ev.body;
    body
}

fn event_field(ev: &ContractEvent, key: &str) -> ScVal {
    let ScVal::Map(Some(entries)) = &event_body(ev).data else {
        panic!("event data is not a map: {:?}", event_body(ev).data);
    };
    entries
        .iter()
        .find(|e| sym_name(&e.key) == key)
        .map(|e| e.val.clone())
        .unwrap_or_else(|| panic!("missing field `{key}` in event data"))
}

fn decode_i128(value: &ScVal) -> i128 {
    let ScVal::I128(parts) = value else {
        panic!("expected i128 ScVal, got {value:?}");
    };
    (i128::from(parts.hi) << 64) | i128::from(parts.lo)
}

fn decode_bytes32(value: &ScVal) -> [u8; 32] {
    let ScVal::Bytes(bytes) = value else {
        panic!("expected bytes ScVal, got {value:?}");
    };
    bytes
        .as_slice()
        .try_into()
        .expect("expected 32-byte pact_id")
}

/// Asserts that the immediately preceding `settle` invocation emitted exactly one `("pact",
/// "settled")` event whose `to_seller` and `to_buyer` fields match the expected split and sum
/// to `cap`. Must be called right after `settle` because `env.events().all()` only retains the
/// last invocation.
fn assert_settled_event(
    f: &Fixture,
    pact_id: &BytesN<32>,
    expected_to_seller: i128,
    expected_to_buyer: i128,
    cap: i128,
) {
    let emitted = f.env.events().all().filter_by_contract(&f.pact.address);
    let events = emitted.events();
    assert_eq!(
        events.len(),
        1,
        "expected exactly one pact event on settle, got {events:?}"
    );
    let ev = &events[0];
    let topics: std::vec::Vec<std::string::String> =
        event_body(ev).topics.iter().map(sym_name).collect();
    assert_eq!(topics, std::vec!["pact", "settled"]);
    assert_eq!(
        decode_bytes32(&event_field(ev, "pact_id")),
        pact_id.to_array()
    );

    let to_seller = decode_i128(&event_field(ev, "to_seller"));
    let to_buyer = decode_i128(&event_field(ev, "to_buyer"));
    assert_eq!(to_seller, expected_to_seller);
    assert_eq!(to_buyer, expected_to_buyer);
    assert_eq!(
        to_seller + to_buyer,
        cap,
        "settled event must conserve cap: {to_seller} + {to_buyer} != {cap}"
    );
}

fn assert_no_pact_events(f: &Fixture) {
    let emitted = f.env.events().all().filter_by_contract(&f.pact.address);
    assert!(
        emitted.events().is_empty(),
        "rejected call must emit zero pact events, got {:?}",
        emitted.events()
    );
}

fn open_with_cap(f: &Fixture, nonce: u64, cap: i128) -> BytesN<32> {
    if f.balance(&f.buyer) < cap {
        let shortfall = cap - f.balance(&f.buyer);
        StellarAssetClient::new(&f.env, &f.token.address).mint(&f.buyer, &shortfall);
    }
    let mut params = f.params(nonce);
    params.cap = cap;
    f.pact.open(&params)
}

fn run_allow_and_settle_case(f: &Fixture, nonce: u64, cap: i128, allowed: i128, actual: i128) {
    let buyer_pre_open = f.balance(&f.buyer);
    let seller_pre_open = f.balance(&f.seller);
    let escrow_pre_open = f.escrow_balance();

    let pact_id = open_with_cap(f, nonce, cap);
    let buyer_post_open = f.balance(&f.buyer);
    let escrow_post_open = f.escrow_balance();
    // Account for any top-up minted inside `open_with_cap`.
    let expected_buyer_post_open = if buyer_pre_open < cap {
        0
    } else {
        buyer_pre_open - cap
    };
    assert_eq!(buyer_post_open, expected_buyer_post_open);
    assert_eq!(f.balance(&f.seller), seller_pre_open);
    assert_eq!(escrow_post_open - escrow_pre_open, cap);

    f.verdict(&pact_id, Verdict::Allow, allowed);
    assert_eq!(f.balance(&f.buyer), buyer_post_open);
    assert_eq!(f.balance(&f.seller), seller_pre_open);
    assert_eq!(f.escrow_balance(), escrow_post_open);

    f.pact.settle(&pact_id, &actual);

    let expected_refund = cap - actual;
    assert_settled_event(f, &pact_id, actual, expected_refund, cap);

    // Exact token balance deltas across buyer, seller, and pact contract.
    assert_eq!(f.balance(&f.buyer) - buyer_post_open, expected_refund);
    assert_eq!(f.balance(&f.seller) - seller_pre_open, actual);
    assert_eq!(escrow_post_open - f.escrow_balance(), cap);
    assert_eq!(f.escrow_balance(), escrow_pre_open);

    let pact = f.pact.get_pact(&pact_id);
    assert_eq!(pact.state, PactState::Settled);
    assert_eq!(pact.allowed_amount, allowed);
    assert_eq!(pact.paid_to_seller, actual);
    assert_eq!(pact.returned_to_buyer, expected_refund);
    assert_eq!(pact.paid_to_seller + pact.returned_to_buyer, cap);
}

// ---------------------------------------------------------------- accepted boundaries

#[test]
fn allow_and_settle_boundary_matrix_small_cap() {
    let f = Fixture::new();
    for (idx, amount) in [1i128, SMALL_CAP - 1, SMALL_CAP].into_iter().enumerate() {
        run_allow_and_settle_case(&f, idx as u64 + 1, SMALL_CAP, amount, amount);
    }
    assert_eq!(f.escrow_balance(), 0);
}

#[test]
fn allow_and_settle_boundary_matrix_large_usdc_cap() {
    let f = Fixture::new();
    for (idx, amount) in [1i128, LARGE_CAP - 1, LARGE_CAP].into_iter().enumerate() {
        run_allow_and_settle_case(&f, idx as u64 + 10, LARGE_CAP, amount, amount);
    }
    assert_eq!(f.escrow_balance(), 0);
}

#[test]
fn settle_below_allowed_amount_conserves_cap_across_caps() {
    let f = Fixture::new();
    let cases = [
        (1u64, SMALL_CAP, SMALL_CAP, 1i128),
        (2, SMALL_CAP, SMALL_CAP, SMALL_CAP - 1),
        (3, SMALL_CAP, SMALL_CAP - 1, 1),
        (4, LARGE_CAP, LARGE_CAP, 1),
        (5, LARGE_CAP, LARGE_CAP, LARGE_CAP - 1),
        (6, LARGE_CAP, LARGE_CAP - 1, 1),
    ];
    for (nonce, cap, allowed, actual) in cases {
        run_allow_and_settle_case(&f, nonce, cap, allowed, actual);
    }
    assert_eq!(f.escrow_balance(), 0);
}

#[test]
fn single_stroop_cap_settles_full_amount_with_zero_refund() {
    let f = Fixture::new();
    run_allow_and_settle_case(&f, 1, 1, 1, 1);
    assert_eq!(f.escrow_balance(), 0);
}

// ---------------------------------------------------------------- zero-amount boundaries

#[test]
fn allow_verdict_with_zero_amount_is_rejected_and_leaves_escrow_intact() {
    let f = Fixture::new();
    for (idx, cap) in [SMALL_CAP, LARGE_CAP].into_iter().enumerate() {
        let pact_id = open_with_cap(&f, idx as u64 + 1, cap);
        let buyer_before = f.balance(&f.buyer);
        let seller_before = f.balance(&f.seller);
        let escrow_before = f.escrow_balance();

        let att = f.attestation(&pact_id, Verdict::Allow, 0);
        let sig = f.sign(&att);
        assert_eq!(
            f.pact.try_record_verdict(&pact_id, &att, &sig),
            Err(Ok(Error::InvalidAmount))
        );
        assert_no_pact_events(&f);
        assert_eq!(f.balance(&f.buyer), buyer_before);
        assert_eq!(f.balance(&f.seller), seller_before);
        assert_eq!(f.escrow_balance(), escrow_before);

        let pact = f.pact.get_pact(&pact_id);
        assert_eq!(pact.state, PactState::Funded);
        assert_eq!(pact.allowed_amount, 0);
    }
}

#[test]
fn settle_with_zero_amount_is_rejected_and_leaves_escrow_intact() {
    let f = Fixture::new();
    for (idx, cap) in [SMALL_CAP, LARGE_CAP].into_iter().enumerate() {
        let pact_id = open_with_cap(&f, idx as u64 + 1, cap);
        f.verdict(&pact_id, Verdict::Allow, cap);

        let buyer_before = f.balance(&f.buyer);
        let seller_before = f.balance(&f.seller);
        let escrow_before = f.escrow_balance();

        assert_eq!(
            f.pact.try_settle(&pact_id, &0),
            Err(Ok(Error::InvalidAmount))
        );
        assert_no_pact_events(&f);
        assert_eq!(f.balance(&f.buyer), buyer_before);
        assert_eq!(f.balance(&f.seller), seller_before);
        assert_eq!(f.escrow_balance(), escrow_before);

        let pact = f.pact.get_pact(&pact_id);
        assert_eq!(pact.state, PactState::Allowed);
        assert_eq!(pact.paid_to_seller, 0);
        assert_eq!(pact.returned_to_buyer, 0);
    }
}

#[test]
fn zero_to_seller_full_refund_path_uses_deny_verdict_and_release() {
    let f = Fixture::new();
    for (idx, cap) in [SMALL_CAP, LARGE_CAP].into_iter().enumerate() {
        let pact_id = open_with_cap(&f, idx as u64 + 1, cap);
        let buyer_post_open = f.balance(&f.buyer);
        let seller_post_open = f.balance(&f.seller);
        let escrow_post_open = f.escrow_balance();

        f.verdict(&pact_id, Verdict::Deny, 0);
        f.pact.release(&pact_id);

        let emitted = f.env.events().all().filter_by_contract(&f.pact.address);
        let events = emitted.events();
        assert_eq!(events.len(), 1);
        let ev = &events[0];
        let topics: std::vec::Vec<std::string::String> =
            event_body(ev).topics.iter().map(sym_name).collect();
        assert_eq!(topics, std::vec!["pact", "released"]);
        assert_eq!(decode_i128(&event_field(ev, "to_buyer")), cap);

        // Exact token balance deltas: full refund to buyer, zero to seller, escrow emptied.
        assert_eq!(f.balance(&f.buyer) - buyer_post_open, cap);
        assert_eq!(f.balance(&f.seller) - seller_post_open, 0);
        assert_eq!(escrow_post_open - f.escrow_balance(), cap);

        let pact = f.pact.get_pact(&pact_id);
        assert_eq!(pact.state, PactState::Released);
        assert_eq!(pact.paid_to_seller, 0);
        assert_eq!(pact.returned_to_buyer, cap);
        assert_eq!(pact.paid_to_seller + pact.returned_to_buyer, cap);
    }
    assert_eq!(f.escrow_balance(), 0);
}

#[test]
fn deny_verdict_rejects_nonzero_and_negative_amounts() {
    let f = Fixture::new();
    for (idx, cap) in [SMALL_CAP, LARGE_CAP].into_iter().enumerate() {
        let pact_id = open_with_cap(&f, idx as u64 + 1, cap);
        let buyer_before = f.balance(&f.buyer);
        let seller_before = f.balance(&f.seller);
        let escrow_before = f.escrow_balance();

        for bad_amount in [1i128, cap - 1, cap, cap + 1, -1, -cap, i128::MIN] {
            let att = f.attestation(&pact_id, Verdict::Deny, bad_amount);
            let sig = f.sign(&att);
            assert_eq!(
                f.pact.try_record_verdict(&pact_id, &att, &sig),
                Err(Ok(Error::InvalidAmount))
            );
            assert_no_pact_events(&f);
        }

        assert_eq!(f.balance(&f.buyer), buyer_before);
        assert_eq!(f.balance(&f.seller), seller_before);
        assert_eq!(f.escrow_balance(), escrow_before);
        assert_eq!(f.pact.get_pact(&pact_id).state, PactState::Funded);
    }
}

// ---------------------------------------------------------------- out-of-range & negative rejections

#[test]
fn record_verdict_rejects_cap_plus_one_and_negative_amounts() {
    let f = Fixture::new();
    for (idx, cap) in [SMALL_CAP, LARGE_CAP].into_iter().enumerate() {
        let pact_id = open_with_cap(&f, idx as u64 + 1, cap);
        let buyer_before = f.balance(&f.buyer);
        let seller_before = f.balance(&f.seller);
        let escrow_before = f.escrow_balance();

        for bad_amount in [cap + 1, i128::MAX, -1, -cap, i128::MIN] {
            let att = f.attestation(&pact_id, Verdict::Allow, bad_amount);
            let sig = f.sign(&att);
            assert_eq!(
                f.pact.try_record_verdict(&pact_id, &att, &sig),
                Err(Ok(Error::InvalidAmount))
            );
            assert_no_pact_events(&f);
        }

        assert_eq!(f.balance(&f.buyer), buyer_before);
        assert_eq!(f.balance(&f.seller), seller_before);
        assert_eq!(f.escrow_balance(), escrow_before);
        let pact = f.pact.get_pact(&pact_id);
        assert_eq!(pact.state, PactState::Funded);
        assert_eq!(pact.allowed_amount, 0);
    }
}

#[test]
fn settle_rejects_above_allowed_and_negative_amounts() {
    let f = Fixture::new();
    for (idx, cap) in [SMALL_CAP, LARGE_CAP].into_iter().enumerate() {
        // Case A: allowed == cap - 1; settling at allowed + 1 (== cap) or cap + 1 must fail.
        let pact_partial = open_with_cap(&f, idx as u64 * 2 + 1, cap);
        let allowed = cap - 1;
        f.verdict(&pact_partial, Verdict::Allow, allowed);

        let buyer_before = f.balance(&f.buyer);
        let seller_before = f.balance(&f.seller);
        let escrow_before = f.escrow_balance();

        for bad_actual in [allowed + 1, cap + 1, -1, -cap, i128::MIN] {
            assert_eq!(
                f.pact.try_settle(&pact_partial, &bad_actual),
                Err(Ok(Error::InvalidAmount))
            );
            assert_no_pact_events(&f);
        }

        assert_eq!(f.balance(&f.buyer), buyer_before);
        assert_eq!(f.balance(&f.seller), seller_before);
        assert_eq!(f.escrow_balance(), escrow_before);
        assert_eq!(f.pact.get_pact(&pact_partial).state, PactState::Allowed);

        // Case B: allowed == cap; settling at cap + 1 or negative must fail.
        let pact_full = open_with_cap(&f, idx as u64 * 2 + 2, cap);
        f.verdict(&pact_full, Verdict::Allow, cap);

        for bad_actual in [cap + 1, i128::MAX, -1, -cap, i128::MIN] {
            assert_eq!(
                f.pact.try_settle(&pact_full, &bad_actual),
                Err(Ok(Error::InvalidAmount))
            );
            assert_no_pact_events(&f);
        }
        assert_eq!(f.pact.get_pact(&pact_full).state, PactState::Allowed);
    }
}

#[test]
#[should_panic(expected = "Error(Contract, #5)")]
fn record_verdict_panics_on_cap_plus_one() {
    let f = Fixture::new();
    let pact_id = open_with_cap(&f, 1, LARGE_CAP);
    let att = f.attestation(&pact_id, Verdict::Allow, LARGE_CAP + 1);
    let sig = f.sign(&att);
    f.pact.record_verdict(&pact_id, &att, &sig);
}

#[test]
#[should_panic(expected = "Error(Contract, #5)")]
fn record_verdict_panics_on_negative_one() {
    let f = Fixture::new();
    let pact_id = open_with_cap(&f, 1, SMALL_CAP);
    let att = f.attestation(&pact_id, Verdict::Allow, -1);
    let sig = f.sign(&att);
    f.pact.record_verdict(&pact_id, &att, &sig);
}

#[test]
#[should_panic(expected = "Error(Contract, #5)")]
fn settle_panics_on_cap_plus_one() {
    let f = Fixture::new();
    let pact_id = open_with_cap(&f, 1, SMALL_CAP);
    f.verdict(&pact_id, Verdict::Allow, SMALL_CAP);
    f.pact.settle(&pact_id, &(SMALL_CAP + 1));
}

#[test]
#[should_panic(expected = "Error(Contract, #5)")]
fn settle_panics_on_negative_one() {
    let f = Fixture::new();
    let pact_id = open_with_cap(&f, 1, LARGE_CAP);
    f.verdict(&pact_id, Verdict::Allow, LARGE_CAP);
    f.pact.settle(&pact_id, &-1);
}

#[test]
fn rejected_boundary_verdicts_do_not_consume_attestation_slot() {
    let f = Fixture::new();
    let pact_id = open_with_cap(&f, 1, LARGE_CAP);

    for bad_amount in [0i128, -1, LARGE_CAP + 1] {
        let att = f.attestation(&pact_id, Verdict::Allow, bad_amount);
        let sig = f.sign(&att);
        assert_eq!(
            f.pact.try_record_verdict(&pact_id, &att, &sig),
            Err(Ok(Error::InvalidAmount))
        );
    }

    // A valid partial verdict still records and settles cleanly afterward.
    let allowed = LARGE_CAP - 1;
    let buyer_post_open = f.balance(&f.buyer);
    let seller_post_open = f.balance(&f.seller);
    let escrow_post_open = f.escrow_balance();

    f.verdict(&pact_id, Verdict::Allow, allowed);
    f.pact.settle(&pact_id, &allowed);

    assert_settled_event(&f, &pact_id, allowed, 1, LARGE_CAP);
    assert_eq!(f.balance(&f.buyer) - buyer_post_open, 1);
    assert_eq!(f.balance(&f.seller) - seller_post_open, allowed);
    assert_eq!(escrow_post_open - f.escrow_balance(), LARGE_CAP);
    assert_eq!(f.escrow_balance(), 0);
}
