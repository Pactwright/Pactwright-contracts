#!/usr/bin/env bash
# Offline unit & negative/failure-mode tests for scripts/pubnet-preflight.sh.
set -euo pipefail
cd "$(dirname "$0")/.."

preflight="$(pwd)/scripts/pubnet-preflight.sh"
tmpdir="$(mktemp -d)"
trap 'rm -rf "$tmpdir"' EXIT

passed=0

assert_eq() {
  local label="$1" expected="$2" actual="$3"
  if [ "$expected" != "$actual" ]; then
    echo "FAIL [$label]: expected '$expected', got '$actual'" >&2
    exit 1
  fi
}

assert_contains() {
  local label="$1" needle="$2" haystack="$3"
  if [[ "$haystack" != *"$needle"* ]]; then
    echo "FAIL [$label]: expected output to contain '$needle', got:" >&2
    echo "$haystack" >&2
    exit 1
  fi
}

# Build a minimal clean git repository fixture in $tmpdir/repo.
repo="${tmpdir}/repo"
mkdir -p "${repo}/scripts" "${repo}/docs" "${repo}/deployments" "${repo}/target/wasm32v1-none/release" "${tmpdir}/bin"

cat > "${repo}/scripts/check_vendor_hashes.sh" <<'EOF'
#!/usr/bin/env bash
exit 0
EOF
chmod +x "${repo}/scripts/check_vendor_hashes.sh"

cat > "${repo}/Cargo.lock" <<'EOF'
# stub lockfile
EOF

cat > "${repo}/budget.toml" <<'EOF'
[tier_b]
open = { instructions = 1 }
record_verdict = { instructions = 1 }
settle = { instructions = 1 }
release = { instructions = 1 }
close_meter = { instructions = 1 }
EOF

printf '# Audit Scope\n' > "${repo}/docs/AUDIT_SCOPE.md"
printf '# Pubnet Rent TTL\n' > "${repo}/docs/PUBNET_RENT_TTL.md"
printf 'NETWORK=mainnet\n' > "${repo}/deployments/pubnet.env"
printf 'fake-wasm-bytes' > "${repo}/target/wasm32v1-none/release/pactwright_pact.wasm"

# Stub cargo CLI so tests run offline and deterministically.
cat > "${tmpdir}/bin/cargo" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
if [ "${1:-}" = "metadata" ]; then
  exit 0
fi
if [ "${1:-}" = "test" ]; then
  if [ "${STUB_CARGO_TEST_FAIL:-0}" = "1" ]; then
    echo "test stub::failure ... FAILED" >&2
    exit 101
  fi
  exit 0
fi
exit 0
EOF
chmod +x "${tmpdir}/bin/cargo"

git -C "$repo" init -q
git -C "$repo" config user.email "test@pactwright.local"
git -C "$repo" config user.name "Test Runner"
git -C "$repo" add -A
git -C "$repo" commit -q -m "init fixture"

run_preflight() {
  PATH="${tmpdir}/bin:${PATH}" PREFLIGHT_REPO_ROOT="$repo" "$preflight" "$@"
}

# 1. Happy path with --skip-tests
out="$(PACTWRIGHT_CONFIRM_PUBNET=yes run_preflight --skip-tests)"
assert_contains "skip-tests: summary" "7 passed, 0 failed, 1 skipped" "$out"
passed=$((passed + 1))

# 2. Happy path without --skip-tests (stubbed cargo test passes)
out="$(PACTWRIGHT_CONFIRM_PUBNET=yes run_preflight)"
assert_contains "full: summary" "8 passed, 0 failed, 0 skipped" "$out"
passed=$((passed + 1))

# 3. Invalid CLI argument fails closed with exit 2
set +e
out="$(PACTWRIGHT_CONFIRM_PUBNET=yes run_preflight --unknown-flag 2>&1)"
rc=$?
set -e
assert_eq "bad-arg: exit code" "2" "$rc"
assert_contains "bad-arg: message" "unexpected argument" "$out"
passed=$((passed + 1))

# 4. Invalid WASM_MAX_BYTES fails closed with exit 2
set +e
out="$(PACTWRIGHT_CONFIRM_PUBNET=yes WASM_MAX_BYTES=notanumber run_preflight --skip-tests 2>&1)"
rc=$?
set -e
assert_eq "bad-wasm-max: exit code" "2" "$rc"
assert_contains "bad-wasm-max: message" "WASM_MAX_BYTES must be a positive integer" "$out"
passed=$((passed + 1))

