#!/usr/bin/env python3
"""Estimate Soroban persistent-storage rent for pact entries.

ROADMAP C-59 (issue #221). Companion to docs/PUBNET_RENT_TTL.md.

Soroban ledgers close about every 5 seconds. The contract keeps an open pact entry
alive for `settle_deadline + GRACE_LEDGERS`, so every estimate adds the GRACE window
(default 17,280 ledgers, one day) to the requested TTL. Rent is approximated with the
Protocol 22 pubnet schedule documented in docs/PUBNET_RENT_TTL.md: roughly 0.00014
stroops per byte per ledger (~160 B for 30 days is ~0.0012 XLM; ~240 B for 7 days is
~0.0004 XLM). All arithmetic uses decimal.Decimal and integer ledger counts.
"""

from __future__ import annotations

import argparse
import json
import sys
from dataclasses import asdict, dataclass
from decimal import Decimal, ROUND_CEILING, InvalidOperation

SECONDS_PER_LEDGER = 5
LEDGERS_PER_DAY = 17_280
GRACE_LEDGERS = LEDGERS_PER_DAY
STROOPS_PER_XLM = Decimal("10000000")
DEFAULT_RATE = Decimal("0.00014")  # stroops per byte per ledger
DEFAULT_DURATIONS = ("1h", "24h", "7d", "30d")
DEFAULT_BYTES = ("160", "240")

_DURATION_UNITS = {
    "s": 1,
    "m": 60,
    "h": 60 * 60,
    "d": 24 * 60 * 60,
    "w": 7 * 24 * 60 * 60,
}


class EstimatorError(ValueError):
    """Raised when an input is invalid; the CLI maps this to a non-zero exit."""


@dataclass(frozen=True)
class RentEstimate:
    entry_bytes: int
    ttl_seconds: int
    base_ledgers: int
    grace_ledgers: int
    total_ledgers: int
    rent_stroops: int
    rent_xlm: str
    rate_stroops_per_byte_ledger: str
    seconds_per_ledger: int


def parse_duration(text: str) -> int:
    """Parse a positive duration such as '1h', '24h', '7d' or '30d' into seconds."""
    if not isinstance(text, str):
        raise EstimatorError("duration must be a string such as 1h, 24h, 7d or 30d")
    value = text.strip().lower()
    if len(value) < 2 or not value[:-1].isdigit():
        raise EstimatorError(
            f"invalid duration '{text}': use a positive integer and a unit (s, m, h, d, w)"
        )
    amount = int(value[:-1])
    unit = value[-1]
    if unit not in _DURATION_UNITS:
        raise EstimatorError(
            f"invalid duration unit in '{text}': use one of s, m, h, d, w"
        )
    if amount <= 0:
        raise EstimatorError(f"invalid duration '{text}': duration must be positive")
    return amount * _DURATION_UNITS[unit]


def ledgers_for_seconds(seconds: int, seconds_per_ledger: int = SECONDS_PER_LEDGER) -> int:
    """Return the ceiling ledger count for a positive number of seconds."""
    if isinstance(seconds, bool) or not isinstance(seconds, int) or seconds <= 0:
        raise EstimatorError(f"duration must be a positive integer number of seconds, got {seconds!r}")
    if (
        isinstance(seconds_per_ledger, bool)
        or not isinstance(seconds_per_ledger, int)
        or seconds_per_ledger <= 0
    ):
        raise EstimatorError(
            f"seconds per ledger must be a positive integer, got {seconds_per_ledger!r}"
        )
    return (seconds + seconds_per_ledger - 1) // seconds_per_ledger


def _as_decimal(value: object, label: str) -> Decimal:
    try:
        result = Decimal(str(value))
    except (InvalidOperation, ValueError) as exc:
        raise EstimatorError(f"{label} must be a decimal number, got {value!r}") from exc
    if not result.is_finite():
        raise EstimatorError(f"{label} must be finite, got {value!r}")
    return result


