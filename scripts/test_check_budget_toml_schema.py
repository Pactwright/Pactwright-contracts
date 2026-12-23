#!/usr/bin/env python3
"""Unit tests for scripts/check-budget-toml-schema.py."""

from __future__ import annotations

import importlib.util
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SCRIPT = ROOT / "scripts" / "check-budget-toml-schema.py"
LIB_RS = ROOT / "contracts" / "pact" / "src" / "lib.rs"
BUDGET_TOML = ROOT / "budget.toml"

spec = importlib.util.spec_from_file_location("check_budget_toml_schema", SCRIPT)
module = importlib.util.module_from_spec(spec)
assert spec.loader is not None
spec.loader.exec_module(module)


def valid_budget():
    return {
        "tier_b": {
            "open": {
                "instructions": 1240000,
                "disk_read_bytes": 310,
                "write_bytes": 1270,
            },
            "record_verdict": {
                "instructions": 1900000,
                "disk_read_bytes": 1,
                "write_bytes": 910,
            },
            "settle": {
                "instructions": 1380000,
                "disk_read_bytes": 290,
                "write_bytes": 1450,
            },
            "release": {
                "instructions": 1190000,
                "disk_read_bytes": 150,
                "write_bytes": 1310,
            },
            "close_meter": {
                "instructions": 2350000,
                "disk_read_bytes": 290,
                "write_bytes": 1550,
            },
        }
    }


ENTRYPOINTS = [
    "__constructor",
    "set_verifier",
    "open",
    "record_verdict",
    "settle",
    "close_meter",
    "release",
    "get_pact",
    "get_config",
    "extend_pact_ttl",
]


class ParseEntrypointsTests(unittest.TestCase):
    def test_reads_all_entrypoints_from_repo_lib_rs(self):
        found = module.parse_entrypoints(LIB_RS.read_text(encoding="utf-8"))
        self.assertEqual(
            found,
            [
                "__constructor",
                "set_verifier",
                "open",
                "record_verdict",
                "settle",
                "close_meter",
                "release",
                "get_pact",
                "get_config",
                "extend_pact_ttl",
            ],
        )

    def test_ignores_public_functions_outside_contractimpl(self):
        source = """
        pub fn helper_outside() {}

        #[contractimpl]
        impl PactContract {
            pub fn open(env: Env) {}
            pub fn close_meter(env: Env) {}
        }

        pub fn another_helper() {}
        """
        self.assertEqual(
            module.parse_entrypoints(source), ["open", "close_meter"]
        )

    def test_missing_contractimpl_is_an_error(self):
        with self.assertRaises(ValueError):
            module.parse_entrypoints("pub fn open() {}")

    def test_unterminated_contractimpl_is_an_error(self):
        with self.assertRaises(ValueError):
            module.parse_entrypoints("#[contractimpl]\nimpl PactContract {\n pub fn open() {}\n")


