//! The Tier A ceilings in `budget.rs` were measured on happy paths. This suite holds the same
//! ceilings over the secondary branches — a settle that moves money twice, a settle with no
//! verdict at all, the two release rules nobody measured, and a metered close that refunds — so an
//! extra host call on one of them fails here instead of aborting on mainnet
//! (ROADMAP C-35, #146).
//!
//! Every limit is the ceiling already published for that entrypoint in `budget.toml`; nothing here
//! raises one. The value each branch measures is recorded above its test (WASM mode,
//! `Fixture::with_wasm`), and the unbudgeted companions prove the call under measurement really
//! moved the funds — a budget test alone would pass on a branch that silently did nothing.

use budget_macros::budget_lt;
// The macro expansion uses std's `format!`, `String` and `ToString`; this crate is `no_std`.
#[allow(unused_imports)]
use std::{
    format,
    string::{String, ToString},
};

use super::*;
use crate::{Error, PactState, Silence, Verdict};

fn setup() -> (Fixture, soroban_sdk::Env) {
    let f = Fixture::with_wasm();
    let env = f.env.clone();
    (f, env)
}

fn reset(env: &soroban_sdk::Env) {
    env.cost_estimate().budget().reset_default();
}

/// `(cpu, mem)` consumed by `call`, with nothing else in the budget window.
fn measure(f: &Fixture, call: impl FnOnce(&Fixture)) -> (u64, u64) {
    reset(&f.env);
    call(f);
    let budget = f.env.cost_estimate().budget();
    (budget.cpu_instruction_cost(), budget.memory_bytes_cost())
}

// -- settle: one transfer vs two ---------------------------------------------

// measured: cpu 896_684, mem 1_441_582
#[test]
#[budget_lt(cpu = 1_240_000, mem = 1_700_000)]
fn a_settle_that_pays_the_full_cap_stays_under_the_settle_ceiling() {
    let (f, env) = setup();
    let pact_id = f.open(1);
    f.verdict(&pact_id, Verdict::Allow, CAP);
    reset(&env);
    f.pact.settle(&pact_id, &CAP);
}

// measured: cpu 1_080_071, mem 1_478_532 — the worst settle branch, and the one `budget.rs`
// covers only at cap/2 without pinning the gap against the single-transfer path.
#[test]
#[budget_lt(cpu = 1_240_000, mem = 1_700_000)]
fn a_settle_that_splits_the_cap_stays_under_the_settle_ceiling() {
    let (f, env) = setup();
    let pact_id = f.open(1);
    f.verdict(&pact_id, Verdict::Allow, CAP);
    reset(&env);
    f.pact.settle(&pact_id, &(CAP / 2));
}

/// The second SAC `transfer` is why the split needs its own test. Measured gap on this WASM:
/// 183_387 cpu / 36_950 mem. Asserted in both directions — non-zero so a settle that stopped
/// refunding the buyer cannot pass, and bounded so a ledger read or an extra event moved into that
/// path shows up as a failure here rather than as a headroom surprise later.
#[test]
fn a_partial_settle_costs_more_than_a_full_one_by_only_the_second_transfer() {
    let (one_transfer, _env) = setup();
    let cap_id = one_transfer.open(1);
    one_transfer.verdict(&cap_id, Verdict::Allow, CAP);
    let (full_cpu, full_mem) = measure(&one_transfer, |f| f.pact.settle(&cap_id, &CAP));

    let (two_transfers, _env) = setup();
    let split_id = two_transfers.open(1);
    two_transfers.verdict(&split_id, Verdict::Allow, CAP);
    let (split_cpu, split_mem) = measure(&two_transfers, |f| f.pact.settle(&split_id, &(CAP / 2)));

    assert!(
        split_cpu > full_cpu && split_mem > full_mem,
        "the refund transfer cost nothing: {split_cpu}/{split_mem} vs {full_cpu}/{full_mem}"
    );
    assert!(
        split_cpu - full_cpu < 300_000 && split_mem - full_mem < 60_000,
        "one extra transfer gained {}/{}, which is no longer just a transfer",
        split_cpu - full_cpu,
        split_mem - full_mem
    );
}