def estimate_rent(
    entry_bytes: int,
    ttl_seconds: int,
    *,
    grace_ledgers: int = GRACE_LEDGERS,
    seconds_per_ledger: int = SECONDS_PER_LEDGER,
    rate_stroops_per_byte_ledger: Decimal | str = DEFAULT_RATE,
) -> RentEstimate:
    """Estimate rent for one entry of `entry_bytes` over `ttl_seconds` plus GRACE."""
    if isinstance(entry_bytes, bool) or not isinstance(entry_bytes, int) or entry_bytes <= 0:
        raise EstimatorError(f"entry bytes must be a positive integer, got {entry_bytes!r}")
    if (
        isinstance(grace_ledgers, bool)
        or not isinstance(grace_ledgers, int)
        or grace_ledgers < 0
    ):
        raise EstimatorError(f"grace ledgers must be a non-negative integer, got {grace_ledgers!r}")
    base_ledgers = ledgers_for_seconds(ttl_seconds, seconds_per_ledger)
    rate = _as_decimal(rate_stroops_per_byte_ledger, "rent rate")
    if rate < 0:
        raise EstimatorError(f"rent rate must be non-negative, got {rate}")

    total_ledgers = base_ledgers + grace_ledgers
    raw_stroops = Decimal(entry_bytes) * Decimal(total_ledgers) * rate
    rent_stroops = int(raw_stroops.to_integral_value(rounding=ROUND_CEILING))
    rent_xlm = (Decimal(rent_stroops) / STROOPS_PER_XLM).quantize(Decimal("0.0000001"))
    return RentEstimate(
        entry_bytes=entry_bytes,
        ttl_seconds=ttl_seconds,
        base_ledgers=base_ledgers,
        grace_ledgers=grace_ledgers,
        total_ledgers=total_ledgers,
        rent_stroops=rent_stroops,
        rent_xlm=f"{rent_xlm:.7f}",
        rate_stroops_per_byte_ledger=f"{rate.normalize():f}",
        seconds_per_ledger=seconds_per_ledger,
    )


def _parse_positive_int(text: str, label: str) -> int:
    if not text.strip().isdigit():
        raise EstimatorError(f"{label} must be a positive integer, got {text!r}")
    value = int(text)
    if value <= 0:
        raise EstimatorError(f"{label} must be positive, got {text!r}")
    return value


def _parse_csv(text: str) -> list[str]:
    items = [item.strip() for item in text.split(",")]
    if not items or any(item == "" for item in items):
        raise EstimatorError(f"expected a comma-separated list, got {text!r}")
    return items


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        description="Estimate Soroban ledger rent for pact persistent entries (TTL + GRACE).",
    )
    parser.add_argument(
        "--durations",
        default=",".join(DEFAULT_DURATIONS),
        help="comma-separated positive durations with unit s, m, h, d or w (default: 1h,24h,7d,30d)",
    )
    parser.add_argument(
        "--bytes",
        default=",".join(DEFAULT_BYTES),
        help="comma-separated entry byte sizes (default: 160,240)",
    )
    parser.add_argument(
        "--grace-ledgers",
        default=str(GRACE_LEDGERS),
        help=f"GRACE ledgers added to every TTL (default: {GRACE_LEDGERS})",
    )
    parser.add_argument(
        "--seconds-per-ledger",
        default=str(SECONDS_PER_LEDGER),
        help=f"average seconds per ledger (default: {SECONDS_PER_LEDGER})",
    )
    parser.add_argument(
        "--rate",
        default=str(DEFAULT_RATE),
        help=(
            "rent rate in stroops per byte per ledger "
            f"(default: {DEFAULT_RATE})"
        ),
    )
    parser.add_argument(
        "--json",
        action="store_true",
        help="print JSON instead of a table",
    )
    return parser


def main(argv: list[str] | None = None) -> int:
    parser = build_parser()
    args = parser.parse_args(argv)
    try:
        durations = [(text, parse_duration(text)) for text in _parse_csv(args.durations)]
        byte_sizes = [_parse_positive_int(text, "entry bytes") for text in _parse_csv(args.bytes)]
        grace = int(args.grace_ledgers)
        if grace < 0:
            raise EstimatorError(f"grace ledgers must be non-negative, got {grace}")
        seconds_per_ledger = _parse_positive_int(args.seconds_per_ledger, "seconds per ledger")
        rate = _as_decimal(args.rate, "rent rate")
        if rate < 0:
            raise EstimatorError(f"rent rate must be non-negative, got {rate}")
        estimates = [
            estimate_rent(
                entry_bytes,
                ttl_seconds,
                grace_ledgers=grace,
                seconds_per_ledger=seconds_per_ledger,
                rate_stroops_per_byte_ledger=rate,
            )
            for entry_bytes in byte_sizes
            for _text, ttl_seconds in durations
        ]
    except (EstimatorError, ValueError) as exc:
        print(f"error: {exc}", file=sys.stderr)
        return 2

    if args.json:
        records = []
        for estimate in estimates:
            record = asdict(estimate)
            records.append(record)
        print(json.dumps({"estimates": records}, indent=2, sort_keys=True))
        return 0

    print(
        f"{'duration':<10} {'bytes':>6} {'base_ledgers':>13} {'grace':>7} "
        f"{'total_ledgers':>14} {'rent_stroops':>13} {'rent_xlm':>11}"
    )
    labels = {seconds: text for text, seconds in durations}
    for estimate in estimates:
        label = labels[estimate.ttl_seconds]
        print(
            f"{label:<10} {estimate.entry_bytes:>6} {estimate.base_ledgers:>13} "
            f"{estimate.grace_ledgers:>7} {estimate.total_ledgers:>14} "
            f"{estimate.rent_stroops:>13} {estimate.rent_xlm:>11}"
        )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
