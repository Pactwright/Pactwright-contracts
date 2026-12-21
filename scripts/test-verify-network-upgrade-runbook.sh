#!/usr/bin/env bash
# Offline unit tests for scripts/verify-network-upgrade-runbook.sh with stubbed tools.
# Covers the passing path, toolchain mismatch, missing wasm target, failed frozen build,
# failed vendor hashes, and missing tools (fail closed).
set -euo pipefail

repo_root="$(cd "$(dirname "$0")/.." && pwd)"
script="$repo_root/scripts/verify-network-upgrade-runbook.sh"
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

make_fixture() {
  local name="$1" rustc_version="$2" target_line="$3" cargo_rc="$4" vendor_rc="$5"
  local root="${tmpdir}/${name}"
  mkdir -p "${root}/scripts" "${root}/bin"
  printf '[toolchain]\nchannel = "1.98.1"\n' > "${root}/rust-toolchain.toml"

  cat > "${root}/scripts/check_vendor_hashes.sh" <<EOF
#!/usr/bin/env bash
exit ${vendor_rc}
EOF
  chmod +x "${root}/scripts/check_vendor_hashes.sh"

  cat > "${root}/bin/rustc" <<EOF
#!/usr/bin/env bash
echo "rustc ${rustc_version} (stub)"
EOF
  cat > "${root}/bin/rustup" <<EOF
#!/usr/bin/env bash
if [ "\${1:-}" = "target" ] && [ "\${2:-}" = "list" ]; then
  echo "${target_line}"
  exit 0
fi
exit 1
EOF
  cat > "${root}/bin/cargo" <<EOF
#!/usr/bin/env bash
exit ${cargo_rc}
EOF
  chmod +x "${root}/bin/rustc" "${root}/bin/rustup" "${root}/bin/cargo"
  printf '%s' "$root"
}

run_script() {
  local root="$1"
  RUNBOOK_ROOT="$root" PATH="${root}/bin:${PATH}" bash "$script" 2>&1
}

# 1. Happy path: all automated checks pass.
root="$(make_fixture pass 1.98.1 wasm32v1-none 0 0)"
set +e
out="$(run_script "$root")"
rc=$?
set -e
assert_eq "pass: exit code" "0" "$rc"
assert_eq "pass: automated PASS" "1" "$(printf '%s\n' "$out" | grep -c 'Automated checks: PASS')"
assert_eq "pass: manual checklist" "1" "$(printf '%s\n' "$out" | grep -c 'Manual checklist')"
passed=$((passed + 1))

# 2. Wrong rustc version fails closed.
root="$(make_fixture badversion 1.97.0 wasm32v1-none 0 0)"
set +e
out="$(run_script "$root")"
rc=$?
set -e
assert_eq "badversion: exit code" "1" "$rc"
assert_eq "badversion: message" "1" "$(printf '%s\n' "$out" | grep -c 'does not match rust-toolchain.toml')"
passed=$((passed + 1))

# 3. Missing wasm32v1-none target reports the exact install command.
root="$(make_fixture notarget 1.98.1 x86_64-unknown-linux-gnu 0 0)"
set +e
out="$(run_script "$root")"
rc=$?
set -e
assert_eq "notarget: exit code" "1" "$rc"
assert_eq "notarget: install command" "1" "$(printf '%s\n' "$out" | grep -c 'rustup target add wasm32v1-none --toolchain 1.98.1')"
passed=$((passed + 1))

# 4. Failed frozen build fails closed.
root="$(make_fixture badcargo 1.98.1 wasm32v1-none 1 0)"
set +e
out="$(run_script "$root")"
rc=$?
set -e
assert_eq "badcargo: exit code" "1" "$rc"
assert_eq "badcargo: message" "1" "$(printf '%s\n' "$out" | grep -c 'cargo check --locked --workspace failed')"
passed=$((passed + 1))

# 5. Failed vendor hash check fails closed.
root="$(make_fixture badvendor 1.98.1 wasm32v1-none 0 1)"
set +e
out="$(run_script "$root")"
rc=$?
set -e
assert_eq "badvendor: exit code" "1" "$rc"
assert_eq "badvendor: message" "1" "$(printf '%s\n' "$out" | grep -c 'vendor WASM hashes do not match')"
passed=$((passed + 1))

# 6. Missing rustc/rustup/cargo fails closed (empty PATH dir).
root="$(make_fixture missingtools 1.98.1 wasm32v1-none 0 0)"
rm -f "${root}/bin/rustc" "${root}/bin/rustup" "${root}/bin/cargo"
set +e
out="$(RUNBOOK_ROOT="$root" PATH="${root}/bin:/usr/bin:/bin" bash "$script" 2>&1)"
rc=$?
set -e
assert_eq "missingtools: exit code" "1" "$rc"
assert_eq "missingtools: rustc message" "1" "$(printf '%s\n' "$out" | grep -c 'rustc not found')"
assert_eq "missingtools: rustup message" "1" "$(printf '%s\n' "$out" | grep -c 'rustup not found')"
passed=$((passed + 1))

echo "test-verify-network-upgrade-runbook.sh: ${passed} passed."
