//! Stateful random action-sequence fuzzing harness (ROADMAP C-57 / #188).
//!
//! Generates arbitrary sequences of 1..=20 operations (`open`, `record_verdict`, `settle`,
//! `close_meter`, `release`, `extend_pact_ttl`, `set_verifier`, and ledger clock advances),
//! maintains a shadow model of expected pact state and token balances, and asserts all 8
//! invariants from `docs/INVARIANTS.md` after every step.

use std::vec::Vec;

use bolero::TypeGenerator;
use ed25519_dalek::{Signer, SigningKey};
use soroban_sdk::{
    testutils::{MockAuth, MockAuthInvoke},
    BytesN, IntoVal,
};

use super::*;
use crate::{
    Error, MeterTerms, Metering, OpenParams, PactState, Silence, UsageVoucher, Verdict,
    VerdictAttestation,
};

const ITERATIONS: usize = 120;
const UNIT_PRICE: i128 = 1_000;
const METER_SEED: u8 = 9;

#[derive(Debug, Clone, Copy, TypeGenerator)]
enum AmountChoice {
    Zero,
    One,
    HalfCap,
    ExactCap,
    OverCap,
    Negative,
}

#[derive(Debug, Clone, Copy, TypeGenerator)]
enum RawAction {
    Open {
        cap_raw: u64,
        metered: bool,
        silence_pay: bool,
        verdict_offset: u16,
        settle_offset: u16,
        reuse_last_nonce: bool,
    },
    RecordVerdict {
        target: u8,
        allow: bool,
        amount_choice: AmountChoice,
        use_current_verifier: bool,
        cross_pact: bool,
        bad_sig: bool,
    },
    Settle {
        target: u8,
        amount_choice: AmountChoice,
        admin_only_auth: bool,
    },
    CloseMeter {
        target: u8,
        units_choice: AmountChoice,
        bad_sig: bool,
        admin_only_auth: bool,
    },
    Release {
        target: u8,
    },
    ExtendPactTtl {
        target: u8,
    },
    SetVerifier {
        key_seed: u8,
    },
    AdvanceClock {
        delta: u16,
    },
}

#[derive(Clone)]
struct ShadowPact {
    id: BytesN<32>,
    cap: i128,
    condition_hash: BytesN<32>,
    verifier: SigningKey,
    metered: bool,
    silence: Silence,
    opened_ledger: u32,
    verdict_deadline: u32,
    settle_deadline: u32,
    state: PactState,
    allowed_amount: i128,
    has_envelope: bool,
    paid_to_seller: i128,
    returned_to_buyer: i128,
}

struct ShadowModel {
    pacts: Vec<ShadowPact>,
    buyer_balance: i128,
    seller_balance: i128,
    next_nonce: u64,
    current_verifier: SigningKey,
}

impl ShadowModel {
    fn new(initial_verifier: SigningKey) -> Self {
        Self {
            pacts: Vec::new(),
            buyer_balance: FUNDS,
            seller_balance: 0,
            next_nonce: 1,
            current_verifier: initial_verifier,
        }
    }

    fn target_pact(&self, target: u8) -> Option<usize> {
        if self.pacts.is_empty() {
            None
        } else {
            Some((target as usize) % self.pacts.len())
        }
    }
}

fn pick_amount(choice: AmountChoice, cap: i128, allowed: i128) -> i128 {
    let reference = if allowed > 0 { allowed } else { cap };
    match choice {
        AmountChoice::Zero => 0,
        AmountChoice::One => 1,
        AmountChoice::HalfCap => (reference / 2).max(1),
        AmountChoice::ExactCap => reference,
        AmountChoice::OverCap => reference.saturating_add(1),
        AmountChoice::Negative => -1,
    }
}

fn pick_units(choice: AmountChoice, cap: i128) -> u32 {
    let max_units = (cap / UNIT_PRICE) as u32;
    match choice {
        AmountChoice::Zero | AmountChoice::Negative => 0,
        AmountChoice::One => 1,
        AmountChoice::HalfCap => max_units / 2,
        AmountChoice::ExactCap => max_units,
        AmountChoice::OverCap => max_units.saturating_add(1),
    }
}

