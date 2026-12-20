#!/usr/bin/env python3
"""Tests for scripts/check-error-codes.py.

Run from the repository root:

    python3 -m unittest scripts/test_check_error_codes.py
"""

import importlib.util
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SCRIPT = Path(__file__).with_name("check-error-codes.py")


def load_script():
    spec = importlib.util.spec_from_file_location("check_error_codes", SCRIPT)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


check = load_script()

ERRORS_HEAD = """//! Contract errors.
use soroban_sdk::contracterror;

#[contracterror]
#[derive(Copy, Clone, Debug, Eq, PartialEq, PartialOrd, Ord)]
#[repr(u32)]
pub enum Error {
"""


def errors_rs(*variants):
    body = "".join("    %s,\n" % variant for variant in variants)
    return ERRORS_HEAD + body + "}\n"


def errors_doc(*rows):
    lines = ["| Code | Name | Meaning | Entrypoints that return it |", "|---|---|---|---|"]
    for code, name in rows:
        lines.append("| %d | `%s` | meaning | somewhere |" % (code, name))
    return "# Pactwright contract errors\n\n" + "\n".join(lines) + "\n"


class CheckErrorCodesTest(unittest.TestCase):
    def test_real_repository_files_pass(self):
        result = subprocess.run(
            [sys.executable, str(SCRIPT)],
            cwd=str(ROOT), capture_output=True, text=True,
        )
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertIn("OK: error codes are unique, sequential and documented", result.stdout)

    def test_parses_all_fifteen_real_variants(self):
        variants = check.parse_error_variants(
            (ROOT / "contracts" / "pact" / "src" / "errors.rs").read_text(encoding="utf-8")
        )
        self.assertEqual(len(variants), 15)
        self.assertEqual(variants[0], ("NotInitialized", 1))
        self.assertEqual(variants[-1], ("Unauthorized", 15))
        self.assertEqual(check.check_codes(variants), [])

    def test_doc_comments_and_attributes_are_ignored(self):
        source = errors_rs(
            "    /// Reserved; code 12 is not reused (see issue = 7).",
            "    #[allow(dead_code)]",
            "    First = 1,",
            "    /* block, comment with = 9 */",
            "    Second = 2,",
        )
        self.assertEqual(
            check.parse_error_variants(source), [("First", 1), ("Second", 2)]
        )

    def test_duplicate_numeric_code_is_detected(self):
        problems = check.check_codes([("First", 1), ("Second", 2), ("Third", 2)])
        self.assertTrue(any("duplicate numeric code 2" in p for p in problems), problems)
        self.assertIn("Third", " ".join(problems))

    def test_missing_explicit_discriminant_is_detected(self):
        with self.assertRaises(check.CheckError) as ctx:
            check.parse_error_variants(errors_rs("First = 1", "Second"))
        self.assertIn("Second", str(ctx.exception))
        self.assertIn("no explicit", str(ctx.exception))

    def test_gap_in_codes_is_detected(self):
        problems = check.check_codes([("First", 1), ("Second", 2), ("Fourth", 4)])
        self.assertEqual(len(problems), 1, problems)
        self.assertIn("missing: 3", problems[0])

    def test_out_of_order_codes_are_detected(self):
        problems = check.check_codes([("First", 2), ("Second", 1)])
        self.assertEqual(problems, ["variants are not declared in ascending code order"])

    def test_duplicate_variant_name_is_detected(self):
        problems = check.check_codes([("First", 1), ("First", 2)])
        self.assertEqual(problems, ["duplicate variant name First"])

    def test_missing_doc_row_is_detected(self):
        problems = check.check_docs(
            [("First", 1), ("Second", 2)], [(1, "First")]
        )
        self.assertEqual(len(problems), 1, problems)
        self.assertIn("no row for code 2 (`Second`)", problems[0])

    def test_doc_name_mismatch_is_detected(self):
        problems = check.check_docs(
            [("First", 1), ("Second", 2)], [(1, "First"), (2, "Other")]
        )
        self.assertEqual(len(problems), 1, problems)
        self.assertIn("names code 2 `Other`, errors.rs says `Second`", problems[0])

    def test_doc_row_without_variant_is_detected(self):
        problems = check.check_docs([("First", 1)], [(1, "First"), (9, "Ghost")])
        self.assertEqual(len(problems), 1, problems)
        self.assertIn("documents code 9 (`Ghost`)", problems[0])

    def test_duplicate_doc_row_is_detected(self):
        problems = check.check_docs(
            [("First", 1)], [(1, "First"), (1, "First")]
        )
        self.assertIn("lists code 1 more than once", " ".join(problems))

    def test_fails_closed_on_unparseable_sources(self):
        with self.assertRaises(check.CheckError):
            check.parse_error_variants("pub enum NotTheOne { A = 1 }\n")
        with self.assertRaises(check.CheckError):
            check.parse_error_variants("pub enum Error {\n    First = 1,\n")
        with self.assertRaises(check.CheckError):
            check.parse_error_variants(errors_rs("First = one"))
        with self.assertRaises(check.CheckError):
            check.parse_error_variants("pub enum Error {\n}\n")
        with self.assertRaises(check.CheckError):
            check.parse_doc_rows("# no table here\n")

    def write_pair(self, directory, errors_text, docs_text):
        errors_path = Path(directory) / "errors.rs"
        docs_path = Path(directory) / "ERRORS.md"
        errors_path.write_text(errors_text, encoding="utf-8")
        docs_path.write_text(docs_text, encoding="utf-8")
        return ["--errors", str(errors_path), "--docs", str(docs_path)]

    def run_cli(self, args):
        return subprocess.run(
            [sys.executable, str(SCRIPT)] + args,
            cwd=str(ROOT), capture_output=True, text=True,
        )

    def test_cli_exit_codes(self):
        with tempfile.TemporaryDirectory() as directory:
            good = self.write_pair(directory, errors_rs("First = 1", "Second = 2"),
                                   errors_doc((1, "First"), (2, "Second")))
            result = self.run_cli(good)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)

            bad = self.write_pair(directory, errors_rs("First = 1", "Second = 1"),
                                  errors_doc((1, "First"), (1, "Second")))
            result = self.run_cli(bad)
            self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
            self.assertIn("FAIL: duplicate numeric code 1", result.stdout)

            malformed = self.write_pair(directory, "not a source file\n", errors_doc((1, "First")))
            result = self.run_cli(malformed)
            self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
            self.assertIn("FAIL: errors.rs", result.stdout)

            result = self.run_cli([
                "--errors", str(Path(directory) / "absent.rs"),
                "--docs", str(Path(directory) / "ERRORS.md"),
            ])
            self.assertEqual(result.returncode, 2, result.stdout + result.stderr)
            self.assertIn("cannot read errors.rs", result.stderr)


if __name__ == "__main__":
    unittest.main()
