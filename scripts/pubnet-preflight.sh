#!/usr/bin/env bash
# Offline preflight readiness checklist before Stellar Pubnet deployment (ROADMAP P8-03).
#
#   scripts/pubnet-preflight.sh [--skip-tests]
#
# Strictly read-only: never broadcasts a transaction and never reads secret keys.
# Exits non-zero on the first failed check and prints remediation steps.
set -euo pipefail

repo_root="${PREFLIGHT_REPO_ROOT:-$(cd "$(dirname "$0")/.." && pwd)}"
cd "$repo_root"

skip_tests=0
while [ $# -gt 0 ]; do
  case "$1" in
    --skip-tests)
      skip_tests=1
      shift
      ;;
    -h|--help)
      cat <<'EOF'
usage: scripts/pubnet-preflight.sh [--skip-tests]

Runs offline readiness checks before Stellar Pubnet deployment:
  1. Explicit pubnet confirmation (PACTWRIGHT_CONFIRM_PUBNET=yes)
  2. Clean git working tree
  3. Vendor WASM SHA-256 verification (scripts/check_vendor_hashes.sh)
  4. Frozen Cargo.lock verification (cargo metadata --locked)
  5. Budget configuration verification (budget.toml)
  6. Audit scope & pubnet docs presence (docs/AUDIT_SCOPE.md, docs/PUBNET_RENT_TTL.md, deployments/pubnet.env)
  7. Contract WASM presence & size check (<= 65536 bytes)
  8. Full test suite (cargo test --locked, skipped with --skip-tests)
EOF
      exit 0
      ;;
    *)
      echo "error: unexpected argument '$1'" >&2
      echo "usage: scripts/pubnet-preflight.sh [--skip-tests]" >&2
      exit 2
      ;;
  esac
done

vendor_hash_script="${VENDOR_HASH_SCRIPT:-scripts/check_vendor_hashes.sh}"
budget_file="${BUDGET_FILE:-budget.toml}"
audit_scope_file="${AUDIT_SCOPE_FILE:-docs/AUDIT_SCOPE.md}"
rent_ttl_file="${RENT_TTL_FILE:-docs/PUBNET_RENT_TTL.md}"
pubnet_env_file="${PUBNET_ENV_FILE:-deployments/pubnet.env}"
wasm_path="${WASM_PATH:-target/wasm32v1-none/release/pactwright_pact.wasm}"
wasm_max_bytes="${WASM_MAX_BYTES:-65536}"

if ! [[ "$wasm_max_bytes" =~ ^[0-9]+$ ]] || [ "$wasm_max_bytes" -le 0 ]; then
  echo "error: WASM_MAX_BYTES must be a positive integer (got '$wasm_max_bytes')" >&2
  exit 2
fi

summary_lines=()
pass_count=0
fail_count=0
skip_count=0

record_pass() {
  local name="$1"
  local detail="${2:-}"
  pass_count=$((pass_count + 1))
  if [ -n "$detail" ]; then
    summary_lines+=("[PASS] ${name} (${detail})")
    echo "[PASS] ${name} (${detail})"
  else
    summary_lines+=("[PASS] ${name}")
    echo "[PASS] ${name}"
  fi
}

record_skip() {
  local name="$1"
  local detail="${2:-}"
  skip_count=$((skip_count + 1))
  if [ -n "$detail" ]; then
    summary_lines+=("[SKIP] ${name} (${detail})")
    echo "[SKIP] ${name} (${detail})"
  else
    summary_lines+=("[SKIP] ${name}")
    echo "[SKIP] ${name}"
  fi
}

print_summary() {
  echo ""
  echo "=== Pubnet Preflight Summary ==="
  local line
  for line in "${summary_lines[@]}"; do
    echo "  $line"
  done
  echo "Totals: ${pass_count} passed, ${fail_count} failed, ${skip_count} skipped"
}

fail_check() {
  local name="$1"
  local reason="$2"
  local remediation="$3"
  fail_count=$((fail_count + 1))
  summary_lines+=("[FAIL] ${name}: ${reason}")
  echo "[FAIL] ${name}: ${reason}" >&2
  echo "Remediation: ${remediation}" >&2
  print_summary
  exit 1
}

# 1. Explicit pubnet confirmation
if [ "${PACTWRIGHT_CONFIRM_PUBNET:-}" != "yes" ]; then
  fail_check \
    "Pubnet confirmation" \
    "PACTWRIGHT_CONFIRM_PUBNET is not set to 'yes'" \
    "Export PACTWRIGHT_CONFIRM_PUBNET=yes to confirm pubnet preflight."
fi
record_pass "Pubnet confirmation" "PACTWRIGHT_CONFIRM_PUBNET=yes"

# 2. Clean git working tree
if ! git rev-parse --is-inside-work-tree >/dev/null 2>&1; then
  fail_check \
    "Clean git status" \
    "not inside a git working tree" \
    "Run this script from inside the Pactwright-contracts git repository."
fi
dirty_files="$(git status --porcelain)"
if [ -n "$dirty_files" ]; then
  fail_check \
    "Clean git status" \
    "working tree has uncommitted or untracked changes" \
    "Commit, stash, or discard local changes before pubnet deployment (check: git status)."