fn sign_usage_with(f: &Fixture, key: &SigningKey, pact_id: &BytesN<32>, units: u32) -> BytesN<64> {
    let voucher = UsageVoucher {
        pact_id: pact_id.clone(),
        units,
    };
    let digest = hashing::usage_message(&f.env, &voucher).to_array();
    BytesN::from_array(&f.env, &key.sign(&digest).to_bytes())
}

/// Asserts all 8 invariants from `docs/INVARIANTS.md` against the contract and shadow model.
fn assert_all_invariants(f: &Fixture, shadow: &ShadowModel) {
    // Invariant 6 (config): config verifier matches the latest set_verifier key.
    assert_eq!(
        f.pact.get_config().verifier,
        public_key(&f.env, &shadow.current_verifier)
    );

    let mut expected_escrow: i128 = 0;

    for sp in &shadow.pacts {
        let on_chain = f.pact.get_pact(&sp.id);

        // Invariant 1: Pact state matches shadow (terminal states never revert or switch).
        assert_eq!(on_chain.state, sp.state);
        assert_eq!(on_chain.opened_ledger, sp.opened_ledger);

        // Invariant 2: paid_to_seller + returned_to_buyer == cap at terminal state; 0 otherwise.
        assert_eq!(on_chain.paid_to_seller, sp.paid_to_seller);
        assert_eq!(on_chain.returned_to_buyer, sp.returned_to_buyer);
        if on_chain.state.is_terminal() {
            assert_eq!(
                on_chain.paid_to_seller + on_chain.returned_to_buyer,
                on_chain.cap
            );
        } else {
            assert_eq!(on_chain.paid_to_seller, 0);
            assert_eq!(on_chain.returned_to_buyer, 0);
            expected_escrow += on_chain.cap;
        }

        // Invariant 5: Attestation recorded iff state moved past Funded (for non-metered pacts).
        if sp.has_envelope {
            assert!(on_chain.envelope_hash.is_some());
            assert_ne!(on_chain.state, PactState::Funded);
        } else {
            assert!(on_chain.envelope_hash.is_none());
        }

        // Invariant 6: set_verifier never affects an already-open pact's snapshotted verifier.
        assert_eq!(on_chain.verifier, public_key(&f.env, &sp.verifier));

        // Invariant 8: Metering mode is immutable.
        assert_eq!(matches!(on_chain.meter, Metering::Units(_)), sp.metered);
    }

    // Invariant 3: Contract token balance equals the sum of `cap` over non-terminal pacts.
    assert_eq!(f.escrow_balance(), expected_escrow);
    assert_eq!(f.balance(&f.buyer), shadow.buyer_balance);
    assert_eq!(f.balance(&f.seller), shadow.seller_balance);
    assert_eq!(
        f.balance(&f.buyer) + f.balance(&f.seller) + f.escrow_balance(),
        FUNDS
    );

    // Invariant 4: Admin never holds pact funds.
    assert_eq!(f.balance(&f.admin), 0);
}

