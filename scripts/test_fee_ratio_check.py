"""Unit tests for scripts/fee-ratio-check.py (issue #209)."""

from __future__ import annotations

import importlib.util
import subprocess
import sys
import tempfile
import unittest
from decimal import Decimal
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SCRIPT = ROOT / "scripts" / "fee-ratio-check.py"


def load_module():
    spec = importlib.util.spec_from_file_location("fee_ratio_check", SCRIPT)
    module = importlib.util.module_from_spec(spec)
    assert spec.loader is not None
    spec.loader.exec_module(module)
    return module


fee_ratio_check = load_module()


class FeeRatioMathTests(unittest.TestCase):
    def test_scenarios_are_exact_decimals(self):
        # 12,059 stroops = 0.0012059 XLM. At $0.10 the USD cost is 0.00012059.
        self.assertEqual(
            fee_ratio_check.fee_usd(12059, Decimal("0.10")),
            Decimal("0.00012059"),
        )
        self.assertEqual(
            fee_ratio_check.fee_usd(12059, Decimal("1.00")),
            Decimal("0.0012059"),
        )
        self.assertEqual(
            fee_ratio_check.fee_pct_of_one_usd(12059, Decimal("0.10")),
            Decimal("0.012059"),
        )

    def test_parse_positive_decimal_rejects_invalid(self):
        for bad in ["0", "-0.1", "-1", "abc", "NaN", "Infinity", "-Infinity", ""]:
            with self.subTest(bad=bad):
                with self.assertRaises(ValueError):
                    fee_ratio_check.parse_positive_decimal(bad, "--xlm-usd")


class FeeRatioCLITests(unittest.TestCase):
    def run_cli(self, *args: str) -> subprocess.CompletedProcess[str]:
        return subprocess.run(
            [sys.executable, str(SCRIPT), *args],
            capture_output=True,
            text=True,
            check=False,
        )

    def write_budget(self, directory: Path, settle: int | str = 12059) -> Path:
        path = directory / "budget.toml"
        path.write_text(f"[fees_stroops]\nsettle = {settle}\n", encoding="utf-8")
        return path

    def test_real_budget_passes_and_prints_all_scenarios(self):
        result = self.run_cli()
        self.assertEqual(result.returncode, 0, result.stderr)
        for price in ("0.10", "0.25", "0.50", "1.00"):
            self.assertIn(f"| {price} |", result.stdout)
        self.assertIn("PASS", result.stdout)

    def test_high_fee_fails_at_reference_price(self):
        with tempfile.TemporaryDirectory() as tmp:
            budget = self.write_budget(Path(tmp), settle=1_000_000)
            result = self.run_cli("--budget", str(budget), "--xlm-usd", "1.00")
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("FAIL", result.stderr)

    def test_exact_limit_passes_and_one_stroop_over_fails(self):
        # 0.5% of $1.00 at $1.00/XLM = 0.005 XLM = 50,000 stroops.
        with tempfile.TemporaryDirectory() as tmp:
            budget = self.write_budget(Path(tmp), settle=50_000)
            at_limit = self.run_cli("--budget", str(budget), "--xlm-usd", "1.00")
            self.assertEqual(at_limit.returncode, 0, at_limit.stderr)

            over = self.write_budget(Path(tmp), settle=50_001)
            above = self.run_cli("--budget", str(over), "--xlm-usd", "1.00")
            self.assertNotEqual(above.returncode, 0)

    def test_custom_max_pct(self):
        with tempfile.TemporaryDirectory() as tmp:
            budget = self.write_budget(Path(tmp), settle=12_059)
            default = self.run_cli("--budget", str(budget), "--xlm-usd", "1.00")
            self.assertEqual(default.returncode, 0, default.stderr)
            strict = self.run_cli(
                "--budget", str(budget), "--xlm-usd", "1.00", "--max-pct", "0.01"
            )
            self.assertNotEqual(strict.returncode, 0)

    def test_invalid_flags_fail_closed(self):
        for args in (
            ("--xlm-usd", "0"),
            ("--xlm-usd", "-0.25"),
            ("--max-pct", "0"),
            ("--max-pct", "-0.5"),
            ("--xlm-usd", "not-a-number"),
            ("--max-pct", "NaN"),
        ):
            with self.subTest(args=args):
                result = self.run_cli(*args)
                self.assertNotEqual(result.returncode, 0)

    def test_missing_budget_file_fails_closed(self):
        result = self.run_cli("--budget", "/nonexistent/budget.toml")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("error:", result.stderr)

    def test_missing_or_invalid_fee_fails_closed(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "budget.toml"
            path.write_text("[other]\nvalue = 1\n", encoding="utf-8")
            result = self.run_cli("--budget", str(path))
            self.assertNotEqual(result.returncode, 0)

            path.write_text("[fees_stroops]\nsettle = -1\n", encoding="utf-8")
            result = self.run_cli("--budget", str(path))
            self.assertNotEqual(result.returncode, 0)

            path.write_text("[fees_stroops]\nsettle = '12059'\n", encoding="utf-8")
            result = self.run_cli("--budget", str(path))
            self.assertNotEqual(result.returncode, 0)

            path.write_text("not = [valid toml", encoding="utf-8")
            result = self.run_cli("--budget", str(path))
            self.assertNotEqual(result.returncode, 0)


if __name__ == "__main__":
    unittest.main()
