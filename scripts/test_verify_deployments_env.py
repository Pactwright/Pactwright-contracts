#!/usr/bin/env python3
"""Unit tests for scripts/verify-deployments-env.py."""

from __future__ import annotations

import importlib.util
import io
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch

_SCRIPT_PATH = Path(__file__).resolve().parent / "verify-deployments-env.py"
_SPEC = importlib.util.spec_from_file_location("verify_deployments_env", _SCRIPT_PATH)
assert _SPEC is not None and _SPEC.loader is not None
vde = importlib.util.module_from_spec(_SPEC)
sys.modules[_SPEC.name] = vde
_SPEC.loader.exec_module(vde)

VALID_C_ID = "CDUXJJUNYFILEYHE3LITANJEKCDFERNAABOSG75OWATFVM776BCMFEV6"
VALID_G_ID = "GD4BTAHYO7JBRTUVIB7DY7OLOTZZSDAE26YLRWPJ7OVQ3KLINK237UOT"
VALID_HASH = "748b5dbcc800d8cd3bdaf4b24555bfa8e3659cdefb60888791fb9a086b35d1a4"


class TestVerifyDeploymentsEnv(unittest.TestCase):
    def test_repo_deployments_pass(self) -> None:
        repo_root = Path(__file__).resolve().parent.parent
        errors = vde.verify_deployments(
            repo_root / "deployments",
            repo_root / "DEPLOYMENTS.md",
        )
        self.assertEqual(errors, [])

    def test_strkey_and_hex64_validators(self) -> None:
        self.assertTrue(vde.is_valid_strkey(VALID_C_ID, expected_prefix="C"))
        self.assertFalse(vde.is_valid_strkey(VALID_C_ID, expected_prefix="G"))
        self.assertTrue(vde.is_valid_strkey(VALID_G_ID, expected_prefix="G"))
        self.assertFalse(vde.is_valid_strkey(VALID_G_ID, expected_prefix="C"))
        self.assertFalse(vde.is_valid_strkey("C" + "A" * 54))  # 55 chars
        self.assertFalse(vde.is_valid_strkey("C" + "1" * 55))  # '1' not in base32
        self.assertTrue(vde.is_valid_hex64(VALID_HASH))
        self.assertFalse(vde.is_valid_hex64(VALID_HASH[:-1]))  # 63 chars
        self.assertFalse(vde.is_valid_hex64("z" * 64))  # non-hex

    def test_detects_placeholders_and_all_zeros(self) -> None:
        for placeholder in ("TODO", "tbd", "PLACEHOLDER", "<fill-in>", "0" * 64, "C" + "A" * 55):
            with self.subTest(placeholder=placeholder):
                self.assertTrue(vde.is_placeholder(placeholder))
                errors = vde.validate_env_entries(
                    "testnet.env",
                    {"PACT_CONTRACT_ID": placeholder},
                    f"Contract: {VALID_C_ID}",
                )
                self.assertEqual(len(errors), 1)
                self.assertIn("placeholder", errors[0].message)

    def test_fails_when_contract_id_missing_from_deployments_md(self) -> None:
        errors = vde.validate_env_entries(
            "testnet.env",
            {"PACT_CONTRACT_ID": VALID_C_ID},
            "DEPLOYMENTS.md without the contract id",
        )
        self.assertEqual(len(errors), 1)
        self.assertIn("not found in DEPLOYMENTS.md", errors[0].message)

    def test_fails_when_wasm_hash_missing_from_deployments_md(self) -> None:
        errors = vde.validate_env_entries(
            "testnet.env",
            {"PACT_WASM_HASH": VALID_HASH},
            f"Contract {VALID_C_ID} only",
        )
        self.assertEqual(len(errors), 1)
        self.assertIn("not found in DEPLOYMENTS.md", errors[0].message)

    def test_fails_on_invalid_strkey_and_invalid_hash_format(self) -> None:
        errors = vde.validate_env_entries(
            "testnet.env",
            {
                "PACT_CONTRACT_ID": "CBAD123",
                "PACT_WASM_HASH": "not-a-hash",
                "ADMIN_ADDRESS": "GBAD123",
            },
            "",
        )
        self.assertEqual(len(errors), 3)

    def test_cli_fails_closed_on_mismatch(self) -> None:
        with tempfile.TemporaryDirectory() as tmpdir:
            tmp = Path(tmpdir)
            dep_dir = tmp / "deployments"
            dep_dir.mkdir()
            (dep_dir / "testnet.env").write_text(
                f"PACT_CONTRACT_ID={VALID_C_ID}\nPACT_WASM_HASH={VALID_HASH}\n",
                encoding="utf-8",
            )
            md = tmp / "DEPLOYMENTS.md"
            md.write_text("# Empty\n", encoding="utf-8")

            stderr = io.StringIO()
            with patch("sys.stderr", stderr):
                rc = vde.main(["--deployments-dir", str(dep_dir), "--deployments-md", str(md)])
            self.assertEqual(rc, 1)
            self.assertIn("FAIL [testnet.env]", stderr.getvalue())


if __name__ == "__main__":
    unittest.main()