fn step(f: &Fixture, shadow: &mut ShadowModel, action: RawAction) {
    match action {
        RawAction::Open {
            cap_raw,
            metered,
            silence_pay,
            verdict_offset,
            settle_offset,
            reuse_last_nonce,
        } => {
            // Keep caps bounded so multiple pacts can be funded from FUNDS.
            let cap = 1_000 + (cap_raw % (CAP as u64)) as i128;
            let now = f.now();
            let v_off = 1 + u32::from(verdict_offset % 400);
            let s_off = 1 + u32::from(settle_offset % 400);
            let verdict_deadline = now.saturating_add(v_off);
            let settle_deadline = verdict_deadline.saturating_add(s_off);

            let nonce = if reuse_last_nonce && shadow.next_nonce > 1 {
                shadow.next_nonce - 1
            } else {
                let n = shadow.next_nonce;
                shadow.next_nonce += 1;
                n
            };

            let condition_hash = f.condition_hash(1);
            let meter = if metered {
                Metering::Units(MeterTerms {
                    unit_price: UNIT_PRICE,
                    meter_key: public_key(&f.env, &signing_key(METER_SEED)),
                })
            } else {
                Metering::None
            };
            let silence = if silence_pay {
                Silence::Pay
            } else {
                Silence::Refund
            };

            let params = OpenParams {
                buyer: f.buyer.clone(),
                seller: f.seller.clone(),
                cap,
                nonce,
                condition_hash: condition_hash.clone(),
                meter,
                silence,
                verdict_deadline,
                settle_deadline,
            };

            let expected_id = hashing::pact_id(
                &f.env,
                &f.pact.address,
                &f.buyer,
                &f.seller,
                nonce,
                &condition_hash,
            );
            let already_exists = shadow.pacts.iter().any(|p| p.id == expected_id);
            let deadlines_ok = now < verdict_deadline
                && verdict_deadline < settle_deadline
                && settle_deadline <= now.saturating_add(MAX_PACT_LEDGERS);
            let can_afford = shadow.buyer_balance >= cap;

            let res = f.pact.try_open(&params);
            if !already_exists && deadlines_ok && can_afford {
                let pact_id = res
                    .expect("valid open should not fail")
                    .expect("valid open should return Ok");
                assert_eq!(pact_id, expected_id);
                shadow.buyer_balance -= cap;
                shadow.pacts.push(ShadowPact {
                    id: pact_id,
                    cap,
                    condition_hash,
                    verifier: shadow.current_verifier.clone(),
                    metered,
                    silence,
                    opened_ledger: now,
                    verdict_deadline,
                    settle_deadline,
                    state: PactState::Funded,
                    allowed_amount: 0,
                    has_envelope: false,
                    paid_to_seller: 0,
                    returned_to_buyer: 0,
                });
            } else {
                assert!(res.is_err(), "invalid open must fail closed");
                if already_exists {
                    assert_eq!(res, Err(Ok(Error::AlreadyExists)));
                } else if !deadlines_ok {
                    assert_eq!(res, Err(Ok(Error::BadDeadlines)));
                }
            }
        }

        RawAction::RecordVerdict {
            target,
            allow,
            amount_choice,
            use_current_verifier,
            cross_pact,
            bad_sig,
        } => {
            let Some(idx) = shadow.target_pact(target) else {
                let missing = BytesN::from_array(&f.env, &[0xaa; 32]);
                let att = f.attestation(&missing, Verdict::Deny, 0);
                let sig = f.sign_with(&shadow.current_verifier, &att);
                assert_eq!(
                    f.pact.try_record_verdict(&missing, &att, &sig),
                    Err(Ok(Error::PactNotFound))
                );
                return;
            };

            let sp = shadow.pacts[idx].clone();
            let verdict = if allow { Verdict::Allow } else { Verdict::Deny };
            let amount = pick_amount(amount_choice, sp.cap, 0);

            let att_pact_id = if cross_pact && shadow.pacts.len() > 1 {
                let other_idx = (idx + 1) % shadow.pacts.len();
                shadow.pacts[other_idx].id.clone()
            } else {
                sp.id.clone()
            };
            let att = VerdictAttestation {
                pact_id: att_pact_id.clone(),
                condition_hash: sp.condition_hash.clone(),
                envelope_hash: BytesN::from_array(&f.env, &[0xee; 32]),
                verdict,
                amount,
                issued_ledger: f.now(),
            };

            let signing_key_used = if use_current_verifier {
                &shadow.current_verifier
            } else {
                &sp.verifier
            };
            let mut sig = f.sign_with(signing_key_used, &att);
            if bad_sig {
                let mut raw = sig.to_array();
                raw[0] ^= 0xff;
                sig = BytesN::from_array(&f.env, &raw);
            }

            let now = f.now();
            let res = f.pact.try_record_verdict(&sp.id, &att, &sig);

            let amount_ok = match verdict {
                Verdict::Allow => amount > 0 && amount <= sp.cap,
                Verdict::Deny => amount == 0,
            };
            let key_matches = signing_key_used.verifying_key() == sp.verifier.verifying_key();

            if sp.state != PactState::Funded {
                assert_eq!(res, Err(Ok(Error::InvalidState)));
            } else if sp.metered {
                // Invariant 8: Metered pacts never accept a verdict.
                assert_eq!(res, Err(Ok(Error::IsMetered)));
            } else if now > sp.verdict_deadline {
                assert_eq!(res, Err(Ok(Error::VerdictWindowClosed)));
            } else if att_pact_id != sp.id {
                // Invariant 5: Attestation bound to one pact_id.
                assert_eq!(res, Err(Ok(Error::AttestationMismatch)));
            } else if !amount_ok {
                assert_eq!(res, Err(Ok(Error::InvalidAmount)));
            } else if bad_sig || !key_matches {
                // Invariant 6: Rotated verifier key cannot sign for an already-open pact.
                assert!(res.is_err());
            } else {
                assert!(res.is_ok(), "valid record_verdict failed: {:?}", res);
                let sp_mut = &mut shadow.pacts[idx];
                match verdict {
                    Verdict::Allow => {
                        sp_mut.state = PactState::Allowed;
                        sp_mut.allowed_amount = amount;
                    }
                    Verdict::Deny => {
                        sp_mut.state = PactState::Denied;
                    }
                }
                sp_mut.has_envelope = true;
            }
        }

        RawAction::Settle {
            target,
            amount_choice,
            admin_only_auth,
        } => {
            let Some(idx) = shadow.target_pact(target) else {
                let missing = BytesN::from_array(&f.env, &[0xbb; 32]);
                assert_eq!(
                    f.pact.try_settle(&missing, &1),
                    Err(Ok(Error::PactNotFound))
                );
                return;
            };

            let sp = shadow.pacts[idx].clone();
            let actual = pick_amount(amount_choice, sp.cap, sp.allowed_amount);

            if admin_only_auth {
                // Invariant 4: Admin cannot settle a pact.
                f.env.mock_auths(&[MockAuth {
                    address: &f.admin,
                    invoke: &MockAuthInvoke {
                        contract: &f.pact.address,
                        fn_name: "settle",
                        args: (sp.id.clone(), actual).into_val(&f.env),
                        sub_invokes: &[],
                    },
                }]);
                let res = f.pact.try_settle(&sp.id, &actual);
                f.env.mock_all_auths();
                assert!(res.is_err(), "admin-only settle must fail");
                return;
            }

            let now = f.now();
            let res = f.pact.try_settle(&sp.id, &actual);

            let silence_pay_ready = sp.state == PactState::Funded
                && sp.silence == Silence::Pay
                && now > sp.verdict_deadline;
            let effective_allowed = if sp.state == PactState::Allowed {
                sp.allowed_amount
            } else if silence_pay_ready {
                sp.cap
            } else {
                0
            };

            if sp.metered {
                // Invariant 8: Metered pacts never accept settle.
                assert_eq!(res, Err(Ok(Error::IsMetered)));
            } else if now > sp.settle_deadline {
                // Invariant 7: settle never succeeds after settle_deadline.
                assert_eq!(res, Err(Ok(Error::SettleWindowClosed)));
            } else if sp.state != PactState::Allowed && !silence_pay_ready {
                assert_eq!(res, Err(Ok(Error::InvalidState)));
            } else if actual <= 0 || actual > effective_allowed {
                assert_eq!(res, Err(Ok(Error::InvalidAmount)));
            } else {
                assert!(res.is_ok(), "valid settle failed: {:?}", res);
                let to_buyer = sp.cap - actual;
                shadow.seller_balance += actual;
                shadow.buyer_balance += to_buyer;
                let sp_mut = &mut shadow.pacts[idx];
                sp_mut.state = PactState::Settled;
                sp_mut.allowed_amount = effective_allowed;
                sp_mut.paid_to_seller = actual;
                sp_mut.returned_to_buyer = to_buyer;
            }
        }

        RawAction::CloseMeter {
            target,
            units_choice,
            bad_sig,
            admin_only_auth,
        } => {
            let Some(idx) = shadow.target_pact(target) else {
                let missing = BytesN::from_array(&f.env, &[0xcc; 32]);
                let sig = BytesN::from_array(&f.env, &[0; 64]);
                assert_eq!(
                    f.pact.try_close_meter(&missing, &0, &sig),
                    Err(Ok(Error::PactNotFound))
                );
                return;
            };

            let sp = shadow.pacts[idx].clone();
            let units = pick_units(units_choice, sp.cap);
            let mut sig = sign_usage_with(f, &signing_key(METER_SEED), &sp.id, units);
            if bad_sig {
                let mut raw = sig.to_array();
                raw[0] ^= 0xff;
                sig = BytesN::from_array(&f.env, &raw);
            }

            if admin_only_auth {
                // Invariant 4: Admin cannot close_meter.
                f.env.mock_auths(&[MockAuth {
                    address: &f.admin,
                    invoke: &MockAuthInvoke {
                        contract: &f.pact.address,
                        fn_name: "close_meter",
                        args: (sp.id.clone(), units, sig.clone()).into_val(&f.env),
                        sub_invokes: &[],
                    },
                }]);
                let res = f.pact.try_close_meter(&sp.id, &units, &sig);
                f.env.mock_all_auths();
                assert!(res.is_err(), "admin-only close_meter must fail");
                return;
            }

            let now = f.now();
            let res = f.pact.try_close_meter(&sp.id, &units, &sig);
            let product = i128::from(units).checked_mul(UNIT_PRICE);

            if !sp.metered {
                // Invariant 8: Verdict pacts never accept close_meter.
                assert_eq!(res, Err(Ok(Error::NotMetered)));
            } else if sp.state != PactState::Funded {
                assert_eq!(res, Err(Ok(Error::InvalidState)));
            } else if now > sp.settle_deadline {
                // Invariant 7: close_meter never succeeds after settle_deadline.
                assert_eq!(res, Err(Ok(Error::SettleWindowClosed)));
            } else if product.is_none_or(|p| p > sp.cap) {
                assert_eq!(res, Err(Ok(Error::InvalidAmount)));
            } else if bad_sig {
                assert!(res.is_err());
            } else {
                assert!(res.is_ok(), "valid close_meter failed: {:?}", res);
                let actual = product.unwrap();
                let to_buyer = sp.cap - actual;
                shadow.seller_balance += actual;
                shadow.buyer_balance += to_buyer;
                let sp_mut = &mut shadow.pacts[idx];
                sp_mut.state = PactState::Settled;
                sp_mut.allowed_amount = actual;
                sp_mut.paid_to_seller = actual;
                sp_mut.returned_to_buyer = to_buyer;
            }
        }

        RawAction::Release { target } => {
            let Some(idx) = shadow.target_pact(target) else {
                let missing = BytesN::from_array(&f.env, &[0xdd; 32]);
                assert_eq!(f.pact.try_release(&missing), Err(Ok(Error::PactNotFound)));
                return;
            };

            let sp = shadow.pacts[idx].clone();
            let now = f.now();
            let res = f.pact.try_release(&sp.id);

            let releasable = match sp.state {
                PactState::Denied => true,
                PactState::Funded | PactState::Allowed if now > sp.settle_deadline => true,
                PactState::Funded
                    if !sp.metered
                        && sp.silence == Silence::Refund
                        && now > sp.verdict_deadline =>
                {
                    true
                }
                _ => false,
            };

            if sp.state.is_terminal() {
                // Invariant 1: Terminal state never transitions again.
                assert_eq!(res, Err(Ok(Error::InvalidState)));
            } else if !releasable {
                // Invariant 7: release never succeeds for Allowed before settle_deadline.
                assert_eq!(res, Err(Ok(Error::NotReleasable)));
            } else {
                assert!(res.is_ok(), "valid release failed: {:?}", res);
                shadow.buyer_balance += sp.cap;
                let sp_mut = &mut shadow.pacts[idx];
                sp_mut.state = PactState::Released;
                sp_mut.returned_to_buyer = sp.cap;
            }
        }

        RawAction::ExtendPactTtl { target } => {
            let Some(idx) = shadow.target_pact(target) else {
                let missing = BytesN::from_array(&f.env, &[0xee; 32]);
                assert_eq!(
                    f.pact.try_extend_pact_ttl(&missing),
                    Err(Ok(Error::PactNotFound))
                );
                return;
            };

            let sp = &shadow.pacts[idx];
            let res = f.pact.try_extend_pact_ttl(&sp.id);
            if sp.state.is_terminal() {
                assert_eq!(res, Err(Ok(Error::InvalidState)));
            } else {
                assert!(res.is_ok(), "extend_pact_ttl on non-terminal pact failed");
            }
        }

        RawAction::SetVerifier { key_seed } => {
            let new_key = signing_key(key_seed);
            f.pact.set_verifier(&public_key(&f.env, &new_key));
            shadow.current_verifier = new_key;
        }

        RawAction::AdvanceClock { delta } => {
            // Bound per-step advance so persistent entries remain within GRACE_LEDGERS.
            let step = u32::from(delta % 300) + 1;
            f.advance_to(f.now().saturating_add(step));
        }
    }
}

