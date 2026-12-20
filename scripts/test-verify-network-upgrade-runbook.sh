#!/usr/bin/env bash
# Offline unit tests for scripts/verify-network-upgrade-runbook.sh using stubbed tools.
set -euo pipefail
cd "$(dirname "$0")/.."

tmpdir="$(mktemp -d)"
trap 'rm -rf "$tmpdir"' EXIT

mkdir -p "${tmpdir}/bin" "${tmpdir}/repo/scripts"

cat > "${tmpdir}/repo/rust-toolchain.toml" <<'EOF'
[toolchain]
channel = "1.98.1"
targets = ["wasm32v1-none"]
EOF
touch "${tmpdir}/repo/Cargo.lock"

cat > "${tmpdir}/repo/scripts/check_vendor_hashes.sh" <<'EOF'
#!/usr/bin/env bash
echo "vendor/wasm: all hashes match."
EOF
chmod +x "${tmpdir}/repo/scripts/check_vendor_hashes.sh"

cat > "${tmpdir}/bin/rustc" <<'EOF'
#!/usr/bin/env bash
echo "rustc 1.98.1 (test)"
EOF
cat > "${tmpdir}/bin/rustup" <<'EOF'
#!/usr/bin/env bash
echo "wasm32v1-none"
echo "x86_64-unknown-linux-gnu"
EOF
cat > "${tmpdir}/bin/cargo" <<'EOF'
#!/usr/bin/env bash
exit 0
EOF
chmod +x "${tmpdir}/bin/rustc" "${tmpdir}/bin/rustup" "${tmpdir}/bin/cargo"

assert_contains() {
  local label="$1" needle="$2" haystack="$3"
  if [[ "$haystack" != *"$needle"* ]]; then
    echo "FAIL [$label]: expected output to contain '$needle', got:" >&2
    echo "$haystack" >&2
    exit 1
  fi
}

# 1. Happy path
out="$(
  PATH="${tmpdir}/bin:${PATH}" \
  ROOT_DIR="${tmpdir}/repo" \
  scripts/verify-network-upgrade-runbook.sh
)"
assert_contains "ok: checklist header" "Network Upgrade Runbook Checklist" "$out"
assert_contains "ok: all pass" "all automated network-upgrade runbook dry-run checks passed." "$out"

# 2. Missing wasm32v1-none target reports exact install command and fails closed
cat > "${tmpdir}/bin/rustup" <<'EOF'
#!/usr/bin/env bash
echo "x86_64-unknown-linux-gnu"
EOF
chmod +x "${tmpdir}/bin/rustup"

set +e
out="$(
  PATH="${tmpdir}/bin:${PATH}" \
  ROOT_DIR="${tmpdir}/repo" \
  scripts/verify-network-upgrade-runbook.sh 2>&1
)"
rc=$?
set -e
if [ "$rc" -eq 0 ]; then
  echo "FAIL [missing target]: expected non-zero exit" >&2
  exit 1
fi
assert_contains "missing target: install cmd" "rustup target add wasm32v1-none" "$out"

# 3. Unknown CLI arg fails closed
set +e
out="$(scripts/verify-network-upgrade-runbook.sh --bogus 2>&1)"
rc=$?
set -e
if [ "$rc" -eq 0 ]; then
  echo "FAIL [unknown arg]: expected non-zero exit" >&2
  exit 1
fi
assert_contains "unknown arg: error message" "unknown argument: --bogus" "$out"

# 4. Toolchain version mismatch fails closed
cat > "${tmpdir}/bin/rustup" <<'EOF'
#!/usr/bin/env bash
echo "wasm32v1-none"
EOF
cat > "${tmpdir}/bin/rustc" <<'EOF'
#!/usr/bin/env bash
echo "rustc 1.80.0 (stale)"
EOF
chmod +x "${tmpdir}/bin/rustup" "${tmpdir}/bin/rustc"

set +e
out="$(
  PATH="${tmpdir}/bin:${PATH}" \
  ROOT_DIR="${tmpdir}/repo" \
  scripts/verify-network-upgrade-runbook.sh 2>&1
)"
rc=$?
set -e
if [ "$rc" -eq 0 ]; then
  echo "FAIL [toolchain mismatch]: expected non-zero exit" >&2
  exit 1
fi
assert_contains "toolchain mismatch: message" "Rust toolchain mismatch" "$out"

echo "ok: all verify-network-upgrade-runbook tests passed (4 cases)."
