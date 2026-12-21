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

## Deploy and network operations

| Script | Purpose | Env vars / inputs | Network |
|---|---|---|---|
| `deploy.sh` | Deploy `pact` and/or `ReceiptAnchor`; supports `--dry-run` (prints redacted commands, no network call). **State-mutating**; pubnet guarded by `PACTWRIGHT_CONFIRM_PUBNET=yes` | inputs from `deployments/<network>.env`; `PACTWRIGHT_CONFIRM_PUBNET` for pubnet; requires `stellar` CLI | State-mutating (testnet or pubnet) |
| `bench-testnet.sh` | Tier B benchmark: run every entrypoint as a real testnet transaction; `--check` compares against `budget.toml` `[tier_b]`. **State-mutating** on a dedicated bench deployment | `STELLAR_RPC_URL` (optional); `stellar` CLI and testnet keystore identities; requires `jq` | State-mutating (testnet) |
| `inspect-pact.sh` | Read one pact back by simulation and print decoded state, deadlines, verifier key and amounts | `deployments/<network>.env` or `--contract`; CLI flags `--network`, `--rpc-url`; requires `stellar` and `jq` | Read-only (testnet/pubnet/local) |
| `verify-deployment.sh` | Fetch live WASM for `pact` and `ReceiptAnchor` and compare SHA-256 with `deployments/<network>.env`; refuses undeployed pubnet | `<network>` argument; `DEPLOYMENTS_DIR` override; `deployments/<network>.env`; requires `stellar` | Read-only (testnet/pubnet) |

## Checks and tests (offline)

| Script | Purpose | Env vars / inputs | Network |
|---|---|---|---|
| `check-budget-toml-schema.py` | Validate that every budgeted public entrypoint in `contracts/pact/src/lib.rs` has a `[tier_b]` entry in `budget.toml` with positive integer limits, and that no `[tier_b]` key is unknown | optional `--lib` and `--budget` paths | None |
| `check_scripts_readme.sh` | Fail if any `.sh`/`.py` file in `scripts/` is missing from this README | optional `SCRIPTS_DIR` and `SCRIPTS_README` overrides for tests | None |
| `check_vendor_hashes.sh` | Verify `vendor/wasm/*.wasm` against `SHA256SUMS` and reject unlisted WASM files | none | None |
| `verify-network-upgrade-runbook.sh` | Offline pre-upgrade checks: toolchain version, `wasm32v1-none` target, `cargo check --locked`, vendor hashes, plus an automated/manual checklist | `RUNBOOK_ROOT` override for tests | None |
| `parse-soroban-events.py` | Decode a local `getEvents` JSON response into a chronological ledger/contract/event/tx table | optional file argument or stdin (`-`) | None |
| `pr-malware-scan.py` | Scan a git diff for Trojan Source Unicode, malware patterns, binaries and workflow tampering | git diff range argument (default `HEAD~1...HEAD`); `PR_IS_FORK`; `GITHUB_BASE_REF` | None |
| `test_check_budget_toml_schema.py` | Unit and CLI tests for `check-budget-toml-schema.py` | none | None |
| `test_parse_soroban_events.py` | Unit and CLI tests for `parse-soroban-events.py` using recorded fixture JSON | none | None |
| `test-check-scripts-readme.sh` | Negative and failure-mode tests for `check_scripts_readme.sh` | none | None |
| `test-verify-deployment.sh` | Offline tests for `verify-deployment.sh` using a stubbed `stellar` CLI | none | None |
| `test-verify-network-upgrade-runbook.sh` | Offline tests for `verify-network-upgrade-runbook.sh` using stubbed tools | none | None |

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
