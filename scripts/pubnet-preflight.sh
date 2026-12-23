#!/usr/bin/env bash
# Offline readiness checks before deploying to Stellar pubnet (ROADMAP P8-03, issue #219).
#
#   scripts/pubnet-preflight.sh [--skip-tests]
#
# Read-only: sends no transaction, makes no network call and never reads secret keys.
# Runs these checks in order and stops at the first failure with remediation steps:
#   1. clean git working tree
#   2. explicit pubnet confirmation (PACTWRIGHT_CONFIRM_PUBNET=yes)
#   3. budget.toml has [tier_b] and every entrypoint baseline
#   4. Cargo.lock present
#   5. vendor/wasm hashes match SHA256SUMS (scripts/check_vendor_hashes.sh)
#   6. audit scope present (docs/AUDIT_SCOPE.md)
#   7. built pact WASM exists, has the WASM magic header and fits the size ceiling
#   8. cargo test --locked (skipped with --skip-tests)
set -euo pipefail
cd "$(dirname "$0")/.."

skip_tests=0
while [ $# -gt 0 ]; do
  case "$1" in
    --skip-tests) skip_tests=1 ;;
    -h|--help)
      echo "usage: scripts/pubnet-preflight.sh [--skip-tests]"
      exit 0
      ;;
    *)
      echo "error: unknown argument '$1'" >&2
      echo "usage: scripts/pubnet-preflight.sh [--skip-tests]" >&2
      exit 2
      ;;
  esac
  shift
done

wasm_size_limit="${PACT_WASM_SIZE_LIMIT:-61440}"
if ! [[ "$wasm_size_limit" =~ ^[1-9][0-9]*$ ]]; then
  echo "error: PACT_WASM_SIZE_LIMIT must be a positive integer, got '$wasm_size_limit'" >&2
  exit 2
fi
wasm_path="${PACT_WASM:-target/wasm32v1-none/release/pactwright_pact.wasm}"

passed=0
failed=0
skipped=0
summary=()

record_pass() {
  passed=$((passed + 1))
  summary+=("PASS  $1")
  echo "[PASS] $1"
}

record_skip() {
  skipped=$((skipped + 1))
  summary+=("SKIP  $1")
  echo "[SKIP] $1"
}

print_summary() {
  echo
  echo "=== Pubnet preflight summary ==="
  local line
  for line in "${summary[@]}"; do
    echo "  $line"
  done
  echo "Result: $passed passed, $failed failed, $skipped skipped"
}

fail() {
  local name="$1"
  local reason="$2"
  shift 2
  failed=$((failed + 1))
  summary+=("FAIL  $name")
  echo "[FAIL] $name: $reason"
  local step
  for step in "$@"; do
    echo "  remediation: $step"
  done
  print_summary
  exit 1
}

# 1. Clean git working tree.
echo "==> [1/8] git working tree"
if ! git rev-parse --is-inside-work-tree >/dev/null 2>&1; then
  fail "git working tree" "not inside a git repository" "run this script from the pactwright-contracts repository"
fi
if [ -n "$(git status --porcelain)" ]; then
  git status --porcelain >&2
  fail "git working tree" "uncommitted or untracked changes present" "commit or stash every change, then re-run this preflight"
fi
record_pass "git working tree is clean"

# 2. Explicit pubnet confirmation.
echo "==> [2/8] pubnet confirmation"
if [ "${PACTWRIGHT_CONFIRM_PUBNET:-}" != "yes" ]; then
  fail "pubnet confirmation" "PACTWRIGHT_CONFIRM_PUBNET is not set to yes" "export PACTWRIGHT_CONFIRM_PUBNET=yes only when you intend to deploy to pubnet"
fi
record_pass "PACTWRIGHT_CONFIRM_PUBNET=yes"

# 3. budget.toml contains the Tier B baselines for every entrypoint.
echo "==> [3/8] budget.toml"
if [ ! -s budget.toml ]; then
  fail "budget.toml" "budget.toml is missing or empty" "restore budget.toml from git history"
fi
if ! grep -q '^\[tier_b\]' budget.toml; then
  fail "budget.toml" "[tier_b] section is missing" "restore the [tier_b] baselines in budget.toml"
