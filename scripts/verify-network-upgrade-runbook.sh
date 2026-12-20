#!/usr/bin/env bash
# Offline dry-run verification for docs/RUNBOOK-network-upgrade.md (XC-04).
# Checks Rust toolchain version, wasm32v1-none target presence, Cargo.lock frozen build,
# and vendor WASM hashes, then prints an automated vs manual checklist.
# Makes zero network mutations.
set -euo pipefail

usage() {
  cat <<'EOF'
Usage: scripts/verify-network-upgrade-runbook.sh [--help]

Run offline dry-run checks from docs/RUNBOOK-network-upgrade.md:
  1. Rust toolchain version matches rust-toolchain.toml
  2. wasm32v1-none target is installed via rustup
  3. Cargo.lock frozen build passes (cargo check --locked --offline)
  4. Vendor WASM hashes match vendor/wasm/SHA256SUMS
EOF
}

if [ "$#" -gt 0 ]; then
  case "$1" in
    -h|--help)
      usage
      exit 0
      ;;
    *)
      echo "error: unknown argument: $1" >&2
      usage >&2
      exit 1
      ;;
  esac
fi

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
ROOT_DIR="${ROOT_DIR:-$(cd "${SCRIPT_DIR}/.." && pwd)}"
RUST_TOOLCHAIN_FILE="${RUST_TOOLCHAIN_FILE:-${ROOT_DIR}/rust-toolchain.toml}"
CARGO_LOCK_FILE="${CARGO_LOCK_FILE:-${ROOT_DIR}/Cargo.lock}"
VENDOR_CHECK_SCRIPT="${VENDOR_CHECK_SCRIPT:-${ROOT_DIR}/scripts/check_vendor_hashes.sh}"
REQUIRED_TARGET="wasm32v1-none"

failures=0
status_toolchain="FAIL"
status_target="FAIL"
status_cargo="FAIL"
status_vendor="FAIL"

fail_step() {
  local message="$1"
  echo "FAIL: ${message}" >&2
  failures=$((failures + 1))
}

# 1. Check Rust toolchain version against rust-toolchain.toml
if [ ! -f "${RUST_TOOLCHAIN_FILE}" ]; then
  fail_step "rust-toolchain.toml not found at ${RUST_TOOLCHAIN_FILE}"
else
  expected_channel="$(sed -nE 's/^[[:space:]]*channel[[:space:]]*=[[:space:]]*"([^"]+)".*/\1/p' "${RUST_TOOLCHAIN_FILE}" | head -n 1)"
  if [ -z "${expected_channel}" ]; then
    fail_step "could not parse toolchain channel from ${RUST_TOOLCHAIN_FILE}"
  elif ! command -v rustc >/dev/null 2>&1; then
    fail_step "rustc not found in PATH (expected ${expected_channel})"
  else
    rustc_version="$(rustc --version)"
    if [[ "${rustc_version}" == *"${expected_channel}"* ]]; then
      echo "OK: Rust toolchain matches ${expected_channel} (${rustc_version})"
      status_toolchain="PASS"
    else
      fail_step "Rust toolchain mismatch: expected ${expected_channel}, got '${rustc_version}'"
    fi
  fi
fi

# 2. Check wasm32v1-none target presence
if ! command -v rustup >/dev/null 2>&1; then
  fail_step "rustup not found in PATH; install target with: rustup target add ${REQUIRED_TARGET}"
else
  installed_targets="$(rustup target list --installed || true)"
  if printf '%s\n' "${installed_targets}" | grep -qx "${REQUIRED_TARGET}"; then
    echo "OK: rustup target ${REQUIRED_TARGET} is installed"
    status_target="PASS"
  else
    fail_step "missing rustup target '${REQUIRED_TARGET}'. Install it with: rustup target add ${REQUIRED_TARGET}"
  fi
fi

# 3. Check Cargo.lock frozen build (offline, zero network mutations)
if [ ! -f "${CARGO_LOCK_FILE}" ]; then
  fail_step "Cargo.lock not found at ${CARGO_LOCK_FILE}"
elif ! command -v cargo >/dev/null 2>&1; then
  fail_step "cargo not found in PATH"
else
  if (cd "${ROOT_DIR}" && cargo check --locked --offline --package pactwright-pact); then
    echo "OK: Cargo.lock frozen offline check passed for pactwright-pact"
    status_cargo="PASS"
  else
    fail_step "cargo check --locked --offline failed"
  fi
fi

# 4. Check vendor WASM hashes
if [ ! -x "${VENDOR_CHECK_SCRIPT}" ]; then
  fail_step "vendor hash check script not executable or missing: ${VENDOR_CHECK_SCRIPT}"
else
  if "${VENDOR_CHECK_SCRIPT}"; then
    echo "OK: vendor WASM hashes verified"
    status_vendor="PASS"
  else
    fail_step "vendor WASM hash verification failed"
  fi
fi

cat <<EOF

=== Network Upgrade Runbook Checklist (docs/RUNBOOK-network-upgrade.md) ===

Automated dry-run checks:
  [${status_toolchain}] Rust toolchain version matches rust-toolchain.toml
  [${status_target}] rustup target ${REQUIRED_TARGET} installed
  [${status_cargo}] Cargo.lock frozen offline build (cargo check --locked --offline)
  [${status_vendor}] Vendor WASM hashes match vendor/wasm/SHA256SUMS

Manual post-upgrade steps:
  [ ] Run full tests & clippy: cargo test --locked && cargo clippy --all-targets --locked -- -D warnings
  [ ] Run Tollcraft cost-lint Action & Tier A budget tests
  [ ] Build release WASM & record hash: scripts/build.sh
  [ ] Re-baseline Tier B budgets on testnet: cargo budget-report --derive-limits (commit measured x 1.15)
  [ ] Update docs/BENCHMARKS.md and verify max_pact_ledgers + GRACE_LEDGERS <= max_ttl
  [ ] Verify live deployment: stellar contract invoke --id \$PACT_CONTRACT_ID --network testnet --source pactwright-deployer --send=no -- get_config
  [ ] Run Pactwright-Kit nightly testnet e2e (K-16) and link the run in the tracking issue
  [ ] Update CHANGELOG.md ([Unreleased]) and ROADMAP.md Update log
EOF

if [ "${failures}" -gt 0 ]; then
  echo "error: ${failures} automated check(s) failed." >&2
  exit 1
fi

echo "ok: all automated network-upgrade runbook dry-run checks passed."
