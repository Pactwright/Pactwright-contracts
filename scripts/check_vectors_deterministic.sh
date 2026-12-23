#!/usr/bin/env bash
# Verify scripts/gen_vectors.sh reproduces test-vectors/ byte-for-byte.
# Runs generation twice, compares the two runs with each other and with the
# committed files, prints a unified diff on any drift or missing file, and
# restores the committed files before exiting. Leaves the working tree untouched.
set -euo pipefail

repo_root="$(cd "$(dirname "$0")/.." && pwd)"
vectors_dir="${repo_root}/test-vectors"
gen_script="${repo_root}/scripts/gen_vectors.sh"

tmp="$(mktemp -d)"
backup="${tmp}/committed"
run1="${tmp}/run1"
run2="${tmp}/run2"

restore() {
  # Put the committed vectors back, whatever happened during generation.
  rm -rf "${vectors_dir}"
  mkdir -p "${vectors_dir}"
  cp -a "${backup}/." "${vectors_dir}/"
}

cleanup() {
  if [ -d "${backup}" ]; then
    restore
  fi
  rm -rf "${tmp}"
}
trap cleanup EXIT

mkdir -p "${backup}" "${run1}" "${run2}"
cp -a "${vectors_dir}/." "${backup}/"

if [ ! -f "${vectors_dir}/condition_hash.json" ]; then
  echo "error: test-vectors/condition_hash.json is missing (Kit-produced, not generated here)" >&2
  exit 1
fi

generate() {
  # Start each run from an empty generated set so stale or extra files are visible.
  # condition_hash.json is produced by the Kit, not by scripts/gen_vectors.sh.
  find "${vectors_dir}" -maxdepth 1 -type f -name '*.json' ! -name 'condition_hash.json' -delete
  bash "${gen_script}" >/dev/null
}

generate
cp -a "${vectors_dir}/." "${run1}/"
generate
cp -a "${vectors_dir}/." "${run2}/"

status=0

if ! diff -ru "${run1}" "${run2}" > "${tmp}/determinism.diff"; then
  echo "error: scripts/gen_vectors.sh is not deterministic (run 1 != run 2)" >&2
  cat "${tmp}/determinism.diff" >&2
  status=1
fi

if ! diff -ru "${backup}" "${run1}" > "${tmp}/drift.diff"; then
  echo "error: test-vectors/ is stale or missing files; run scripts/gen_vectors.sh" >&2
  cat "${tmp}/drift.diff" >&2
  status=1
fi

restore
rm -rf "${tmp}"

if [ "${status}" -ne 0 ]; then
  exit 1
fi
echo "test-vectors: deterministic and up to date."
