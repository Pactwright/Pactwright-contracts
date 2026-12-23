#!/usr/bin/env python3
"""Compare measured contract metrics JSON against budget.toml ceilings.

Emits a Markdown table with baseline (ceiling), measured value, percent delta
and PASS/WARN/FAIL status. Exits non-zero if any ceiling is exceeded, a budget
entrypoint is missing from the measured output, or an input is invalid.

Stdlib only (tomllib). Supports the bench-testnet.py-style report
({"rows": [{"label": ..., ...}]}) and a plain mapping of
{entrypoint: {metric: value}} (optionally nested under "tier_b" or
"entrypoints").
"""

from __future__ import annotations

import argparse
import json
import sys
import tomllib
from pathlib import Path
from typing import Any

DEFAULT_WARN_RATIO = 0.90


class InputError(ValueError):
    """Raised for invalid or incomplete input."""


def load_budget(path: Path, tier: str) -> dict[str, dict[str, int]]:
    try:
        raw = path.read_bytes()
    except OSError as exc:
        raise InputError(f"cannot read budget file {path}: {exc}") from None
    try:
        data = tomllib.loads(raw.decode("utf-8"))
    except (UnicodeDecodeError, tomllib.TOMLDecodeError) as exc:
        raise InputError(f"cannot parse budget file {path}: {exc}") from None

    section = data.get(tier)
    if not isinstance(section, dict) or not section:
        raise InputError(f"{path}: missing or empty [{tier}] table")
    budget: dict[str, dict[str, int]] = {}
    for entry, metrics in section.items():
        if not isinstance(metrics, dict) or not metrics:
            raise InputError(f"{path}: [{tier}].{entry} must be a table of metrics")
        parsed: dict[str, int] = {}
        for metric, value in metrics.items():
            if isinstance(value, bool) or not isinstance(value, int):
                raise InputError(f"{path}: [{tier}].{entry}.{metric} must be an integer")
            if value < 0:
                raise InputError(f"{path}: [{tier}].{entry}.{metric} must not be negative")
            parsed[metric] = value
        budget[entry] = parsed
    return budget


def _as_number(value: Any, where: str) -> int | float:
    if isinstance(value, bool) or not isinstance(value, (int, float)):
        raise InputError(f"{where} must be a number")
    if value != value or value in (float("inf"), float("-inf")):
        raise InputError(f"{where} must be finite")
    if value < 0:
        raise InputError(f"{where} must not be negative")
    return value


def load_measured(path: Path) -> dict[str, dict[str, int | float]]:
    try:
        raw = path.read_bytes()
    except OSError as exc:
        raise InputError(f"cannot read measured file {path}: {exc}") from None
    try:
        data = json.loads(raw.decode("utf-8"))
    except (UnicodeDecodeError, json.JSONDecodeError) as exc:
        raise InputError(f"cannot parse measured file {path}: {exc}") from None

    measured: dict[str, dict[str, int | float]] = {}
    if isinstance(data, dict) and isinstance(data.get("rows"), list):
        for index, row in enumerate(data["rows"]):
            if not isinstance(row, dict):
                raise InputError(f"rows[{index}] must be an object")
            label = row.get("label", row.get("entrypoint"))
            if not isinstance(label, str) or not label:
                raise InputError(f"rows[{index}] needs a string label")
            if label in measured:
                raise InputError(f"duplicate measured entrypoint {label!r}")
            metrics = {k: _as_number(v, f"rows[{index}].{k}") for k, v in row.items() if k not in ("label", "entrypoint", "tx")}
            measured[label] = metrics
        return measured

    if isinstance(data, dict):
        source = data
        for key in ("tier_b", "entrypoints", "measured", "metrics"):
            if isinstance(data.get(key), dict):
                source = data[key]
                break
        for entry, metrics in source.items():
            if not isinstance(metrics, dict):
                raise InputError(f"measured entry {entry!r} must be an object of metrics")
            measured[entry] = {
                metric: _as_number(value, f"{entry}.{metric}")
                for metric, value in metrics.items()
            }
        return measured

    raise InputError("measured JSON must be an object or a {rows: [...]} report")


