//! The exact bytes Studio's indexer (S-02) and the receipt anchorer read: topic pair, payload key
//! names, key order, value types and amounts, asserted against `docs/EVENTS.md` field by field and
//! cross-checked against the token transfers in the same invocation (ROADMAP C-36, #147).

use soroban_sdk::testutils::Events as _;
use soroban_sdk::xdr::{ContractEvent, ContractEventBody, ScVal};
use soroban_sdk::{map, vec, Address, IntoVal, Map, Symbol, Val, Vec};

use super::*;
use crate::{ReleaseReason, Silence, Verdict};

/// `Symbol::new` rather than `symbol_short!`: `meter_closed` and `condition_hash` are both longer
/// than the short form allows, and one spelling helper keeps the expectations honest.
fn sym(env: &Env, s: &str) -> Val {
    Symbol::new(env, s).into_val(env)
}

/// A payload key name, decoded from the XDR the network stores.
fn name(value: &ScVal) -> std::string::String {
    let ScVal::Symbol(symbol) = value else {
        panic!("payload key is not a symbol: {value:?}");
    };
    std::string::String::from_utf8(symbol.0.to_vec()).expect("symbol keys are utf-8")
}

fn body(ev: &ContractEvent) -> &soroban_sdk::xdr::ContractEventV0 {
    let ContractEventBody::V0(body) = &ev.body;
    body
}

/// The topic symbols, in order.
fn topics(ev: &ContractEvent) -> std::vec::Vec<std::string::String> {
    body(ev).topics.iter().map(name).collect()
}

/// The payload as (key, value) pairs in stored order. `#[contractevent]` writes a map, so the
/// stored order is lexicographic; `docs/EVENTS.md` lists fields in declaration order, and the two
/// differ. Both are pinned here so a consumer that reads by name and a consumer that reads by
/// position are covered.
fn payload(ev: &ContractEvent) -> std::vec::Vec<(std::string::String, ScVal)> {
    let ScVal::Map(Some(entries)) = &body(ev).data else {
        panic!("event data is not a map: {:?}", body(ev).data);
    };
    entries
        .iter()
        .map(|e| (name(&e.key), e.val.clone()))
        .collect()
}

fn key_order(ev: &ContractEvent) -> std::vec::Vec<std::string::String> {
    payload(ev).into_iter().map(|(k, _)| k).collect()
}

/// One payload field by name, which is how the indexer reaches it.
fn field(ev: &ContractEvent, key: &str) -> ScVal {
    payload(ev)
        .into_iter()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v)
        .unwrap_or_else(|| panic!("no {key} field, keys are {:?}", key_order(ev)))
}

/// The `("pact", <name>)` event the pact contract published during the last invocation, as the raw
/// XDR an indexer would decode, and nothing else: exactly one pact event per transition is part of
/// the contract's invariants, so a second one fails here rather than confusing a consumer later.
fn pact_event(f: &Fixture, event: &str, data: Map<Symbol, Val>) -> ContractEvent {
    let env = &f.env;
    let emitted = env.events().all().filter_by_contract(&f.pact.address);
    let events = emitted.events();
    assert_eq!(
        events.len(),
        1,
        "pact events published by the last invocation: {events:?}"
    );
    let topic_vals: Vec<Val> = vec![env, sym(env, "pact"), sym(env, event)];
    let expected: Vec<(Address, Vec<Val>, Val)> = vec![
        env,
        (f.pact.address.clone(), topic_vals, data.into_val(env)),
    ];
    assert_eq!(
        emitted, expected,
        "the {event} event does not match docs/EVENTS.md"
    );
    let published = events[0].clone();
    assert_eq!(topics(&published).len(), 2, "topic pair for {event}");
    assert_eq!(topics(&published)[0], "pact", "first topic of {event}");
    assert_eq!(topics(&published)[1], event, "second topic of {event}");
    published
}

/// An `i128` amount, reassembled from the two halves the network stores it in.
fn stroops(value: &ScVal) -> i128 {
    let ScVal::I128(parts) = value else {
        panic!("amount is not an i128: {value:?}");
    };
    ((i128::from(parts.hi)) << 64) | i128::from(parts.lo)
}

/// A small unsigned value: the `u32` deadlines, the `u32` unit count, and the integer discriminant
/// each enum type is written as.
fn counter(value: &ScVal) -> u32 {
    let ScVal::U32(n) = value else {
        panic!("counter is not a u32: {value:?}");
    };
    *n
}

