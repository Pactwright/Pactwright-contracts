#!/usr/bin/env python3
"""Unit tests for scripts/verify-deployments-env.py (ROADMAP XC-37, issue #212)."""

import importlib.util
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SCRIPT = ROOT / "scripts" / "verify-deployments-env.py"


def load_module():
    spec = importlib.util.spec_from_file_location("verify_deployments_env", SCRIPT)
    module = importlib.util.module_from_spec(spec)
    assert spec.loader is not None
    spec.loader.exec_module(module)
    return module


mod = load_module()

CONTRACT_A = "CDUXJJUNYFILEYHE3LITANJEKCDFERNAABOSG75OWATFVM776BCMFEV6"
CONTRACT_B = "CBIELTK6YBZJU5UP2WWQEUCYKLPU6AUNZ2BQ4WWFEIE3USCIHMXQDAMA"
CONTRACT_C = "C" + "A" * 55
HASH_A = "748b5dbcc800d8cd3bdaf4b24555bfa8e3659cdefb60888791fb9a086b35d1a4"
HASH_B = "d7ec929b1f678d1f26f98dd803a566a44502ce7ddb890613612007166061f31e"
ACCOUNT = "GD4BTAHYO7JBRTUVIB7DY7OLOTZZSDAE26YLRWPJ7OVQ3KLINK237UOT"


