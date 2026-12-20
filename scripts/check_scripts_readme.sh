#!/usr/bin/env bash
# Fail if any shell or Python script under scripts/ is absent from scripts/README.md.
set -euo pipefail
export LC_ALL=C

SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)"
REPO_ROOT="$(cd -- "$SCRIPT_DIR/.." && pwd -P)"
README="$SCRIPT_DIR/README.md"

if [ "$#" -ne 0 ]; then
  echo "usage: bash scripts/check_scripts_readme.sh" >&2
  exit 2
fi

if [ ! -d "$SCRIPT_DIR" ]; then
  echo "error: scripts directory is missing: $SCRIPT_DIR" >&2
  exit 1
fi

if [ ! -f "$README" ] || [ ! -r "$README" ]; then
  echo "error: scripts/README.md is missing or unreadable" >&2
  exit 1
fi

file_list="$(mktemp)"
trap 'rm -f "$file_list"' EXIT

if ! { find "$SCRIPT_DIR" -type f \( -name '*.sh' -o -name '*.py' \) -print0 | sort -z; } > "$file_list"; then
  echo "error: could not inventory scripts/" >&2
  exit 1
fi

count=0
failures=0

while IFS= read -r -d '' file; do
  relative_path="${file#"$REPO_ROOT"/}"
  needle='`'"$relative_path"'`'
  count=$((count + 1))

  if ! grep -Fq -- "$needle" "$README"; then
    echo "error: $relative_path is not listed in scripts/README.md" >&2
    failures=$((failures + 1))
  fi
done < "$file_list"

if [ "$count" -eq 0 ]; then
  echo "error: no .sh or .py scripts found under scripts/" >&2
  exit 1
fi

if [ "$failures" -ne 0 ]; then
  echo "FAILED: $failures of $count scripts are missing from the index." >&2
  exit 1
fi

echo "scripts/check_scripts_readme.sh: all $count shell/Python scripts are indexed."