fn flag(value: &ScVal) -> bool {
    let ScVal::Bool(b) = value else {
        panic!("flag is not a bool: {value:?}");
    };
    *b
}

/// `docs/EVENTS.md` promises the two amounts of a terminal event always add back to the escrowed
/// cap, whichever party the verdict favoured.
fn amounts_add_to_cap(ev: &ContractEvent, cap: i128) {
    let seller = stroops(&field(ev, "to_seller"));
    let buyer = stroops(&field(ev, "to_buyer"));
    assert_eq!(
        seller + buyer,
        cap,
        "{:?} does not add up to the cap",
        payload(ev)
    );
}

/// The token amounts moved by the last invocation, in transfer order. An indexer that totals the
/// SAC events instead of reading the lifecycle payload has to arrive at the same numbers.
fn transfers(f: &Fixture) -> std::vec::Vec<i128> {
    f.env
        .events()
        .all()
        .events()
        .iter()
        .filter(|ev| {
            body(ev)
                .topics
                .first()
                .is_some_and(|topic| name(topic) == "transfer")
        })
        .map(|ev| stroops(&body(ev).data))
        .collect()
}

#[test]
fn opened_carries_every_documented_field() {
    let f = Fixture::new();
    let pact_id = f.open(1);
    let ev = pact_event(
        &f,
        "opened",
        map![
            &f.env,
            (Symbol::new(&f.env, "buyer"), f.buyer.into_val(&f.env)),
            (Symbol::new(&f.env, "cap"), CAP.into_val(&f.env)),
            (
                Symbol::new(&f.env, "condition_hash"),
                f.condition_hash(1).into_val(&f.env)
            ),
            (Symbol::new(&f.env, "metered"), false.into_val(&f.env)),
            (
                Symbol::new(&f.env, "pact_id"),
                pact_id.clone().into_val(&f.env)
            ),
            (Symbol::new(&f.env, "seller"), f.seller.into_val(&f.env)),
            (
                Symbol::new(&f.env, "settle_deadline"),
                (START_LEDGER + SETTLE_LEDGERS).into_val(&f.env)
            ),
            (
                Symbol::new(&f.env, "silence"),
                Silence::Refund.into_val(&f.env)
            ),
            (
                Symbol::new(&f.env, "verdict_deadline"),
                (START_LEDGER + VERDICT_LEDGERS).into_val(&f.env)
            ),
        ],
    );

    assert_eq!(
        key_order(&ev),
        std::vec![
            "buyer",
            "cap",
            "condition_hash",
            "metered",
            "pact_id",
            "seller",
            "settle_deadline",
            "silence",
            "verdict_deadline"
        ],
        "opened payload keys, in stored order"
    );
    assert_eq!(stroops(&field(&ev, "cap")), CAP);
    assert_eq!(
        counter(&field(&ev, "silence")),
        1,
        "Refund is documented as 1"
    );
    assert!(!flag(&field(&ev, "metered")));
}

#[test]
fn opened_marks_a_metered_pact_without_changing_its_shape() {
    let f = Fixture::new();
    let pact_id = f.pact.open(&f.metered_params(1));
    let ev = pact_event(
        &f,
        "opened",
        map![
            &f.env,
            (Symbol::new(&f.env, "buyer"), f.buyer.into_val(&f.env)),
            (Symbol::new(&f.env, "cap"), CAP.into_val(&f.env)),
            (
                Symbol::new(&f.env, "condition_hash"),
                f.condition_hash(1).into_val(&f.env)
            ),
            (Symbol::new(&f.env, "metered"), true.into_val(&f.env)),
            (Symbol::new(&f.env, "pact_id"), pact_id.into_val(&f.env)),
            (Symbol::new(&f.env, "seller"), f.seller.into_val(&f.env)),
            (
                Symbol::new(&f.env, "settle_deadline"),
                (START_LEDGER + SETTLE_LEDGERS).into_val(&f.env)
            ),
            (
                Symbol::new(&f.env, "silence"),
                Silence::Refund.into_val(&f.env)
            ),
            (
                Symbol::new(&f.env, "verdict_deadline"),
                (START_LEDGER + VERDICT_LEDGERS).into_val(&f.env)
            ),
        ],
    );

    assert!(flag(&field(&ev, "metered")));
    assert_eq!(
        counter(&field(&ev, "silence")),
        1,
        "a metered pact still opens with the documented default silence"
    );
}

