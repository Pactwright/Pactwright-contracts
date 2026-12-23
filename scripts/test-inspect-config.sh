#!/usr/bin/env bash
# Offline tests for scripts/inspect-config.sh (ROADMAP XC-36, issue #211).
# Uses a stubbed stellar CLI for the --check-env paths and a temporary deployments dir.
set -euo pipefail
cd "$(dirname "$0")/.."

tmpdir="$(mktemp -d)"
trap 'rm -rf "$tmpdir"' EXIT

CONTRACT=CDUXJJUNYFILEYHE3LITANJEKCDFERNAABOSG75OWATFVM776BCMFEV6
TOKEN=CBIELTK6YBZJU5UP2WWQEUCYKLPU6AUNZ2BQ4WWFEIE3USCIHMXQDAMA
VERIFIER=4efdaeb6c34ef1babbc844909afe576b288a36a2afe43a8bf6fcff82c9ffe4ff
ADMIN=GD4BTAHYO7JBRTUVIB7DY7OLOTZZSDAE26YLRWPJ7OVQ3KLINK237UOT

mkdir -p "${tmpdir}/deployments" "${tmpdir}/bin"

cat > "${tmpdir}/deployments/testnet.env" <<EOF
NETWORK=testnet
USDC_SAC_ID=${TOKEN}
VERIFIER_PUBLIC_KEY=${VERIFIER}
MAX_PACT_LEDGERS=120960
PACT_CONTRACT_ID=${CONTRACT}
EOF

cat > "${tmpdir}/bin/stellar" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
if [ "${1:-}" != "contract" ] || [ "${2:-}" != "invoke" ]; then
  echo "unexpected stellar command: $*" >&2
  exit 1
fi
if [ -n "${STELLAR_FAIL:-}" ]; then
  echo "rpc error: contract not found" >&2
  exit 1
fi
config_json="${STELLAR_CONFIG_JSON:-}"
if [ -z "$config_json" ]; then
  config_json='{"admin":"GAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAWHF","token":"CBIELTK6YBZJU5UP2WWQEUCYKLPU6AUNZ2BQ4WWFEIE3USCIHMXQDAMA","verifier":"4efdaeb6c34ef1babbc844909afe576b288a36a2afe43a8bf6fcff82c9ffe4ff","max_pact_ledgers":120960}'
fi
printf '%s\n' "$config_json"
EOF
chmod +x "${tmpdir}/bin/stellar"

passed=0
fail() { echo "FAIL [$1]: $2" >&2; exit 1; }
assert_contains() {
  local label="$1" needle="$2" haystack="$3"
  [[ "$haystack" == *"$needle"* ]] || fail "$label" "expected output to contain '$needle', got: $haystack"
}

# 1. Dry run on testnet: prints the read-only command, exits 0.
out="$(DEPLOYMENTS_DIR="${tmpdir}/deployments" bash scripts/inspect-config.sh --network testnet --dry-run 2>&1)"
assert_contains "dry-run command" "stellar contract invoke" "$out"
assert_contains "dry-run get_config" "get_config" "$out"
assert_contains "dry-run send=no" "--send=no" "$out"
assert_contains "dry-run read-only note" "no network call" "$out"
passed=$((passed + 1))

# 2. Dry run with --check-env also validates env keys.
out="$(DEPLOYMENTS_DIR="${tmpdir}/deployments" bash scripts/inspect-config.sh --network testnet --check-env --dry-run 2>&1)"
assert_contains "dry-run check-env" "would compare live config" "$out"
passed=$((passed + 1))

# 3. Missing deployments/<network>.env fails with exit 1.
set +e
out="$(DEPLOYMENTS_DIR="${tmpdir}/empty" bash scripts/inspect-config.sh --network testnet --dry-run 2>&1)"
rc=$?
set -e
[ "$rc" -eq 1 ] || fail "missing env exit" "expected 1, got $rc"
assert_contains "missing env message" "not found" "$out"
passed=$((passed + 1))

# 4. Unknown network fails with exit 2.
set +e
out="$(bash scripts/inspect-config.sh --network devnet --dry-run 2>&1)"
rc=$?
set -e
[ "$rc" -eq 2 ] || fail "bad network exit" "expected 2, got $rc"
assert_contains "bad network message" "testnet or pubnet" "$out"
passed=$((passed + 1))

# 5. Missing --network fails with exit 2.
set +e
out="$(bash scripts/inspect-config.sh --dry-run 2>&1)"
rc=$?
set -e
[ "$rc" -eq 2 ] || fail "missing network exit" "expected 2, got $rc"
assert_contains "missing network usage" "usage:" "$out"
passed=$((passed + 1))

