//! Stateful random action-sequence fuzzer (ROADMAP C-53, #188).
//!
//! Generates sequences of 1..20 operations (`open`, `record_verdict`, `settle`, `close_meter`,
//! `release`, `extend_pact_ttl`, `set_verifier`, ledger clock advances) and maintains a shadow
//! model of every pact and the token balances. After every step it asserts all 8 invariants
//! from `docs/INVARIANTS.md` and that the contract state matches the shadow model.

use soroban_sdk::BytesN;

use super::*;
use crate::{Error, Metering, PactState, Silence, Verdict};

const ITERATIONS: usize = 80;
const MAX_STEPS: usize = 20;
/// Keeps every generated ledger inside the TTL of every entry the test env created.
const CLOCK_HEADROOM: u32 = 10_000;
/// Maximum pacts opened per sequence, so the invariant sweep stays bounded.
const MAX_PACTS: usize = 6;

#[derive(Clone)]
struct ShadowPact {
    id: BytesN<32>,
    cap: i128,
    metered: bool,
    silence: Silence,
    verdict_deadline: u32,
    settle_deadline: u32,
    verifier: BytesN<32>,
    verifier_seed: u8,
    state: PactState,
    allowed_amount: i128,
    paid_to_seller: i128,
    returned_to_buyer: i128,
}

struct Harness {
    f: Fixture,
    now: u32,
    pacts: std::vec::Vec<ShadowPact>,
    verifier_seed: u8,
    next_nonce: u64,
    rng: u64,
}

impl Harness {
    fn new(rng: u64) -> Self {
        let f = Fixture::new();
        Harness {
            f,
            now: START_LEDGER,
            pacts: std::vec::Vec::new(),
            verifier_seed: 7,
            next_nonce: 1,
            rng: rng | 1,
        }
    }

    fn next_rand(&mut self) -> u64 {
        let mut x = self.rng;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.rng = x;
        x
    }

    fn current_verifier(&self) -> BytesN<32> {
        public_key(&self.f.env, &signing_key(self.verifier_seed))
    }

    /// All 8 invariants from `docs/INVARIANTS.md`, plus shadow-model parity, after every step.
    fn assert_invariants(&self) {
        let buyer = self.f.balance(&self.f.buyer);
        let seller = self.f.balance(&self.f.seller);
        let escrow = self.f.escrow_balance();
        let config = self.f.pact.get_config();

        // Invariant 4: no admin path to funds or to an open pact.
        assert_eq!(self.f.balance(&self.f.admin), 0);
        assert_eq!(config.admin, self.f.admin);
        assert_eq!(config.verifier, self.current_verifier());

        let mut expected_buyer = FUNDS;
        let mut expected_seller: i128 = 0;
        let mut expected_escrow: i128 = 0;

        for shadow in &self.pacts {
            expected_buyer -= shadow.cap;
            expected_buyer += shadow.returned_to_buyer;
            expected_seller += shadow.paid_to_seller;

            let pact = self.f.pact.get_pact(&shadow.id);

            // Shadow-model parity: state and amounts match what the model expects.
            assert_eq!(pact.state, shadow.state);
            assert_eq!(pact.cap, shadow.cap);
            assert_eq!(pact.allowed_amount, shadow.allowed_amount);
            assert_eq!(pact.paid_to_seller, shadow.paid_to_seller);
            assert_eq!(pact.returned_to_buyer, shadow.returned_to_buyer);
            assert_eq!(pact.verdict_deadline, shadow.verdict_deadline);
            assert_eq!(pact.settle_deadline, shadow.settle_deadline);
            assert_eq!(pact.silence, shadow.silence);

            // Invariant 6: the verifier key is the one snapshotted at open.
            assert_eq!(pact.verifier, shadow.verifier);

            // Invariant 8: metered and verdict paths are disjoint types.
            let is_metered = matches!(pact.meter, Metering::Units(_));
            assert_eq!(is_metered, shadow.metered);

            // Invariant 1 / 2: exactly one terminal state and full conservation at terminal.
            if pact.state.is_terminal() {
                assert!(matches!(
                    pact.state,
                    PactState::Settled | PactState::Released
                ));
                assert_eq!(pact.paid_to_seller + pact.returned_to_buyer, pact.cap);
            } else {
                assert_eq!(pact.paid_to_seller, 0);
                assert_eq!(pact.returned_to_buyer, 0);
                expected_escrow += pact.cap;
            }
        }

        // Invariant 3: the contract's balance equals the sum of cap over non-terminal pacts.
        assert_eq!(escrow, expected_escrow);
        assert_eq!(buyer, expected_buyer);
        assert_eq!(seller, expected_seller);
        assert_eq!(buyer + seller + escrow, FUNDS);
    }

