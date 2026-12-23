# Scripts

Operational scripts for Pactwright-contracts. `scripts/check_scripts_readme.sh` fails when a
`.sh` or `.py` script in this directory is missing from the table below.

Legend for **Network**:

- **None** — runs locally, makes no network calls.
- **Read-only** — reads from a public RPC; sends no transaction and changes no state.
- **State-mutating** — deploys contracts, sends transactions or writes deployment files.

## Build and release (offline)

| Script | Purpose | Env vars / inputs | Network |
|---|---|---|---|
| `build.sh` | Build the `pact` WASM (`--locked`) and print its path and SHA-256 hash | none; requires `stellar` CLI | None |
| `bindings.sh` | Generate TypeScript bindings and pack them into `dist/pactwright-pact-bindings.tgz` | none; requires `stellar` CLI | None |
| `release-assets.sh` | Build every release asset into `dist/release/` (`<tag>` argument) | none; requires `stellar` CLI | None |
| `gen_vectors.sh` | Regenerate `test-vectors/*.json` from the contract crate | `PACTWRIGHT_WRITE_VECTORS=1` (set by the script) | None |
| `sync-shared-docs.sh` | Copy shared design docs from the sibling `pactwright.github.io` checkout | none; expects sibling checkout | None |
| `audit-bundle.sh` | Collect the audit package for an external reviewer | none | None |
| `pubnet-preflight.sh` | Offline readiness checklist for the pubnet deploy | `PACTWRIGHT_CONFIRM_PUBNET=yes`; `--skip-tests` | None |
| `verify-bindings-fresh.sh` | Compare generated TypeScript bindings with the current WASM | `--wasm`; requires `stellar` CLI | None |
| `verify-deployments-env.py` | Validate `deployments/*.env` against `DEPLOYMENTS.md` | none | None |
| `export-abi-summary.py` | Export the pact contract ABI as a Markdown table | none | None |
| `bench-compare.py` | Compare benchmark runs with `budget.toml` Tier B | benchmark JSON | None |
| `budget-diff.py` | Compare measured metrics JSON with the ceilings in `budget.toml` | metrics JSON | None |
| `fee-ratio-check.py` | Check the settle fee stays under 0.5% of a 1 USDC pact | `--budget` | None |
| `rent-estimator.py` | Project ledger counts and rent for pact entries | `--durations`, `--bytes` | None |
| `seed_fuzz_corpus.sh` | Write or check the deterministic fuzz seed corpus | `--check`, `--out` | None |

## Deploy and network operations

| Script | Purpose | Env vars / inputs | Network |
|---|---|---|---|
| `deploy.sh` | Deploy `pact` and/or `ReceiptAnchor`; supports `--dry-run` (prints redacted commands, no network call). **State-mutating**; pubnet guarded by `PACTWRIGHT_CONFIRM_PUBNET=yes` | inputs from `deployments/<network>.env`; `PACTWRIGHT_CONFIRM_PUBNET` for pubnet; requires `stellar` CLI | State-mutating (testnet or pubnet) |
| `bench-testnet.sh` | Tier B benchmark: run every entrypoint as a real testnet transaction; `--check` compares against `budget.toml` `[tier_b]`. **State-mutating** on a dedicated bench deployment | `STELLAR_RPC_URL` (optional); `stellar` CLI and testnet keystore identities; requires `jq` | State-mutating (testnet) |
| `inspect-pact.sh` | Read one pact back by simulation and print decoded state, deadlines, verifier key and amounts | `deployments/<network>.env` or `--contract`; CLI flags `--network`, `--rpc-url`; requires `stellar` and `jq` | Read-only (testnet/pubnet/local) |
| `inspect-config.sh` | Print the live pact contract config; `--check-env` compares it with the deployment file | `--network`; requires `stellar` | Read-only (testnet/pubnet) |
| `verify-deployment.sh` | Fetch live WASM for `pact` and `ReceiptAnchor` and compare SHA-256 with `deployments/<network>.env`; refuses undeployed pubnet | `<network>` argument; `DEPLOYMENTS_DIR` override; `deployments/<network>.env`; requires `stellar` | Read-only (testnet/pubnet) |

## Checks and tests (offline)