class ValidateTests(unittest.TestCase):
    def test_repository_budget_is_valid(self):
        budget = module.load_budget(BUDGET_TOML)
        entrypoints = module.parse_entrypoints(LIB_RS.read_text(encoding="utf-8"))
        self.assertEqual(module.validate(budget, entrypoints), [])

    def test_valid_fixture_budget_passes(self):
        self.assertEqual(module.validate(valid_budget(), ENTRYPOINTS), [])

    def test_missing_entrypoint_fails(self):
        budget = valid_budget()
        del budget["tier_b"]["settle"]
        errors = module.validate(budget, ENTRYPOINTS)
        self.assertTrue(any("settle" in e and "missing" in e for e in errors), errors)

    def test_missing_entrypoint_for_new_public_function_fails(self):
        errors = module.validate(valid_budget(), ENTRYPOINTS + ["dispute"])
        self.assertTrue(any("dispute" in e and "missing" in e for e in errors), errors)

    def test_unknown_or_typo_entrypoint_key_fails(self):
        budget = valid_budget()
        budget["tier_b"]["opne"] = budget["tier_b"].pop("open")
        errors = module.validate(budget, ENTRYPOINTS)
        self.assertTrue(any("opne" in e for e in errors), errors)
        self.assertTrue(any("'open'" in e and "missing" in e for e in errors), errors)

    def test_zero_disk_read_is_allowed(self):
        budget = valid_budget()
        budget["tier_b"]["record_verdict"]["disk_read_bytes"] = 0
        self.assertEqual(module.validate(budget, ENTRYPOINTS), [])
        budget["tier_b"]["record_verdict"]["disk_read_bytes"] = False
        self.assertNotEqual(module.validate(budget, ENTRYPOINTS), [])

    def test_zero_ceiling_fails(self):
        budget = valid_budget()
        budget["tier_b"]["open"]["instructions"] = 0
        errors = module.validate(budget, ENTRYPOINTS)
        self.assertTrue(any("open.instructions" in e for e in errors), errors)

    def test_negative_ceiling_fails(self):
        budget = valid_budget()
        budget["tier_b"]["release"]["write_bytes"] = -1
        errors = module.validate(budget, ENTRYPOINTS)
        self.assertTrue(any("release.write_bytes" in e for e in errors), errors)

    def test_non_integer_ceiling_fails(self):
        for bad in ("1240000", 12.5, None):
            with self.subTest(bad=bad):
                budget = valid_budget()
                budget["tier_b"]["settle"]["instructions"] = bad
                errors = module.validate(budget, ENTRYPOINTS)
                self.assertTrue(any("settle.instructions" in e for e in errors), errors)

    def test_boolean_ceiling_fails(self):
        budget = valid_budget()
        budget["tier_b"]["open"]["write_bytes"] = True
        errors = module.validate(budget, ENTRYPOINTS)
        self.assertTrue(any("open.write_bytes" in e for e in errors), errors)

    def test_missing_required_metric_fails(self):
        budget = valid_budget()
        del budget["tier_b"]["close_meter"]["disk_read_bytes"]
        errors = module.validate(budget, ENTRYPOINTS)
        self.assertTrue(any("close_meter" in e and "disk_read_bytes" in e for e in errors), errors)

    def test_entry_must_be_a_table(self):
        budget = valid_budget()
        budget["tier_b"]["settle"] = 1380000
        errors = module.validate(budget, ENTRYPOINTS)
        self.assertTrue(any("settle" in e and "table" in e for e in errors), errors)

    def test_missing_tier_b_table_fails(self):
        errors = module.validate({}, ENTRYPOINTS)
        self.assertTrue(any("tier_b" in e for e in errors), errors)


class CliTests(unittest.TestCase):
    def run_cli(self, *args):
        return subprocess.run(
            [sys.executable, str(SCRIPT), *args],
            text=True,
            capture_output=True,
            check=False,
        )

    def test_cli_passes_on_repository_files(self):
        result = self.run_cli()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("budgeted entrypoints covered", result.stdout)

    def test_cli_fails_on_missing_entrypoint(self):
        with tempfile.TemporaryDirectory() as tmp:
            budget = Path(tmp) / "budget.toml"
            budget.write_text("[tier_b]\nopen = { instructions = 10, disk_read_bytes = 1, write_bytes = 1 }\n")
            result = self.run_cli("--budget", str(budget))
            self.assertEqual(result.returncode, 1)
            self.assertIn("error:", result.stderr)

    def test_cli_fails_on_malformed_toml(self):
        with tempfile.TemporaryDirectory() as tmp:
            budget = Path(tmp) / "budget.toml"
            budget.write_text("[tier_b\nopen = {}")
            result = self.run_cli("--budget", str(budget))
            self.assertEqual(result.returncode, 1)
            self.assertIn("cannot read", result.stderr)

    def test_cli_fails_on_missing_files(self):
        result = self.run_cli("--budget", "/nonexistent/budget.toml")
        self.assertEqual(result.returncode, 1)
        result = self.run_cli("--lib", "/nonexistent/lib.rs")
        self.assertEqual(result.returncode, 1)


if __name__ == "__main__":
    unittest.main()
