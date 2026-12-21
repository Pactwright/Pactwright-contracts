//! Bolero fuzzer for the event-cardinality invariant (ROADMAP C-58, #200).
//!
//! Studio's indexer expects a 1-to-1 mapping between a contract transition and one
//! `('pact', <name>)` lifecycle event. Across random lifecycle paths, every successful state
//! transition publishes exactly one pact event, while read-only, TTL and rejected calls
//! publish zero. Token `transfer` events come from the SAC contract and are excluded.

use std::string::String;

use soroban_sdk::testutils::Events as _;
use soroban_sdk::BytesN;
use soroban_sdk::xdr::{ContractEventBody, ScVal};

use super::fuzz::seed_lines;
use super::*;
use crate::{Error, PactState, Silence, Verdict, VerdictAttestation};

const ITERATIONS: usize = 200;
const LIFECYCLE_EVENTS: [&str; 6] = [
    "opened",
    "verdict",
    "settled",
    "meter_closed",
    "released",
    "verifier_set",
];

fn symbol_name(value: &ScVal) -> String {
    let ScVal::Symbol(symbol) = value else {
        panic!("topic is not a symbol: {value:?}");
    };
    String::from_utf8(symbol.0.to_vec()).expect("symbol is UTF-8")
}

/// Number of `('pact', <name>)` lifecycle events the last invocation published. Token
/// transfers are filtered out by contract address; the topic pair is asserted on every event.
fn pact_event_count(f: &Fixture) -> usize {
    let emitted = f.env.events().all().filter_by_contract(&f.pact.address);
    let events = emitted.events();
    for ev in events {
        let ContractEventBody::V0(body) = &ev.body;
        assert_eq!(body.topics.len(), 2, "pact events carry a topic pair");
        assert_eq!(symbol_name(&body.topics[0]), "pact");
        let name = symbol_name(&body.topics[1]);
        assert!(
            LIFECYCLE_EVENTS.contains(&name.as_str()),
            "unknown pact event: {name}"
        );
    }
    events.len()
}

/// Asserts the last invocation emitted exactly `expected` pact events (and no token transfer
/// event can be counted as a lifecycle event).
fn assert_events(f: &Fixture, expected: usize, step: &str) {
    assert_eq!(
        pact_event_count(f),
        expected,
        "{step}: expected {expected} pact lifecycle events"
    );
}

