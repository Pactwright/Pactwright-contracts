#!/usr/bin/env bash
# Build the deterministic boundary seed corpus for the Bolero fuzz targets (#202).
# Re-running the script produces identical bytes, so it is safe in CI or locally.
#
# Usage:
#   bash scripts/seed_fuzz_corpus.sh            # write fuzz/corpus/
#   bash scripts/seed_fuzz_corpus.sh --check    # fail if fuzz/corpus/ differs
#   bash scripts/seed_fuzz_corpus.sh --out DIR  # write seeds to DIR instead
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
MAX_TOTAL_BYTES=4096
MAX_FILE_BYTES=128

usage() {
    echo "usage: $0 [--check] [--out DIR]"
}

mode="write"
out="$ROOT/fuzz/corpus"
while [ "$#" -gt 0 ]; do
    case "$1" in
        --check)
            mode="check"
            shift
            ;;
        --out)
            if [ "$#" -lt 2 ] || [ -z "$2" ]; then
                echo "error: --out needs a directory" >&2
                exit 2
            fi
            out="$2"
            shift 2
            ;;
        -h|--help)
            usage
            exit 0
            ;;
        *)
            echo "error: unknown argument: $1" >&2
            usage >&2
            exit 2
            ;;
    esac
done

tmp="$(mktemp -d "$ROOT/fuzz/.seed-corpus.XXXXXX")"
cleanup() {
    rm -rf "$tmp"
}
trap cleanup EXIT

fail() {
    echo "error: $*" >&2
    exit 1
}

# emit <target> <seed-name> <comma-separated decimal line>
emit() {
    local target="$1" name="$2" line="$3"
    case "$target" in
        fuzz_amounts_always_sum_to_cap|\
        fuzz_verdict_requires_valid_signature|\
        fuzz_deadlines_never_trap|\
        fuzz_metered_amounts_sum_to_cap|\
        fuzz_usage_voucher_binds_pact_key_and_units|\
        fuzz_receipt_leaf|\
        fuzz_event_cardinality|\
        fuzz_storage_bounds)
            ;;
        *)
            echo "error: unknown fuzz target: $target" >&2
            exit 2
            ;;
    esac
    case "$name" in
        ""|*[!a-z0-9_]*)
            echo "error: invalid seed name: $name" >&2
            exit 2
            ;;
    esac
    if ! printf '%s' "$line" | LC_ALL=C grep -Eq '^-?[0-9]+(,-?[0-9]+)*$'; then
        echo "error: seed $target/$name is not comma-separated integers" >&2
        exit 2
    fi
    if [ "${#line}" -gt "$MAX_FILE_BYTES" ]; then
        echo "error: seed $target/$name is too long" >&2
        exit 2
    fi
    mkdir -p "$tmp/$target"
    printf '%s\n' "$line" > "$tmp/$target/$name.txt"
}

# --- fuzz_amounts_always_sum_to_cap: cap_raw,amount_raw,actual_raw,wild_actual,deny,settle
# cap = 1 + cap_raw % FUNDS, amount = 1 + amount_raw % cap. Raw FUNDS-1 gives cap = FUNDS.
emit fuzz_amounts_always_sum_to_cap cap_is_one "0,0,0,0,0,1"
emit fuzz_amounts_always_sum_to_cap full_cap_settle "9999999999,9999999999,9999999999,0,0,1"
emit fuzz_amounts_always_sum_to_cap cap_plus_one_wild "9999999999,0,0,1000000001,0,1"
emit fuzz_amounts_always_sum_to_cap deny_release "9999999999,0,0,1,1,0"
emit fuzz_amounts_always_sum_to_cap partial_settle "9999999999,1000000000,1000000000,1,0,1"
emit fuzz_amounts_always_sum_to_cap silence_release "1000,1000,1000,1,0,0"

# --- fuzz_verdict_requires_valid_signature: sig_fill,field,tweak
emit fuzz_verdict_requires_valid_signature zero_signature "0,0,0"
emit fuzz_verdict_requires_valid_signature all_ones_signature "255,1,31"
emit fuzz_verdict_requires_valid_signature changed_verdict "127,2,0"
emit fuzz_verdict_requires_valid_signature old_ledger "1,3,999"

# --- fuzz_deadlines_never_trap: verdict_raw,settle_raw,jump,raw
emit fuzz_deadlines_never_trap raw_zero_deadlines "0,0,0,1"
emit fuzz_deadlines_never_trap raw_equal_deadlines "1,1,0,1"
emit fuzz_deadlines_never_trap raw_u32_max "4294967295,4294967295,0,1"
emit fuzz_deadlines_never_trap exact_deadlines "120,720,20000,0"
emit fuzz_deadlines_never_trap one_ledger_windows "1,1,0,0"
emit fuzz_deadlines_never_trap max_jump "19999,19999,19999,0"