    fn open_random(&mut self) {
        let r = self.next_rand();
        let cap = match r % 5 {
            0 => 1,
            1 => 1 + (r >> 8) as i128 % 1_000,
            2 => 1 + (r >> 16) as i128 % 100_000,
            3 => 1 + (r >> 24) as i128 % (CAP / 2),
            _ => 1 + (r >> 32) as i128 % CAP,
        };
        let flags = self.next_rand();
        let metered = flags.is_multiple_of(4);
        let silence = if (flags >> 3) % 2 == 1 {
            Silence::Pay
        } else {
            Silence::Refund
        };
        let nonce = self.next_nonce;
        self.next_nonce += 1;

        let mut params = if metered {
            self.f.metered_params(nonce)
        } else {
            self.f.params(nonce)
        };
        params.cap = cap;
        params.silence = silence;
        params.verdict_deadline = self.now + 1 + (self.next_rand() % 120) as u32;
        params.settle_deadline = params.verdict_deadline + 1 + (self.next_rand() % 600) as u32;

        // One in eight `open` attempts uses invalid parameters and must fail closed.
        if (flags >> 5).is_multiple_of(8) {
            let expected = match (flags >> 8) % 3 {
                0 => {
                    params.cap = 0;
                    Error::InvalidAmount
                }
                1 => {
                    params.buyer = self.f.seller.clone();
                    Error::SelfDealing
                }
                _ => {
                    params.verdict_deadline = self.now;
                    Error::BadDeadlines
                }
            };
            assert_eq!(self.f.pact.try_open(&params), Err(Ok(expected)));
            return;
        }

        let expected_id = hashing::pact_id(
            &self.f.env,
            &self.f.pact.address,
            &params.buyer,
            &params.seller,
            params.nonce,
            &params.condition_hash,
        );
        let result = self.f.pact.try_open(&params);
        assert_eq!(result, Ok(Ok(expected_id.clone())));
        let verifier = public_key(&self.f.env, &signing_key(self.verifier_seed));
        self.pacts.push(ShadowPact {
            id: expected_id,
            cap,
            metered,
            silence,
            verdict_deadline: params.verdict_deadline,
            settle_deadline: params.settle_deadline,
            verifier,
            verifier_seed: self.verifier_seed,
            state: PactState::Funded,
            allowed_amount: 0,
            paid_to_seller: 0,
            returned_to_buyer: 0,
        });
    }

