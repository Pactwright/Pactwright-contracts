#!/usr/bin/env python3
"""Unit tests for scripts/export-abi-summary.py (ROADMAP XC-38, issue #213)."""

import importlib.util
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SCRIPT = ROOT / "scripts" / "export-abi-summary.py"
LIB_RS = ROOT / "contracts" / "pact" / "src" / "lib.rs"


def load_module():
    spec = importlib.util.spec_from_file_location("export_abi_summary", SCRIPT)
    module = importlib.util.module_from_spec(spec)
    assert spec.loader is not None
    spec.loader.exec_module(module)
    return module


mod = load_module()

SAMPLE = """
use soroban_sdk::{contract, contractimpl, Address};

#[contract]
pub struct Demo;

#[contractimpl]
impl Demo {
    /// A doc comment with pub fn fake() { }
    pub fn __constructor(env: Env, admin: Address) {}

    pub fn multi_line(
        env: Env,
        pact_id: BytesN<32>,
        attestation: VerdictAttestation,
        signature: BytesN<64>,
    ) -> Result<(), Error> {
        Ok(())
    }

    pub fn open(env: Env, params: OpenParams) -> Result<BytesN<32>, Error> {
        Ok(BytesN::from_array(&env, &[0u8; 32]))
    }

    pub fn nothing(env: Env) {}
}
"""


class TestExtractEntrypoints(unittest.TestCase):
    def test_parses_multi_line_and_generic_returns(self):
        eps = mod.extract_entrypoints(SAMPLE)
        names = [e["name"] for e in eps]
        self.assertEqual(names, ["__constructor", "multi_line", "open", "nothing"])
        multi = eps[1]
        self.assertEqual(
            multi["arguments"],
            [
                "env: Env",
                "pact_id: BytesN<32>",
                "attestation: VerdictAttestation",
                "signature: BytesN<64>",
            ],
        )
        self.assertEqual(multi["return_type"], "Result<(), Error>")
        self.assertEqual(eps[2]["return_type"], "Result<BytesN<32>, Error>")
        self.assertEqual(eps[0]["return_type"], "()")

    def test_comments_do_not_create_entrypoints(self):
        eps = mod.extract_entrypoints(SAMPLE)
        self.assertNotIn("fake", [e["name"] for e in eps])

    def test_multiple_contractimpl_blocks(self):
        source = SAMPLE + """
#[contractimpl]
impl Other {
    pub fn second(env: Env) -> u32 { 1 }
}
"""
        eps = mod.extract_entrypoints(source)
        self.assertEqual(
            [e["name"] for e in eps],
            ["__constructor", "multi_line", "open", "nothing", "second"],
        )

    def test_missing_contractimpl_fails_closed(self):
        with self.assertRaises(mod.ParseError):
            mod.extract_entrypoints("pub fn nope() {}")

    def test_missing_entrypoints_fails_closed(self):
        with self.assertRaises(mod.ParseError):
            mod.extract_entrypoints("#[contractimpl]\nimpl Empty {}\n")

    def test_unbalanced_parens_fails_closed(self):
        source = "#[contractimpl]\nimpl X {\n pub fn broken(env: Env {}\n}\n"
        with self.assertRaises(mod.ParseError):
            mod.extract_entrypoints(source)

    def test_argument_without_type_fails_closed(self):
        source = "#[contractimpl]\nimpl X {\n pub fn bad(env) -> Result<(), Error> {}\n}\n"
        with self.assertRaises(mod.ParseError):
            mod.extract_entrypoints(source)

    def test_return_arrow_without_type_fails_closed(self):
        source = "#[contractimpl]\nimpl X {\n pub fn bad(env: Env) -> {}\n}\n"
        # '-> {' is an empty return type: the tail before '{' is '-> '.
        with self.assertRaises(mod.ParseError):
            mod.extract_entrypoints(source)