def status_for(measured: int | float, ceiling: int | float, warn_ratio: float) -> tuple[str, str]:
    """Return (percent delta string, status) for one comparison."""
    if ceiling == 0:
        delta = "n/a" if measured == 0 else "+inf"
        return delta, ("PASS" if measured == 0 else "FAIL")
    pct = (measured - ceiling) / ceiling * 100.0
    if measured > ceiling:
        status = "FAIL"
    elif measured >= ceiling * warn_ratio:
        status = "WARN"
    else:
        status = "PASS"
    return f"{pct:+.1f}%", status


def compare(
    budget: dict[str, dict[str, int]],
    measured: dict[str, dict[str, int | float]],
    warn_ratio: float,
) -> tuple[list[tuple[str, str, int, int | float, str, str]], list[str]]:
    rows: list[tuple[str, str, int, int | float, str, str]] = []
    failures: list[str] = []

    missing_entries = [entry for entry in budget if entry not in measured]
    for entry in missing_entries:
        failures.append(f"missing entrypoint in measured output: {entry}")

    for entry, metrics in budget.items():
        if entry not in measured:
            continue
        for metric, ceiling in metrics.items():
            if metric not in measured[entry]:
                failures.append(f"missing metric {entry}.{metric} in measured output")
                rows.append((entry, metric, ceiling, float("nan"), "n/a", "FAIL"))
                continue
            value = measured[entry][metric]
            delta, status = status_for(value, ceiling, warn_ratio)
            if status == "FAIL":
                failures.append(f"{entry}.{metric} exceeds ceiling: {value} > {ceiling}")
            rows.append((entry, metric, ceiling, value, delta, status))
    return rows, failures


def format_value(value: int | float) -> str:
    if isinstance(value, float):
        if value != value:
            return "missing"
        if value.is_integer():
            return str(int(value))
    return str(value)


def render_markdown(rows: list[tuple[str, str, int, int | float, str, str]]) -> str:
    lines = [
        "| Entrypoint | Metric | Baseline | Measured | % delta | Status |",
        "|---|---|---:|---:|---:|---|",
    ]
    for entry, metric, ceiling, value, delta, status in rows:
        lines.append(
            f"| `{entry}` | `{metric}` | {ceiling} | {format_value(value)} | {delta} | {status} |"
        )
    return "\n".join(lines)


def build_parser() -> argparse.ArgumentParser:
    default_budget = Path(__file__).resolve().parent.parent / "budget.toml"
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("measured", type=Path, help="measured metrics JSON file")
    parser.add_argument(
        "--budget",
        type=Path,
        default=default_budget,
        help=f"path to budget.toml (default: {default_budget})",
    )
    parser.add_argument("--tier", default="tier_b", help="budget.toml tier table (default: tier_b)")
    parser.add_argument(
        "--warn-pct",
        default="90",
        help="WARN when measured reaches this %% of the ceiling (default: 90)",
    )
    return parser


def main(argv: list[str] | None = None) -> int:
    parser = build_parser()
    args = parser.parse_args(argv)
    try:
        warn_pct = float(args.warn_pct)
    except ValueError:
        parser.error("--warn-pct must be a number")
    if not (0 < warn_pct < 100):
        parser.error("--warn-pct must be greater than 0 and less than 100")
    try:
        budget = load_budget(args.budget, args.tier)
        measured = load_measured(args.measured)
    except InputError as exc:
        print(f"error: {exc}", file=sys.stderr)
        return 2

    rows, failures = compare(budget, measured, warn_pct / 100.0)
    print(render_markdown(rows))
    if failures:
        print()
        for failure in failures:
            print(f"FAIL: {failure}", file=sys.stderr)
        return 1

    statuses = {status for *_, status in rows}
    if "WARN" in statuses:
        print("\nWARN: one or more metrics reached the warning threshold.", file=sys.stderr)
    print("\nPASS: all measured metrics are within budget.toml ceilings.")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