    fn record_verdict_random(&mut self, index: usize) {
        let p = self.pacts[index].clone();
        let r = self.next_rand();
        let allow = r.is_multiple_of(2);
        let invalid_amount = (r >> 8).is_multiple_of(8);
        let amount = if allow {
            if invalid_amount {
                if (r >> 16).is_multiple_of(2) {
                    0
                } else {
                    p.cap + 1
                }
            } else {
                1 + ((r >> 16) as i128 % p.cap)
            }
        } else if invalid_amount {
            1 + ((r >> 16) as i128 % p.cap)
        } else {
            0
        };
        let verdict = if allow { Verdict::Allow } else { Verdict::Deny };
        let mismatched = (r >> 24).is_multiple_of(8);

        let mut attestation = self.f.attestation(&p.id, verdict, amount);
        if mismatched {
            attestation.condition_hash = BytesN::from_array(&self.f.env, &[0x99; 32]);
        }
        let signer = signing_key(p.verifier_seed);
        let signature = self.f.sign_with(&signer, &attestation);

        let now = self.now;
        let expected: Result<(), Error> = if p.state != PactState::Funded {
            Err(Error::InvalidState)
        } else if p.metered {
            Err(Error::IsMetered)
        } else if now > p.verdict_deadline {
            Err(Error::VerdictWindowClosed)
        } else if mismatched {
            Err(Error::AttestationMismatch)
        } else if (allow && (amount <= 0 || amount > p.cap)) || (!allow && amount != 0) {
            Err(Error::InvalidAmount)
        } else {
            Ok(())
        };

        let actual = self
            .f
            .pact
            .try_record_verdict(&p.id, &attestation, &signature);
        match (expected, actual) {
            (Ok(()), Ok(Ok(()))) => {
                let shadow = &mut self.pacts[index];
                match verdict {
                    Verdict::Allow => {
                        shadow.state = PactState::Allowed;
                        shadow.allowed_amount = amount;
                    }
                    Verdict::Deny => shadow.state = PactState::Denied,
                }
            }
            (Err(expected_err), Err(Ok(actual_err))) => assert_eq!(actual_err, expected_err),
            (expected_outcome, actual_outcome) => panic!(
                "record_verdict shadow mismatch: expected {:?}, got {:?}",
                expected_outcome, actual_outcome
            ),
        }
    }

    fn settle_random(&mut self, index: usize) {
        let p = self.pacts[index].clone();
        let r = self.next_rand();
        let invalid_amount = (r >> 8).is_multiple_of(8);
        let now = self.now;

        let allowed_amount = match p.state {
            PactState::Allowed => p.allowed_amount,
            PactState::Funded if p.silence == Silence::Pay && now > p.verdict_deadline => p.cap,
            _ => 0,
        };
        let actual = if invalid_amount {
            match (r >> 16) % 3 {
                0 => 0,
                1 => allowed_amount + 1,
                _ => -(1 + ((r >> 24) % 1_000) as i128),
            }
        } else if allowed_amount > 0 {
            1 + ((r >> 16) as i128 % allowed_amount)
        } else {
            1 + ((r >> 16) as i128 % p.cap)
        };

        let expected: Result<(), Error> = if p.metered {
            Err(Error::IsMetered)
        } else if now > p.settle_deadline {
            Err(Error::SettleWindowClosed)
        } else if allowed_amount > 0 {
            if actual > 0 && actual <= allowed_amount {
                Ok(())
            } else {
                Err(Error::InvalidAmount)
            }
        } else {
            Err(Error::InvalidState)
        };

        let actual_result = self.f.pact.try_settle(&p.id, &actual);
        match (expected, actual_result) {
            (Ok(()), Ok(Ok(()))) => {
                let shadow = &mut self.pacts[index];
                shadow.state = PactState::Settled;
                if p.state == PactState::Funded {
                    shadow.allowed_amount = p.cap;
                }
                shadow.paid_to_seller = actual;
                shadow.returned_to_buyer = p.cap - actual;
            }
            (Err(expected_err), Err(Ok(actual_err))) => assert_eq!(actual_err, expected_err),
            (expected_outcome, actual_outcome) => panic!(
                "settle shadow mismatch: expected {:?}, got {:?}",
                expected_outcome, actual_outcome
            ),
        }
    }

    fn release_random(&mut self, index: usize) {
        let p = self.pacts[index].clone();
        let now = self.now;
        let releasable = p.state == PactState::Denied
            || (matches!(p.state, PactState::Funded | PactState::Allowed)
                && now > p.settle_deadline)
            || (p.state == PactState::Funded
                && !p.metered
                && p.silence == Silence::Refund
                && now > p.verdict_deadline);
        let expected: Result<(), Error> = if p.state.is_terminal() {
            Err(Error::InvalidState)
        } else if releasable {
            Ok(())
        } else {
            Err(Error::NotReleasable)
        };

        let actual = self.f.pact.try_release(&p.id);
        match (expected, actual) {
            (Ok(()), Ok(Ok(()))) => {
                let shadow = &mut self.pacts[index];
                shadow.state = PactState::Released;
                shadow.returned_to_buyer = shadow.cap;
            }
            (Err(expected_err), Err(Ok(actual_err))) => assert_eq!(actual_err, expected_err),
            (expected_outcome, actual_outcome) => panic!(
                "release shadow mismatch: expected {:?}, got {:?}",
                expected_outcome, actual_outcome
            ),
        }
    }