fi
record_pass "Clean git status"

# 3. Vendor WASM hashes
if [ ! -x "$vendor_hash_script" ]; then
  fail_check \
    "Vendor WASM hashes" \
    "verification script '$vendor_hash_script' is missing or not executable" \
    "Restore scripts/check_vendor_hashes.sh and make it executable."
fi
if ! "$vendor_hash_script" >/dev/null; then
  fail_check \
    "Vendor WASM hashes" \
    "vendor WASM hash verification failed" \
    "Run ${vendor_hash_script} and restore vendor/wasm/*.wasm to match SHA256SUMS."
fi
record_pass "Vendor WASM hashes"

# 4. Frozen Cargo.lock
if ! command -v cargo >/dev/null 2>&1; then
  fail_check \
    "Frozen Cargo.lock" \
    "cargo CLI not found in PATH" \
    "Install the pinned Rust toolchain and ensure cargo is on PATH."
fi
if [ ! -f "Cargo.lock" ]; then
  fail_check \
    "Frozen Cargo.lock" \
    "Cargo.lock is missing" \
    "Restore Cargo.lock from git before running preflight."
fi
if ! cargo metadata --locked --format-version 1 >/dev/null 2>&1; then
  fail_check \
    "Frozen Cargo.lock" \
    "Cargo.lock is out of sync with Cargo.toml manifests" \
    "Run cargo check --locked to diagnose lockfile drift and commit an updated Cargo.lock."
fi
record_pass "Frozen Cargo.lock"

# 5. Budget configuration
if [ ! -s "$budget_file" ]; then
  fail_check \
    "Budget configuration" \
    "'$budget_file' is missing or empty" \
    "Restore budget.toml with Tier B resource limits."
fi
if ! grep -q '^\[tier_b\]' "$budget_file"; then
  fail_check \
    "Budget configuration" \
    "'$budget_file' is missing [tier_b] section" \
    "Ensure [tier_b] ceilings are present in budget.toml."
fi
for entrypoint in open record_verdict settle release close_meter; do
  if ! grep -qE "^${entrypoint}[[:space:]]*=" "$budget_file"; then
    fail_check \
      "Budget configuration" \
      "'$budget_file' is missing Tier B baseline for '${entrypoint}'" \
      "Add the '${entrypoint}' baseline to [tier_b] in budget.toml."
  fi
done
record_pass "Budget configuration" "$budget_file"

# 6. Audit scope & pubnet docs presence
if [ ! -s "$audit_scope_file" ]; then
  fail_check \
    "Audit scope & pubnet docs" \
    "'$audit_scope_file' is missing or empty" \
    "Ensure docs/AUDIT_SCOPE.md is present and non-empty."
fi
if [ ! -s "$rent_ttl_file" ]; then
  fail_check \
    "Audit scope & pubnet docs" \
    "'$rent_ttl_file' is missing or empty" \
    "Ensure docs/PUBNET_RENT_TTL.md is present and non-empty."
fi
if [ ! -s "$pubnet_env_file" ]; then
  fail_check \
    "Audit scope & pubnet docs" \
    "'$pubnet_env_file' is missing or empty" \
    "Ensure deployments/pubnet.env is present with NETWORK=mainnet."
fi
if ! grep -q '^NETWORK=mainnet$' "$pubnet_env_file"; then
  fail_check \
    "Audit scope & pubnet docs" \
    "'$pubnet_env_file' does not declare NETWORK=mainnet" \
    "Set NETWORK=mainnet in deployments/pubnet.env."
fi
record_pass "Audit scope & pubnet docs"

# 7. Contract WASM presence & size check
if [ ! -f "$wasm_path" ] && [ "$skip_tests" -eq 0 ] && [ "$wasm_path" = "target/wasm32v1-none/release/pactwright_pact.wasm" ]; then
  if ! scripts/build.sh >/dev/null; then
    fail_check \
      "Contract WASM size" \
      "scripts/build.sh failed to build $wasm_path" \
      "Fix the contract build error and re-run scripts/build.sh."
  fi
fi
if [ ! -s "$wasm_path" ]; then
  fail_check \
    "Contract WASM size" \
    "'$wasm_path' is missing or empty" \
    "Build the contract WASM with scripts/build.sh."
fi
wasm_bytes="$(wc -c < "$wasm_path" | tr -d '[:space:]')"
if [ "$wasm_bytes" -gt "$wasm_max_bytes" ]; then
  fail_check \
    "Contract WASM size" \
    "${wasm_bytes} bytes exceeds limit of ${wasm_max_bytes} bytes" \
    "Reduce contract WASM size below ${wasm_max_bytes} bytes and rebuild with scripts/build.sh."
fi
record_pass "Contract WASM size" "${wasm_bytes} / ${wasm_max_bytes} bytes"

# 8. Test suite (cargo test --locked)
if [ "$skip_tests" -eq 1 ]; then
  record_skip "cargo test --locked" "--skip-tests"
else
  if ! cargo test --locked; then
    fail_check \
      "cargo test --locked" \
      "workspace test suite failed" \
      "Fix failing tests and verify locally with: scripts/build.sh && cargo test --locked"
  fi
  record_pass "cargo test --locked"
fi

print_summary
exit 0
