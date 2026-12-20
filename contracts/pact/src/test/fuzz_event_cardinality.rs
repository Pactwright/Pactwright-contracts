//! Event-count invariant fuzzer (ROADMAP C-57, #200).
//!
//! Studio's indexer assumes a 1-to-1 mapping between contract state transitions and
//! `("pact", <name>)` lifecycle events. These tests fuzz random valid and invalid lifecycle
//! paths and assert:
//! - every successful state transition (`open`, `record_verdict`, `settle`, `close_meter`,
//!   `release`, `set_verifier`) emits **exactly 1** `("pact", *)` event (excluding token SAC
//!   transfer events),
//! - read-only and TTL calls (`get_pact`, `get_config`, `extend_pact_ttl`) emit **0** events, and
//! - rejected calls fail closed and emit **0** events.

use soroban_sdk::{
    testutils::Events as _,
    xdr::{ContractEvent, ContractEventBody},
    BytesN, Symbol, TryFromVal,
};

use super::*;
use crate::{PactState, Silence, Verdict};

const ITERATIONS: usize = 100;

/// Counts `("pact", *)` lifecycle events emitted by the `pact` contract in the last invocation,
/// excluding token transfer events emitted by the SAC token contract.
fn count_pact_events(f: &Fixture) -> usize {
    let emitted = f.env.events().all().filter_by_contract(&f.pact.address);
    let pact_sym = Symbol::new(&f.env, "pact");
    let mut count = 0usize;
    for ev in emitted.events() {
        let ContractEvent {
            body: ContractEventBody::V0(body),
            ..
        } = ev;
        assert_eq!(
            body.topics.len(),
            2,
            "every pact event must have exactly 2 topics"
        );
        let first = Symbol::try_from_val(&f.env, &body.topics[0])
            .expect("first topic of pact event is a Symbol");
        assert_eq!(first, pact_sym, "first topic must be `pact`");
        count += 1;
    }
    count
}

/// Every successful state transition emits exactly 1 `("pact", *)` event; `get_pact`,
/// `get_config`, and `extend_pact_ttl` emit 0 events.
#[test]
fn fuzz_event_cardinality_state_transitions_emit_exactly_one() {
    bolero::check!()
        .with_type::<(u8, u64, u64, bool)>()
        .with_iterations(ITERATIONS)
        .for_each(|&(path, nonce, amount_seed, rotate_verifier)| {
            let f = Fixture::new();

            if rotate_verifier {
                let new_key = public_key(&f.env, &signing_key(8));
                f.pact.set_verifier(&new_key);
                assert_eq!(count_pact_events(&f), 1, "set_verifier must emit 1 event");
            }

            let _ = f.pact.get_config();
            assert_eq!(count_pact_events(&f), 0, "get_config must emit 0 events");

            let is_metered = path % 5 == 4;
            let mut params = if is_metered {
                f.metered_params(nonce)
            } else {
                f.params(nonce)
            };
            if path % 5 == 2 {
                params.silence = Silence::Pay;
            }
            // If we rotated verifier above, sign attestations with key 8; otherwise f.verifier.
            let active_verifier = if rotate_verifier {
                signing_key(8)
            } else {
                f.verifier.clone()
            };

            let pact_id = f.pact.open(&params);
            assert_eq!(count_pact_events(&f), 1, "open must emit 1 event");

            let _ = f.pact.get_pact(&pact_id);
            assert_eq!(count_pact_events(&f), 0, "get_pact must emit 0 events");

            f.pact.extend_pact_ttl(&pact_id);
            assert_eq!(
                count_pact_events(&f),
                0,
                "extend_pact_ttl must emit 0 events"
            );

            match path % 5 {
                0 => {
                    // Allow + partial or full settle.
                    let allowed = 1 + (amount_seed % CAP as u64) as i128;
                    let actual = 1 + (amount_seed % allowed as u64) as i128;
                    let att = f.attestation(&pact_id, Verdict::Allow, allowed);
                    let sig = f.sign_with(&active_verifier, &att);
                    f.pact.record_verdict(&pact_id, &att, &sig);
                    assert_eq!(count_pact_events(&f), 1, "record_verdict must emit 1 event");

                    f.pact.settle(&pact_id, &actual);
                    assert_eq!(count_pact_events(&f), 1, "settle must emit 1 event");
                    assert_eq!(f.pact.get_pact(&pact_id).state, PactState::Settled);
                    assert_eq!(count_pact_events(&f), 0);
                }
                1 => {
                    // Deny + release.
                    let att = f.attestation(&pact_id, Verdict::Deny, 0);
                    let sig = f.sign_with(&active_verifier, &att);
                    f.pact.record_verdict(&pact_id, &att, &sig);
                    assert_eq!(count_pact_events(&f), 1, "record_verdict must emit 1 event");

                    f.pact.release(&pact_id);
                    assert_eq!(count_pact_events(&f), 1, "release must emit 1 event");
                    assert_eq!(f.pact.get_pact(&pact_id).state, PactState::Released);
                    assert_eq!(count_pact_events(&f), 0);
                }
                2 => {
                    // Silence::Pay after verdict_deadline -> settle without verdict.
                    f.advance_to(params.verdict_deadline + 1);
                    let actual = 1 + (amount_seed % CAP as u64) as i128;
                    f.pact.settle(&pact_id, &actual);
                    assert_eq!(
                        count_pact_events(&f),
                        1,
                        "silence-pay settle must emit 1 event"
                    );
                    assert_eq!(f.pact.get_pact(&pact_id).state, PactState::Settled);
                }
                3 => {
                    // Silence::Refund after verdict_deadline -> release.
                    f.advance_to(params.verdict_deadline + 1);
                    f.pact.release(&pact_id);
                    assert_eq!(
                        count_pact_events(&f),
                        1,
                        "silence-refund release must emit 1 event"
                    );
                    assert_eq!(f.pact.get_pact(&pact_id).state, PactState::Released);
                }
                _ => {
                    // Metered close_meter.
                    let units = (amount_seed % 10_000) as u32;
                    let sig = f.sign_usage(&pact_id, units);
                    f.pact.close_meter(&pact_id, &units, &sig);
                    assert_eq!(count_pact_events(&f), 1, "close_meter must emit 1 event");
                    assert_eq!(f.pact.get_pact(&pact_id).state, PactState::Settled);
                }
            }
        });
}

