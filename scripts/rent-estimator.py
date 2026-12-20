#!/usr/bin/env python3
"""Soroban persistent-storage rent and TTL ledger estimator for Pactwright.

Calculates ledger counts (~5s/ledger) and estimated rent in stroops and XLM
across configurable entry byte sizes, TTL durations, and GRACE windows.
Uses decimal.Decimal and integer ledger arithmetic with zero external dependencies.
"""

from __future__ import annotations

import argparse
from dataclasses import asdict, dataclass
from decimal import Decimal, InvalidOperation, ROUND_CEILING
import json
import re
import sys
from typing import Sequence

SECONDS_PER_LEDGER = 5
DEFAULT_GRACE_LEDGERS = 17280  # ~1 day at 5s/ledger (ADR-009, docs/PUBNET_RENT_TTL.md)
DEFAULT_PERSISTENT_ENTRY_BYTES = 240  # PactState entry size (docs/PUBNET_RENT_TTL.md)
DEFAULT_INSTANCE_ENTRY_BYTES = 160  # Config entry size (docs/PUBNET_RENT_TTL.md)
STROOPS_PER_XLM = Decimal("10000000")

# Calibrated to docs/PUBNET_RENT_TTL.md: ~240 bytes for 1 day (17,280 ledgers) ~ 0.0004 XLM (4,000 stroops).
DEFAULT_STROOPS_PER_BYTE_LEDGER = Decimal("4000") / (
    Decimal(DEFAULT_PERSISTENT_ENTRY_BYTES) * Decimal(DEFAULT_GRACE_LEDGERS)
)

DEFAULT_PRESET_DURATIONS = ("1h", "24h", "7d", "30d")

_DURATION_RE = re.compile(r"^\s*([+-]?\d+)\s*([smhdSMHD]?)\s*$")
_UNIT_SECONDS = {
    "": 1,
    "s": 1,
    "m": 60,
    "h": 3600,
    "d": 86400,
}


@dataclass(frozen=True)
class RentEstimate:
    """Immutable rent projection for a single duration and entry size."""

    label: str
    duration_seconds: int
    entry_bytes: int
    ttl_ledgers: int
    grace_ledgers: int
    total_ledgers: int
    rent_stroops: int
    rent_xlm: str


def parse_duration_seconds(value: str) -> int:
    """Parse a positive duration string (e.g. '1h', '24h', '7d', '30d', '3600s') into integer seconds."""
    if not isinstance(value, str):
        raise ValueError(f"duration must be a string, got {type(value).__name__}")
    match = _DURATION_RE.match(value)
    if not match:
        raise ValueError(f"invalid duration format: {value!r}")
    amount = int(match.group(1))
    unit = match.group(2).lower()
    if amount <= 0:
        raise ValueError(f"duration must be positive, got {value!r}")
    return amount * _UNIT_SECONDS[unit]


def seconds_to_ledgers(seconds: int, seconds_per_ledger: int = SECONDS_PER_LEDGER) -> int:
    """Convert a positive duration in seconds to integer ledgers using ceiling division."""
    if not isinstance(seconds, int) or isinstance(seconds, bool) or seconds <= 0:
        raise ValueError(f"duration seconds must be a positive integer, got {seconds!r}")
    if (
        not isinstance(seconds_per_ledger, int)
        or isinstance(seconds_per_ledger, bool)
        or seconds_per_ledger <= 0
    ):
        raise ValueError(
            f"seconds_per_ledger must be a positive integer, got {seconds_per_ledger!r}"
        )
    return (seconds + seconds_per_ledger - 1) // seconds_per_ledger


def parse_positive_decimal(value: str, name: str = "value") -> Decimal:
    """Parse a finite, strictly positive Decimal from a string."""
    try:
        dec = Decimal(value)
    except (InvalidOperation, TypeError) as exc:
        raise ValueError(f"invalid decimal for {name}: {value!r}") from exc
    if not dec.is_finite() or dec <= 0:
        raise ValueError(f"{name} must be a finite positive decimal, got {value!r}")
    return dec


