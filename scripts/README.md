# Operational scripts

Small, read-only checks and helpers used before release and pubnet deployment.
Run every command from the repository root.

## `pubnet-preflight.sh` (#219)

Offline readiness checklist for the pubnet deploy (ROADMAP P8-03):

```bash
PACTWRIGHT_CONFIRM_PUBNET=yes scripts/pubnet-preflight.sh --skip-tests
PACTWRIGHT_CONFIRM_PUBNET=yes scripts/pubnet-preflight.sh
```

Checks the git tree, pubnet confirmation, `budget.toml` Tier B baselines,
`Cargo.lock`, vendor WASM hashes, audit scope, built WASM size (magic header and
60 KiB ceiling) and `cargo test --locked`. Stops at the first failure with
remediation steps and prints a pass/fail summary. `--skip-tests` skips only the
test run for a fast dry run. The script never broadcasts a transaction or reads
a secret key.

Tests: `scripts/test-pubnet-preflight.sh`.

## `verify-bindings-fresh.sh` (#220)

Checks that the TypeScript bindings generated from the current pact WASM are fresh:

```bash
scripts/verify-bindings-fresh.sh
scripts/verify-bindings-fresh.sh --wasm target/wasm32v1-none/release/pactwright_pact.wasm
```

Generates bindings into a temporary directory with `stellar contract bindings
typescript`. When `dist/bindings` exists it diffs against it and exits 1 on
drift; otherwise it validates the generated TypeScript with `tsc` when
available (structural fallback when `tsc` is missing). Requires the `stellar`
CLI; a missing CLI prints an install hint and exits 1. The repository tree stays
clean.

Tests: `scripts/test-verify-bindings-fresh.sh`.

## `rent-estimator.py` (#221)

Projects ledger counts and rent stroops for persistent pact entries over TTL
windows plus `GRACE_LEDGERS`:

```bash
python3 scripts/rent-estimator.py
python3 scripts/rent-estimator.py --durations 1h,24h,7d,30d --bytes 160,240 --json
python3 scripts/rent-estimator.py --durations 7d --bytes 240 --grace-ledgers 17280
```

Uses 5 seconds per ledger, 17,280 ledgers per day for GRACE and the Protocol 22
pubnet rent approximation in `docs/PUBNET_RENT_TTL.md`. Rejects non-positive
durations, byte sizes and ledger counts. Python 3 stdlib only.

Tests: `python3 -m unittest scripts/test_rent_estimator.py`.

## `check-notice-credits.py` (#222)

Asserts that `NOTICE` credits all seven source projects with their license
attributions (case-insensitive):

```bash
python3 scripts/check-notice-credits.py
python3 scripts/check-notice-credits.py --notice NOTICE
```

Prints every missing project or attribution and exits 1 on failure. Python 3
stdlib only.

Tests: `python3 -m unittest scripts/test_check_notice_credits.py`.
