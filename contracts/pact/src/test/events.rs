//! Event emission tests: topics and every data field of each event, checked against the
//! matching row of docs/EVENTS.md.

use soroban_sdk::{
    testutils::Events as _,
    xdr::{ContractEvent, ContractEventBody},
    Env, Map, Symbol, TryFromVal, Val,
};

use super::*;
use crate::{Error, ReleaseReason, Silence, Verdict};

/// Decodes the single event emitted by the last invocation: its topics as symbols and its
/// data as a symbol-keyed map.
fn emitted(f: &Fixture) -> (std::vec::Vec<Symbol>, Map<Symbol, Val>) {
    let events = f.env.events().all().filter_by_contract(&f.pact.address);
    let events = events.events();
    assert_eq!(events.len(), 1, "expected exactly one event");
    let ContractEvent {
        body: ContractEventBody::V0(body),
        ..
    } = &events[0];
    let topics = body
        .topics
        .iter()
        .map(|topic| Symbol::try_from_val(&f.env, topic).expect("topic is a symbol"))
        .collect::<std::vec::Vec<_>>();
    let data = Map::<Symbol, Val>::try_from_val(&f.env, &body.data).expect("data is a map");
    (topics, data)
}

/// Asserts the event topics are `("pact", name)` and the data map has exactly `fields`.
fn assert_event(
    f: &Fixture,
    topics: &[Symbol],
    data: &Map<Symbol, Val>,
    name: &str,
    fields: &[&str],
) {
    assert_eq!(
        topics,
        &[Symbol::new(&f.env, "pact"), Symbol::new(&f.env, name)]
    );
    assert_eq!(data.len() as usize, fields.len(), "unexpected data fields");
    for field in fields {
        assert!(
            data.contains_key(Symbol::new(&f.env, field)),
            "missing field {field}"
        );
    }
}

fn field<T: TryFromVal<Env, Val>>(f: &Fixture, data: &Map<Symbol, Val>, name: &str) -> T {
    let value = data
        .get(Symbol::new(&f.env, name))
        .unwrap_or_else(|| panic!("missing field {name}"));
    T::try_from_val(&f.env, &value).expect("field has the documented type")
}

/// docs/EVENTS.md, row `opened` (emitted by `open`).
#[test]
fn opened_event_matches_docs() {
    let f = Fixture::new();
    let params = f.params(1);
    let pact_id = f.pact.open(&params);

    let (topics, data) = emitted(&f);
    assert_event(
        &f,
        &topics,
        &data,
        "opened",
        &[
            "pact_id",
            "buyer",
            "seller",
            "cap",
            "condition_hash",
            "metered",
            "silence",
            "verdict_deadline",
            "settle_deadline",
        ],
    );
    assert_eq!(field::<BytesN<32>>(&f, &data, "pact_id"), pact_id);
    assert_eq!(field::<Address>(&f, &data, "buyer"), f.buyer);
    assert_eq!(field::<Address>(&f, &data, "seller"), f.seller);
    assert_eq!(field::<i128>(&f, &data, "cap"), CAP);
    assert_eq!(
        field::<BytesN<32>>(&f, &data, "condition_hash"),
        params.condition_hash
    );
    assert!(!field::<bool>(&f, &data, "metered"));
    assert_eq!(field::<Silence>(&f, &data, "silence"), Silence::Refund);
    assert_eq!(
        field::<u32>(&f, &data, "verdict_deadline"),
        params.verdict_deadline
    );
    assert_eq!(
        field::<u32>(&f, &data, "settle_deadline"),
        params.settle_deadline
    );

    f.pact.open(&f.metered_params(2));
    let (topics, data) = emitted(&f);
    assert_event(
        &f,
        &topics,
        &data,
        "opened",
        &[
            "pact_id",
            "buyer",
            "seller",
            "cap",
            "condition_hash",
            "metered",
            "silence",
            "verdict_deadline",
            "settle_deadline",
        ],
    );
    assert!(field::<bool>(&f, &data, "metered"));
}

/// docs/EVENTS.md, row `verdict` (emitted by `record_verdict`).
#[test]
fn verdict_event_matches_docs() {
    let f = Fixture::new();
    let pact_id = f.open(1);
    let attestation = f.attestation(&pact_id, Verdict::Allow, CAP / 2);
    let signature = f.sign(&attestation);
    f.pact.record_verdict(&pact_id, &attestation, &signature);

    let (topics, data) = emitted(&f);
    assert_event(
        &f,
        &topics,
        &data,
        "verdict",
        &["pact_id", "verdict", "amount", "envelope_hash"],
    );
    assert_eq!(field::<BytesN<32>>(&f, &data, "pact_id"), pact_id);
    assert_eq!(field::<Verdict>(&f, &data, "verdict"), Verdict::Allow);
    assert_eq!(field::<u32>(&f, &data, "verdict"), 1);
    assert_eq!(field::<i128>(&f, &data, "amount"), CAP / 2);
    assert_eq!(
        field::<BytesN<32>>(&f, &data, "envelope_hash"),
        attestation.envelope_hash
    );
}