class TestRenderMarkdown(unittest.TestCase):
    def test_deterministic_table(self):
        eps = mod.extract_entrypoints(SAMPLE)
        out = mod.render_markdown(eps)
        self.assertTrue(out.startswith("| Entrypoint | Arguments | Return type |\n"))
        self.assertIn("| `multi_line` |", out)
        self.assertIn("`env: Env`, `pact_id: BytesN<32>`", out)
        self.assertIn("`Result<BytesN<32>, Error>`", out)
        self.assertEqual(out, mod.render_markdown(eps))

    def test_real_lib_rs_has_expected_entrypoints(self):
        eps = mod.extract_entrypoints(LIB_RS.read_text(encoding="utf-8"))
        names = [e["name"] for e in eps]
        self.assertEqual(
            names,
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
        by_name = {e["name"]: e for e in eps}
        self.assertEqual(by_name["record_verdict"]["return_type"], "Result<(), Error>")
        self.assertEqual(
            by_name["open"]["arguments"],
            ["env: Env", "params: OpenParams"],
        )
        self.assertEqual(by_name["close_meter"]["arguments"][1:], [
            "pact_id: BytesN<32>",
            "units: u32",
            "signature: BytesN<64>",
        ])


class TestCli(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.dir = Path(self.tmp.name)

    def tearDown(self):
        self.tmp.cleanup()

    def test_prints_table(self):
        src = self.dir / "lib.rs"
        src.write_text(SAMPLE, encoding="utf-8")
        result = subprocess.run(
            [sys.executable, str(SCRIPT), "--input", str(src)],
            capture_output=True,
            text=True,
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("| Entrypoint | Arguments | Return type |", result.stdout)
        self.assertIn("`multi_line`", result.stdout)

    def test_check_passes_on_matching_file(self):
        src = self.dir / "lib.rs"
        src.write_text(SAMPLE, encoding="utf-8")
        table = self.dir / "ABI.md"
        table.write_text(mod.generate(src), encoding="utf-8")
        result = subprocess.run(
            [
                sys.executable,
                str(SCRIPT),
                "--input",
                str(src),
                "--check",
                str(table),
            ],
            capture_output=True,
            text=True,
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("OK", result.stdout)

    def test_check_fails_on_drift(self):
        src = self.dir / "lib.rs"
        src.write_text(SAMPLE, encoding="utf-8")
        table = self.dir / "ABI.md"
        table.write_text("stale table\n", encoding="utf-8")
        result = subprocess.run(
            [
                sys.executable,
                str(SCRIPT),
                "--input",
                str(src),
                "--check",
                str(table),
            ],
            capture_output=True,
            text=True,
        )
        self.assertEqual(result.returncode, 1)
        self.assertIn("out of date", result.stderr)

    def test_check_fails_on_missing_file(self):
        src = self.dir / "lib.rs"
        src.write_text(SAMPLE, encoding="utf-8")
        result = subprocess.run(
            [
                sys.executable,
                str(SCRIPT),
                "--input",
                str(src),
                "--check",
                str(self.dir / "missing.md"),
            ],
            capture_output=True,
            text=True,
        )
        self.assertEqual(result.returncode, 1)
        self.assertIn("cannot read", result.stderr)

    def test_invalid_input_fails_closed(self):
        src = self.dir / "lib.rs"
        src.write_text("pub enum Error {}\n", encoding="utf-8")
        result = subprocess.run(
            [sys.executable, str(SCRIPT), "--input", str(src)],
            capture_output=True,
            text=True,
        )
        self.assertEqual(result.returncode, 1)
        self.assertIn("no #[contractimpl]", result.stderr)

    def test_missing_input_fails_closed(self):
        result = subprocess.run(
            [
                sys.executable,
                str(SCRIPT),
                "--input",
                str(self.dir / "missing.rs"),
            ],
            capture_output=True,
            text=True,
        )
        self.assertEqual(result.returncode, 1)
        self.assertIn("cannot read", result.stderr)


if __name__ == "__main__":
    unittest.main()