    fn extend_random(&mut self, index: usize) {
        let p = self.pacts[index].clone();
        let expected: Result<(), Error> = if p.state.is_terminal() {
            Err(Error::InvalidState)
        } else {
            Ok(())
        };
        let actual = self.f.pact.try_extend_pact_ttl(&p.id);
        match (expected, actual) {
            (Ok(()), Ok(Ok(()))) => {}
            (Err(expected_err), Err(Ok(actual_err))) => assert_eq!(actual_err, expected_err),
            (expected_outcome, actual_outcome) => panic!(
                "extend_pact_ttl shadow mismatch: expected {:?}, got {:?}",
                expected_outcome, actual_outcome
            ),
        }
    }

    fn close_meter_random(&mut self, index: usize) {
        let p = self.pacts[index].clone();
        let units = (self.next_rand() % 2_000) as u32;
        let signature = self.f.sign_usage(&p.id, units);
        let now = self.now;

        let expected: Result<i128, Error> = if !p.metered {
            Err(Error::NotMetered)
        } else if p.state != PactState::Funded {
            Err(Error::InvalidState)
        } else if now > p.settle_deadline {
            Err(Error::SettleWindowClosed)
        } else {
            let actual = i128::from(units) * 1_000;
            if actual > p.cap {
                Err(Error::InvalidAmount)
            } else {
                Ok(actual)
            }
        };

        let actual = self.f.pact.try_close_meter(&p.id, &units, &signature);
        match (expected, actual) {
            (Ok(amount), Ok(Ok(()))) => {
                let shadow = &mut self.pacts[index];
                shadow.state = PactState::Settled;
                shadow.allowed_amount = amount;
                shadow.paid_to_seller = amount;
                shadow.returned_to_buyer = p.cap - amount;
            }
            (Err(expected_err), Err(Ok(actual_err))) => assert_eq!(actual_err, expected_err),
            (expected_outcome, actual_outcome) => panic!(
                "close_meter shadow mismatch: expected {:?}, got {:?}",
                expected_outcome, actual_outcome
            ),
        }
    }

    fn set_verifier_random(&mut self) {
        let before: std::vec::Vec<(BytesN<32>, crate::Pact)> = self
            .pacts
            .iter()
            .map(|p| (p.id.clone(), self.f.pact.get_pact(&p.id)))
            .collect();
        let new_seed = 8 + (self.next_rand() % 8) as u8;
        let new_key = public_key(&self.f.env, &signing_key(new_seed));
        self.f.pact.set_verifier(&new_key);
        self.verifier_seed = new_seed;

        // Invariant 6: existing pacts keep their snapshotted verifier key.
        for (id, old_pact) in before {
            assert_eq!(self.f.pact.get_pact(&id), old_pact);
        }
        assert_eq!(self.f.pact.get_config().verifier, new_key);
    }

    fn advance_clock_random(&mut self) {
        let delta = (self.next_rand() % 400) as u32;
        let target = self
            .now
            .saturating_add(delta)
            .min(START_LEDGER + CLOCK_HEADROOM);
        self.f.advance_to(target);
        self.now = target;
    }

    /// Attempts all four state-changing calls against a terminal pact and proves nothing moves.
    fn repeat_terminal_random(&mut self, index: usize) {
        let p = self.pacts[index].clone();
        if !p.state.is_terminal() {
            return;
        }
        let before_pact = self.f.pact.get_pact(&p.id);
        let before_buyer = self.f.balance(&self.f.buyer);
        let before_seller = self.f.balance(&self.f.seller);
        let before_escrow = self.f.escrow_balance();

        self.record_verdict_random(index);
        self.settle_random(index);
        self.release_random(index);
        self.close_meter_random(index);

        assert_eq!(self.f.pact.get_pact(&p.id), before_pact);
        assert_eq!(self.f.balance(&self.f.buyer), before_buyer);
        assert_eq!(self.f.balance(&self.f.seller), before_seller);
        assert_eq!(self.f.escrow_balance(), before_escrow);
    }