# --- fuzz_metered_amounts_sum_to_cap: cap_raw,price_raw,units_raw
# cap_raw 0 -> cap 1; cap_raw 9999999 -> cap CAP (10_000_000); price_raw 999 -> 1000.
emit fuzz_metered_amounts_sum_to_cap zero_units "0,0,0"
emit fuzz_metered_amounts_sum_to_cap exact_cap "9999999,999,10000"
emit fuzz_metered_amounts_sum_to_cap one_over_cap "9999999,999,10001"
emit fuzz_metered_amounts_sum_to_cap partial_units "9999999,999,250"

# --- fuzz_usage_voucher_binds_pact_key_and_units: sig_fill,signed_raw,other_raw,byte_idx,key_seed
emit fuzz_usage_voucher_binds_pact_key_and_units zero_units "0,0,1,0,0"
emit fuzz_usage_voucher_binds_pact_key_and_units max_units "255,125,0,63,7"
emit fuzz_usage_voucher_binds_pact_key_and_units decreasing_units "1,126,1,32,8"

# --- fuzz_receipt_leaf: pact_fill,transition_raw,to_seller,to_buyer,envelope_selector,ledger
# transition_raw 0..3 selects paid/settled/released/refunded; envelope_selector 0 means None.
emit fuzz_receipt_leaf paid "1,0,10000000,0,0,500"
emit fuzz_receipt_leaf settled_partial "1,1,7500000,2500000,3,600"
emit fuzz_receipt_leaf released "1,2,0,10000000,4,700"
emit fuzz_receipt_leaf refunded "1,3,0,10000000,0,800"
emit fuzz_receipt_leaf zero_amounts "0,0,0,0,0,0"
emit fuzz_receipt_leaf max_ledger "0,3,0,0,0,4294967295"

# --- fuzz_event_cardinality: path,nonce,cap_raw,choice
emit fuzz_event_cardinality open_deny_release "0,1,0,0"
emit fuzz_event_cardinality open_allow_settle "1,1,0,1"
emit fuzz_event_cardinality metered_close "2,1,0,0"
emit fuzz_event_cardinality read_only_and_ttl "3,1,0,0"
emit fuzz_event_cardinality rejected_calls "4,1,0,0"
emit fuzz_event_cardinality verifier_rotation "5,1,0,0"
emit fuzz_event_cardinality silence_refund "7,1,0,0"

# --- fuzz_storage_bounds: n_pacts,seed
emit fuzz_storage_bounds one_pact "1,0"
emit fuzz_storage_bounds middle_count "25,1"
emit fuzz_storage_bounds fifty_pacts "50,2"

# Validate every generated file before it can replace the corpus.
total_bytes=0
while IFS= read -r -d '' file; do
    size="$(wc -c < "$file" | tr -d ' ')"
    if [ "$size" -le 0 ] || [ "$size" -gt "$MAX_FILE_BYTES" ]; then
        fail "seed file out of size bounds: $file ($size bytes)"
    fi
    if [ -n "$(LC_ALL=C tr -d ' -~\n' < "$file")" ]; then
        fail "seed file is not plain ASCII text: $file"
    fi
    first_two="$(head -c 2 "$file")"
    if [ "$first_two" = "#!" ]; then
        fail "seed file has a script header: $file"
    fi
    total_bytes=$((total_bytes + size))
done < <(find "$tmp" -type f -print0 | sort -z)

if [ "$total_bytes" -ge "$MAX_TOTAL_BYTES" ]; then
    fail "seed corpus is $total_bytes bytes, must be under $MAX_TOTAL_BYTES"
fi

if [ "$mode" = "check" ]; then
    if [ ! -d "$out" ]; then
        fail "corpus directory does not exist: $out (run $0)"
    fi
    if ! diff -r "$tmp" "$out" >/dev/null 2>&1; then
        fail "seed corpus differs from $out (run $0 to regenerate)"
    fi
    echo "fuzz seed corpus is up to date ($total_bytes bytes, $(find "$tmp" -type f | wc -l | tr -d ' ') seeds)"
    exit 0
fi

if [ -e "$out" ] && [ ! -d "$out" ]; then
    fail "output path is not a directory: $out"
fi
mkdir -p "$(dirname "$out")"
rm -rf "$out"
mv "$tmp" "$out"
trap - EXIT
echo "seeded $out ($total_bytes bytes, $(find "$out" -type f | wc -l | tr -d ' ') seeds)"
