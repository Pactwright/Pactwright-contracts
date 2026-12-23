#!/usr/bin/env python3
"""Unit tests for scripts/bench-compare.py (issue #217)."""

from __future__ import annotations

import importlib.util
import io
import tempfile
import textwrap
import unittest
from contextlib import redirect_stderr, redirect_stdout
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SCRIPT = ROOT / "scripts" / "bench-compare.py"

spec = importlib.util.spec_from_file_location("bench_compare", SCRIPT)
module = importlib.util.module_from_spec(spec)
assert spec.loader is not None
spec.loader.exec_module(module)

SAMPLE = """\
[tier_b]
open           = { instructions = 1_000, disk_read_bytes = 100, write_bytes = 10, fee_stroops = 50 }
record_verdict = { instructions = 2_000, disk_read_bytes = 0,   write_bytes = 20, fee_stroops = 60 }
settle         = { instructions = 3_000, disk_read_bytes = 30,  write_bytes = 30, fee_stroops = 70 }
release        = { instructions = 4_000, disk_read_bytes = 40,  write_bytes = 40, fee_stroops = 80 }
close_meter    = { instructions = 5_000, disk_read_bytes = 50,  write_bytes = 50, fee_stroops = 90 }
extend_pact_ttl = { instructions = 6_000, disk_read_bytes = 60, write_bytes = 60, fee_stroops = 100 }
"""


class BenchCompareTests(unittest.TestCase):
    def setUp(self) -> None:
        self.tmp = tempfile.TemporaryDirectory()
        self.dir = Path(self.tmp.name)

    def tearDown(self) -> None:
        self.tmp.cleanup()

    def budget(self, text: str) -> Path:
        path = self.dir / "budget.toml"
        path.write_text(textwrap.dedent(text), encoding="utf-8")
        return path

    def run_cli(self, argv: list[str]) -> tuple[int, str, str]:
        out, err = io.StringIO(), io.StringIO()
        with redirect_stdout(out), redirect_stderr(err):
            try:
                code = module.main(argv)
            except SystemExit as exc:
                code = int(exc.code)
        return code, out.getvalue(), err.getvalue()

    def test_path_totals(self) -> None:
        entries = module.load_tier_b(self.budget(SAMPLE))
        rows = {r["path"]: r for r in module.compute_paths(entries)}
        self.assertEqual(rows["M2 happy path"]["instructions"], 6_000)
        self.assertEqual(rows["M2 happy path"]["disk_read_bytes"], 130)
        self.assertEqual(rows["M2 happy path"]["write_bytes"], 60)
        self.assertEqual(rows["M2 happy path"]["fee_stroops"], 180)
        self.assertEqual(rows["M2 denied/release path"]["instructions"], 7_000)
        self.assertEqual(rows["M2 denied/release path"]["fee_stroops"], 190)
        self.assertEqual(rows["M2 silence-pay path"]["instructions"], 4_000)
        self.assertEqual(rows["M2 silence-pay path"]["fee_stroops"], 120)
        self.assertEqual(rows["Metered close path"]["instructions"], 6_000)
        self.assertEqual(rows["Metered close path"]["fee_stroops"], 140)

    def test_extend_ttl_add_on_flag(self) -> None:
        entries = module.load_tier_b(self.budget(SAMPLE))
        rows = {r["path"]: r for r in module.compute_paths(entries, extend_ttl=True)}
        self.assertEqual(rows["M2 happy path"]["instructions"], 12_000)
        self.assertEqual(rows["M2 happy path"]["fee_stroops"], 280)
        self.assertEqual(rows["M2 silence-pay path"]["instructions"], 10_000)
        self.assertIn("extend_pact_ttl", rows["M2 happy path"]["steps"])

    def test_extend_ttl_missing_entry_fails_closed(self) -> None:
        without = "\n".join(
            line for line in SAMPLE.splitlines() if not line.startswith("extend_pact_ttl")
        )
        entries = module.load_tier_b(self.budget(without))
        with self.assertRaises(module.BudgetError):
            module.compute_paths(entries, extend_ttl=True)
        code, _, err = self.run_cli(["--budget", str(self.budget(without)), "--extend-ttl"])
        self.assertEqual(code, 1)
        self.assertIn("extend_pact_ttl", err)

    def test_extend_ttl_entry_not_used_without_flag(self) -> None:
        entries = module.load_tier_b(self.budget(SAMPLE))
        rows = {r["path"]: r for r in module.compute_paths(entries)}
        self.assertEqual(rows["M2 happy path"]["instructions"], 6_000)
        self.assertNotIn("extend_pact_ttl", rows["M2 happy path"]["steps"])

    def test_markdown_is_deterministic_and_lists_all_paths(self) -> None:
        path = self.budget(SAMPLE)
        code1, out1, _ = self.run_cli(["--budget", str(path)])
        code2, out2, _ = self.run_cli(["--budget", str(path)])
        self.assertEqual(code1, 0)
        self.assertEqual(out1, out2)
        for label in (
            "M2 happy path",
            "M2 denied/release path",
            "M2 silence-pay path",
            "Metered close path",
        ):
            self.assertIn(label, out1)
        self.assertIn("| M2 happy path |", out1)
        self.assertIn("CPU instructions", out1)
        self.assertIn("Fee (stroops)", out1)

    def test_real_repo_budget_passes(self) -> None:
        entries = module.load_tier_b(ROOT / "budget.toml")
        rows = module.compute_paths(entries)
        self.assertEqual(len(rows), 4)

    def test_missing_file_fails_closed(self) -> None:
        code, _, err = self.run_cli(["--budget", str(self.dir / "missing.toml")])
        self.assertEqual(code, 1)
        self.assertIn("cannot read", err)

    def test_invalid_toml_fails_closed(self) -> None:
        code, _, err = self.run_cli(["--budget", str(self.budget("[tier_b\n"))])
        self.assertEqual(code, 1)
        self.assertIn("invalid TOML", err)

    def test_missing_tier_b_fails_closed(self) -> None:
        code, _, err = self.run_cli(["--budget", str(self.budget('network = "testnet"\n'))])
        self.assertEqual(code, 1)
        self.assertIn("[tier_b]", err)

    def test_missing_metric_fails_closed(self) -> None:
        text = SAMPLE.replace("write_bytes = 10, ", "")
        code, _, err = self.run_cli(["--budget", str(self.budget(text))])
        self.assertEqual(code, 1)
        self.assertIn("write_bytes", err)

    def test_negative_metric_fails_closed(self) -> None:
        text = SAMPLE.replace("fee_stroops = 50", "fee_stroops = -1")
        code, _, err = self.run_cli(["--budget", str(self.budget(text))])
        self.assertEqual(code, 1)
        self.assertIn("non-negative", err)

    def test_non_integer_metric_fails_closed(self) -> None:
        text = SAMPLE.replace("instructions = 1_000", 'instructions = "1000"')
        code, _, err = self.run_cli(["--budget", str(self.budget(text))])
        self.assertEqual(code, 1)
        self.assertIn("integer", err)

    def test_missing_required_entrypoint_fails_closed(self) -> None:
        text = "\n".join(
            line for line in SAMPLE.splitlines() if not line.startswith("release")
        )
        code, _, err = self.run_cli(["--budget", str(self.budget(text))])
        self.assertEqual(code, 1)
        self.assertIn("release", err)

    def test_unknown_argument_fails_closed(self) -> None:
        code, _, _ = self.run_cli(["--bogus"])
        self.assertEqual(code, 2)


if __name__ == "__main__":
    unittest.main()