class TestParseEnvFile(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.dir = Path(self.tmp.name)

    def tearDown(self):
        self.tmp.cleanup()

    def write(self, name, text):
        path = self.dir / name
        path.write_text(text, encoding="utf-8")
        return path

    def test_parses_comments_blank_lines_and_values(self):
        path = self.write(
            "testnet.env",
            "# comment\n\nNETWORK=testnet\nPACT_CONTRACT_ID=%s\nMAX_PACT_LEDGERS=120960\n"
            % CONTRACT_A,
        )
        values = mod.parse_env_file(path)
        self.assertEqual(
            values,
            {
                "NETWORK": "testnet",
                "PACT_CONTRACT_ID": CONTRACT_A,
                "MAX_PACT_LEDGERS": "120960",
            },
        )

    def test_malformed_line_fails_closed(self):
        path = self.write("bad.env", "NETWORK=testnet\nthis line has no equals\n")
        with self.assertRaises(ValueError):
            mod.parse_env_file(path)

    def test_duplicate_key_fails_closed(self):
        path = self.write("dup.env", "NETWORK=testnet\nNETWORK=pubnet\n")
        with self.assertRaises(ValueError):
            mod.parse_env_file(path)

    def test_empty_file_fails_closed(self):
        path = self.write("empty.env", "# only a comment\n")
        with self.assertRaises(ValueError):
            mod.parse_env_file(path)


class TestValidateValue(unittest.TestCase):
    def test_valid_contract_id(self):
        self.assertEqual(mod.validate_value("PACT_CONTRACT_ID", CONTRACT_A), [])

    def test_valid_hash(self):
        self.assertEqual(mod.validate_value("PACT_WASM_HASH", HASH_A), [])

    def test_valid_account_id(self):
        self.assertEqual(mod.validate_value("ADMIN", ACCOUNT), [])

    def test_empty_value_is_skipped(self):
        self.assertEqual(mod.validate_value("PACT_CONTRACT_ID", ""), [])

    def test_todo_placeholder_fails(self):
        errors = mod.validate_value("PACT_CONTRACT_ID", "TODO")
        self.assertTrue(errors)
        self.assertIn("placeholder", errors[0])

    def test_tbd_placeholder_fails(self):
        errors = mod.validate_value("PACT_WASM_HASH", "TBD")
        self.assertTrue(errors)

    def test_all_zeros_hash_fails(self):
        errors = mod.validate_value("PACT_WASM_HASH", "0" * 64)
        self.assertTrue(errors)
        self.assertIn("all-zero", errors[0])

    def test_all_zeros_contract_fails(self):
        errors = mod.validate_value("PACT_CONTRACT_ID", "0" * 56)
        self.assertTrue(errors)

    def test_short_contract_id_fails(self):
        errors = mod.validate_value("PACT_CONTRACT_ID", "CSHORT")
        self.assertTrue(errors)
        self.assertIn("contract StrKey", errors[0])

    def test_lowercase_contract_id_fails(self):
        errors = mod.validate_value("PACT_CONTRACT_ID", CONTRACT_A.lower())
        self.assertTrue(errors)

    def test_bad_account_id_fails(self):
        errors = mod.validate_value("ADMIN", "GSHORT")
        self.assertTrue(errors)
        self.assertIn("account StrKey", errors[0])

    def test_short_hash_fails(self):
        errors = mod.validate_value("PACT_WASM_HASH", HASH_A[:-1])
        self.assertTrue(errors)
        self.assertIn("64-character", errors[0])

    def test_uppercase_hash_fails(self):
        errors = mod.validate_value("PACT_WASM_HASH", HASH_A.upper())
        self.assertTrue(errors)

    def test_non_hex_hash_fails(self):
        errors = mod.validate_value("PACT_WASM_HASH", "z" * 64)
        self.assertTrue(errors)


class TestValidateRepo(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.dir = Path(self.tmp.name)
        self.deployments = self.dir / "deployments"
        self.deployments.mkdir()
        self.md = self.dir / "DEPLOYMENTS.md"
        self.md.write_text(
            f"| pact | {CONTRACT_A} | `{HASH_A}` |\n"
            f"| token | {CONTRACT_B} | |\n"
            f"| anchor | {CONTRACT_A} | `{HASH_B}` |\n",
            encoding="utf-8",
        )

    def tearDown(self):
        self.tmp.cleanup()

    def write_env(self, name, text):
        (self.deployments / name).write_text(text, encoding="utf-8")

    def test_valid_env_passes(self):
        self.write_env(
            "testnet.env",
            f"NETWORK=testnet\nPACT_CONTRACT_ID={CONTRACT_A}\n"
            f"PACT_WASM_HASH={HASH_A}\nUSDC_SAC_ID={CONTRACT_B}\n",
        )
        self.assertEqual(mod.validate_repo(self.deployments, self.md), [])

    def test_missing_from_deployments_md_fails(self):
        self.write_env(
            "testnet.env",
            f"NETWORK=testnet\nPACT_CONTRACT_ID={CONTRACT_C}\nPACT_WASM_HASH={HASH_A}\n",
        )
        errors = mod.validate_repo(self.deployments, self.md)
        self.assertTrue(any("does not appear" in e for e in errors), errors)
        self.assertTrue(any("PACT_CONTRACT_ID" in e for e in errors), errors)

    def test_missing_hash_in_md_fails(self):
        self.write_env(
            "testnet.env",
            f"NETWORK=testnet\nPACT_CONTRACT_ID={CONTRACT_A}\n"
            f"PACT_WASM_HASH={'a' * 64}\n",
        )
        errors = mod.validate_repo(self.deployments, self.md)
        self.assertTrue(any("PACT_WASM_HASH" in e and "does not appear" in e for e in errors), errors)

    def test_placeholder_env_fails(self):
        self.write_env(
            "testnet.env",
            f"NETWORK=testnet\nPACT_CONTRACT_ID=TODO\nPACT_WASM_HASH=TBD\n",
        )
        errors = mod.validate_repo(self.deployments, self.md)
        self.assertTrue(any("placeholder" in e for e in errors), errors)

    def test_empty_pubnet_values_are_skipped(self):
        self.write_env(
            "pubnet.env",
            "NETWORK=mainnet\nPACT_CONTRACT_ID=\nPACT_WASM_HASH=\n",
        )
        self.assertEqual(mod.validate_repo(self.deployments, self.md), [])

    def test_missing_deployments_dir_fails(self):
        errors = mod.validate_repo(self.dir / "missing", self.md)
        self.assertTrue(errors)
        self.assertIn("not found", errors[0])

    def test_no_env_files_fails(self):
        errors = mod.validate_repo(self.deployments, self.md)
        self.assertTrue(errors)
        self.assertIn("no .env files", errors[0])

    def test_missing_markdown_fails(self):
        errors = mod.validate_repo(self.deployments, self.dir / "missing.md")
        self.assertTrue(errors)
        self.assertIn("not found", errors[0])

    def test_repository_files_pass(self):
        errors = mod.validate_repo(ROOT / "deployments", ROOT / "DEPLOYMENTS.md")
        self.assertEqual(errors, [])


class TestCli(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.dir = Path(self.tmp.name)
        self.deployments = self.dir / "deployments"
        self.deployments.mkdir()
        self.md = self.dir / "DEPLOYMENTS.md"
        self.md.write_text(f"{CONTRACT_A}\n{HASH_A}\n{CONTRACT_B}\n", encoding="utf-8")

    def tearDown(self):
        self.tmp.cleanup()

    def run_cli(self):
        return subprocess.run(
            [
                sys.executable,
                str(SCRIPT),
                "--deployments-dir",
                str(self.deployments),
                "--deployments-md",
                str(self.md),
            ],
            capture_output=True,
            text=True,
        )

    def test_cli_passes_on_valid_env(self):
        (self.deployments / "testnet.env").write_text(
            f"NETWORK=testnet\nPACT_CONTRACT_ID={CONTRACT_A}\n"
            f"PACT_WASM_HASH={HASH_A}\n",
            encoding="utf-8",
        )
        result = self.run_cli()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("OK", result.stdout)

    def test_cli_fails_on_invalid_env(self):
        (self.deployments / "testnet.env").write_text(
            "NETWORK=testnet\nPACT_CONTRACT_ID=BAD\nPACT_WASM_HASH=TODO\n",
            encoding="utf-8",
        )
        result = self.run_cli()
        self.assertEqual(result.returncode, 1)
        self.assertIn("FAILED", result.stderr)


if __name__ == "__main__":
    unittest.main()
