#!/usr/bin/env bash
# Check that the TypeScript bindings in dist/bindings/ match bindings generated from the
# current pact WASM, so pactwright-kit's contracts-client never ships against a stale
# interface. ROADMAP C-57.
#
# Generates bindings into a temporary directory with the same `stellar contract bindings
# typescript` call as scripts/bindings.sh, then:
#   - when dist/bindings/ exists, diffs it against the fresh output (any difference fails);
#   - when it does not, checks that every generated .ts file is syntactically valid
#     TypeScript (needs `tsc` on PATH).
# Nothing outside the temporary directory and target/ is written, so the tree stays clean.
#
# Usage: scripts/verify-bindings-fresh.sh [--wasm <path>] [--expected <dir>]
#   --wasm <path>     use this WASM instead of building it with scripts/build.sh
#   --expected <dir>  committed/packed bindings to compare against (default: dist/bindings)
#
# Exit codes: 0 fresh, 1 stale or invalid bindings, 2 missing prerequisite or input,
# 64 usage error.
set -euo pipefail
cd "$(dirname "$0")/.."

usage() {
  sed -n '/^# Usage:/,/^#   --expected/s/^# \{0,1\}//p' "$0" >&2
}

wasm=""
expected="dist/bindings"
while [ $# -gt 0 ]; do
  case "$1" in
    --wasm)
      if [ $# -lt 2 ] || [ -z "$2" ]; then echo "error: --wasm needs a path" >&2; usage; exit 64; fi
      wasm="$2"; shift 2 ;;
    --expected)
      if [ $# -lt 2 ] || [ -z "$2" ]; then echo "error: --expected needs a directory" >&2; usage; exit 64; fi
      expected="$2"; shift 2 ;;
    -h|--help) usage; exit 0 ;;
    *) echo "error: unknown argument: $1" >&2; usage; exit 64 ;;
  esac
done

# Prerequisites of scripts/bindings.sh (and scripts/build.sh when no --wasm is given).
missing=0
if ! command -v stellar >/dev/null 2>&1; then
  echo "error: the stellar CLI is not installed or not on PATH." >&2
  echo "       scripts/bindings.sh and this check need it to generate TypeScript bindings." >&2
  echo "       Install stellar-cli (CI pins v28.1.0, see .github/workflows/ci.yml) and retry." >&2
  missing=1
fi
if ! command -v diff >/dev/null 2>&1; then
  echo "error: diff is not installed or not on PATH." >&2
  missing=1
fi
if [ -z "$wasm" ] && ! command -v cargo >/dev/null 2>&1; then
  echo "error: cargo is not on PATH; scripts/build.sh needs it (or pass --wasm <path>)." >&2
  missing=1
fi
[ "$missing" -eq 0 ] || exit 2

if [ -z "$wasm" ]; then
  read -r wasm _hash < <(scripts/build.sh) || { echo "error: scripts/build.sh failed" >&2; exit 2; }
fi
if [ ! -s "$wasm" ]; then
  echo "error: WASM not found or empty: $wasm" >&2
  exit 2
fi

tmpdir="$(mktemp -d)"
trap 'rm -rf "$tmpdir"' EXIT
fresh="$tmpdir/bindings"

if ! stellar contract bindings typescript --wasm "$wasm" --output-dir "$fresh" --overwrite >&2; then
  echo "error: stellar contract bindings typescript failed for $wasm" >&2
  exit 1
fi
if ! find "$fresh" -type f -name '*.ts' -print -quit 2>/dev/null | grep -q .; then
  echo "error: no TypeScript files were generated in $fresh" >&2
  exit 1
fi

if [ -d "$expected" ]; then
  # node_modules/ and build output are local artifacts of the generated package, not part of
  # the interface, so they are left out of the comparison.
  if diff -r -u --exclude=node_modules --exclude=dist "$expected" "$fresh" >"$tmpdir/drift.diff"; then
    echo "OK: $expected matches bindings generated from $wasm"
    exit 0
  fi
  echo "STALE: $expected differs from bindings generated from $wasm" >&2
  echo "       Regenerate with scripts/bindings.sh. First lines of the difference:" >&2
  head -n 40 "$tmpdir/drift.diff" >&2
  exit 1
fi

echo "note: $expected not found; checking TypeScript syntax of the generated bindings instead" >&2
if ! command -v tsc >/dev/null 2>&1; then
  echo "error: tsc (TypeScript) is not on PATH, so the generated bindings cannot be checked." >&2
  echo "       Install it (npm install -g typescript) or run scripts/bindings.sh and retry." >&2
  exit 2
fi
ts_files=()
while IFS= read -r -d '' file; do
  ts_files+=("$file")
done < <(find "$fresh" -type f -name '*.ts' -not -path '*/node_modules/*' -print0)

# Syntax errors (TS1xxx) fail, and so do compiler option or file errors (TS5xxx, TS6xxx),
# which would mean nothing was checked. The generated package imports @stellar/stellar-sdk,
# which is not installed here, so type and module-resolution errors are expected noise.
tsc --noEmit --noResolve --skipLibCheck --target es2022 --module esnext "${ts_files[@]}" \
  >"$tmpdir/tsc.log" 2>&1 || true
if grep -E 'error TS(1[0-9]{3}|5[0-9]{3}|6[0-9]{3}):' "$tmpdir/tsc.log" >"$tmpdir/syntax.log"; then
  echo "INVALID: generated bindings contain TypeScript syntax errors:" >&2
  cat "$tmpdir/syntax.log" >&2
  exit 1
fi
echo "OK: ${#ts_files[@]} generated TypeScript file(s) are syntactically valid"