fn run_path(kind: u8, nonce: u64, cap_raw: u64, choice: u8) {
    let f = Fixture::new();
    let cap = 1 + (cap_raw % CAP as u64) as i128;

    match kind % 8 {
        // open -> DENY verdict -> release.
        0 => {
            let mut params = f.params(nonce);
            params.cap = cap;
            let id = f.pact.open(&params);
            assert_events(&f, 1, "open");
            f.verdict(&id, Verdict::Deny, 0);
            assert_events(&f, 1, "verdict");
            f.pact.release(&id);
            assert_events(&f, 1, "release");
            assert_eq!(f.pact.get_pact(&id).state, PactState::Released);
            assert_events(&f, 0, "get_pact");
        }
        // open -> ALLOW verdict -> full or partial settle.
        1 => {
            let mut params = f.params(nonce);
            params.cap = cap;
            let id = f.pact.open(&params);
            assert_events(&f, 1, "open");
            f.verdict(&id, Verdict::Allow, cap);
            assert_events(&f, 1, "verdict");
            let actual = if choice % 2 == 0 { cap } else { (cap / 2).max(1) };
            f.pact.settle(&id, &actual);
            assert_events(&f, 1, "settle");
            assert_eq!(f.pact.get_pact(&id).state, PactState::Settled);
            // A second terminal call is rejected and publishes nothing.
            assert!(f.pact.try_settle(&id, &actual).is_err());
            assert_events(&f, 0, "second settle");
        }
        // Metered pact -> close_meter at a valid unit count.
        2 => {
            let mut params = f.metered_params(nonce);
            params.cap = cap;
            let id = f.pact.open(&params);
            assert_events(&f, 1, "open metered");
            let max_units = (cap / 1_000) as u32;
            let units = (choice as u32) % (max_units + 1);
            let signature = f.sign_usage(&id, units);
            f.pact.close_meter(&id, &units, &signature);
            assert_events(&f, 1, "close_meter");
            assert_eq!(f.pact.get_pact(&id).state, PactState::Settled);
        }
        // Read-only and TTL calls never emit a lifecycle event.
        3 => {
            let id = f.open(nonce);
            assert_events(&f, 1, "open");
            assert_eq!(f.pact.try_extend_pact_ttl(&id), Ok(Ok(())));
            assert_events(&f, 0, "extend_pact_ttl");
            let _ = f.pact.get_pact(&id);
            assert_events(&f, 0, "get_pact");
            let _ = f.pact.get_config();
            assert_events(&f, 0, "get_config");
            let unknown = BytesN::from_array(&f.env, &[0xaa; 32]);
            assert_eq!(
                f.pact.try_get_pact(&unknown),
                Err(Ok(Error::PactNotFound))
            );
            assert_events(&f, 0, "get_pact unknown");
        }
        // Rejected transitions publish nothing and leave state and funds untouched.
        4 => {
            let mut zero_cap = f.params(nonce);
            zero_cap.cap = 0;
            assert_eq!(
                f.pact.try_open(&zero_cap),
                Err(Ok(Error::InvalidAmount))
            );
            assert_events(&f, 0, "open zero cap");

            let mut bad_deadline = f.params(nonce);
            bad_deadline.verdict_deadline = f.now();
            assert_eq!(
                f.pact.try_open(&bad_deadline),
                Err(Ok(Error::BadDeadlines))
            );
            assert_events(&f, 0, "open bad deadline");

            let mut params = f.params(nonce);
            params.cap = cap;
            let id = f.pact.open(&params);
            assert_events(&f, 1, "open");
            let escrow = f.escrow_balance();
            assert_eq!(escrow, cap);

            assert_eq!(
                f.pact.try_open(&params),
                Err(Ok(Error::AlreadyExists))
            );
            assert_events(&f, 0, "duplicate open");

            assert_eq!(
                f.pact.try_settle(&id, &cap),
                Err(Ok(Error::InvalidState))
            );
            assert_events(&f, 0, "settle while funded");

            let signature = f.sign_usage(&id, 1);
            assert_eq!(
                f.pact.try_close_meter(&id, &1u32, &signature),
                Err(Ok(Error::NotMetered))
            );
            assert_events(&f, 0, "close_meter on non-metered");

            let base = f.attestation(&id, Verdict::Allow, cap);
            let bad = VerdictAttestation {
                condition_hash: f.condition_hash(0xdd),
                ..base
            };
            let signature = f.sign(&bad);
            assert_eq!(
                f.pact.try_record_verdict(&id, &bad, &signature),
                Err(Ok(Error::AttestationMismatch))
            );
            assert_events(&f, 0, "mismatched verdict");

            assert_eq!(f.pact.try_release(&id), Err(Ok(Error::NotReleasable)));
            assert_events(&f, 0, "premature release");

            assert_eq!(f.pact.get_pact(&id).state, PactState::Funded);
            assert_eq!(f.escrow_balance(), escrow);
        }
        // Verifier rotation emits its own event; an existing pact keeps its old key.
        5 => {
            let id = f.open(nonce);
            assert_events(&f, 1, "open");
            let successor = public_key(&f.env, &signing_key(1 + (choice % 8)));
            f.pact.set_verifier(&successor);
            assert_events(&f, 1, "set_verifier");
            f.verdict(&id, Verdict::Allow, cap);
            assert_events(&f, 1, "verdict with snapshotted key");
            f.pact.settle(&id, &cap);
            assert_events(&f, 1, "settle");
        }
        // Over-cap metered product is rejected with zero events, then zero units settles.
        6 => {
            let mut params = f.metered_params(nonce);
            params.cap = cap;
            let id = f.pact.open(&params);
            assert_events(&f, 1, "open metered");
            let over_units = (cap / 1_000) as u32 + 1;
            let signature = f.sign_usage(&id, over_units);
            assert_eq!(
                f.pact.try_close_meter(&id, &over_units, &signature),
                Err(Ok(Error::InvalidAmount))
            );
            assert_events(&f, 0, "over-cap close_meter");
            assert_eq!(f.pact.get_pact(&id).state, PactState::Funded);
            assert_eq!(f.escrow_balance(), cap);

            let zero_signature = f.sign_usage(&id, 0);
            f.pact.close_meter(&id, &0, &zero_signature);
            assert_events(&f, 1, "close_meter zero units");
            assert_eq!(f.pact.get_pact(&id).state, PactState::Settled);
        }
        // Silence refund after the verdict deadline.
        _ => {
            let mut params = f.params(nonce);
            params.cap = cap;
            params.silence = Silence::Refund;
            let id = f.pact.open(&params);
            assert_events(&f, 1, "open");
            f.advance_to(params.verdict_deadline + 1 + u32::from(choice));
            f.pact.release(&id);
            assert_events(&f, 1, "silence release");
            assert_eq!(f.pact.get_pact(&id).state, PactState::Released);
            assert_eq!(f.escrow_balance(), 0);
        }
    }
}