fi
missing_entries=()
for entrypoint in open record_verdict settle release close_meter; do
  if ! grep -Eq "^${entrypoint}[[:space:]]*=" budget.toml; then
    missing_entries+=("$entrypoint")
  fi
done
if [ ${#missing_entries[@]} -gt 0 ]; then
  fail "budget.toml" "[tier_b] is missing baselines: ${missing_entries[*]}" "add the missing entrypoint baselines from docs/BENCHMARKS.md"
fi
record_pass "budget.toml has all Tier B baselines"

# 4. Frozen lockfile is present.
echo "==> [4/8] Cargo.lock"
if [ ! -s Cargo.lock ]; then
  fail "Cargo.lock" "Cargo.lock is missing or empty" "run cargo generate-lockfile and commit Cargo.lock"
fi
record_pass "Cargo.lock is present"

# 5. Vendor WASM hashes.
echo "==> [5/8] vendor WASM hashes"
if [ ! -x scripts/check_vendor_hashes.sh ]; then
  fail "vendor WASM hashes" "scripts/check_vendor_hashes.sh is missing or not executable" "restore scripts/check_vendor_hashes.sh and its executable bit"
fi
if ! scripts/check_vendor_hashes.sh; then
  fail "vendor WASM hashes" "vendor/wasm does not match SHA256SUMS" "restore vendor/wasm from git or update SHA256SUMS only for a reviewed vendor bump"
fi
record_pass "vendor WASM hashes match SHA256SUMS"

# 6. Audit scope is present.
echo "==> [6/8] audit scope"
if [ ! -s docs/AUDIT_SCOPE.md ]; then
  fail "audit scope" "docs/AUDIT_SCOPE.md is missing or empty" "restore docs/AUDIT_SCOPE.md from git history"
fi
if ! grep -qi 'audit perimeter' docs/AUDIT_SCOPE.md; then
  fail "audit scope" "docs/AUDIT_SCOPE.md has no Audit Perimeter section" "restore the full docs/AUDIT_SCOPE.md from git history"
fi
record_pass "audit scope is present"

# 7. Built pact WASM exists and fits the size ceiling.
echo "==> [7/8] pact WASM size"
if [ ! -f "$wasm_path" ]; then
  fail "pact WASM size" "$wasm_path not found" "run scripts/build.sh to build the pact WASM, then re-run this preflight"
fi
wasm_bytes="$(wc -c < "$wasm_path" | tr -d ' ')"
if [ "$wasm_bytes" -le 0 ]; then
  fail "pact WASM size" "$wasm_path is empty" "run scripts/build.sh to rebuild the pact WASM"
fi
wasm_magic="$(od -An -tx1 -N4 "$wasm_path" | tr -d ' \n')"
if [ "$wasm_magic" != "0061736d" ]; then
  fail "pact WASM size" "$wasm_path does not start with the WASM magic header" "run scripts/build.sh to rebuild the pact WASM"
fi
if [ "$wasm_bytes" -gt "$wasm_size_limit" ]; then
  fail "pact WASM size" "$wasm_path is ${wasm_bytes} bytes, over the ${wasm_size_limit}-byte ceiling" "reduce binary size or rebuild with scripts/build.sh; never raise the ceiling without review"
fi
record_pass "pact WASM is ${wasm_bytes} bytes (ceiling ${wasm_size_limit})"

# 8. Tests.
echo "==> [8/8] cargo test --locked"
if [ "$skip_tests" -eq 1 ]; then
  record_skip "cargo test --locked (--skip-tests)"
else
  if ! command -v cargo >/dev/null 2>&1; then
    fail "cargo test --locked" "cargo is not installed or not in PATH" "install the Rust toolchain from rust-toolchain.toml, then re-run without --skip-tests"
  fi
  if ! cargo test --locked; then
    fail "cargo test --locked" "the test suite failed" "fix the failing tests and run cargo test --locked again"
  fi
  record_pass "cargo test --locked"
fi

print_summary
echo "Pubnet preflight passed. No transaction was sent and no secret key was read."