/// Stateful fuzz harness: executes arbitrary 1..=20 operation sequences against a shadow model
/// and asserts all 8 invariants from `docs/INVARIANTS.md` after every step.
#[test]
fn fuzz_state_machine_all_invariants() {
    let gen = bolero::generator::produce::<Vec<RawAction>>()
        .with()
        .len(1usize..=20);

    bolero::check!()
        .with_generator(gen)
        .with_iterations(ITERATIONS)
        .for_each(|actions| {
            let f = Fixture::new();
            let mut shadow = ShadowModel::new(f.verifier.clone());
            assert_all_invariants(&f, &shadow);

            for &action in actions {
                step(&f, &mut shadow, action);
                assert_all_invariants(&f, &shadow);
            }
        });
}

/// Repeated `release`, `settle`, `record_verdict`, and `close_meter` attempts on terminal
/// (`Settled` and `Released`) pacts must fail closed and never alter balances or pact state.
#[test]
fn fuzz_state_machine_terminal_repeats_never_alter_balances() {
    let gen = bolero::generator::produce::<Vec<RawAction>>()
        .with()
        .len(1usize..=20);

    bolero::check!()
        .with_generator(gen)
        .with_iterations(ITERATIONS)
        .for_each(|actions| {
            let f = Fixture::new();
            let mut shadow = ShadowModel::new(f.verifier.clone());

            // 1. Verdict Settled pact
            step(
                &f,
                &mut shadow,
                RawAction::Open {
                    cap_raw: 10_000,
                    metered: false,
                    silence_pay: false,
                    verdict_offset: 50,
                    settle_offset: 100,
                    reuse_last_nonce: false,
                },
            );
            step(
                &f,
                &mut shadow,
                RawAction::RecordVerdict {
                    target: 0,
                    allow: true,
                    amount_choice: AmountChoice::HalfCap,
                    use_current_verifier: false,
                    cross_pact: false,
                    bad_sig: false,
                },
            );
            step(
                &f,
                &mut shadow,
                RawAction::Settle {
                    target: 0,
                    amount_choice: AmountChoice::ExactCap,
                    admin_only_auth: false,
                },
            );

            // 2. Denied -> Released pact
            step(
                &f,
                &mut shadow,
                RawAction::Open {
                    cap_raw: 20_000,
                    metered: false,
                    silence_pay: false,
                    verdict_offset: 50,
                    settle_offset: 100,
                    reuse_last_nonce: false,
                },
            );
            step(
                &f,
                &mut shadow,
                RawAction::RecordVerdict {
                    target: 1,
                    allow: false,
                    amount_choice: AmountChoice::Zero,
                    use_current_verifier: false,
                    cross_pact: false,
                    bad_sig: false,
                },
            );
            step(&f, &mut shadow, RawAction::Release { target: 1 });

            let buyer_before = f.balance(&f.buyer);
            let seller_before = f.balance(&f.seller);
            let escrow_before = f.escrow_balance();
            assert_eq!(escrow_before, 0);

            // Run arbitrary non-open follow-up operations on the terminal pacts.
            for &action in actions {
                let filtered = match action {
                    RawAction::Open { .. } => RawAction::Release { target: 0 },
                    other => other,
                };
                step(&f, &mut shadow, filtered);
                assert_all_invariants(&f, &shadow);
                assert_eq!(f.balance(&f.buyer), buyer_before);
                assert_eq!(f.balance(&f.seller), seller_before);
                assert_eq!(f.escrow_balance(), 0);
            }
        });
}