#[test]
fn fuzz_event_cardinality_one_per_transition() {
    for seed in seed_lines("fuzz_event_cardinality", 4) {
        run_path(
            seed[0] as u8,
            seed[1] as u64,
            seed[2] as u64,
            seed[3] as u8,
        );
    }

    bolero::check!()
        .with_type::<(u8, u64, u64, u8)>()
        .with_iterations(ITERATIONS)
        .for_each(|&(kind, nonce, cap_raw, choice)| {
            run_path(kind, nonce, cap_raw, choice);
        });
}

/// Every successful state transition emits exactly one lifecycle event.
#[test]
fn each_successful_transition_emits_exactly_one_event() {
    let f = Fixture::new();
    let id = f.open(1);
    assert_events(&f, 1, "open");

    f.verdict(&id, Verdict::Allow, CAP);
    assert_events(&f, 1, "record_verdict");

    f.pact.settle(&id, &CAP);
    assert_events(&f, 1, "settle");

    let metered = f.pact.open(&f.metered_params(2));
    assert_events(&f, 1, "open metered");
    let signature = f.sign_usage(&metered, 10);
    f.pact.close_meter(&metered, &10, &signature);
    assert_events(&f, 1, "close_meter");

    let denied = f.open(3);
    assert_events(&f, 1, "open");
    f.verdict(&denied, Verdict::Deny, 0);
    assert_events(&f, 1, "verdict deny");
    f.pact.release(&denied);
    assert_events(&f, 1, "release");

    let successor = public_key(&f.env, &signing_key(2));
    f.pact.set_verifier(&successor);
    assert_events(&f, 1, "set_verifier");
}

/// `extend_pact_ttl` and `get_pact` are non-transition calls: they emit zero lifecycle events,
/// even though the token may emit transfers on other calls.
#[test]
fn read_only_and_ttl_calls_emit_zero_events() {
    let f = Fixture::new();
    let id = f.open(1);
    assert_events(&f, 1, "open");

    f.pact.extend_pact_ttl(&id);
    assert_events(&f, 0, "extend_pact_ttl");
    let _ = f.pact.get_pact(&id);
    assert_events(&f, 0, "get_pact");
    let _ = f.pact.get_config();
    assert_events(&f, 0, "get_config");

    // Terminal pacts reject extend_pact_ttl and still emit zero events.
    f.verdict(&id, Verdict::Allow, CAP);
    assert_events(&f, 1, "verdict");
    f.pact.settle(&id, &CAP);
    assert_events(&f, 1, "settle");
    assert_eq!(
        f.pact.try_extend_pact_ttl(&id),
        Err(Ok(Error::InvalidState))
    );
    assert_events(&f, 0, "extend terminal");
}
