#!/usr/bin/env bash
# Offline unit and negative/failure-mode tests for scripts/pubnet-preflight.sh.
# Each case builds a temporary git repository and stubs cargo, so the real tree is untouched.
set -euo pipefail

repo_root="$(cd "$(dirname "$0")/.." && pwd)"
script="${repo_root}/scripts/pubnet-preflight.sh"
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

make_repo() {
  local dir="$1"
  rm -rf "$dir"
  mkdir -p "$dir/scripts" "$dir/docs" "$dir/deployments" "$dir/bin"
  cp "$script" "$dir/scripts/pubnet-preflight.sh"
  chmod +x "$dir/scripts/pubnet-preflight.sh"
  cat > "$dir/scripts/check_vendor_hashes.sh" <<'EOF'
#!/usr/bin/env bash
echo "vendor/wasm: all hashes match."
EOF
  chmod +x "$dir/scripts/check_vendor_hashes.sh"
  cat > "$dir/budget.toml" <<'EOF'
[tier_b]
open = { instructions = 1 }
record_verdict = { instructions = 1 }
settle = { instructions = 1 }
release = { instructions = 1 }
close_meter = { instructions = 1 }
EOF
  echo "lockfile" > "$dir/Cargo.lock"
  echo "# Audit Perimeter" > "$dir/docs/AUDIT_SCOPE.md"
  mkdir -p "$dir/target/wasm32v1-none/release"
  printf '\0asm\1\0\0\0' > "$dir/target/wasm32v1-none/release/pactwright_pact.wasm"
  printf 'target/\n' > "$dir/.gitignore"
  cat > "$dir/bin/cargo" <<'EOF'
#!/usr/bin/env bash
if [ "${STUB_CARGO_FAIL:-0}" = "1" ]; then
  echo "test failure" >&2
  exit 1
fi
echo "cargo test stub ok"
EOF
  chmod +x "$dir/bin/cargo"
  git -C "$dir" init -q
  git -C "$dir" config user.email test@example.com
  git -C "$dir" config user.name test
  git -C "$dir" add -A
  git -C "$dir" commit -qm "fixture"
}

run_preflight() {
  local dir="$1"
  shift
  PATH="$dir/bin:$PATH" PACTWRIGHT_CONFIRM_PUBNET="${CONFIRM-yes}" \
    "$dir/scripts/pubnet-preflight.sh" "$@"
}

work="$tmpdir/repo"

# 1. Happy path with --skip-tests.
make_repo "$work"
out="$(run_preflight "$work" --skip-tests 2>&1)"
assert_contains "happy: summary" "Result: 7 passed, 0 failed, 1 skipped" "$out"
passed=$((passed + 1))

# 2. Happy path runs cargo test by default.
out="$(run_preflight "$work" 2>&1)"
assert_contains "tests: summary" "Result: 8 passed, 0 failed, 0 skipped" "$out"
assert_contains "tests: cargo stub output" "cargo test stub ok" "$out"
passed=$((passed + 1))

# 3. Missing pubnet confirmation fails closed.
set +e
out="$(CONFIRM="" run_preflight "$work" --skip-tests 2>&1)"
rc=$?
set -e
assert_eq "confirm: exit code" "1" "$rc"
assert_contains "confirm: reason" "PACTWRIGHT_CONFIRM_PUBNET" "$out"
assert_contains "confirm: remediation" "remediation:" "$out"
passed=$((passed + 1))

# 4. Dirty git tree fails closed.
echo "dirty" >> "$work/Cargo.lock"
set +e
out="$(run_preflight "$work" --skip-tests 2>&1)"
rc=$?
set -e
assert_eq "dirty: exit code" "1" "$rc"
assert_contains "dirty: reason" "uncommitted or untracked changes" "$out"
passed=$((passed + 1))

# 5. Missing budget baseline fails closed.
make_repo "$work"
sed -i.bak '/^close_meter/d' "$work/budget.toml"
rm -f "$work/budget.toml.bak"
git -C "$work" add -A
git -C "$work" commit -qm "remove baseline"
set +e
out="$(run_preflight "$work" --skip-tests 2>&1)"
rc=$?
set -e
assert_eq "budget: exit code" "1" "$rc"
assert_contains "budget: missing entrypoint" "close_meter" "$out"
passed=$((passed + 1))

# 6. Failing vendor hash check fails closed.
make_repo "$work"
printf '#!/usr/bin/env bash\nexit 1\n' > "$work/scripts/check_vendor_hashes.sh"
chmod +x "$work/scripts/check_vendor_hashes.sh"
git -C "$work" add -A
git -C "$work" commit -qm "fail vendor"
set +e
out="$(run_preflight "$work" --skip-tests 2>&1)"
rc=$?
set -e
assert_eq "vendor: exit code" "1" "$rc"
assert_contains "vendor: reason" "vendor WASM hashes" "$out"
passed=$((passed + 1))

# 7. Missing audit scope fails closed.
make_repo "$work"
rm -f "$work/docs/AUDIT_SCOPE.md"
git -C "$work" add -A
git -C "$work" commit -qm "drop audit scope"
set +e
out="$(run_preflight "$work" --skip-tests 2>&1)"
rc=$?
set -e
assert_eq "audit: exit code" "1" "$rc"
assert_contains "audit: reason" "audit scope" "$out"
passed=$((passed + 1))

# 8. Missing WASM fails closed with a build hint.
make_repo "$work"
rm -f "$work/target/wasm32v1-none/release/pactwright_pact.wasm"
set +e
out="$(run_preflight "$work" --skip-tests 2>&1)"
rc=$?
set -e
assert_eq "wasm missing: exit code" "1" "$rc"
assert_contains "wasm missing: reason" "not found" "$out"
assert_contains "wasm missing: remediation" "scripts/build.sh" "$out"
passed=$((passed + 1))

# 9. Oversized WASM fails closed.
make_repo "$work"
printf '\0asm\1\0\0\0' > "$work/target/wasm32v1-none/release/pactwright_pact.wasm"
head -c 70000 /dev/zero >> "$work/target/wasm32v1-none/release/pactwright_pact.wasm"
set +e
out="$(run_preflight "$work" --skip-tests 2>&1)"
rc=$?
set -e
assert_eq "wasm size: exit code" "1" "$rc"
assert_contains "wasm size: reason" "over the" "$out"
passed=$((passed + 1))

# 10. Failing tests fail closed.
make_repo "$work"
set +e
out="$(STUB_CARGO_FAIL=1 run_preflight "$work" 2>&1)"
rc=$?
set -e
assert_eq "cargo fail: exit code" "1" "$rc"
assert_contains "cargo fail: reason" "test suite failed" "$out"
passed=$((passed + 1))

# 11. Unknown argument is rejected.
set +e
out="$(run_preflight "$work" --bogus 2>&1)"
rc=$?
set -e
assert_eq "bad arg: exit code" "2" "$rc"
assert_contains "bad arg: usage" "usage:" "$out"
passed=$((passed + 1))

# 12. Invalid size limit is rejected.
set +e
out="$(PACT_WASM_SIZE_LIMIT=abc run_preflight "$work" --skip-tests 2>&1)"
rc=$?
set -e
assert_eq "bad limit: exit code" "2" "$rc"
assert_contains "bad limit: message" "positive integer" "$out"
passed=$((passed + 1))

echo "test-pubnet-preflight.sh: ${passed} passed."