/// Negative / failure-mode fuzz test: invalid `open`, `record_verdict`, `settle`, and
/// `close_meter` inputs fail closed without mutating balances or pact state.
#[test]
fn fuzz_state_machine_invalid_inputs_fail_closed() {
    bolero::check!()
        .with_type::<(i64, u32, u32, u8)>()
        .with_iterations(ITERATIONS)
        .for_each(|&(bad_cap_raw, bad_v, bad_s, seed)| {
            let f = Fixture::new();

            // Invalid open: non-positive cap.
            let mut p_cap = f.params(1);
            p_cap.cap = -i128::from(bad_cap_raw).abs();
            assert_eq!(f.pact.try_open(&p_cap), Err(Ok(Error::InvalidAmount)));

            // Invalid open: self-dealing.
            let mut p_self = f.params(2);
            p_self.seller = p_self.buyer.clone();
            assert_eq!(f.pact.try_open(&p_self), Err(Ok(Error::SelfDealing)));

            // Invalid open: inverted or past deadlines.
            let mut p_dl = f.params(3);
            p_dl.verdict_deadline = f.now().saturating_sub(bad_v % 100);
            p_dl.settle_deadline = p_dl.verdict_deadline.saturating_sub(bad_s % 100);
            assert_eq!(f.pact.try_open(&p_dl), Err(Ok(Error::BadDeadlines)));

            assert_eq!(f.escrow_balance(), 0);
            assert_eq!(f.balance(&f.buyer), FUNDS);

            // Open one valid pact and verify invalid verdict/settle/close_meter fail closed.
            let pact_id = f.open(10);
            let snapshot = f.pact.get_pact(&pact_id);

            // Wrong condition_hash on attestation.
            let mut att = f.attestation(&pact_id, Verdict::Allow, CAP);
            att.condition_hash = f.condition_hash(seed.wrapping_add(2));
            let sig = f.sign(&att);
            assert_eq!(
                f.pact.try_record_verdict(&pact_id, &att, &sig),
                Err(Ok(Error::AttestationMismatch))
            );

            // Issued ledger in the future.
            let mut att_future = f.attestation(&pact_id, Verdict::Allow, CAP);
            att_future.issued_ledger = f.now() + 1;
            let sig_future = f.sign(&att_future);
            assert_eq!(
                f.pact
                    .try_record_verdict(&pact_id, &att_future, &sig_future),
                Err(Ok(Error::AttestationMismatch))
            );

            // Allow with amount == 0 or > CAP.
            for bad_amt in [0i128, CAP + 1] {
                let att_amt = f.attestation(&pact_id, Verdict::Allow, bad_amt);
                let sig_amt = f.sign(&att_amt);
                assert_eq!(
                    f.pact.try_record_verdict(&pact_id, &att_amt, &sig_amt),
                    Err(Ok(Error::InvalidAmount))
                );
            }

            // Deny with non-zero amount.
            let att_deny = f.attestation(&pact_id, Verdict::Deny, 1);
            let sig_deny = f.sign(&att_deny);
            assert_eq!(
                f.pact.try_record_verdict(&pact_id, &att_deny, &sig_deny),
                Err(Ok(Error::InvalidAmount))
            );

            // Settle while still Funded (before verdict_deadline) and close_meter on non-metered.
            assert_eq!(
                f.pact.try_settle(&pact_id, &1),
                Err(Ok(Error::InvalidState))
            );
            let zero_sig = BytesN::from_array(&f.env, &[0; 64]);
            assert_eq!(
                f.pact.try_close_meter(&pact_id, &1, &zero_sig),
                Err(Ok(Error::NotMetered))
            );

            assert_eq!(f.pact.get_pact(&pact_id), snapshot);
            assert_eq!(f.escrow_balance(), CAP);
            assert_eq!(f.balance(&f.buyer), FUNDS - CAP);
            assert_eq!(f.balance(&f.seller), 0);
        });
}
