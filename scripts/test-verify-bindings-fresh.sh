#!/usr/bin/env bash
# Offline unit tests for scripts/verify-bindings-fresh.sh using a stubbed stellar CLI.
# Verifies fresh bindings, drift (changed, added and removed files), the TypeScript syntax
# check, a missing stellar CLI, a missing WASM, a failing generator, empty output and bad
# arguments. Every failure mode must exit non-zero (fail closed).
set -euo pipefail
cd "$(dirname "$0")/.."

tmpdir="$(mktemp -d)"
trap 'rm -rf "$tmpdir"' EXIT

printf 'fake-pact-wasm-bytes-v1' > "${tmpdir}/pact.wasm"
printf 'fake-pact-wasm-bytes-v2' > "${tmpdir}/pact-v2.wasm"
: > "${tmpdir}/empty.wasm"

# Stub stellar CLI: writes a tiny bindings package whose content depends on the WASM bytes.
# STUB_MODE=fail makes generation fail, =invalid emits broken TypeScript, =empty emits nothing.
mkdir -p "${tmpdir}/bin"
cat > "${tmpdir}/bin/stellar" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
if [ "${1:-}" != "contract" ] || [ "${2:-}" != "bindings" ] || [ "${3:-}" != "typescript" ]; then
  echo "unexpected stellar subcommand: $*" >&2
  exit 1
fi
shift 3
wasm=""
out=""
while [ $# -gt 0 ]; do
  case "$1" in
    --wasm) wasm="$2"; shift 2 ;;
    --output-dir) out="$2"; shift 2 ;;
    *) shift ;;
  esac
done
case "${STUB_MODE:-ok}" in
  fail) echo "error: failed to read wasm" >&2; exit 1 ;;
  empty) mkdir -p "$out"; exit 0 ;;
esac
mkdir -p "$out/src"
printf '{ "name": "pactwright-pact-bindings" }\n' > "$out/package.json"
if [ "${STUB_MODE:-ok}" = "invalid" ]; then
  printf 'export const broken = {\n' > "$out/src/index.ts"
else
  printf 'export const wasmTag: string = "%s";\n' "$(cat "$wasm")" > "$out/src/index.ts"
fi
EOF
chmod +x "${tmpdir}/bin/stellar"

run() {
  # Runs the script under test, capturing combined output and the exit code.
  set +e
  out="$(PATH="${tmpdir}/bin:${PATH}" scripts/verify-bindings-fresh.sh "$@" 2>&1)"
  rc=$?
  set -e
}

passed=0
assert_eq() {
  local label="$1" expected="$2" actual="$3"
  if [ "$expected" != "$actual" ]; then
    echo "FAIL [$label]: expected '$expected', got '$actual'" >&2
    echo "$out" >&2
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

# Reference bindings generated from pact.wasm by the stub.
expected="${tmpdir}/expected"
PATH="${tmpdir}/bin:${PATH}" stellar contract bindings typescript \
  --wasm "${tmpdir}/pact.wasm" --output-dir "$expected" --overwrite

# 1. Fresh: committed bindings match the current WASM.
run --wasm "${tmpdir}/pact.wasm" --expected "$expected"
assert_eq "fresh: exit code" "0" "$rc"
assert_contains "fresh: OK line" "OK: ${expected} matches" "$out"
passed=$((passed + 1))

# 2. Stale: the WASM changed but the bindings did not.
run --wasm "${tmpdir}/pact-v2.wasm" --expected "$expected"
assert_eq "stale wasm: exit code" "1" "$rc"
assert_contains "stale wasm: STALE line" "STALE:" "$out"
assert_contains "stale wasm: shows diff" "fake-pact-wasm-bytes-v2" "$out"
passed=$((passed + 1))

# 3. Stale: a file was added to the committed copy.
cp -R "$expected" "${tmpdir}/extra"
printf 'export {};\n' > "${tmpdir}/extra/src/extra.ts"
run --wasm "${tmpdir}/pact.wasm" --expected "${tmpdir}/extra"
assert_eq "extra file: exit code" "1" "$rc"
assert_contains "extra file: names it" "extra.ts" "$out"
passed=$((passed + 1))

# 4. Stale: a file is missing from the committed copy.
cp -R "$expected" "${tmpdir}/missing"
rm "${tmpdir}/missing/package.json"
run --wasm "${tmpdir}/pact.wasm" --expected "${tmpdir}/missing"
assert_eq "missing file: exit code" "1" "$rc"
assert_contains "missing file: names it" "package.json" "$out"
passed=$((passed + 1))

# 5-6. No committed bindings: valid TypeScript passes, broken TypeScript fails.
if command -v tsc >/dev/null 2>&1; then
  run --wasm "${tmpdir}/pact.wasm" --expected "${tmpdir}/absent"
  assert_eq "syntax ok: exit code" "0" "$rc"
  assert_contains "syntax ok: OK line" "syntactically valid" "$out"
  passed=$((passed + 1))

  STUB_MODE=invalid run --wasm "${tmpdir}/pact.wasm" --expected "${tmpdir}/absent"
  assert_eq "syntax broken: exit code" "1" "$rc"
  assert_contains "syntax broken: INVALID line" "INVALID:" "$out"
  passed=$((passed + 1))
else
  echo "skip: tsc not on PATH, syntax-check cases not run" >&2
fi

# 7. Missing stellar CLI: clear diagnostic, exit 2. PATH holds only the tools the script needs.
mkdir -p "${tmpdir}/nostellar"
for tool in bash dirname cat sed diff cargo; do
  if path="$(command -v "$tool")"; then ln -sf "$path" "${tmpdir}/nostellar/$tool"; fi
done
set +e
out="$(PATH="${tmpdir}/nostellar" "${tmpdir}/nostellar/bash" scripts/verify-bindings-fresh.sh \
  --wasm "${tmpdir}/pact.wasm" --expected "$expected" 2>&1)"
rc=$?
set -e
assert_eq "no stellar: exit code" "2" "$rc"
assert_contains "no stellar: diagnostic" "stellar CLI is not installed" "$out"
passed=$((passed + 1))

# 8. WASM path missing or empty: exit 2.
run --wasm "${tmpdir}/nope.wasm" --expected "$expected"
assert_eq "missing wasm: exit code" "2" "$rc"
assert_contains "missing wasm: diagnostic" "WASM not found" "$out"
run --wasm "${tmpdir}/empty.wasm" --expected "$expected"
assert_eq "empty wasm: exit code" "2" "$rc"
passed=$((passed + 1))

# 9. Generator failure and empty generator output: exit 1.
STUB_MODE=fail run --wasm "${tmpdir}/pact.wasm" --expected "$expected"
assert_eq "generator fails: exit code" "1" "$rc"
assert_contains "generator fails: diagnostic" "bindings typescript failed" "$out"
STUB_MODE=empty run --wasm "${tmpdir}/pact.wasm" --expected "$expected"
assert_eq "empty output: exit code" "1" "$rc"
assert_contains "empty output: diagnostic" "no TypeScript files" "$out"
passed=$((passed + 1))

# 10. Bad arguments: exit 64.
run --bogus
assert_eq "unknown arg: exit code" "64" "$rc"
run --wasm
assert_eq "--wasm without value: exit code" "64" "$rc"
run --expected ""
assert_eq "--expected empty: exit code" "64" "$rc"
passed=$((passed + 1))

echo "verify-bindings-fresh: ${passed} test groups passed"
