#!/usr/bin/env python3
"""Unit tests for scripts/check-error-codes.py (ROADMAP XC-39, issue #214)."""

import importlib.util
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SCRIPT = ROOT / "scripts" / "check-error-codes.py"
ERRORS_RS = ROOT / "contracts" / "pact" / "src" / "errors.rs"
ERRORS_MD = ROOT / "docs" / "ERRORS.md"


def load_module():
    spec = importlib.util.spec_from_file_location("check_error_codes", SCRIPT)
    module = importlib.util.module_from_spec(spec)
    assert spec.loader is not None
    spec.loader.exec_module(module)
    return module


mod = load_module()


def errors_source(variants: str, repr_attr: str = "#[repr(u32)]") -> str:
    return f"""
use soroban_sdk::contracterror;

#[contracterror]
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
{repr_attr}
pub enum Error {{
{variants}
}}
"""


class TestValidCodes(unittest.TestCase):
    def test_sequential_codes_pass(self):
        src = errors_source("    A = 1,\n    B = 2,\n    C = 3,\n")
        self.assertEqual(mod.validate_error_codes(src), [])

    def test_doc_comments_with_braces_and_commas_are_ignored(self):
        src = errors_source(
            "    /// Reserved; code 1 is not reused, and `{x}` is documented.\n"
            "    A = 1,\n    B = 2,\n"
        )
        self.assertEqual(mod.validate_error_codes(src), [])

    def test_real_errors_rs_passes(self):
        source = ERRORS_RS.read_text(encoding="utf-8")
        self.assertEqual(mod.validate_error_codes(source), [])
        variants, errors = mod.parse_variants(source)
        self.assertEqual(errors, [])
        self.assertEqual(len(variants), 15)
        self.assertEqual([code for _, code in variants], list(range(1, 16)))


class TestInvalidCodes(unittest.TestCase):
    def test_duplicate_numeric_code_fails(self):
        src = errors_source("    A = 1,\n    B = 2,\n    C = 2,\n")
        errors = mod.validate_error_codes(src)
        self.assertTrue(any("duplicate numeric code 2" in e for e in errors), errors)

    def test_duplicate_variant_name_fails(self):
        src = errors_source("    A = 1,\n    A = 2,\n")
        errors = mod.validate_error_codes(src)
        self.assertTrue(any("duplicate variant name A" in e for e in errors), errors)

    def test_missing_explicit_discriminant_fails(self):
        src = errors_source("    A = 1,\n    B,\n")
        errors = mod.validate_error_codes(src)
        self.assertTrue(
            any("missing explicit discriminant" in e for e in errors), errors
        )

    def test_gap_in_codes_fails(self):
        src = errors_source("    A = 1,\n    B = 2,\n    C = 4,\n")
        errors = mod.validate_error_codes(src)
        self.assertTrue(any("not sequential" in e for e in errors), errors)

    def test_codes_must_start_at_one(self):
        src = errors_source("    A = 2,\n    B = 3,\n")
        errors = mod.validate_error_codes(src)
        self.assertTrue(any("not sequential from 1" in e for e in errors), errors)

    def test_out_of_order_codes_fail(self):
        src = errors_source("    A = 2,\n    B = 1,\n")
        errors = mod.validate_error_codes(src)
        self.assertTrue(any("not sequential" in e for e in errors), errors)

    def test_zero_code_fails(self):
        src = errors_source("    A = 0,\n    B = 1,\n")
        errors = mod.validate_error_codes(src)
        self.assertTrue(any("outside u32" in e for e in errors), errors)

    def test_negative_code_fails(self):
        src = errors_source("    A = -1,\n    B = 1,\n")
        errors = mod.validate_error_codes(src)
        self.assertTrue(any("outside u32" in e for e in errors), errors)

    def test_overflowing_u32_code_fails(self):
        src = errors_source(f"    A = {2**32},\n    B = 1,\n")
        errors = mod.validate_error_codes(src)
        self.assertTrue(any("outside u32" in e for e in errors), errors)

    def test_non_numeric_discriminant_fails(self):
        src = errors_source("    A = nope,\n    B = 2,\n")
        errors = mod.validate_error_codes(src)
        self.assertTrue(any("cannot parse enum variant" in e for e in errors), errors)

    def test_missing_repr_u32_fails(self):
        src = errors_source("    A = 1,\n", repr_attr="#[repr(u8)]")
        errors = mod.validate_error_codes(src)
        self.assertTrue(any("#[repr(u32)]" in e for e in errors), errors)

    def test_no_enum_fails_closed(self):
        errors = mod.validate_error_codes("pub enum Other { A = 1 }\n")
        self.assertTrue(any("no `pub enum Error`" in e for e in errors), errors)

    def test_empty_enum_fails_closed(self):
        src = errors_source("")
        errors = mod.validate_error_codes(src)
        self.assertTrue(any("no variants" in e for e in errors), errors)

    def test_unbalanced_braces_fails_closed(self):
        src = "#[contracterror]\n#[repr(u32)]\npub enum Error { A = 1,\n"
        errors = mod.validate_error_codes(src)
        self.assertTrue(any("unbalanced" in e for e in errors), errors)


