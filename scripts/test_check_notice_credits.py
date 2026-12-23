"""Unit tests for scripts/check-notice-credits.py (ROADMAP C-60, issue #222)."""

from __future__ import annotations

import importlib.util
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

SCRIPT = Path(__file__).resolve().with_name("check-notice-credits.py")
SPEC = importlib.util.spec_from_file_location("check_notice_credits", SCRIPT)
assert SPEC and SPEC.loader
check_notice_credits = importlib.util.module_from_spec(SPEC)
sys.modules[SPEC.name] = check_notice_credits
SPEC.loader.exec_module(check_notice_credits)

REPO_NOTICE = Path(__file__).resolve().parent.parent / "NOTICE"

VALID_NOTICE = """\
Pactwright
Copyright 2026 Pactwright contributors

Accensa (MIT / Apache-2.0)
  https://github.com/accensa/accensa-contracts - RefundVault

Tollcraft (Apache-2.0 / MIT)
  https://github.com/Tollcraft/soroban-cost-linter - cost lint

Witness (Apache-2.0)
  https://github.com/fabian416/witness - verdict envelope format

Ficha (MIT)
  https://github.com/beto-rocha-blockchain/ficha-stellar - idea only

Vespi (Apache-2.0)
  https://github.com/andresanemic/vespi - budget gate

BookerBob (MIT)
  https://github.com/hustle1hustle/bookerbob-hackmeridian-2026 - reputation

Pollar
  https://docs.pollar.xyz - public Pollar SDK only.
  Pollar Studio has no license file; integration by partnership only.
"""


class CheckNoticeTests(unittest.TestCase):
    def test_real_repository_notice_passes(self) -> None:
        self.assertEqual(check_notice_credits.check_notice_file(REPO_NOTICE), [])

    def test_valid_notice_passes(self) -> None:
        self.assertEqual(check_notice_credits.check_notice(VALID_NOTICE), [])

    def test_check_is_case_insensitive(self) -> None:
        text = VALID_NOTICE.replace("Accensa", "ACCENSA").replace("mit", "MIT")
        text = text.replace("Tollcraft", "tollcraft").replace("Apache-2.0", "apache-2.0")
        self.assertEqual(check_notice_credits.check_notice(text), [])

    def test_missing_project_is_reported(self) -> None:
        text = VALID_NOTICE.replace("BookerBob", "Removed")
        failures = check_notice_credits.check_notice(text)
        self.assertEqual(failures, ["missing project: BookerBob"])

    def test_missing_multiple_projects_are_all_reported(self) -> None:
        text = VALID_NOTICE.replace("Ficha", "Gone").replace("Vespi", "Gone")
        failures = check_notice_credits.check_notice(text)
        self.assertIn("missing project: Ficha", failures)
        self.assertIn("missing project: Vespi", failures)

    def test_missing_license_attribution_is_reported(self) -> None:
        text = VALID_NOTICE.replace("Ficha (MIT)", "Ficha")
        failures = check_notice_credits.check_notice(text)
        self.assertEqual(len(failures), 1)
        self.assertIn("missing attribution for Ficha", failures[0])

    def test_pollar_without_no_license_note_is_reported(self) -> None:
        text = VALID_NOTICE.replace("no license file", "see website").replace("partnership", "contact")
        failures = check_notice_credits.check_notice(text)
        self.assertIn("missing attribution for Pollar", "\n".join(failures))

    def test_empty_notice_fails(self) -> None:
        self.assertTrue(check_notice_credits.check_notice(""))
        self.assertTrue(check_notice_credits.check_notice("  \n\n  "))


class CliTests(unittest.TestCase):
    def run_cli(self, *args: str) -> subprocess.CompletedProcess[str]:
        return subprocess.run(
            [sys.executable, str(SCRIPT), *args],
            capture_output=True,
            text=True,
            check=False,
        )

    def test_repository_notice_cli_passes(self) -> None:
        result = self.run_cli()
        self.assertEqual(result.returncode, 0, result.stderr)
        for project in check_notice_credits.PROJECTS:
            self.assertIn(project, result.stdout)

    def test_temp_notice_cli_passes(self) -> None:
        with tempfile.NamedTemporaryFile("w", encoding="utf-8", suffix=".NOTICE", delete=False) as handle:
            handle.write(VALID_NOTICE)
            path = handle.name
        try:
            result = self.run_cli("--notice", path)
        finally:
            Path(path).unlink(missing_ok=True)
        self.assertEqual(result.returncode, 0, result.stderr)

    def test_missing_notice_file_fails_closed(self) -> None:
        result = self.run_cli("--notice", "/nonexistent/NOTICE")
        self.assertEqual(result.returncode, 1)
        self.assertIn("cannot read NOTICE file", result.stderr)

    def test_incomplete_notice_fails_closed_with_list(self) -> None:
        with tempfile.NamedTemporaryFile("w", encoding="utf-8", suffix=".NOTICE", delete=False) as handle:
            handle.write("Accensa (MIT)\n")
            path = handle.name
        try:
            result = self.run_cli("--notice", path)
        finally:
            Path(path).unlink(missing_ok=True)
        self.assertEqual(result.returncode, 1)
        self.assertIn("missing project: Tollcraft", result.stderr)
        self.assertIn("missing project: BookerBob", result.stderr)

    def test_empty_notice_fails_closed(self) -> None:
        with tempfile.NamedTemporaryFile("w", encoding="utf-8", suffix=".NOTICE", delete=False) as handle:
            handle.write(" \n")
            path = handle.name
        try:
            result = self.run_cli("--notice", path)
        finally:
            Path(path).unlink(missing_ok=True)
        self.assertEqual(result.returncode, 1)
        self.assertIn("empty", result.stderr)


if __name__ == "__main__":
    unittest.main()