def estimate_rent(
    duration_seconds: int,
    *,
    label: str | None = None,
    entry_bytes: int = DEFAULT_PERSISTENT_ENTRY_BYTES,
    grace_ledgers: int = DEFAULT_GRACE_LEDGERS,
    seconds_per_ledger: int = SECONDS_PER_LEDGER,
    stroops_per_byte_ledger: Decimal = DEFAULT_STROOPS_PER_BYTE_LEDGER,
) -> RentEstimate:
    """Estimate TTL + GRACE ledger counts and storage rent in stroops and XLM."""
    if not isinstance(entry_bytes, int) or isinstance(entry_bytes, bool) or entry_bytes <= 0:
        raise ValueError(f"entry_bytes must be a positive integer, got {entry_bytes!r}")
    if not isinstance(grace_ledgers, int) or isinstance(grace_ledgers, bool) or grace_ledgers < 0:
        raise ValueError(f"grace_ledgers must be a non-negative integer, got {grace_ledgers!r}")
    if (
        not isinstance(stroops_per_byte_ledger, Decimal)
        or not stroops_per_byte_ledger.is_finite()
        or stroops_per_byte_ledger <= 0
    ):
        raise ValueError(
            f"stroops_per_byte_ledger must be a finite positive Decimal, got {stroops_per_byte_ledger!r}"
        )

    ttl_ledgers = seconds_to_ledgers(duration_seconds, seconds_per_ledger=seconds_per_ledger)
    total_ledgers = ttl_ledgers + grace_ledgers

    exact_stroops = Decimal(entry_bytes) * Decimal(total_ledgers) * stroops_per_byte_ledger
    rent_stroops = int(exact_stroops.to_integral_value(rounding=ROUND_CEILING))
    rent_xlm = (Decimal(rent_stroops) / STROOPS_PER_XLM).quantize(Decimal("0.0000001"))

    return RentEstimate(
        label=label if label is not None else f"{duration_seconds}s",
        duration_seconds=duration_seconds,
        entry_bytes=entry_bytes,
        ttl_ledgers=ttl_ledgers,
        grace_ledgers=grace_ledgers,
        total_ledgers=total_ledgers,
        rent_stroops=rent_stroops,
        rent_xlm=format(rent_xlm, "f"),
    )


def build_arg_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        description="Estimate Soroban ledger counts and persistent-storage rent for TTL + GRACE windows."
    )
    parser.add_argument(
        "--duration",
        action="append",
        dest="durations",
        help="Duration to estimate (e.g. 1h, 24h, 7d, 30d, 3600s). Can be passed multiple times. "
        "Defaults to 1h, 24h, 7d, 30d.",
    )
    parser.add_argument(
        "--entry-bytes",
        type=int,
        default=DEFAULT_PERSISTENT_ENTRY_BYTES,
        help=f"Ledger entry size in bytes (default: {DEFAULT_PERSISTENT_ENTRY_BYTES}).",
    )
    parser.add_argument(
        "--grace-ledgers",
        type=int,
        default=DEFAULT_GRACE_LEDGERS,
        help=f"GRACE ledger buffer added to TTL (default: {DEFAULT_GRACE_LEDGERS}).",
    )
    parser.add_argument(
        "--seconds-per-ledger",
        type=int,
        default=SECONDS_PER_LEDGER,
        help=f"Average ledger close time in seconds (default: {SECONDS_PER_LEDGER}).",
    )
    parser.add_argument(
        "--stroops-per-byte-ledger",
        type=str,
        default=None,
        help="Override rent rate in stroops per byte per ledger (decimal string).",
    )
    parser.add_argument(
        "--json",
        action="store_true",
        help="Output JSON instead of a human-readable table.",
    )
    return parser


def format_table(estimates: Sequence[RentEstimate]) -> str:
    headers = (
        "Duration",
        "Bytes",
        "TTL Ledgers",
        "GRACE",
        "Total Ledgers",
        "Rent (stroops)",
        "Rent (XLM)",
    )
    rows = [
        (
            e.label,
            str(e.entry_bytes),
            str(e.ttl_ledgers),
            str(e.grace_ledgers),
            str(e.total_ledgers),
            str(e.rent_stroops),
            e.rent_xlm,
        )
        for e in estimates
    ]
    widths = [
        max(len(headers[i]), *(len(row[i]) for row in rows)) for i in range(len(headers))
    ]
    lines = [
        "  ".join(headers[i].ljust(widths[i]) for i in range(len(headers))),
        "  ".join("-" * widths[i] for i in range(len(headers))),
    ]
    for row in rows:
        lines.append("  ".join(row[i].ljust(widths[i]) for i in range(len(headers))))
    return "\n".join(lines)


def main(argv: Sequence[str] | None = None) -> int:
    parser = build_arg_parser()
    args = parser.parse_args(argv)

    raw_durations = args.durations if args.durations else list(DEFAULT_PRESET_DURATIONS)
    try:
        rate = (
            parse_positive_decimal(args.stroops_per_byte_ledger, "stroops_per_byte_ledger")
            if args.stroops_per_byte_ledger is not None
            else DEFAULT_STROOPS_PER_BYTE_LEDGER
        )
        estimates = []
        for raw in raw_durations:
            seconds = parse_duration_seconds(raw)
            estimates.append(
                estimate_rent(
                    seconds,
                    label=raw.strip(),
                    entry_bytes=args.entry_bytes,
                    grace_ledgers=args.grace_ledgers,
                    seconds_per_ledger=args.seconds_per_ledger,
                    stroops_per_byte_ledger=rate,
                )
            )
    except ValueError as exc:
        print(f"error: {exc}", file=sys.stderr)
        return 1

    if args.json:
        print(json.dumps([asdict(e) for e in estimates], indent=2))
    else:
        print(format_table(estimates))
    return 0


if __name__ == "__main__":
    sys.exit(main())
