#!/usr/bin/env python3
"""Unit tests for scripts/rent-estimator.py."""

from __future__ import annotations

from decimal import Decimal
import importlib.util
import io
import json
from pathlib import Path
import sys
import unittest
from unittest.mock import patch

_SCRIPT_PATH = Path(__file__).resolve().parent / "rent-estimator.py"
_SPEC = importlib.util.spec_from_file_location("rent_estimator", _SCRIPT_PATH)
assert _SPEC is not None and _SPEC.loader is not None
rent_estimator = importlib.util.module_from_spec(_SPEC)
sys.modules[_SPEC.name] = rent_estimator
_SPEC.loader.exec_module(rent_estimator)


class TestRentEstimator(unittest.TestCase):
    def test_parse_duration_seconds_presets(self) -> None:
        self.assertEqual(rent_estimator.parse_duration_seconds("1h"), 3600)
        self.assertEqual(rent_estimator.parse_duration_seconds("24h"), 86400)
        self.assertEqual(rent_estimator.parse_duration_seconds("7d"), 604800)
        self.assertEqual(rent_estimator.parse_duration_seconds("30d"), 2592000)
        self.assertEqual(rent_estimator.parse_duration_seconds("15m"), 900)
        self.assertEqual(rent_estimator.parse_duration_seconds("42s"), 42)
        self.assertEqual(rent_estimator.parse_duration_seconds("10"), 10)

    def test_seconds_to_ledgers_integer_ceiling(self) -> None:
        self.assertEqual(rent_estimator.seconds_to_ledgers(3600), 720)
        self.assertEqual(rent_estimator.seconds_to_ledgers(86400), 17280)
        self.assertEqual(rent_estimator.seconds_to_ledgers(604800), 120960)
        self.assertEqual(rent_estimator.seconds_to_ledgers(2592000), 518400)
        # Non-exact multiple rounds up to the next integer ledger.
        self.assertEqual(rent_estimator.seconds_to_ledgers(1), 1)
        self.assertEqual(rent_estimator.seconds_to_ledgers(6), 2)

    def test_estimate_rent_adds_grace_ledgers(self) -> None:
        # 24h (17,280 ledgers) + 17,280 GRACE = 34,560 ledgers; 240 bytes -> 8,000 stroops (0.0008 XLM).
        est = rent_estimator.estimate_rent(86400, label="24h")
        self.assertEqual(est.ttl_ledgers, 17280)
        self.assertEqual(est.grace_ledgers, 17280)
        self.assertEqual(est.total_ledgers, 34560)
        self.assertEqual(est.rent_stroops, 8000)
        self.assertEqual(est.rent_xlm, "0.0008000")

    def test_estimate_rent_zero_grace_matches_pubnet_doc_baseline(self) -> None:
        est = rent_estimator.estimate_rent(86400, label="24h", grace_ledgers=0)
        self.assertEqual(est.total_ledgers, 17280)
        self.assertEqual(est.rent_stroops, 4000)
        self.assertEqual(est.rent_xlm, "0.0004000")

    def test_estimate_rent_scales_with_entry_bytes(self) -> None:
        est_240 = rent_estimator.estimate_rent(604800, entry_bytes=240, grace_ledgers=17280)
        est_480 = rent_estimator.estimate_rent(604800, entry_bytes=480, grace_ledgers=17280)
        self.assertEqual(est_240.ttl_ledgers, 120960)
        self.assertEqual(est_240.total_ledgers, 138240)
        self.assertEqual(est_480.rent_stroops, est_240.rent_stroops * 2)

    def test_rejects_non_positive_durations(self) -> None:
        for bad in ("0", "0s", "0h", "-1", "-5h", "-7d", "", "   ", "1.5h", "7w", "abc"):
            with self.subTest(bad=bad):
                with self.assertRaises(ValueError):
                    rent_estimator.parse_duration_seconds(bad)

        for bad_sec in (0, -1, -3600, True):
            with self.subTest(bad_sec=bad_sec):
                with self.assertRaises(ValueError):
                    rent_estimator.estimate_rent(bad_sec)

    def test_rejects_invalid_numeric_parameters(self) -> None:
        with self.assertRaises(ValueError):
            rent_estimator.estimate_rent(3600, entry_bytes=0)
        with self.assertRaises(ValueError):
            rent_estimator.estimate_rent(3600, entry_bytes=-10)
        with self.assertRaises(ValueError):
            rent_estimator.estimate_rent(3600, grace_ledgers=-1)
        with self.assertRaises(ValueError):
            rent_estimator.estimate_rent(3600, seconds_per_ledger=0)
        with self.assertRaises(ValueError):
            rent_estimator.estimate_rent(3600, stroops_per_byte_ledger=Decimal("0"))
        with self.assertRaises(ValueError):
            rent_estimator.estimate_rent(3600, stroops_per_byte_ledger=Decimal("NaN"))

    def test_cli_default_presets_json(self) -> None:
        stdout = io.StringIO()
        with patch("sys.stdout", stdout):
            rc = rent_estimator.main(["--json"])
        self.assertEqual(rc, 0)
        payload = json.loads(stdout.getvalue())
        self.assertEqual([item["label"] for item in payload], ["1h", "24h", "7d", "30d"])
        self.assertEqual(payload[2]["ttl_ledgers"], 120960)
        self.assertEqual(payload[2]["grace_ledgers"], 17280)
        self.assertEqual(payload[2]["total_ledgers"], 138240)

    def test_cli_fails_closed_on_invalid_input(self) -> None:
        stderr = io.StringIO()
        with patch("sys.stderr", stderr):
            rc = rent_estimator.main(["--duration", "0h"])
        self.assertEqual(rc, 1)
        self.assertIn("error:", stderr.getvalue())


if __name__ == "__main__":
    unittest.main()