# 6. Unexpected argument fails with exit 2.
set +e
out="$(bash scripts/inspect-config.sh --network testnet --bogus 2>&1)"
rc=$?
set -e
[ "$rc" -eq 2 ] || fail "bogus arg exit" "expected 2, got $rc"
assert_contains "bogus arg message" "unexpected argument" "$out"
passed=$((passed + 1))

# 7. Invalid contract ID in env fails with exit 1.
mkdir -p "${tmpdir}/badid"
cat > "${tmpdir}/badid/testnet.env" <<EOF
NETWORK=testnet
PACT_CONTRACT_ID=not-a-contract
EOF
set +e
out="$(DEPLOYMENTS_DIR="${tmpdir}/badid" bash scripts/inspect-config.sh --network testnet --dry-run 2>&1)"
rc=$?
set -e
[ "$rc" -eq 1 ] || fail "bad id exit" "expected 1, got $rc"
assert_contains "bad id message" "valid contract StrKey" "$out"
passed=$((passed + 1))

# 8. Pubnet with undeployed repo env fails cleanly with exit 1.
set +e
out="$(bash scripts/inspect-config.sh --network pubnet --dry-run 2>&1)"
rc=$?
set -e
[ "$rc" -eq 1 ] || fail "pubnet undeployed exit" "expected 1, got $rc"
assert_contains "pubnet undeployed message" "PACT_CONTRACT_ID" "$out"
passed=$((passed + 1))

# 9. --check-env with missing compare key fails with exit 1.
mkdir -p "${tmpdir}/missingkey"
cat > "${tmpdir}/missingkey/testnet.env" <<EOF
NETWORK=testnet
PACT_CONTRACT_ID=${CONTRACT}
EOF
set +e
out="$(DEPLOYMENTS_DIR="${tmpdir}/missingkey" bash scripts/inspect-config.sh --network testnet --check-env --dry-run 2>&1)"
rc=$?
set -e
[ "$rc" -eq 1 ] || fail "missing key exit" "expected 1, got $rc"
assert_contains "missing key message" "USDC_SAC_ID" "$out"
passed=$((passed + 1))

# 10. Live config matching env passes --check-env and prints the four fields.
out="$(PATH="${tmpdir}/bin:${PATH}" DEPLOYMENTS_DIR="${tmpdir}/deployments" \
  STELLAR_CONFIG_JSON="{\"admin\":\"${ADMIN}\",\"token\":\"${TOKEN}\",\"verifier\":\"${VERIFIER}\",\"max_pact_ledgers\":120960}" \
  bash scripts/inspect-config.sh --network testnet --check-env 2>&1)"
assert_contains "config admin" "admin" "$out"
assert_contains "config token" "$TOKEN" "$out"
assert_contains "config verifier" "$VERIFIER" "$out"
assert_contains "config max ledgers" "120960" "$out"
assert_contains "config match OK" "OK    token matches USDC_SAC_ID" "$out"
passed=$((passed + 1))

# 11. Drifted token fails closed with exit 1.
set +e
out="$(PATH="${tmpdir}/bin:${PATH}" DEPLOYMENTS_DIR="${tmpdir}/deployments" \
  STELLAR_CONFIG_JSON="{\"admin\":\"${ADMIN}\",\"token\":\"CZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZZ\",\"verifier\":\"${VERIFIER}\",\"max_pact_ledgers\":120960}" \
  bash scripts/inspect-config.sh --network testnet --check-env 2>&1)"
rc=$?
set -e
[ "$rc" -eq 1 ] || fail "drift exit" "expected 1, got $rc"
assert_contains "drift message" "DRIFT token" "$out"
passed=$((passed + 1))

# 12. RPC failure exits 1 with the stellar error.
set +e
out="$(PATH="${tmpdir}/bin:${PATH}" DEPLOYMENTS_DIR="${tmpdir}/deployments" STELLAR_FAIL=1 \
  bash scripts/inspect-config.sh --network testnet 2>&1)"
rc=$?
set -e
[ "$rc" -eq 1 ] || fail "rpc failure exit" "expected 1, got $rc"
assert_contains "rpc failure message" "could not call get_config" "$out"
passed=$((passed + 1))

# 13. Missing stellar CLI on a live call fails with exit 1.
set +e
out="$(PATH="/usr/bin:/bin" DEPLOYMENTS_DIR="${tmpdir}/deployments" \
  bash scripts/inspect-config.sh --network testnet 2>&1)"
rc=$?
set -e
[ "$rc" -eq 1 ] || fail "missing stellar exit" "expected 1, got $rc"
assert_contains "missing stellar message" "stellar CLI not found" "$out"
passed=$((passed + 1))

echo "test-inspect-config.sh: ${passed} passed."