| Script | Purpose | Env vars / inputs | Network |
|---|---|---|---|
| `check-budget-toml-schema.py` | Validate that every budgeted public entrypoint in `contracts/pact/src/lib.rs` has a `[tier_b]` entry in `budget.toml` with integer limits (positive, except that `disk_read_bytes` may be 0), and that no `[tier_b]` key is unknown | optional `--lib` and `--budget` paths | None |
| `check_scripts_readme.sh` | Fail if any `.sh`/`.py` file in `scripts/` is missing from this README | optional `SCRIPTS_DIR` and `SCRIPTS_README` overrides for tests | None |
| `check_vendor_hashes.sh` | Verify `vendor/wasm/*.wasm` against `SHA256SUMS` and reject unlisted WASM files | none | None |
| `verify-network-upgrade-runbook.sh` | Offline pre-upgrade checks: toolchain version, `wasm32v1-none` target, `cargo check --locked`, vendor hashes, plus an automated/manual checklist | `RUNBOOK_ROOT` override for tests | None |
| `parse-soroban-events.py` | Decode a local `getEvents` JSON response into a chronological ledger/contract/event/tx table | optional file argument or stdin (`-`) | None |
| `pr-malware-scan.py` | Scan a git diff for Trojan Source Unicode, malware patterns, binaries and workflow tampering | git diff range argument (default `HEAD~1...HEAD`); `PR_IS_FORK`; `GITHUB_BASE_REF` | None |
| `check-adr-index.py` | Check the ADR index matches the ADR files | none | None |
| `check-changelog-entry.py` | Validate the headings in `CHANGELOG.md` | none | None |
| `check-error-codes.py` | Check the contract error codes are unique and stable | none | None |
| `check-no-unbounded-storage.py` | Allow only `Config` in instance storage and reject panics in contract code | none | None |
| `check-notice-credits.py` | Check `NOTICE` credits every source project | `--notice` | None |
| `check-wasm-size.sh` | Check the built WASM against its size ceiling | built WASM | None |
| `check_fuzz_docs.sh` | Check every fuzz target is documented | none | None |
| `check_vectors_deterministic.sh` | Regenerate the test vectors twice and compare them with the committed files | none | None |
| `test_check_budget_toml_schema.py` | Unit and CLI tests for `check-budget-toml-schema.py` | none | None |
| `test_parse_soroban_events.py` | Unit and CLI tests for `parse-soroban-events.py` using recorded fixture JSON | none | None |
| `test-check-scripts-readme.sh` | Negative and failure-mode tests for `check_scripts_readme.sh` | none | None |
| `test-verify-deployment.sh` | Offline tests for `verify-deployment.sh` using a stubbed `stellar` CLI | none | None |
| `test-verify-network-upgrade-runbook.sh` | Offline tests for `verify-network-upgrade-runbook.sh` using stubbed tools | none | None |
| `test-inspect-config.sh` | Offline tests for the script of the same name | none | None |
| `test-pubnet-preflight.sh` | Offline tests for the script of the same name | none | None |
| `test-verify-bindings-fresh.sh` | Offline tests for the script of the same name | none | None |
| `test_bench_compare.py` | Offline tests for the script of the same name | none | None |
| `test_budget_diff.py` | Offline tests for the script of the same name | none | None |
| `test_check_adr_index.py` | Offline tests for the script of the same name | none | None |
| `test_check_changelog_entry.py` | Offline tests for the script of the same name | none | None |
| `test_check_error_codes.py` | Offline tests for the script of the same name | none | None |
| `test_check_fuzz_docs.py` | Offline tests for the script of the same name | none | None |
| `test_check_no_unbounded_storage.py` | Offline tests for the script of the same name | none | None |
| `test_check_notice_credits.py` | Offline tests for the script of the same name | none | None |
| `test_check_wasm_size.py` | Offline tests for the script of the same name | none | None |
| `test_export_abi_summary.py` | Offline tests for the script of the same name | none | None |
| `test_fee_ratio_check.py` | Offline tests for the script of the same name | none | None |
| `test_release_assets.sh` | Offline tests for the script of the same name | none | None |
| `test_rent_estimator.py` | Offline tests for the script of the same name | none | None |
| `test_verify_deployments_env.py` | Offline tests for the script of the same name | none | None |

## Common verification commands

```bash
# Budget schema check
python3 -m unittest scripts/test_check_budget_toml_schema.py && python3 scripts/check-budget-toml-schema.py

# Scripts index completeness
bash scripts/check_scripts_readme.sh

# Event parser tests
python3 -m unittest scripts/test_parse_soroban_events.py

# Network-upgrade runbook checks (offline)
bash scripts/verify-network-upgrade-runbook.sh
bash scripts/test-verify-network-upgrade-runbook.sh

# Deployment hash verifier tests (offline)
bash scripts/test-verify-deployment.sh

# Vendor hashes
bash scripts/check_vendor_hashes.sh
```

**Safe dry-run commands:** `scripts/deploy.sh --dry-run testnet all` validates inputs and prints
redacted commands without calling the network or writing `deployments/testnet.env`. For read-only
inspection use `scripts/inspect-pact.sh` (simulation) and `scripts/verify-deployment.sh` (fetch and
hash only).

## Details

Run every command from the repository root.

### `pubnet-preflight.sh` (#219)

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

### `verify-bindings-fresh.sh` (#220)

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

### `rent-estimator.py` (#221)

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

### `check-notice-credits.py` (#222)

Asserts that `NOTICE` credits all seven source projects with their license
attributions (case-insensitive):

```bash
python3 scripts/check-notice-credits.py
python3 scripts/check-notice-credits.py --notice NOTICE
```

Prints every missing project or attribution and exits 1 on failure. Python 3
stdlib only.

Tests: `python3 -m unittest scripts/test_check_notice_credits.py`.