#[test]
fn verdict_reports_the_allow_and_the_envelope_hash() {
    let f = Fixture::new();
    let pact_id = f.open(1);
    f.verdict(&pact_id, Verdict::Allow, CAP / 2);
    let ev = pact_event(
        &f,
        "verdict",
        map![
            &f.env,
            (Symbol::new(&f.env, "amount"), (CAP / 2).into_val(&f.env)),
            (
                Symbol::new(&f.env, "envelope_hash"),
                f.condition_hash(0xee).into_val(&f.env)
            ),
            (Symbol::new(&f.env, "pact_id"), pact_id.into_val(&f.env)),
            (
                Symbol::new(&f.env, "verdict"),
                Verdict::Allow.into_val(&f.env)
            ),
        ],
    );

    assert_eq!(
        key_order(&ev),
        std::vec!["amount", "envelope_hash", "pact_id", "verdict"]
    );
    assert_eq!(
        counter(&field(&ev, "verdict")),
        1,
        "Allow is documented as 1"
    );
    assert_eq!(stroops(&field(&ev, "amount")), CAP / 2);
}

#[test]
fn a_deny_verdict_reports_amount_zero() {
    let f = Fixture::new();
    let pact_id = f.open(1);
    f.verdict(&pact_id, Verdict::Deny, 0);
    let ev = pact_event(
        &f,
        "verdict",
        map![
            &f.env,
            (Symbol::new(&f.env, "amount"), 0i128.into_val(&f.env)),
            (
                Symbol::new(&f.env, "envelope_hash"),
                f.condition_hash(0xee).into_val(&f.env)
            ),
            (Symbol::new(&f.env, "pact_id"), pact_id.into_val(&f.env)),
            (
                Symbol::new(&f.env, "verdict"),
                Verdict::Deny.into_val(&f.env)
            ),
        ],
    );

    assert_eq!(
        counter(&field(&ev, "verdict")),
        2,
        "Deny is documented as 2"
    );
    assert_eq!(stroops(&field(&ev, "amount")), 0);
}

#[test]
fn a_full_settle_pays_the_seller_the_cap_and_the_buyer_nothing() {
    let f = Fixture::new();
    let pact_id = f.open(1);
    f.verdict(&pact_id, Verdict::Allow, CAP);
    f.pact.settle(&pact_id, &CAP);
    let ev = pact_event(
        &f,
        "settled",
        map![
            &f.env,
            (Symbol::new(&f.env, "pact_id"), pact_id.into_val(&f.env)),
            (Symbol::new(&f.env, "to_buyer"), 0i128.into_val(&f.env)),
            (Symbol::new(&f.env, "to_seller"), CAP.into_val(&f.env)),
        ],
    );

    assert_eq!(
        key_order(&ev),
        std::vec!["pact_id", "to_buyer", "to_seller"]
    );
    amounts_add_to_cap(&ev, CAP);
    // One transfer, because `pay_out` skips a zero amount; an indexer that totals transfers must
    // see the same split the event claims.
    assert_eq!(transfers(&f), std::vec![CAP]);
}

#[test]
fn a_partial_settle_splits_the_cap_and_both_transfers_are_published() {
    let f = Fixture::new();
    let pact_id = f.open(1);
    f.verdict(&pact_id, Verdict::Allow, CAP);
    f.pact.settle(&pact_id, &(CAP / 3));
    let ev = pact_event(
        &f,
        "settled",
        map![
            &f.env,
            (Symbol::new(&f.env, "pact_id"), pact_id.into_val(&f.env)),
            (
                Symbol::new(&f.env, "to_buyer"),
                (CAP - CAP / 3).into_val(&f.env)
            ),
            (Symbol::new(&f.env, "to_seller"), (CAP / 3).into_val(&f.env)),
        ],
    );

    amounts_add_to_cap(&ev, CAP);
    assert_eq!(
        transfers(&f),
        std::vec![CAP / 3, CAP - CAP / 3],
        "seller transfer first, then the buyer refund"
    );
}