// -- settle with no verdict ---------------------------------------------------

// measured: cpu 892_310, mem 1_440_742 — no `envelope_hash` write, so it lands near a full settle.
#[test]
#[budget_lt(cpu = 1_240_000, mem = 1_700_000)]
fn a_silence_pay_settle_stays_under_the_settle_ceiling() {
    let (f, env) = setup();
    let mut params = f.params(1);
    params.silence = Silence::Pay;
    let pact_id = f.pact.open(&params);
    f.advance_to(START_LEDGER + VERDICT_LEDGERS + 1);
    reset(&env);
    f.pact.settle(&pact_id, &CAP);
}

#[test]
fn a_silence_pay_settle_pays_the_seller_the_whole_cap() {
    let (f, _env) = setup();
    let mut params = f.params(1);
    params.silence = Silence::Pay;
    let pact_id = f.pact.open(&params);
    f.advance_to(START_LEDGER + VERDICT_LEDGERS + 1);
    let buyer_before = f.balance(&f.buyer);
    f.pact.settle(&pact_id, &CAP);

    let pact = f.pact.get_pact(&pact_id);
    assert_eq!(pact.state, PactState::Settled);
    assert_eq!(pact.paid_to_seller, CAP);
    assert_eq!(pact.returned_to_buyer, 0);
    assert_eq!(f.balance(&f.buyer), buyer_before, "the buyer was refunded");
    assert_eq!(f.escrow_balance(), 0);
}

// -- release branches ---------------------------------------------------------

// measured: cpu 866_652, mem 1_423_716
#[test]
#[budget_lt(cpu = 1_010_000, mem = 1_640_000)]
fn a_silence_release_stays_under_the_release_ceiling() {
    let (f, env) = setup();
    let pact_id = f.open(1);
    f.advance_to(START_LEDGER + VERDICT_LEDGERS + 1);
    reset(&env);
    f.pact.release(&pact_id);
}

// measured: cpu 871_026, mem 1_424_556 — the `Allowed` state takes a different rule than the
// `budget_release` test's `Denied` one, and still moves the whole cap in a single transfer.
#[test]
#[budget_lt(cpu = 1_010_000, mem = 1_640_000)]
fn a_deadline_release_of_an_allowed_pact_stays_under_the_release_ceiling() {
    let (f, env) = setup();
    let pact_id = f.open(1);
    f.verdict(&pact_id, Verdict::Allow, CAP / 2);
    f.advance_to(START_LEDGER + SETTLE_LEDGERS + 1);
    reset(&env);
    f.pact.release(&pact_id);
}

#[test]
fn a_deadline_release_pays_the_cap_rather_than_the_allowed_amount() {
    let (f, _env) = setup();
    let pact_id = f.open(1);
    f.verdict(&pact_id, Verdict::Allow, CAP / 2);
    f.advance_to(START_LEDGER + SETTLE_LEDGERS + 1);
    let seller_before = f.balance(&f.seller);
    f.pact.release(&pact_id);

    let pact = f.pact.get_pact(&pact_id);
    assert_eq!(pact.state, PactState::Released);
    assert_eq!(pact.returned_to_buyer, CAP);
    assert_eq!(
        f.balance(&f.seller),
        seller_before,
        "a stale ALLOW paid the seller"
    );
    assert_eq!(f.escrow_balance(), 0);
}

// -- close_meter branches -----------------------------------------------------

// measured: cpu 1_552_918, mem 1_490_218 — the ed25519 check plus two transfers.
#[test]
#[budget_lt(cpu = 1_800_000, mem = 1_710_000)]
fn a_meter_close_that_refunds_almost_everything_stays_under_the_close_ceiling() {
    let (f, env) = setup();
    let pact_id = f.pact.open(&f.metered_params(1));
    let units = 1u32;
    let signature = f.sign_usage(&pact_id, units);
    reset(&env);
    f.pact.close_meter(&pact_id, &units, &signature);
}

