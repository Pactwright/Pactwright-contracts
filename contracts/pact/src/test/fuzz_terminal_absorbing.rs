//! Terminal states are absorbing (ROADMAP C-53, ARCHITECTURE_ESSENTIALS §4): once a pact is
//! `Settled` or `Released`, no sequence of `record_verdict`, `settle`, `close_meter`, `release`,
//! `extend_pact_ttl` or ledger advances changes its stored state or moves any token.
//!
//! Every terminal path is covered: M2 settle, `Silence::Pay` settle, `close_meter`, a Denied
//! release and an expired release.

use soroban_sdk::BytesN;

use super::*;
use crate::{Error, Pact, PactState, Silence, Verdict};

/// Each case builds a fresh env and replays STEPS calls, so this target runs fewer cases than the others.
const ITERATIONS: usize = 50;
const STEPS: usize = 8;
/// Keeps ledger jumps inside the TTL of every entry the test env created.
const MAX_JUMP: u32 = 20_000;
const UNITS: u32 = 7;

#[derive(Clone, Copy, Debug)]
enum Path {
    M2Settle,
    SilencePaySettle,
    CloseMeter,
    DeniedRelease,
    ExpiredRelease,
}

const PATHS: [Path; 5] = [
    Path::M2Settle,
    Path::SilencePaySettle,
    Path::CloseMeter,
    Path::DeniedRelease,
    Path::ExpiredRelease,
];

/// Drives one pact to a terminal state and returns it with the state it must stay in.
fn terminal_pact(f: &Fixture, path: Path) -> (BytesN<32>, PactState) {
    match path {
        Path::M2Settle => {
            let id = f.open(1);
            f.verdict(&id, Verdict::Allow, CAP);
            f.pact.settle(&id, &(CAP / 2));
            (id, PactState::Settled)
        }
        Path::SilencePaySettle => {
            let mut params = f.params(1);
            params.silence = Silence::Pay;
            let id = f.pact.open(&params);
            f.advance_to(START_LEDGER + VERDICT_LEDGERS + 1);
            f.pact.settle(&id, &CAP);
            (id, PactState::Settled)
        }
        Path::CloseMeter => {
            let id = f.pact.open(&f.metered_params(1));
            f.pact.close_meter(&id, &UNITS, &f.sign_usage(&id, UNITS));
            (id, PactState::Settled)
        }
        Path::DeniedRelease => {
            let id = f.open(1);
            f.verdict(&id, Verdict::Deny, 0);
            f.pact.release(&id);
            (id, PactState::Released)
        }
        Path::ExpiredRelease => {
            let id = f.open(1);
            f.advance_to(START_LEDGER + SETTLE_LEDGERS + 1);
            f.pact.release(&id);
            (id, PactState::Released)
        }
    }
}

/// Everything a mutation could change: the stored pact and all three token balances.
fn snapshot(f: &Fixture, id: &BytesN<32>) -> (Pact, [i128; 3]) {
    (
        f.pact.get_pact(id),
        [
            f.balance(&f.buyer),
            f.balance(&f.seller),
            f.escrow_balance(),
        ],
    )
}

/// One mutation attempt chosen by `op`. Returns whether the call must be rejected.
fn attempt(f: &Fixture, id: &BytesN<32>, op: u8, arg: u64, sig: &[u8; 64]) {
    let garbage = BytesN::from_array(&f.env, sig);
    match op % 8 {
        // A correctly signed verdict, which must be refused because of the state alone.
        0 => {
            let verdict = if arg.is_multiple_of(2) {
                Verdict::Allow
            } else {
                Verdict::Deny
            };
            let a = f.attestation(id, verdict, 1 + (arg % CAP as u64) as i128);
            let r = f.pact.try_record_verdict(id, &a, &f.sign(&a));
            assert_eq!(r, Err(Ok(Error::InvalidState)));
        }
        // A forged verdict.
        1 => {
            let a = f.attestation(id, Verdict::Allow, CAP);
            assert!(f.pact.try_record_verdict(id, &a, &garbage).is_err());
        }
        2 => {
            let r = f.pact.try_settle(id, &((arg % (2 * CAP as u64)) as i128));
            assert!(r.is_err());
            assert!(!matches!(r, Err(Err(_))), "settle trapped");
        }
        // A correctly signed voucher: NotMetered on escrow pacts, InvalidState on metered ones.
        3 => {
            let units = (arg % u64::from(UNITS + 1)) as u32;
            let r = f.pact.try_close_meter(id, &units, &f.sign_usage(id, units));
            assert!(matches!(
                r,
                Err(Ok(Error::NotMetered)) | Err(Ok(Error::InvalidState))
            ));
        }
        4 => {
            let r = f.pact.try_close_meter(id, &UNITS, &garbage);
            assert!(r.is_err());
        }
        5 => assert_eq!(f.pact.try_release(id), Err(Ok(Error::InvalidState))),
        // Extending the TTL of a terminal pact is refused (see edge_extend_ttl.rs); either way
        // nothing it does may be visible in the snapshot taken around it.
        6 => {
            let _ = f.pact.try_extend_pact_ttl(id);
        }
        _ => {}
    }
}

/// Random call sequences and ledger advances after every terminal path change nothing.
#[test]
fn fuzz_terminal_states_are_absorbing() {
    bolero::check!()
        .with_type::<(u8, [(u8, u64, u32); STEPS], [u8; 64])>()
        .with_iterations(ITERATIONS)
        .for_each(|(path, steps, sig)| {
            let f = Fixture::new();
            let (id, expected_state) = terminal_pact(&f, PATHS[usize::from(*path) % PATHS.len()]);
            let baseline = snapshot(&f, &id);
            assert_eq!(baseline.0.state, expected_state);
            assert_eq!(
                baseline.0.paid_to_seller + baseline.0.returned_to_buyer,
                baseline.0.cap
            );
            assert_eq!(baseline.1[2], 0, "escrow is empty at the terminal state");

            let ceiling = f.now().saturating_add(MAX_JUMP);
            for &(op, arg, jump) in steps {
                let before = snapshot(&f, &id);
                attempt(&f, &id, op, arg, sig);
                assert_eq!(snapshot(&f, &id), before, "op {op} changed a terminal pact");

                // Ledger jump, capped so every entry the env created is still live.
                f.advance_to(f.now().saturating_add(jump % 5_000).min(ceiling));
                assert_eq!(
                    snapshot(&f, &id),
                    before,
                    "a ledger jump changed a terminal pact"
                );
            }
            assert_eq!(snapshot(&f, &id), baseline);
        });
}

/// Deterministic cover of every path x every mutation, including the explicit calls from the
/// issue: nothing changes, and `extend_pact_ttl` leaves state and balances untouched.
#[test]
fn every_terminal_path_rejects_every_mutation() {
    for path in PATHS {
        let f = Fixture::new();
        let (id, state) = terminal_pact(&f, path);
        let baseline = snapshot(&f, &id);
        let sig = [0x5a; 64];
        for ledger_jump in [0u32, 1, VERDICT_LEDGERS + 1, SETTLE_LEDGERS + 1, 3_000] {
            f.advance_to(START_LEDGER + SETTLE_LEDGERS + 1 + ledger_jump);
            for op in 0..8u8 {
                for arg in [0u64, 1, CAP as u64 - 1, CAP as u64, 2 * CAP as u64] {
                    attempt(&f, &id, op, arg, &sig);
                    assert_eq!(snapshot(&f, &id), baseline, "{path:?} op {op} arg {arg}");
                }
            }
        }
        assert_eq!(f.pact.get_pact(&id).state, state, "{path:?}");
    }
}