#[test]
fn a_silence_pay_settle_pays_the_full_cap() {
    // No verdict ever arrived, yet the seller's settle after the deadline owes the whole cap.
    let f = Fixture::new();
    let mut params = f.params(1);
    params.silence = Silence::Pay;
    let pact_id = f.pact.open(&params);
    f.advance_to(START_LEDGER + VERDICT_LEDGERS + 1);
    f.pact.settle(&pact_id, &CAP);
    let ev = pact_event(
        &f,
        "settled",
        map![
            &f.env,
            (Symbol::new(&f.env, "pact_id"), pact_id.into_val(&f.env)),
            (Symbol::new(&f.env, "to_buyer"), 0i128.into_val(&f.env)),
            (Symbol::new(&f.env, "to_seller"), CAP.into_val(&f.env)),
        ],
    );

    assert_eq!(stroops(&field(&ev, "to_seller")), CAP);
    assert_eq!(stroops(&field(&ev, "to_buyer")), 0);
    amounts_add_to_cap(&ev, CAP);
}

#[test]
fn closing_a_meter_at_zero_units_returns_the_whole_cap() {
    let f = Fixture::new();
    let pact_id = f.pact.open(&f.metered_params(1));
    let signature = f.sign_usage(&pact_id, 0);
    f.pact.close_meter(&pact_id, &0, &signature);
    let ev = pact_event(
        &f,
        "meter_closed",
        map![
            &f.env,
            (Symbol::new(&f.env, "pact_id"), pact_id.into_val(&f.env)),
            (Symbol::new(&f.env, "to_buyer"), CAP.into_val(&f.env)),
            (Symbol::new(&f.env, "to_seller"), 0i128.into_val(&f.env)),
            (Symbol::new(&f.env, "units"), 0u32.into_val(&f.env)),
        ],
    );

    assert_eq!(
        key_order(&ev),
        std::vec!["pact_id", "to_buyer", "to_seller", "units"]
    );
    assert_eq!(stroops(&field(&ev, "to_seller")), 0);
    assert_eq!(stroops(&field(&ev, "to_buyer")), CAP);
    amounts_add_to_cap(&ev, CAP);
    assert_eq!(transfers(&f), std::vec![CAP], "only the buyer was paid");
}

#[test]
fn meter_closed_pays_units_times_the_unit_price() {
    let f = Fixture::new();
    let pact_id = f.pact.open(&f.metered_params(1));
    let units = 250u32;
    let price = 1_000i128; // `metered_params` sets `unit_price` to this.
    let signature = f.sign_usage(&pact_id, units);
    f.pact.close_meter(&pact_id, &units, &signature);
    let actual = i128::from(units) * price;
    let ev = pact_event(
        &f,
        "meter_closed",
        map![
            &f.env,
            (Symbol::new(&f.env, "pact_id"), pact_id.into_val(&f.env)),
            (
                Symbol::new(&f.env, "to_buyer"),
                (CAP - actual).into_val(&f.env)
            ),
            (Symbol::new(&f.env, "to_seller"), actual.into_val(&f.env)),
            (Symbol::new(&f.env, "units"), units.into_val(&f.env)),
        ],
    );

    assert_eq!(stroops(&field(&ev, "to_seller")), actual);
    assert_eq!(counter(&field(&ev, "units")), units);
    amounts_add_to_cap(&ev, CAP);
    assert_eq!(transfers(&f), std::vec![actual, CAP - actual]);
}