// measured: cpu 1_369_531, mem 1_453_268 — the largest billable unit count, and one transfer
// because nothing is left to refund.
#[test]
#[budget_lt(cpu = 1_800_000, mem = 1_710_000)]
fn a_meter_close_at_exactly_the_cap_stays_under_the_close_ceiling() {
    let (f, env) = setup();
    let pact_id = f.pact.open(&f.metered_params(1));
    // `metered_params` prices a unit at 1_000 stroops, so this bills exactly the cap.
    let units = (CAP / 1_000) as u32;
    let signature = f.sign_usage(&pact_id, units);
    reset(&env);
    f.pact.close_meter(&pact_id, &units, &signature);
}

#[test]
fn a_meter_close_at_exactly_the_cap_leaves_nothing_to_refund() {
    let (f, _env) = setup();
    let pact_id = f.pact.open(&f.metered_params(1));
    let units = (CAP / 1_000) as u32;
    let buyer_before = f.balance(&f.buyer);
    let signature = f.sign_usage(&pact_id, units);
    f.pact.close_meter(&pact_id, &units, &signature);

    let pact = f.pact.get_pact(&pact_id);
    assert_eq!(pact.state, PactState::Settled);
    assert_eq!(pact.paid_to_seller, CAP);
    assert_eq!(pact.returned_to_buyer, 0);
    assert_eq!(f.balance(&f.buyer), buyer_before, "the buyer was refunded");
    assert_eq!(f.escrow_balance(), 0);
}

// -- failure modes inside the same window ------------------------------------
//
// A refusal has to be cheap as well as correct: it is the path an attacker repeats, and it aborts
// before any transfer. All three measure under 620_000 cpu against ceilings of 1.01M-1.8M.

// measured: cpu 602_563, mem 1_346_741
#[test]
#[budget_lt(cpu = 1_240_000, mem = 1_700_000)]
fn a_settle_above_the_allowed_amount_fails_closed_within_the_settle_ceiling() {
    let (f, env) = setup();
    let pact_id = f.open(1);
    f.verdict(&pact_id, Verdict::Allow, CAP / 2);
    reset(&env);
    assert_eq!(
        f.pact.try_settle(&pact_id, &(CAP / 2 + 1)),
        Err(Ok(Error::InvalidAmount))
    );
}

// measured: cpu 615_378, mem 1_351_231 — the signature is valid here, so the refusal costs the
// full ed25519 check and still lands well under the close ceiling.
#[test]
#[budget_lt(cpu = 1_800_000, mem = 1_710_000)]
fn a_meter_close_beyond_the_cap_fails_closed_within_the_close_ceiling() {
    let (f, env) = setup();
    let pact_id = f.pact.open(&f.metered_params(1));
    let units = (CAP / 1_000 + 1) as u32;
    let signature = f.sign_usage(&pact_id, units);
    reset(&env);
    assert_eq!(
        f.pact.try_close_meter(&pact_id, &units, &signature),
        Err(Ok(Error::InvalidAmount))
    );
}

// measured: cpu 577_067, mem 1_338_234
#[test]
#[budget_lt(cpu = 1_010_000, mem = 1_640_000)]
fn a_release_with_no_rule_met_fails_closed_within_the_release_ceiling() {
    let (f, env) = setup();
    let pact_id = f.open(1);
    reset(&env);
    assert_eq!(f.pact.try_release(&pact_id), Err(Ok(Error::NotReleasable)));
}

#[test]
fn a_rejected_settle_moves_nothing() {
    let (f, _env) = setup();
    let pact_id = f.open(1);
    f.verdict(&pact_id, Verdict::Allow, CAP / 2);
    let escrow = f.escrow_balance();
    let seller_before = f.balance(&f.seller);

    assert_eq!(
        f.pact.try_settle(&pact_id, &(CAP / 2 + 1)),
        Err(Ok(Error::InvalidAmount))
    );
    assert_eq!(f.pact.get_pact(&pact_id).state, PactState::Allowed);
    assert_eq!(f.balance(&f.seller), seller_before);
    assert_eq!(f.escrow_balance(), escrow);
}
