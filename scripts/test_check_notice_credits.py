#!/usr/bin/env python3
"""Unit tests for scripts/check-notice-credits.py."""

from __future__ import annotations

import importlib.util
import tempfile
import unittest
from pathlib import Path

MODULE_PATH = Path(__file__).resolve().parent / "check-notice-credits.py"
SPEC = importlib.util.spec_from_file_location("check_notice_credits", MODULE_PATH)
assert SPEC is not None and SPEC.loader is not None
check_notice_credits = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(check_notice_credits)

VALID_NOTICE = """\
Pactwright
Copyright 2026 Pactwright contributors

Accensa (MIT / Apache-2.0)
  https://github.com/accensa/accensa-contracts

Tollcraft (Apache-2.0 / MIT)
  https://github.com/Tollcraft/soroban-cost-linter

Witness (Apache-2.0)
  https://github.com/fabian416/witness

Ficha (MIT)
  https://github.com/beto-rocha-blockchain/ficha-stellar

Vespi (Apache-2.0)
  https://github.com/andresanemic/vespi

BookerBob (MIT)
  https://github.com/hustle1hustle/bookerbob-hackmeridian-2026

Pollar
  https://docs.pollar.xyz - seedless wallets via the public Pollar SDK only.
  Pollar Studio has no license file; no Pollar Studio code is used. Integration is by
  partnership only (ROADMAP F-09).
"""


class TestCheckNoticeCredits(unittest.TestCase):
    def test_repo_notice_passes(self) -> None:
        repo_notice = Path(__file__).resolve().parent.parent / "NOTICE"
        self.assertEqual(check_notice_credits.check_notice_file(repo_notice), 0)

    def test_case_insensitive_projects_and_licenses_pass(self) -> None:
        lowered = VALID_NOTICE.lower()
        missing_projects, missing_attributions = check_notice_credits.check_notice_text(
            lowered
        )
        self.assertEqual(missing_projects, [])
        self.assertEqual(missing_attributions, [])

    def test_missing_single_project_fails_closed(self) -> None:
        without_vespi = VALID_NOTICE.replace(
            "Vespi (Apache-2.0)\n  https://github.com/andresanemic/vespi\n\n", ""
        )
        missing_projects, missing_attributions = check_notice_credits.check_notice_text(
            without_vespi
        )
        self.assertEqual(missing_projects, ["Vespi"])
        self.assertEqual(missing_attributions, [])

    def test_missing_license_attribution_fails_closed(self) -> None:
        no_license_bookerbob = VALID_NOTICE.replace("BookerBob (MIT)", "BookerBob")
        missing_projects, missing_attributions = check_notice_credits.check_notice_text(
            no_license_bookerbob
        )
        self.assertEqual(missing_projects, [])
        self.assertEqual(missing_attributions, ["BookerBob"])

    def test_pollar_without_attribution_fails_closed(self) -> None:
        pollar_stripped = VALID_NOTICE.replace(
            "Pollar Studio has no license file; no Pollar Studio code is used. Integration is by\n  partnership only (ROADMAP F-09).",
            "https://docs.pollar.xyz",
        )
        missing_projects, missing_attributions = check_notice_credits.check_notice_text(
            pollar_stripped
        )
        self.assertEqual(missing_projects, [])
        self.assertEqual(missing_attributions, ["Pollar"])

    def test_empty_and_missing_file_fail_closed(self) -> None:
        with tempfile.TemporaryDirectory() as tmpdir:
            tmp = Path(tmpdir)
            missing_file = tmp / "DOES_NOT_EXIST"
            self.assertEqual(check_notice_credits.check_notice_file(missing_file), 1)

            empty_file = tmp / "NOTICE"
            empty_file.write_text("   \n", encoding="utf-8")
            self.assertEqual(check_notice_credits.check_notice_file(empty_file), 1)


if __name__ == "__main__":
    unittest.main()
