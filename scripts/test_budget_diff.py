"""Unit tests for scripts/budget-diff.py (issue #208)."""

from __future__ import annotations

import importlib.util
import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SCRIPT = ROOT / "scripts" / "budget-diff.py"


def load_module():
    spec = importlib.util.spec_from_file_location("budget_diff", SCRIPT)
    module = importlib.util.module_from_spec(spec)
    assert spec.loader is not None
    spec.loader.exec_module(module)
    return module


budget_diff = load_module()


class BudgetDiffCLITests(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.dir = Path(self.tmp.name)
        self.budget = self.dir / "budget.toml"
        self.budget.write_text(
            "[tier_b]\n"
            "open = { instructions = 1000, disk_read_bytes = 100 }\n"
            "settle = { instructions = 2000, write_bytes = 50 }\n",
            encoding="utf-8",
        )

    def tearDown(self):
        self.tmp.cleanup()

    def write_measured(self, payload) -> Path:
        path = self.dir / "measured.json"
        path.write_text(json.dumps(payload), encoding="utf-8")
        return path

    def run_cli(self, measured: Path, *args: str) -> subprocess.CompletedProcess[str]:
        return subprocess.run(
            [sys.executable, str(SCRIPT), str(measured), "--budget", str(self.budget), *args],
            capture_output=True,
            text=True,
            check=False,
        )

    def test_all_within_budget_passes_and_emits_table(self):
        measured = self.write_measured(
            {
                "rows": [
                    {
                        "label": "open",
                        "instructions": 900,
                        "disk_read_bytes": 50,
                    },
                    {
                        "label": "settle",
                        "instructions": 1500,
                        "write_bytes": 40,
                    },
                ]
            }
        )
        result = self.run_cli(measured)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("| Entrypoint | Metric | Baseline | Measured | % delta | Status |", result.stdout)
        self.assertIn("PASS", result.stdout)

    def test_exact_boundary_passes_and_ceiling_plus_one_fails(self):
        exact = self.write_measured(
            {
                "open": {"instructions": 1000, "disk_read_bytes": 100},
                "settle": {"instructions": 2000, "write_bytes": 50},
            }
        )
        result = self.run_cli(exact)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertNotIn("FAIL", result.stdout)

        over = self.write_measured(
            {
                "open": {"instructions": 1001, "disk_read_bytes": 100},
                "settle": {"instructions": 2000, "write_bytes": 50},
            }
        )
        result = self.run_cli(over)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("FAIL", result.stdout)
        self.assertIn("open.instructions", result.stderr)

    def test_missing_entrypoint_is_hard_failure(self):
        measured = self.write_measured({"open": {"instructions": 10, "disk_read_bytes": 10}})
        result = self.run_cli(measured)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("missing entrypoint", result.stderr)

    def test_missing_metric_is_hard_failure(self):
        measured = self.write_measured(
            {
                "open": {"instructions": 10},
                "settle": {"instructions": 10, "write_bytes": 10},
            }
        )
        result = self.run_cli(measured)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("missing metric", result.stderr)

    def test_zero_baseline_does_not_divide_by_zero(self):
        budget = self.dir / "zero.toml"
        budget.write_text("[tier_b]\nopen = { instructions = 0 }\n", encoding="utf-8")
        self.budget = budget

        ok = self.write_measured({"open": {"instructions": 0}})
        result = self.run_cli(ok)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("n/a", result.stdout)

        bad = self.write_measured({"open": {"instructions": 1}})
        result = self.run_cli(bad)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("FAIL", result.stdout)

    def test_warn_status_still_exits_zero(self):
        measured = self.write_measured(
            {
                "open": {"instructions": 950, "disk_read_bytes": 100},
                "settle": {"instructions": 2000, "write_bytes": 50},
            }
        )
        result = self.run_cli(measured)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("WARN", result.stdout)

    def test_invalid_inputs_fail_closed(self):
        bad_json = self.dir / "bad.json"
        bad_json.write_text("{not json", encoding="utf-8")
        result = self.run_cli(bad_json)
        self.assertNotEqual(result.returncode, 0)

        negative = self.write_measured(
            {
                "open": {"instructions": -1, "disk_read_bytes": 10},
                "settle": {"instructions": 2000, "write_bytes": 50},
            }
        )
        result = self.run_cli(negative)
        self.assertNotEqual(result.returncode, 0)

        missing = self.run_cli(self.dir / "does-not-exist.json")
        self.assertNotEqual(missing.returncode, 0)

        result = self.run_cli(self.write_measured({}), "--warn-pct", "0")
        self.assertNotEqual(result.returncode, 0)

    def test_bad_budget_fails_closed(self):
        self.budget.write_text("not = [valid toml", encoding="utf-8")
        measured = self.write_measured({"open": {"instructions": 1}})
        result = self.run_cli(measured)
        self.assertNotEqual(result.returncode, 0)


if __name__ == "__main__":
    unittest.main()