    fn step(&mut self) {
        let r = self.next_rand();
        let op = r % 10;

        if self.pacts.is_empty() {
            self.open_random();
        } else if op <= 1 {
            if self.pacts.len() < MAX_PACTS {
                self.open_random();
            } else {
                let index = ((r >> 8) as usize) % self.pacts.len();
                if op == 0 {
                    self.release_random(index);
                } else {
                    self.extend_random(index);
                }
            }
        } else {
            let index = ((r >> 8) as usize) % self.pacts.len();
            match op {
                2 => self.record_verdict_random(index),
                3 => self.settle_random(index),
                4 => self.release_random(index),
                5 => self.extend_random(index),
                6 => self.set_verifier_random(),
                7 => self.advance_clock_random(),
                8 => self.close_meter_random(index),
                _ => self.repeat_terminal_random(index),
            }
        }
    }
}

/// Random 1..20-step sequences keep all 8 invariants and match the shadow model after each step.
#[test]
fn fuzz_state_machine_all_invariants() {
    bolero::check!()
        .with_type::<([u8; 32], u32)>()
        .with_iterations(ITERATIONS)
        .for_each(|&(seed, len_raw)| {
            let mut bytes = [0u8; 8];
            bytes.copy_from_slice(&seed[..8]);
            let mut harness = Harness::new(u64::from_be_bytes(bytes));
            let steps = 1 + (len_raw as usize) % MAX_STEPS;
            for _ in 0..steps {
                harness.step();
                harness.assert_invariants();
            }
        });
}

/// Repeated `release` / `settle` / `record_verdict` / `close_meter` on terminal pacts fail
/// closed and never alter the pact or any balance.
#[test]
fn fuzz_state_machine_terminal_repeats_never_alter_balances() {
    // Settled pact (Allow + settle).
    let f = Fixture::new();
    let pact_id = f.open(1);
    f.verdict(&pact_id, Verdict::Allow, CAP);
    f.pact.settle(&pact_id, &CAP);
    assert_terminal_repeats_are_inert(&f, &pact_id);

    // Released pact (Deny + release).
    let f = Fixture::new();
    let pact_id = f.open(1);
    f.verdict(&pact_id, Verdict::Deny, 0);
    f.pact.release(&pact_id);
    assert_terminal_repeats_are_inert(&f, &pact_id);

    // Released pact (silence refund after verdict deadline).
    let f = Fixture::new();
    let pact_id = f.open(1);
    f.advance_to(START_LEDGER + VERDICT_LEDGERS + 1);
    f.pact.release(&pact_id);
    assert_terminal_repeats_are_inert(&f, &pact_id);
}

fn assert_terminal_repeats_are_inert(f: &Fixture, pact_id: &BytesN<32>) {
    let before_pact = f.pact.get_pact(pact_id);
    let before_buyer = f.balance(&f.buyer);
    let before_seller = f.balance(&f.seller);
    let before_escrow = f.escrow_balance();
    assert!(before_pact.state.is_terminal());

    for _ in 0..3 {
        let att = f.attestation(pact_id, Verdict::Allow, CAP);
        let sig = f.sign(&att);
        assert!(f.pact.try_record_verdict(pact_id, &att, &sig).is_err());
        assert!(f.pact.try_settle(pact_id, &CAP).is_err());
        assert!(f.pact.try_release(pact_id).is_err());
        let zero = BytesN::from_array(&f.env, &[0u8; 64]);
        assert!(f.pact.try_close_meter(pact_id, &1, &zero).is_err());

        assert_eq!(f.pact.get_pact(pact_id), before_pact);
        assert_eq!(f.balance(&f.buyer), before_buyer);
        assert_eq!(f.balance(&f.seller), before_seller);
        assert_eq!(f.escrow_balance(), before_escrow);
    }
}

