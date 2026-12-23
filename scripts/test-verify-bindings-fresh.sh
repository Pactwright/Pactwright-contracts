#!/usr/bin/env bash
# Offline unit and negative/failure-mode tests for scripts/verify-bindings-fresh.sh.
# Uses a stubbed stellar CLI (and optional stub tsc) in temporary repositories.
set -euo pipefail

repo_root="$(cd "$(dirname "$0")/.." && pwd)"
script="${repo_root}/scripts/verify-bindings-fresh.sh"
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
  mkdir -p "$dir/scripts" "$dir/bin"
  cp "$script" "$dir/scripts/verify-bindings-fresh.sh"
  chmod +x "$dir/scripts/verify-bindings-fresh.sh"
  printf '#!/usr/bin/env bash\necho "stub build"\n' > "$dir/scripts/build.sh"
  chmod +x "$dir/scripts/build.sh"
  printf '#!/usr/bin/env bash\necho "stub bindings"\n' > "$dir/scripts/bindings.sh"
  chmod +x "$dir/scripts/bindings.sh"
  printf '\0asm\1\0\0\0' > "$dir/pact.wasm"
  cat > "$dir/bin/stellar" <<'EOF'
#!/usr/bin/env bash
set -euo pipefail
if [ "${STUB_STELLAR_FAIL:-0}" = "1" ]; then
  echo "bindings generation failed" >&2
  exit 1
fi
out=""
while [ $# -gt 0 ]; do
  case "$1" in
    --output-dir) out="$2"; shift 2 ;;
    *) shift ;;
  esac
done
mkdir -p "$out"
printf '%s\n' "${STUB_BINDING_CONTENT:-export interface Pact { id: string }}" > "$out/index.ts"
EOF
  chmod +x "$dir/bin/stellar"
}

run_verify() {
  local dir="$1"
  shift
  PATH="$dir/bin:$PATH" "$dir/scripts/verify-bindings-fresh.sh" "$@"
}

work="$tmpdir/repo"

# 1. Graceful diagnostic when stellar CLI is not installed.
make_repo "$work"
mkdir -p "$tmpdir/nostellar"
for tool in bash sh dirname mktemp find grep cat diff rm printf; do
  tool_path="$(command -v "$tool" || true)"
  [ -n "$tool_path" ] && ln -sf "$tool_path" "$tmpdir/nostellar/$tool"
done
set +e
out="$(PATH="$tmpdir/nostellar" "$work/scripts/verify-bindings-fresh.sh" --wasm "$work/pact.wasm" 2>&1)"
rc=$?
set -e
assert_eq "missing stellar: exit code" "1" "$rc"
assert_contains "missing stellar: diagnostic" "stellar CLI not found" "$out"
passed=$((passed + 1))

# 2. Fresh bindings match dist/bindings.
make_repo "$work"
mkdir -p "$work/dist/bindings"
printf 'export interface Pact { id: string }\n' > "$work/dist/bindings/index.ts"
out="$(run_verify "$work" --wasm "$work/pact.wasm" --dist "$work/dist/bindings" 2>&1)"
assert_contains "fresh: success message" "bindings fresh" "$out"
passed=$((passed + 1))

# 3. Stale bindings differ from dist/bindings and fail closed.
make_repo "$work"
mkdir -p "$work/dist/bindings"
printf 'export interface Stale { id: string }\n' > "$work/dist/bindings/index.ts"
set +e
out="$(run_verify "$work" --wasm "$work/pact.wasm" --dist "$work/dist/bindings" 2>&1)"
rc=$?
set -e
assert_eq "stale: exit code" "1" "$rc"
assert_contains "stale: diff message" "differ from" "$out"
passed=$((passed + 1))

# 4. No dist: tsc syntax check failure fails closed.
make_repo "$work"
cat > "$work/bin/tsc" <<'EOF'
#!/usr/bin/env bash
echo "syntax error" >&2
exit 1
EOF
chmod +x "$work/bin/tsc"
set +e
out="$(run_verify "$work" --wasm "$work/pact.wasm" --dist "$work/no-dist" 2>&1)"
rc=$?
set -e
assert_eq "tsc fail: exit code" "1" "$rc"
assert_contains "tsc fail: diagnostic" "do not type-check" "$out"
passed=$((passed + 1))

# 5. No dist and no tsc: structural fallback passes for generated bindings.
make_repo "$work"
out="$(run_verify "$work" --wasm "$work/pact.wasm" --dist "$work/no-dist" 2>&1)"
assert_contains "structural: success message" "structural check passed" "$out"
passed=$((passed + 1))

# 6. No dist and no tsc: generated file without export fails closed.
make_repo "$work"
set +e
out="$(STUB_BINDING_CONTENT='interface NoExport { id: string }' run_verify "$work" --wasm "$work/pact.wasm" --dist "$work/no-dist" 2>&1)"
rc=$?
set -e
assert_eq "no export: exit code" "1" "$rc"
assert_contains "no export: diagnostic" "no exports" "$out"
passed=$((passed + 1))

# 7. Bindings generation failure fails closed.
make_repo "$work"
set +e
out="$(STUB_STELLAR_FAIL=1 run_verify "$work" --wasm "$work/pact.wasm" --dist "$work/no-dist" 2>&1)"
rc=$?
set -e
assert_eq "generation fail: exit code" "1" "$rc"
assert_contains "generation fail: diagnostic" "bindings were not generated" "$out"
passed=$((passed + 1))

# 8. Missing prerequisite script fails closed.
make_repo "$work"
rm -f "$work/scripts/bindings.sh"
set +e
out="$(run_verify "$work" --wasm "$work/pact.wasm" 2>&1)"
rc=$?
set -e
assert_eq "missing prereq: exit code" "1" "$rc"
assert_contains "missing prereq: diagnostic" "scripts/bindings.sh not found" "$out"
passed=$((passed + 1))

# 9. Unknown argument is rejected.
make_repo "$work"
set +e
out="$(run_verify "$work" --bogus 2>&1)"
rc=$?
set -e
assert_eq "bad arg: exit code" "2" "$rc"
assert_contains "bad arg: usage" "usage:" "$out"
passed=$((passed + 1))

echo "test-verify-bindings-fresh.sh: ${passed} passed."