/// docs/EVENTS.md, row `settled` (emitted by `settle`).
#[test]
fn settled_event_matches_docs() {
    let f = Fixture::new();
    let pact_id = f.open(1);
    let to_seller = CAP / 4;
    f.verdict(&pact_id, Verdict::Allow, to_seller);
    f.pact.settle(&pact_id, &to_seller);

    let (topics, data) = emitted(&f);
    assert_event(
        &f,
        &topics,
        &data,
        "settled",
        &["pact_id", "to_seller", "to_buyer"],
    );
    assert_eq!(field::<BytesN<32>>(&f, &data, "pact_id"), pact_id);
    assert_eq!(field::<i128>(&f, &data, "to_seller"), to_seller);
    assert_eq!(field::<i128>(&f, &data, "to_buyer"), CAP - to_seller);
}

/// docs/EVENTS.md, row `meter_closed` (emitted by `close_meter`).
#[test]
fn meter_closed_event_matches_docs() {
    let f = Fixture::new();
    let params = f.metered_params(1);
    let Metering::Units(terms) = params.meter.clone() else {
        unreachable!("metered_params returns a metered pact");
    };
    let pact_id = f.pact.open(&params);
    let units = 500u32;
    let signature = f.sign_usage(&pact_id, units);
    f.pact.close_meter(&pact_id, &units, &signature);

    let to_seller = i128::from(units) * terms.unit_price;
    let (topics, data) = emitted(&f);
    assert_event(
        &f,
        &topics,
        &data,
        "meter_closed",
        &["pact_id", "units", "to_seller", "to_buyer"],
    );
    assert_eq!(field::<BytesN<32>>(&f, &data, "pact_id"), pact_id);
    assert_eq!(field::<u32>(&f, &data, "units"), units);
    assert_eq!(field::<i128>(&f, &data, "to_seller"), to_seller);
    assert_eq!(field::<i128>(&f, &data, "to_buyer"), CAP - to_seller);
}

/// docs/EVENTS.md, row `released` (emitted by `release`), for all three `ReleaseReason`s.
#[test]
fn released_event_matches_docs() {
    let f = Fixture::new();

    let denied_id = f.open(1);
    f.verdict(&denied_id, Verdict::Deny, 0);
    f.pact.release(&denied_id);
    let (topics, data) = emitted(&f);
    assert_event(
        &f,
        &topics,
        &data,
        "released",
        &["pact_id", "reason", "to_buyer"],
    );
    assert_eq!(field::<BytesN<32>>(&f, &data, "pact_id"), denied_id);
    assert_eq!(
        field::<ReleaseReason>(&f, &data, "reason"),
        ReleaseReason::Denied
    );
    assert_eq!(field::<u32>(&f, &data, "reason"), 1);
    assert_eq!(field::<i128>(&f, &data, "to_buyer"), CAP);

    let silence_params = f.params(2);
    let silence_id = f.pact.open(&silence_params);
    f.advance_to(silence_params.verdict_deadline + 1);
    f.pact.release(&silence_id);
    let (topics, data) = emitted(&f);
    assert_event(
        &f,
        &topics,
        &data,
        "released",
        &["pact_id", "reason", "to_buyer"],
    );
    assert_eq!(field::<BytesN<32>>(&f, &data, "pact_id"), silence_id);
    assert_eq!(
        field::<ReleaseReason>(&f, &data, "reason"),
        ReleaseReason::Silence
    );
    assert_eq!(field::<u32>(&f, &data, "reason"), 2);
    assert_eq!(field::<i128>(&f, &data, "to_buyer"), CAP);

    let deadline_params = f.params(3);
    let deadline_id = f.pact.open(&deadline_params);
    f.advance_to(deadline_params.settle_deadline + 1);
    f.pact.release(&deadline_id);
    let (topics, data) = emitted(&f);
    assert_event(
        &f,
        &topics,
        &data,
        "released",
        &["pact_id", "reason", "to_buyer"],
    );
    assert_eq!(field::<BytesN<32>>(&f, &data, "pact_id"), deadline_id);
    assert_eq!(
        field::<ReleaseReason>(&f, &data, "reason"),
        ReleaseReason::Deadline
    );
    assert_eq!(field::<u32>(&f, &data, "reason"), 3);
    assert_eq!(field::<i128>(&f, &data, "to_buyer"), CAP);
}

/// docs/EVENTS.md, row `verifier_set` (emitted by `set_verifier`).
#[test]
fn verifier_set_event_matches_docs() {
    let f = Fixture::new();
    let key = public_key(&f.env, &signing_key(11));
    f.pact.set_verifier(&key);

    let (topics, data) = emitted(&f);
    assert_event(&f, &topics, &data, "verifier_set", &["key"]);
    assert_eq!(field::<BytesN<32>>(&f, &data, "key"), key);
}

/// A failed call emits nothing (docs/EVENTS.md: exactly one terminal event per pact).
#[test]
fn failed_call_emits_nothing() {
    let f = Fixture::new();
    let pact_id = f.open(1);

    assert_eq!(f.pact.try_release(&pact_id), Err(Ok(Error::NotReleasable)));
    assert!(f.env.events().all().events().is_empty());

    let mut bad = f.params(2);
    bad.cap = 0;
    assert_eq!(f.pact.try_open(&bad), Err(Ok(Error::InvalidAmount)));
    assert!(f.env.events().all().events().is_empty());
}
