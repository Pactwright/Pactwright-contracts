#!/usr/bin/env python3
"""Check that the settle fee stays under a share of a 1 USDC pact.

Reads `settle` fee stroops from budget.toml and converts them to USD at the
fixed XLM price scenarios ($0.10, $0.25, $0.50, $1.00) and at the configured
reference price. Exits non-zero if the reference price exceeds --max-pct
of $1.00 (default 0.5%).

Uses decimal.Decimal only: no binary floating-point rounding.
"""

from __future__ import annotations

import argparse
import sys
import tomllib
from decimal import Decimal, InvalidOperation
from pathlib import Path

STROOPS_PER_XLM = Decimal("10000000")
USDC_PACT_USD = Decimal("1.00")
SCENARIOS = (Decimal("0.10"), Decimal("0.25"), Decimal("0.50"), Decimal("1.00"))
DEFAULT_XLM_USD = Decimal("0.25")
DEFAULT_MAX_PCT = Decimal("0.5")


def parse_positive_decimal(value: str, name: str) -> Decimal:
    """Parse a finite Decimal strictly greater than zero."""
    try:
        number = Decimal(value)
    except (InvalidOperation, ValueError):
        raise ValueError(f"{name} must be a decimal number, got {value!r}") from None
    if not number.is_finite():
        raise ValueError(f"{name} must be finite, got {value!r}")
    if number <= 0:
        raise ValueError(f"{name} must be greater than 0, got {value!r}")
    return number


def load_settle_fee_stroops(budget_path: Path) -> int:
    """Read the settle fee in stroops from budget.toml."""
    try:
        raw = budget_path.read_bytes()
    except OSError as exc:
        raise ValueError(f"cannot read budget file {budget_path}: {exc}") from None
    try:
        data = tomllib.loads(raw.decode("utf-8"))
    except (UnicodeDecodeError, tomllib.TOMLDecodeError) as exc:
        raise ValueError(f"cannot parse budget file {budget_path}: {exc}") from None

    fees = data.get("fees_stroops")
    if not isinstance(fees, dict):
        raise ValueError(f"{budget_path}: missing [fees_stroops] table")
    fee = fees.get("settle")
    if isinstance(fee, bool) or not isinstance(fee, int):
        raise ValueError(f"{budget_path}: [fees_stroops].settle must be an integer number of stroops")
    if fee < 0:
        raise ValueError(f"{budget_path}: [fees_stroops].settle must not be negative")
    return fee


def fee_usd(fee_stroops: int, xlm_usd: Decimal) -> Decimal:
    """Convert a fee in stroops to USD at the given XLM price."""
    return (Decimal(fee_stroops) / STROOPS_PER_XLM) * xlm_usd


def fee_pct_of_one_usd(fee_stroops: int, xlm_usd: Decimal) -> Decimal:
    """Return the fee as a percentage of a $1.00 pact."""
    return (fee_usd(fee_stroops, xlm_usd) / USDC_PACT_USD) * Decimal("100")


def format_usd(amount: Decimal) -> str:
    """Format a USD amount with at least 6 decimals, keeping exact digits."""
    return format(amount, "f")


def run(budget_path: Path, xlm_usd: Decimal, max_pct: Decimal) -> int:
    fee_stroops = load_settle_fee_stroops(budget_path)
    print(f"Settle fee: {fee_stroops} stroops ({Decimal(fee_stroops) / STROOPS_PER_XLM} XLM)")
    print()
    print("| XLM price (USD) | Settle fee (USD) | % of $1.00 pact |")
    print("|---:|---:|---:|")
    for price in SCENARIOS:
        usd = fee_usd(fee_stroops, price)
        pct = fee_pct_of_one_usd(fee_stroops, price)
        print(f"| {price} | {format_usd(usd)} | {format(pct, 'f')}% |")
    if xlm_usd not in SCENARIOS:
        usd = fee_usd(fee_stroops, xlm_usd)
        pct = fee_pct_of_one_usd(fee_stroops, xlm_usd)
        print(f"| {xlm_usd} (reference) | {format_usd(usd)} | {format(pct, 'f')}% |")

    reference_pct = fee_pct_of_one_usd(fee_stroops, xlm_usd)
    print()
    print(
        f"Reference XLM price ${xlm_usd}: settle is {format(reference_pct, 'f')}% "
        f"of a $1.00 pact (limit {max_pct}%)."
    )
    if reference_pct > max_pct:
        print(
            f"FAIL: settle fee exceeds {max_pct}% of a $1.00 pact at ${xlm_usd}/XLM.",
            file=sys.stderr,
        )
        return 1
    print("PASS: settle fee stays within the limit.")
    return 0


def build_parser() -> argparse.ArgumentParser:
    default_budget = Path(__file__).resolve().parent.parent / "budget.toml"
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--budget",
        type=Path,
        default=default_budget,
        help=f"path to budget.toml (default: {default_budget})",
    )
    parser.add_argument(
        "--xlm-usd",
        default=str(DEFAULT_XLM_USD),
        help=f"reference XLM price in USD, > 0 (default: {DEFAULT_XLM_USD})",
    )
    parser.add_argument(
        "--max-pct",
        default=str(DEFAULT_MAX_PCT),
        help=f"maximum settle fee as %% of a $1.00 pact, > 0 (default: {DEFAULT_MAX_PCT})",
    )
    return parser


def main(argv: list[str] | None = None) -> int:
    parser = build_parser()
    args = parser.parse_args(argv)
    try:
        xlm_usd = parse_positive_decimal(args.xlm_usd, "--xlm-usd")
        max_pct = parse_positive_decimal(args.max_pct, "--max-pct")
    except ValueError as exc:
        parser.error(str(exc))
    try:
        return run(args.budget, xlm_usd, max_pct)
    except ValueError as exc:
        print(f"error: {exc}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    raise SystemExit(main())