#[test]
fn released_names_which_rule_freed_the_escrow() {
    // Denied = 1, Silence = 2, Deadline = 3, all from one entrypoint, so an indexer can tell a
    // refund from a forfeiture without re-deriving the rule.
    let f = Fixture::new();
    let denied = f.open(1);
    f.verdict(&denied, Verdict::Deny, 0);
    f.pact.release(&denied);
    let ev = pact_event(
        &f,
        "released",
        map![
            &f.env,
            (Symbol::new(&f.env, "pact_id"), denied.into_val(&f.env)),
            (
                Symbol::new(&f.env, "reason"),
                ReleaseReason::Denied.into_val(&f.env)
            ),
            (Symbol::new(&f.env, "to_buyer"), CAP.into_val(&f.env)),
        ],
    );
    assert_eq!(key_order(&ev), std::vec!["pact_id", "reason", "to_buyer"]);
    assert_eq!(counter(&field(&ev, "reason")), 1);
    assert_eq!(stroops(&field(&ev, "to_buyer")), CAP);

    f.advance_to(f.now() + VERDICT_LEDGERS + 1);
    let silence = f.open(2);
    f.advance_to(f.now() + VERDICT_LEDGERS + 1);
    f.pact.release(&silence);
    let ev = pact_event(
        &f,
        "released",
        map![
            &f.env,
            (Symbol::new(&f.env, "pact_id"), silence.into_val(&f.env)),
            (
                Symbol::new(&f.env, "reason"),
                ReleaseReason::Silence.into_val(&f.env)
            ),
            (Symbol::new(&f.env, "to_buyer"), CAP.into_val(&f.env)),
        ],
    );
    assert_eq!(counter(&field(&ev, "reason")), 2);

    f.advance_to(f.now() + VERDICT_LEDGERS + 1);
    let deadline = f.open(3);
    f.verdict(&deadline, Verdict::Allow, CAP / 2);
    f.advance_to(f.now() + SETTLE_LEDGERS + 1);
    f.pact.release(&deadline);
    let ev = pact_event(
        &f,
        "released",
        map![
            &f.env,
            (Symbol::new(&f.env, "pact_id"), deadline.into_val(&f.env)),
            (
                Symbol::new(&f.env, "reason"),
                ReleaseReason::Deadline.into_val(&f.env)
            ),
            (Symbol::new(&f.env, "to_buyer"), CAP.into_val(&f.env)),
        ],
    );
    assert_eq!(counter(&field(&ev, "reason")), 3);
    assert_eq!(stroops(&field(&ev, "to_buyer")), CAP);
}

#[test]
fn verifier_set_publishes_only_the_new_key() {
    let f = Fixture::new();
    let successor = public_key(&f.env, &signing_key(8));
    f.pact.set_verifier(&successor);
    let ev = pact_event(
        &f,
        "verifier_set",
        map![
            &f.env,
            (Symbol::new(&f.env, "key"), successor.into_val(&f.env))
        ],
    );

    assert_eq!(key_order(&ev), std::vec!["key"]);
    assert_eq!(
        transfers(&f),
        std::vec::Vec::<i128>::new(),
        "a rotation moves no funds"
    );
}

#[test]
fn a_rejected_transition_publishes_no_event() {
    let f = Fixture::new();
    let pact_id = f.open(1);
    assert_eq!(pact_event_count(&f), 1, "open published its event");

    // No verdict yet, so this settle is refused on state; the event log must not change.
    assert!(f.pact.try_settle(&pact_id, &CAP).is_err());
    assert_eq!(
        pact_event_count(&f),
        0,
        "a refused settle published an event"
    );

    let bad = f.attestation(&f.condition_hash(0xdd), Verdict::Allow, CAP);
    let signature = f.sign(&bad);
    assert_eq!(
        f.pact.try_record_verdict(&pact_id, &bad, &signature),
        Err(Ok(crate::Error::AttestationMismatch))
    );
    assert_eq!(
        pact_event_count(&f),
        0,
        "a refused verdict published an event"
    );

    assert!(f
        .pact
        .try_close_meter(&pact_id, &1, &f.sign_usage(&pact_id, 1))
        .is_err());
    assert_eq!(
        pact_event_count(&f),
        0,
        "a refused meter close published an event"
    );
}

/// `events().all()` reports only the last invocation, so this counts the pact events one call
/// after it happened — which is exactly the granularity the contract promises per transition.
fn pact_event_count(f: &Fixture) -> usize {
    f.env
        .events()
        .all()
        .filter_by_contract(&f.pact.address)
        .events()
        .len()
}

#[test]
fn each_transition_publishes_exactly_one_lifecycle_event() {
    let f = Fixture::new();
    let pact_id = f.open(1);
    assert_eq!(pact_event_count(&f), 1);
    f.verdict(&pact_id, Verdict::Allow, CAP);
    assert_eq!(pact_event_count(&f), 1);
    f.pact.settle(&pact_id, &(CAP / 2));
    assert_eq!(pact_event_count(&f), 1);
    // Exactly one of settled / meter_closed / released per pact (invariant 1): a second terminal
    // call publishes nothing at all.
    assert!(f.pact.try_settle(&pact_id, &(CAP / 2)).is_err());
    assert_eq!(pact_event_count(&f), 0);
}
