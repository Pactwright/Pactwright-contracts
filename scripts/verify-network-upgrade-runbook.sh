#!/usr/bin/env bash
# Offline pre-upgrade checks from docs/RUNBOOK-network-upgrade.md (ROADMAP XC-04, issue #225).
#
#   scripts/verify-network-upgrade-runbook.sh
#
# Verifies the Rust toolchain version, the wasm32v1-none target, a frozen Cargo.lock
# build and the vendor WASM hashes. Prints a structured checklist of automated and
# manual post-upgrade steps. Exits non-zero when any automated check fails.
# Read-only and offline: makes no network mutations.
set -euo pipefail

ROOT="${RUNBOOK_ROOT:-$(cd "$(dirname "$0")/.." && pwd)}"
toolchain_file="$ROOT/rust-toolchain.toml"
failed=0

pass() { printf '  [PASS] %s\n' "$*"; }
fail() { printf '  [FAIL] %s\n' "$*" >&2; failed=1; }

echo "==> Network-upgrade runbook verification ($ROOT)"

# 1. Rust toolchain version from rust-toolchain.toml.
expected=""
if [ -f "$toolchain_file" ]; then
  expected="$(sed -n 's/^[[:space:]]*channel[[:space:]]*=[[:space:]]*"\([^"]*\)".*/\1/p' "$toolchain_file" | head -1)"
fi
if [ -z "$expected" ]; then
  fail "could not read channel from $toolchain_file"
elif ! command -v rustc >/dev/null 2>&1; then
  fail "rustc not found; install rustup and run: rustup toolchain install ${expected}"
else
  actual="$(rustc --version | awk '{print $2}')"
  if [ "$actual" = "$expected" ]; then
    pass "rustc version $actual matches rust-toolchain.toml"
  else
    fail "rustc $actual does not match rust-toolchain.toml ($expected); run: rustup toolchain install $expected && rustup override set $expected"
  fi
fi

# 2. wasm32v1-none target presence.
if ! command -v rustup >/dev/null 2>&1; then
  fail "rustup not found; install rustup, then run: rustup target add wasm32v1-none --toolchain ${expected:-stable}"
else
  installed="$(rustup target list --installed 2>/dev/null || true)"
  if grep -qx 'wasm32v1-none' <<< "$installed"; then
    pass "wasm32v1-none target installed"
  else
    fail "wasm32v1-none target missing; run: rustup target add wasm32v1-none --toolchain ${expected:-stable}"
  fi
fi

# 3. Cargo.lock frozen build.
if ! command -v cargo >/dev/null 2>&1; then
  fail "cargo not found; install the toolchain from rust-toolchain.toml"
elif (cd "$ROOT" && cargo check --locked --workspace --quiet); then
  pass "cargo check --locked --workspace succeeded (Cargo.lock frozen)"
else
  fail "cargo check --locked --workspace failed; Cargo.lock is missing, unlocked or the build is broken"
fi

# 4. Vendor WASM hashes.
vendor_check="$ROOT/scripts/check_vendor_hashes.sh"
if [ ! -f "$vendor_check" ]; then
  fail "missing $vendor_check"
elif bash "$vendor_check" >/dev/null; then
  pass "vendor WASM hashes match SHA256SUMS"
else
  fail "vendor WASM hashes do not match SHA256SUMS (run scripts/check_vendor_hashes.sh)"
fi

echo
if [ "$failed" -eq 0 ]; then
  echo "Automated checks: PASS"
else
  echo "Automated checks: FAIL"
fi
echo
echo "Manual checklist (docs/RUNBOOK-network-upgrade.md):"
echo "  [ ] Read protocol release notes and note limit or cost-model changes"
echo "  [ ] Open a tracking issue: Protocol <N> upgrade"
echo "  [ ] Bump soroban-sdk / stellar-cli / rust-toolchain only if required"
echo "  [ ] Run cargo test (vectors must not drift) and cargo clippy --all-targets -- -D warnings"
echo "  [ ] Run scripts/build.sh and record the WASM hash"
echo "  [ ] Re-baseline Tier A/B budgets on testnet (measured x 1.15) and update docs/BENCHMARKS.md"
echo "  [ ] Verify the live deployment with get_config and link the Kit testnet e2e run"
echo "  [ ] On a redeploy or testnet reset: update deployments/<network>.env, DEPLOYMENTS.md and consumers"
echo "  [ ] Add CHANGELOG and ROADMAP Update log entries; close the tracking issue"

exit "$failed"