class TestDocs(unittest.TestCase):
    def test_real_docs_match_errors_rs(self):
        source = ERRORS_RS.read_text(encoding="utf-8")
        variants, _ = mod.parse_variants(source)
        docs = ERRORS_MD.read_text(encoding="utf-8")
        self.assertEqual(mod.check_docs(variants, docs), [])

    def test_missing_doc_row_fails(self):
        variants = [("A", 1), ("B", 2)]
        docs = "| Code | Name |\n|---|---|\n| 1 | `A` | x |\n"
        errors = mod.check_docs(variants, docs)
        self.assertTrue(any("missing code 2" in e for e in errors), errors)

    def test_wrong_doc_name_fails(self):
        variants = [("A", 1), ("B", 2)]
        docs = "| 1 | `A` | x |\n| 2 | `Wrong` | x |\n"
        errors = mod.check_docs(variants, docs)
        self.assertTrue(any("code 2 is `Wrong`" in e for e in errors), errors)

    def test_extra_doc_row_fails(self):
        variants = [("A", 1)]
        docs = "| 1 | `A` | x |\n| 2 | `B` | x |\n"
        errors = mod.check_docs(variants, docs)
        self.assertTrue(any("not in errors.rs" in e for e in errors), errors)

    def test_empty_docs_fails_closed(self):
        variants = [("A", 1)]
        errors = mod.check_docs(variants, "# no table\n")
        self.assertTrue(any("no documented error table" in e for e in errors), errors)


class TestCli(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.dir = Path(self.tmp.name)

    def tearDown(self):
        self.tmp.cleanup()

    def run_cli(self, *args):
        return subprocess.run(
            [sys.executable, str(SCRIPT), *args],
            capture_output=True,
            text=True,
        )

    def test_cli_passes_with_no_docs(self):
        src = self.dir / "errors.rs"
        src.write_text(errors_source("    A = 1,\n    B = 2,\n"), encoding="utf-8")
        result = self.run_cli("--errors", str(src), "--no-docs")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("OK (2 error codes", result.stdout)

    def test_cli_fails_on_duplicate(self):
        src = self.dir / "errors.rs"
        src.write_text(errors_source("    A = 1,\n    B = 1,\n"), encoding="utf-8")
        result = self.run_cli("--errors", str(src), "--no-docs")
        self.assertEqual(result.returncode, 1)
        self.assertIn("duplicate numeric code 1", result.stderr)

    def test_cli_fails_on_missing_file(self):
        result = self.run_cli("--errors", str(self.dir / "missing.rs"), "--no-docs")
        self.assertEqual(result.returncode, 1)
        self.assertIn("cannot read", result.stderr)

    def test_cli_fails_on_docs_drift(self):
        src = self.dir / "errors.rs"
        src.write_text(errors_source("    A = 1,\n    B = 2,\n"), encoding="utf-8")
        docs = self.dir / "ERRORS.md"
        docs.write_text("| 1 | `A` | x |\n", encoding="utf-8")
        result = self.run_cli("--errors", str(src), "--docs", str(docs))
        self.assertEqual(result.returncode, 1)
        self.assertIn("missing code 2", result.stderr)

    def test_cli_fails_when_docs_missing(self):
        src = self.dir / "errors.rs"
        src.write_text(errors_source("    A = 1,\n"), encoding="utf-8")
        result = self.run_cli(
            "--errors", str(src), "--docs", str(self.dir / "missing.md")
        )
        self.assertEqual(result.returncode, 1)
        self.assertIn("cannot read", result.stderr)


if __name__ == "__main__":
    unittest.main()