/// Rejected calls across every entrypoint fail closed and emit 0 `("pact", *)` events.
#[test]
fn fuzz_event_cardinality_rejected_calls_emit_zero() {
    bolero::check!()
        .with_type::<(u64, i64, u32)>()
        .with_iterations(ITERATIONS)
        .for_each(|&(nonce, bad_amount, bad_units)| {
            let f = Fixture::new();

            // 1. Rejected open (non-positive cap).
            let mut bad_params = f.params(nonce);
            bad_params.cap = if bad_amount > 0 {
                -(bad_amount as i128)
            } else {
                bad_amount as i128
            };
            assert!(f.pact.try_open(&bad_params).is_err());
            assert_eq!(count_pact_events(&f), 0, "rejected open must emit 0 events");

            // 2. Rejected open (self-dealing).
            let mut self_deal = f.params(nonce.wrapping_add(1));
            self_deal.seller = self_deal.buyer.clone();
            assert!(f.pact.try_open(&self_deal).is_err());
            assert_eq!(
                count_pact_events(&f),
                0,
                "self-dealing open must emit 0 events"
            );

            // Open a valid pact and test rejected transitions on it.
            let pact_id = f.open(nonce.wrapping_add(2));
            assert_eq!(count_pact_events(&f), 1);

            // 3. Duplicate nonce open fails with 0 events.
            assert!(f.pact.try_open(&f.params(nonce.wrapping_add(2))).is_err());
            assert_eq!(
                count_pact_events(&f),
                0,
                "duplicate open must emit 0 events"
            );

            // 4. Premature settle & release fail with 0 events.
            assert!(f.pact.try_settle(&pact_id, &CAP).is_err());
            assert_eq!(
                count_pact_events(&f),
                0,
                "premature settle must emit 0 events"
            );
            assert!(f.pact.try_release(&pact_id).is_err());
            assert_eq!(
                count_pact_events(&f),
                0,
                "premature release must emit 0 events"
            );

            // 5. Verdict with wrong signature or out-of-bounds amount fails with 0 events.
            let bad_att = f.attestation(&pact_id, Verdict::Allow, CAP + 1);
            let bad_sig = f.sign(&bad_att);
            assert!(f
                .pact
                .try_record_verdict(&pact_id, &bad_att, &bad_sig)
                .is_err());
            assert_eq!(
                count_pact_events(&f),
                0,
                "rejected verdict must emit 0 events"
            );

            // 6. close_meter on non-metered pact fails with 0 events.
            let bogus_sig = BytesN::from_array(&f.env, &[0xaa; 64]);
            assert!(f
                .pact
                .try_close_meter(&pact_id, &bad_units, &bogus_sig)
                .is_err());
            assert_eq!(
                count_pact_events(&f),
                0,
                "rejected close_meter must emit 0 events"
            );

            // Transition to terminal state and verify post-terminal calls emit 0 events.
            f.verdict(&pact_id, Verdict::Deny, 0);
            assert_eq!(count_pact_events(&f), 1);
            f.pact.release(&pact_id);
            assert_eq!(count_pact_events(&f), 1);

            assert!(f.pact.try_extend_pact_ttl(&pact_id).is_err());
            assert_eq!(
                count_pact_events(&f),
                0,
                "extend_pact_ttl on terminal pact must emit 0 events"
            );
            assert!(f.pact.try_release(&pact_id).is_err());
            assert_eq!(
                count_pact_events(&f),
                0,
                "double release must emit 0 events"
            );
        });
}