/// Invalid inputs fail closed: bad `open` params, mismatched or invalid verdicts, and invalid
/// settlement amounts leave state and balances unchanged.
#[test]
fn fuzz_state_machine_invalid_inputs_fail_closed() {
    let f = Fixture::new();
    let now = f.now();
    let buyer_before = f.balance(&f.buyer);

    let mut zero_cap = f.params(1);
    zero_cap.cap = 0;
    assert_eq!(f.pact.try_open(&zero_cap), Err(Ok(Error::InvalidAmount)));

    let mut negative_cap = f.params(2);
    negative_cap.cap = -1;
    assert_eq!(
        f.pact.try_open(&negative_cap),
        Err(Ok(Error::InvalidAmount))
    );

    let mut self_dealing = f.params(3);
    self_dealing.buyer = f.seller.clone();
    assert_eq!(f.pact.try_open(&self_dealing), Err(Ok(Error::SelfDealing)));

    let mut bad_deadline = f.params(4);
    bad_deadline.verdict_deadline = now;
    assert_eq!(f.pact.try_open(&bad_deadline), Err(Ok(Error::BadDeadlines)));

    let mut equal_deadlines = f.params(5);
    equal_deadlines.verdict_deadline = now + 10;
    equal_deadlines.settle_deadline = now + 10;
    assert_eq!(
        f.pact.try_open(&equal_deadlines),
        Err(Ok(Error::BadDeadlines))
    );

    let mut far_settle = f.params(6);
    far_settle.settle_deadline = now + MAX_PACT_LEDGERS + 1;
    assert_eq!(f.pact.try_open(&far_settle), Err(Ok(Error::BadDeadlines)));

    assert_eq!(f.balance(&f.buyer), buyer_before);
    assert_eq!(f.escrow_balance(), 0);

    let pact_id = f.open(1);
    let escrow_before = f.escrow_balance();
    let buyer_before = f.balance(&f.buyer);

    // Mismatched condition hash is rejected without changing the pact.
    let mut mismatched = f.attestation(&pact_id, Verdict::Allow, CAP);
    mismatched.condition_hash = BytesN::from_array(&f.env, &[0x99; 32]);
    let mismatched_sig = f.sign(&mismatched);
    assert_eq!(
        f.pact
            .try_record_verdict(&pact_id, &mismatched, &mismatched_sig),
        Err(Ok(Error::AttestationMismatch))
    );

    // Invalid amounts fail closed.
    for (verdict, amount) in [
        (Verdict::Allow, 0i128),
        (Verdict::Allow, CAP + 1),
        (Verdict::Allow, -1),
        (Verdict::Deny, 1),
    ] {
        let att = f.attestation(&pact_id, verdict, amount);
        let sig = f.sign(&att);
        assert_eq!(
            f.pact.try_record_verdict(&pact_id, &att, &sig),
            Err(Ok(Error::InvalidAmount))
        );
    }

    // A signature by a foreign verifier key traps the host check and changes nothing.
    let att = f.attestation(&pact_id, Verdict::Allow, CAP);
    let foreign_sig = f.sign_with(&signing_key(42), &att);
    assert!(matches!(
        f.pact.try_record_verdict(&pact_id, &att, &foreign_sig),
        Err(Err(_))
    ));

    assert_eq!(f.pact.get_pact(&pact_id).state, PactState::Funded);
    assert_eq!(f.escrow_balance(), escrow_before);
    assert_eq!(f.balance(&f.buyer), buyer_before);

    // Invalid settlement amounts fail closed on an Allowed pact.
    f.verdict(&pact_id, Verdict::Allow, CAP);
    for bad in [0i128, -5, CAP + 1] {
        assert_eq!(
            f.pact.try_settle(&pact_id, &bad),
            Err(Ok(Error::InvalidAmount))
        );
        assert_eq!(f.pact.get_pact(&pact_id).state, PactState::Allowed);
        assert_eq!(f.escrow_balance(), escrow_before);
        assert_eq!(f.balance(&f.buyer), buyer_before);
        assert_eq!(f.balance(&f.seller), 0);
    }

    // Premature release fails closed.
    assert_eq!(f.pact.try_release(&pact_id), Err(Ok(Error::NotReleasable)));
    assert_eq!(f.pact.get_pact(&pact_id).state, PactState::Allowed);
}
