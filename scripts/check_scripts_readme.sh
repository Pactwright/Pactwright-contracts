#!/usr/bin/env bash
# Verify every .sh and .py script in scripts/ is listed in scripts/README.md (issue #224).
# Optional overrides for tests: SCRIPTS_DIR, SCRIPTS_README.
set -euo pipefail

scripts_dir="${SCRIPTS_DIR:-$(cd "$(dirname "$0")" && pwd)}"
readme="${SCRIPTS_README:-${scripts_dir}/README.md}"

if [ ! -f "$readme" ]; then
  echo "error: $readme not found" >&2
  exit 1
fi

shopt -s nullglob
found=0
missing=0
for path in "$scripts_dir"/*.sh "$scripts_dir"/*.py; do
  name="$(basename "$path")"
  found=$((found + 1))
  escaped="${name//./\\.}"
  if ! grep -Eq "(^|[^A-Za-z0-9_.-])${escaped}([^A-Za-z0-9_.-]|$)" "$readme"; then
    echo "error: scripts/${name} is not listed in scripts/README.md" >&2
    missing=$((missing + 1))
  fi
done

if [ "$found" -eq 0 ]; then
  echo "error: no .sh or .py scripts found in $scripts_dir" >&2
  exit 1
fi

if [ "$missing" -gt 0 ]; then
  echo "scripts/README.md: ${missing} script(s) missing from the index" >&2
  exit 1
fi

echo "scripts/README.md: all ${found} scripts listed."
