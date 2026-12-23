"""Unit tests for scripts/rent-estimator.py (ROADMAP C-59, issue #221)."""

from __future__ import annotations

import importlib.util
import json
import subprocess
import sys
import tempfile
import unittest
from decimal import Decimal
from pathlib import Path

SCRIPT = Path(__file__).resolve().with_name("rent-estimator.py")
SPEC = importlib.util.spec_from_file_location("rent_estimator", SCRIPT)
assert SPEC and SPEC.loader
rent_estimator = importlib.util.module_from_spec(SPEC)
sys.modules[SPEC.name] = rent_estimator
SPEC.loader.exec_module(rent_estimator)


class DurationTests(unittest.TestCase):
    def test_valid_durations(self) -> None:
        self.assertEqual(rent_estimator.parse_duration("1h"), 3600)
        self.assertEqual(rent_estimator.parse_duration("24h"), 86400)
        self.assertEqual(rent_estimator.parse_duration("7d"), 604800)
        self.assertEqual(rent_estimator.parse_duration("30d"), 2592000)
        self.assertEqual(rent_estimator.parse_duration(" 2W "), 1209600)
        self.assertEqual(rent_estimator.parse_duration("90m"), 5400)
        self.assertEqual(rent_estimator.parse_duration("30s"), 30)

    def test_invalid_durations_are_rejected(self) -> None:
        for bad in ("", "0h", "-1d", "7", "abc", "1.5h", "h", "1h30m", "7x", "  "):
            with self.subTest(bad=bad):
                with self.assertRaises(rent_estimator.EstimatorError):
                    rent_estimator.parse_duration(bad)


class LedgerTests(unittest.TestCase):
    def test_rounded_up_to_whole_ledgers(self) -> None:
        self.assertEqual(rent_estimator.ledgers_for_seconds(5), 1)
        self.assertEqual(rent_estimator.ledgers_for_seconds(6), 2)
        self.assertEqual(rent_estimator.ledgers_for_seconds(3600), 720)
        self.assertEqual(rent_estimator.ledgers_for_seconds(86400), 17280)
        self.assertEqual(rent_estimator.ledgers_for_seconds(604800), 120960)
        self.assertEqual(rent_estimator.ledgers_for_seconds(2592000), 518400)

    def test_non_positive_inputs_are_rejected(self) -> None:
        for bad in (0, -5, True):
            with self.subTest(seconds=bad):
                with self.assertRaises(rent_estimator.EstimatorError):
                    rent_estimator.ledgers_for_seconds(bad)
        for bad in (0, -1):
            with self.subTest(seconds_per_ledger=bad):
                with self.assertRaises(rent_estimator.EstimatorError):
                    rent_estimator.ledgers_for_seconds(5, bad)


class EstimateTests(unittest.TestCase):
    def test_grace_ledgers_are_added(self) -> None:
        estimate = rent_estimator.estimate_rent(240, 3600)
        self.assertEqual(estimate.base_ledgers, 720)
        self.assertEqual(estimate.grace_ledgers, 17280)
        self.assertEqual(estimate.total_ledgers, 720 + 17280)

    def test_default_projections(self) -> None:
        expected = {
            3600: (720, 18000, 605),
            86400: (17280, 34560, 1162),
            604800: (120960, 138240, 4645),
            2592000: (518400, 535680, 17999),
        }
        for seconds, (base, total, stroops) in expected.items():
            with self.subTest(ttl=seconds):
                estimate = rent_estimator.estimate_rent(240, seconds)
                self.assertEqual(estimate.base_ledgers, base)
                self.assertEqual(estimate.total_ledgers, total)
                self.assertEqual(estimate.rent_stroops, stroops)
                self.assertEqual(estimate.rent_xlm, f"{Decimal(stroops) / Decimal(10_000_000):.7f}")

    def test_custom_bytes_and_rate(self) -> None:
        estimate = rent_estimator.estimate_rent(
            160,
            2592000,
            grace_ledgers=0,
            rate_stroops_per_byte_ledger=Decimal("0.00014"),
        )
        self.assertEqual(estimate.total_ledgers, 518400)
        self.assertEqual(estimate.rent_stroops, 11613)
        self.assertEqual(estimate.rent_xlm, "0.0011613")

    def test_grace_can_be_disabled_but_not_negative(self) -> None:
        estimate = rent_estimator.estimate_rent(100, 5, grace_ledgers=0, rate_stroops_per_byte_ledger="0")
        self.assertEqual(estimate.total_ledgers, 1)
        self.assertEqual(estimate.rent_stroops, 0)
        with self.assertRaises(rent_estimator.EstimatorError):
            rent_estimator.estimate_rent(100, 5, grace_ledgers=-1)

    def test_invalid_entry_bytes_and_rates_fail(self) -> None:
        for bad in (0, -1, True):
            with self.subTest(bytes=bad):
                with self.assertRaises(rent_estimator.EstimatorError):
                    rent_estimator.estimate_rent(bad, 3600)
        with self.assertRaises(rent_estimator.EstimatorError):
            rent_estimator.estimate_rent(240, 3600, rate_stroops_per_byte_ledger="-0.1")
        with self.assertRaises(rent_estimator.EstimatorError):
            rent_estimator.estimate_rent(240, 3600, rate_stroops_per_byte_ledger="NaN")


class CliTests(unittest.TestCase):
    def run_cli(self, *args: str) -> subprocess.CompletedProcess[str]:
        return subprocess.run(
            [sys.executable, str(SCRIPT), *args],
            capture_output=True,
            text=True,
            check=False,
        )

    def test_json_output(self) -> None:
        result = self.run_cli("--durations", "1h", "--bytes", "240", "--json")
        self.assertEqual(result.returncode, 0, result.stderr)
        data = json.loads(result.stdout)
        self.assertEqual(len(data["estimates"]), 1)
        record = data["estimates"][0]
        self.assertEqual(record["base_ledgers"], 720)
        self.assertEqual(record["grace_ledgers"], 17280)
        self.assertEqual(record["total_ledgers"], 18000)
        self.assertEqual(record["rent_stroops"], 605)

    def test_table_output_lists_default_windows(self) -> None:
        result = self.run_cli()
        self.assertEqual(result.returncode, 0, result.stderr)
        for token in ("1h", "24h", "7d", "30d", "160", "240", "rent_stroops"):
            self.assertIn(token, result.stdout)

    def test_negative_and_invalid_inputs_fail_closed(self) -> None:
        for args in (
            ("--durations", "0h"),
            ("--durations", "-1d"),
            ("--durations", "bogus"),
            ("--bytes", "0"),
            ("--bytes", "-240"),
            ("--grace-ledgers", "-1"),
            ("--seconds-per-ledger", "0"),
            ("--rate", "-0.1"),
            ("--durations", "1h,,7d"),
        ):
            with self.subTest(args=args):
                result = self.run_cli(*args)
                self.assertNotEqual(result.returncode, 0)
                self.assertIn("error:", result.stderr)

    def test_missing_argument_value_exits_2(self) -> None:
        result = self.run_cli("--durations")
        self.assertEqual(result.returncode, 2)


if __name__ == "__main__":
    unittest.main()
