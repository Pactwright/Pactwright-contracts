#!/usr/bin/env bash
# Verifies every fuzz file and target function named in fuzz/README.md exists in
# contracts/pact/src/test/. Exits non-zero if any documented file or target is missing.

set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
README="${1:-$REPO_ROOT/fuzz/README.md}"
TEST_DIR="${2:-$REPO_ROOT/contracts/pact/src/test}"

if [ ! -f "$README" ]; then
  echo "error: fuzz README not found at $README" >&2
  exit 1
fi

if [ ! -d "$TEST_DIR" ]; then
  echo "error: test directory not found at $TEST_DIR" >&2
  exit 1
fi

# 1. Check every documented fuzz file (fuzz.rs or fuzz_*.rs).
files="$(grep -oE '\b(fuzz|fuzz_[a-zA-Z0-9_]+)\.rs\b' "$README" | sort -u || true)"
if [ -z "$files" ]; then
  echo "error: no fuzz*.rs files documented in $README" >&2
  exit 1
fi

missing=0
for file in $files; do
  if [ ! -f "$TEST_DIR/$file" ]; then
    echo "error: documented fuzz file missing: $TEST_DIR/$file" >&2
    missing=1
  fi
done

# 2. Check every documented fuzz_* target function exists in contracts/pact/src/test/fuzz*.rs.
targets="$(grep -oE '\bfuzz_[a-zA-Z0-9_]+\b' "$README" | sort -u || true)"
if [ -z "$targets" ]; then
  echo "error: no fuzz_* targets documented in $README" >&2
  exit 1
fi

for target in $targets; do
  if ! grep -qE "fn[[:space:]]+${target}\b" "$TEST_DIR"/fuzz*.rs 2>/dev/null; then
    echo "error: documented fuzz target not found in $TEST_DIR/fuzz*.rs: $target" >&2
    missing=1
  fi
done

if [ "$missing" -ne 0 ]; then
  exit 1
fi

file_count="$(printf '%s\n' "$files" | wc -l | tr -d ' ')"
target_count="$(printf '%s\n' "$targets" | wc -l | tr -d ' ')"
echo "OK: verified $file_count fuzz file(s) and $target_count fuzz target(s) in $README"
