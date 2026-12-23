# Fuzzing (ROADMAP C-16)

Property tests use [bolero](https://github.com/camshaft/bolero) and live with the contract's
other tests in `contracts/pact/src/test/fuzz.rs`, where they can reach the test fixture and the
crate-internal hashing used to sign attestations.

## Invariant to fuzz target map

Invariants are defined in `docs/INVARIANTS.md` (ARCHITECTURE.md §4.5). Targets with "no dedicated
fuzz target" are covered by the named unit test instead.

| Invariant | Fuzz target(s) in `fuzz.rs` | Also covered by |
|---|---|---|
| 1 — exactly one terminal state | no dedicated fuzz target | `invariant_1_exactly_one_terminal_state` |
| 2 — `paid + returned == cap` | `fuzz_amounts_always_sum_to_cap`, `fuzz_metered_amounts_sum_to_cap` | `invariant_2_amounts_sum_to_cap` |
| 3 — balance equals open caps | `fuzz_amounts_always_sum_to_cap` | `invariant_3_balance_equals_open_caps` |
| 4 — admin cannot move funds | no dedicated fuzz target | `invariant_4_admin_cannot_move_funds` |
| 5 — attestation bound and single | `fuzz_verdict_requires_valid_signature` | `invariant_5_attestation_bound_and_single` |
| 6 — `set_verifier` spares open pacts | no dedicated fuzz target | `invariant_6_set_verifier_spares_open_pacts` |
| 7 — deadlines enforced | `fuzz_deadlines_never_trap` | `deadlines.rs` |
| 8 — metered and verdict paths disjoint | `fuzz_metered_amounts_sum_to_cap`, `fuzz_usage_voucher_binds_pact_key_and_units` | `invariant_8_metered_and_verdict_paths_disjoint` |

## Targets

| Target | Property |
|---|---|
| `fuzz_amounts_always_sum_to_cap` | Random caps, verdict amounts, settle amounts and paths always end with `paid + returned == cap`, an empty escrow and no lost tokens (invariant 2). |
| `fuzz_verdict_requires_valid_signature` | Random signatures, and valid signatures over a changed attestation, never record a verdict. |
| `fuzz_deadlines_never_trap` | Random deadlines and ledger jumps never trap: every call returns a value or a contract error. |
| `fuzz_metered_amounts_sum_to_cap` | Random caps, unit prices and voucher units: `close_meter` pays `units × unit_price` and returns the rest with an empty escrow, or rejects an over-cap product without moving funds. |
| `fuzz_usage_voucher_binds_pact_key_and_units` | A usage voucher with a random or corrupted signature, another pact's voucher, a different (including decreasing) unit count or a foreign meter key never settles; the untouched voucher still does. |
| `fuzz_id_derivation.rs` | `nonce_from_key` and `pact_id` never panic on arbitrary 0..512-byte keys and condition hashes, are deterministic, and differ for different inputs; a repeat `open` fails closed. |
| `fuzz_verdict_sig.rs` | Random 64-byte signatures and single-bit flips of `pact_id`, `condition_hash`, `envelope_hash`, `amount` or the signature are rejected by `record_verdict`; the pact stays `Funded`. |
| `fuzz_meter_sig.rs` | Random signatures and single-bit mutations of a buyer-signed voucher never settle `close_meter`; the pact stays `Funded`. |
| `fuzz_terminal_absorbing.rs` | After any terminal path, random verdict, settle, close, release, TTL and ledger-advance sequences change neither `get_pact` nor any balance. |
| `fuzz_merkle.rs` | Sorted-pair SHA-256 Merkle trees of 1..=64 leaves verify every leaf; a 1-bit flip in the leaf, root or proof sibling, a truncated or extended proof, and 1-leaf/duplicate-leaf edge cases all fail closed, with `ReceiptAnchor` parity checks. |
| `fuzz_meter_math.rs` | Random `(cap, unit_price, units)` never panic `close_meter` on `i128` overflow and any successful close conserves `cap`; overflowing and over-cap products fail closed. |
| `fuzz_verifier_rotation.rs` | Interleaved `open`, `set_verifier` and `record_verdict` schedules across 4 keys: `record_verdict` succeeds only with the pact's snapshotted verifier, including after rotating `V1 → V2 → V1`. |

## Running

```bash
cargo test fuzz                     # bounded: 200 cases per target, part of CI (`ci.yml`)
cargo install cargo-bolero          # longer, coverage-guided runs
cargo bolero test --package pactwright-pact test::fuzz::fuzz_amounts_always_sum_to_cap
cargo bolero test --package pactwright-pact test::fuzz::fuzz_verdict_requires_valid_signature
cargo bolero test --package pactwright-pact test::fuzz::fuzz_deadlines_never_trap
cargo bolero test --package pactwright-pact test::fuzz::fuzz_metered_amounts_sum_to_cap
cargo bolero test --package pactwright-pact test::fuzz::fuzz_usage_voucher_binds_pact_key_and_units
```

`scripts/check_fuzz_docs.sh` fails if a target named in this file is missing from
`contracts/pact/src/test/` (ROADMAP XC-30).

## Crash-seed triage

1. Keep the failing case: Bolero prints the seed and the failing input. Re-run that exact target
   locally with `cargo bolero test --package pactwright-pact test::fuzz::<target> -- --seed <seed>`
   (or set `BOLERO_SEED=<seed>` and run `cargo test test::fuzz::<target> -- --nocapture`).
2. Reproduce deterministically first. A bounded `cargo test fuzz` run must fail the same way before
   you change any contract code.
3. Reduce the input to the smallest values that still fail, then compare the failure against the
   invariant row above and `docs/INVARIANTS.md`.
4. If it is a test-harness bug, fix the target. If it is a contract bug, stop and follow
   `SECURITY.md` and the core-team review rules (`AGENTS.md` §5); do not weaken the property.
5. Add the reduced case to the matching unit test in `contracts/pact/src/test/` as a regression
   test, and record the seed in the PR description.
6. Run `cargo test fuzz`, `cargo test invariant` and `bash scripts/check_fuzz_docs.sh` before
   opening the PR.
