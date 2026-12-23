//! Bolero property tests for verifier key rotation snapshot isolation (#194).

use std::vec::Vec;

use soroban_sdk::BytesN;

use super::*;
use crate::{PactState, Verdict};

const ITERATIONS: usize = 100;

/// Interleaves `open`, `set_verifier(new_key)`, and `record_verdict(pact_i, key_j)` across a
/// pool of 4 deterministic Ed25519 keypairs. `record_verdict` succeeds iff the pact is still
/// `Funded` and `key_j` equals the pact's snapshotted verifier.
#[test]
fn fuzz_verifier_rotation_schedule() {
    bolero::check!()
        .with_type::<Vec<(u8, u8, u8)>>()
        .with_iterations(ITERATIONS)
        .for_each(|steps| {
            let f = Fixture::new();
            let pool = [
                signing_key(7),
                signing_key(10),
                signing_key(11),
                signing_key(12),
            ];
            let pool_pubs = [
                public_key(&f.env, &pool[0]),
                public_key(&f.env, &pool[1]),
                public_key(&f.env, &pool[2]),
                public_key(&f.env, &pool[3]),
            ];

            let mut active_idx: usize = 0;
            let mut next_nonce: u64 = 1;
            // (pact_id, snapshotted_verifier_idx, verdict_recorded)
            let mut pacts: Vec<(BytesN<32>, usize, bool)> = Vec::new();

            for &(op, arg1, arg2) in steps.iter().take(24) {
                match op % 3 {
                    0 => {
                        let pact_id = f.open(next_nonce);
                        next_nonce += 1;
                        assert_eq!(f.pact.get_pact(&pact_id).verifier, pool_pubs[active_idx]);
                        pacts.push((pact_id, active_idx, false));
                    }
                    1 => {
                        active_idx = (arg1 % 4) as usize;
                        f.pact.set_verifier(&pool_pubs[active_idx]);
                        assert_eq!(f.pact.get_config().verifier, pool_pubs[active_idx]);
                        for (id, snap_idx, _) in &pacts {
                            assert_eq!(f.pact.get_pact(id).verifier, pool_pubs[*snap_idx]);
                        }
                    }
                    _ => {
                        if pacts.is_empty() {
                            continue;
                        }
                        let i = (arg1 as usize) % pacts.len();
                        let j = (arg2 % 4) as usize;
                        let pact_id = pacts[i].0.clone();
                        let snap_idx = pacts[i].1;
                        let recorded = pacts[i].2;
                        let before_state = f.pact.get_pact(&pact_id).state;

                        let attestation = f.attestation(&pact_id, Verdict::Allow, CAP);
                        let sig = f.sign_with(&pool[j], &attestation);
                        let res = f.pact.try_record_verdict(&pact_id, &attestation, &sig);

                        if !recorded && j == snap_idx {
                            assert!(res.is_ok());
                            assert_eq!(f.pact.get_pact(&pact_id).state, PactState::Allowed);
                            pacts[i].2 = true;
                        } else {
                            assert!(res.is_err());
                            assert_eq!(f.pact.get_pact(&pact_id).state, before_state);
                        }
                    }
                }
            }
        });
}

/// Edge case `V1 -> V2 -> V1`: a pact opened under `V2` still rejects `V1` even after rotating
/// back to `V1`, and unauthorized `set_verifier` fails closed.
#[test]
fn fuzz_verifier_rotation_v1_v2_v1_and_negative_controls() {
    let f = Fixture::new();
    let v1 = signing_key(7);
    let v2 = signing_key(10);
    let v1_pub = public_key(&f.env, &v1);
    let v2_pub = public_key(&f.env, &v2);

    // Open p1 under V1.
    let p1 = f.open(1);
    assert_eq!(f.pact.get_pact(&p1).verifier, v1_pub);

    // Rotate V1 -> V2 and open p2 under V2.
    f.pact.set_verifier(&v2_pub);
    let p2 = f.open(2);
    assert_eq!(f.pact.get_pact(&p2).verifier, v2_pub);

    // Rotate V2 -> V1 and open p3 under V1.
    f.pact.set_verifier(&v1_pub);
    let p3 = f.open(3);
    assert_eq!(f.pact.get_pact(&p3).verifier, v1_pub);

    // Negative control: p2 opened under V2 must still reject V1 (the active key).
    let att_p2 = f.attestation(&p2, Verdict::Allow, CAP);
    let sig_p2_v1 = f.sign_with(&v1, &att_p2);
    assert!(f.pact.try_record_verdict(&p2, &att_p2, &sig_p2_v1).is_err());
    assert_eq!(f.pact.get_pact(&p2).state, PactState::Funded);

    // Negative control: unauthorized set_verifier fails closed.
    f.env.mock_auths(&[]);
    assert!(f.pact.try_set_verifier(&v2_pub).is_err());
    assert_eq!(f.pact.get_config().verifier, v1_pub);
    f.env.mock_all_auths();

    // Each pact accepts its own snapshotted key.
    let sig_p2_v2 = f.sign_with(&v2, &att_p2);
    f.pact.record_verdict(&p2, &att_p2, &sig_p2_v2);
    assert_eq!(f.pact.get_pact(&p2).state, PactState::Allowed);

    for p in [&p1, &p3] {
        let att = f.attestation(p, Verdict::Allow, CAP);
        let sig_v2 = f.sign_with(&v2, &att);
        assert!(f.pact.try_record_verdict(p, &att, &sig_v2).is_err());
        let sig_v1 = f.sign_with(&v1, &att);
        f.pact.record_verdict(p, &att, &sig_v1);
        assert_eq!(f.pact.get_pact(p).state, PactState::Allowed);
    }
}