# 5. Missing PACTWRIGHT_CONFIRM_PUBNET=yes fails closed with remediation
set +e
out="$(PACTWRIGHT_CONFIRM_PUBNET=no run_preflight --skip-tests 2>&1)"
rc=$?
set -e
assert_eq "no-confirm: exit code" "1" "$rc"
assert_contains "no-confirm: fail" "[FAIL] Pubnet confirmation" "$out"
assert_contains "no-confirm: remediation" "Remediation:" "$out"
passed=$((passed + 1))

# 6. Dirty git working tree fails closed
touch "${repo}/untracked.txt"
set +e
out="$(PACTWRIGHT_CONFIRM_PUBNET=yes run_preflight --skip-tests 2>&1)"
rc=$?
set -e
rm -f "${repo}/untracked.txt"
assert_eq "dirty-git: exit code" "1" "$rc"
assert_contains "dirty-git: fail" "[FAIL] Clean git status" "$out"
assert_contains "dirty-git: remediation" "Remediation:" "$out"
passed=$((passed + 1))

# 7. Vendor hash failure fails closed
cat > "${repo}/scripts/check_vendor_hashes.sh" <<'EOF'
#!/usr/bin/env bash
exit 1
EOF
git -C "$repo" commit -am "break vendor check" -q
set +e
out="$(PACTWRIGHT_CONFIRM_PUBNET=yes run_preflight --skip-tests 2>&1)"
rc=$?
set -e
cat > "${repo}/scripts/check_vendor_hashes.sh" <<'EOF'
#!/usr/bin/env bash
exit 0
EOF
git -C "$repo" commit -am "restore vendor check" -q
assert_eq "vendor-fail: exit code" "1" "$rc"
assert_contains "vendor-fail: fail" "[FAIL] Vendor WASM hashes" "$out"
passed=$((passed + 1))

# 8. Missing budget.toml entrypoint fails closed
cat > "${repo}/budget.toml" <<'EOF'
[tier_b]
open = { instructions = 1 }
EOF
git -C "$repo" commit -am "incomplete budget" -q
set +e
out="$(PACTWRIGHT_CONFIRM_PUBNET=yes run_preflight --skip-tests 2>&1)"
rc=$?
set -e
cat > "${repo}/budget.toml" <<'EOF'
[tier_b]
open = { instructions = 1 }
record_verdict = { instructions = 1 }
settle = { instructions = 1 }
release = { instructions = 1 }
close_meter = { instructions = 1 }
EOF
git -C "$repo" commit -am "restore budget" -q
assert_eq "budget-fail: exit code" "1" "$rc"
assert_contains "budget-fail: fail" "[FAIL] Budget configuration" "$out"
passed=$((passed + 1))

# 9. Missing docs/AUDIT_SCOPE.md fails closed
git -C "$repo" rm -q docs/AUDIT_SCOPE.md
git -C "$repo" commit -q -m "remove audit scope"
set +e
out="$(PACTWRIGHT_CONFIRM_PUBNET=yes run_preflight --skip-tests 2>&1)"
rc=$?
set -e
printf '# Audit Scope\n' > "${repo}/docs/AUDIT_SCOPE.md"
git -C "$repo" add docs/AUDIT_SCOPE.md
git -C "$repo" commit -q -m "restore audit scope"
assert_eq "audit-scope-fail: exit code" "1" "$rc"
assert_contains "audit-scope-fail: fail" "[FAIL] Audit scope & pubnet docs" "$out"
passed=$((passed + 1))

# 10. Oversized WASM fails closed
set +e
out="$(PACTWRIGHT_CONFIRM_PUBNET=yes WASM_MAX_BYTES=5 run_preflight --skip-tests 2>&1)"
rc=$?
set -e
assert_eq "wasm-size-fail: exit code" "1" "$rc"
assert_contains "wasm-size-fail: fail" "[FAIL] Contract WASM size" "$out"
passed=$((passed + 1))

# 11. Failing cargo test --locked fails closed
set +e
out="$(PACTWRIGHT_CONFIRM_PUBNET=yes STUB_CARGO_TEST_FAIL=1 run_preflight 2>&1)"
rc=$?
set -e
assert_eq "cargo-test-fail: exit code" "1" "$rc"
assert_contains "cargo-test-fail: fail" "[FAIL] cargo test --locked" "$out"
assert_contains "cargo-test-fail: remediation" "Remediation:" "$out"
passed=$((passed + 1))

echo "test-pubnet-preflight: ${passed} passed, 0 failed"
