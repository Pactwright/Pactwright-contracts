# Fuzzing (ROADMAP C-16)

Property tests use [bolero](https://github.com/camshaft/bolero) and live with the contract's
other tests in `contracts/pact/src/test/` (starting in `fuzz.rs`), where they can reach the
test fixture and the crate-internal hashing used to sign attestations.

## Target Inventory

| File | Target | Property |
|---|---|---|
| `fuzz.rs` | `fuzz_amounts_always_sum_to_cap` | Random caps, verdict amounts, settle amounts and paths always end with `paid + returned == cap`, an empty escrow and no lost tokens (invariant 2). |
| `fuzz.rs` | `fuzz_verdict_requires_valid_signature` | Random signatures, and valid signatures over a changed attestation, never record a verdict. |
| `fuzz.rs` | `fuzz_deadlines_never_trap` | Random deadlines and ledger jumps never trap: every call returns a value or a contract error. |
| `fuzz.rs` | `fuzz_metered_amounts_sum_to_cap` | Random caps, unit prices and voucher units: `close_meter` pays `units × unit_price` and returns the rest with an empty escrow, or rejects an over-cap product without moving funds. |
| `fuzz.rs` | `fuzz_usage_voucher_binds_pact_key_and_units` | A usage voucher with a random or corrupted signature, another pact's voucher, a different (including decreasing) unit count or a foreign meter key never settles; the untouched voucher still does. |

## Invariant Coverage Map (Invariants 1–8)

Cross-reference with [`docs/INVARIANTS.md`](../docs/INVARIANTS.md) and `contracts/pact/src/test/invariants.rs`:

| # | Invariant | Fuzz target(s) (`contracts/pact/src/test/`) | Deterministic companion |
|---|---|---|---|
| 1 | A pact reaches exactly one terminal state (`Settled` or `Released`). | `fuzz_amounts_always_sum_to_cap`, `fuzz_metered_amounts_sum_to_cap` | `invariant_1_exactly_one_terminal_state` |
| 2 | `paid_to_seller + returned_to_buyer == cap` at the terminal state. | `fuzz_amounts_always_sum_to_cap`, `fuzz_metered_amounts_sum_to_cap` | `invariant_2_amounts_sum_to_cap` |
| 3 | Contract token balance equals sum of `cap` over non-terminal pacts. | `fuzz_amounts_always_sum_to_cap`, `fuzz_metered_amounts_sum_to_cap`, `fuzz_usage_voucher_binds_pact_key_and_units` | `invariant_3_balance_equals_open_caps` |
| 4 | No entrypoint lets the admin move funds or change an open pact. | — (covered by deterministic auth matrix) | `invariant_4_admin_cannot_move_funds` |
| 5 | Attestation is bound to one `pact_id` and `condition_hash`; second `record_verdict` fails. | `fuzz_verdict_requires_valid_signature` | `invariant_5_attestation_bound_and_single` |
| 6 | `set_verifier` never affects an already-open pact. | — (covered by deterministic rotation suite) | `invariant_6_set_verifier_spares_open_pacts` |
| 7 | `settle`/`close_meter` fail after `settle_deadline`; `release` fails before it for `Allowed`. | `fuzz_deadlines_never_trap` | `invariant_7_deadlines_enforced` |
| 8 | Metered pacts never accept a verdict; verdict pacts never accept `close_meter`. | `fuzz_usage_voucher_binds_pact_key_and_units` | `invariant_8_metered_and_verdict_paths_disjoint` |

## Local Reproduction Workflow

### 1. Bounded CI run (`cargo test`)

Runs every Bolero property test for 200 deterministic/random iterations:

```bash
cargo test --locked -p pactwright-pact fuzz
```

### 2. Coverage-guided fuzzing (`cargo bolero`)

Install `cargo-bolero` once, then run any target continuously with libFuzzer:

```bash
cargo install cargo-bolero
cargo bolero test --package pactwright-pact test::fuzz::fuzz_amounts_always_sum_to_cap
cargo bolero test --package pactwright-pact test::fuzz::fuzz_verdict_requires_valid_signature
cargo bolero test --package pactwright-pact test::fuzz::fuzz_deadlines_never_trap
cargo bolero test --package pactwright-pact test::fuzz::fuzz_metered_amounts_sum_to_cap
cargo bolero test --package pactwright-pact test::fuzz::fuzz_usage_voucher_binds_pact_key_and_units
```

### 3. Crash-seed triage steps

When `cargo bolero` finds a failing input, it writes the crashing seed under
`contracts/pact/src/test/__fuzz__/<target>/crashes/`:

1. **Reproduce the exact crash locally** by re-running the target with `cargo bolero test` or
   replaying the seed file via `BOLERO_RANDOM_SEED` / `cargo bolero reduce`:
   ```bash
   cargo bolero test --package pactwright-pact test::fuzz::<target>
   ```
2. **Minimize the failing input** (if using libFuzzer) to obtain the smallest byte sequence that
   triggers the failure:
   ```bash
   cargo bolero reduce --package pactwright-pact test::fuzz::<target>
   ```
3. **Decode the tuple / byte payload** into concrete `OpenParams`, `VerdictAttestation`, or
   ledger jump values and add a deterministic unit test in `contracts/pact/src/test/` before
   fixing the bug.
4. **Verify documentation sync** after adding or renaming any fuzz file or target:
   ```bash
   bash scripts/check_fuzz_docs.sh
   ```
