#!/usr/bin/env python3
"""Unit tests for scripts/parse-soroban-events.py using recorded fixture JSON."""

from __future__ import annotations

import base64
import importlib.util
import json
import struct
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SCRIPT = ROOT / "scripts" / "parse-soroban-events.py"

spec = importlib.util.spec_from_file_location("parse_soroban_events", SCRIPT)
module = importlib.util.module_from_spec(spec)
assert spec.loader is not None
spec.loader.exec_module(module)


def scval_symbol(text: str) -> str:
    raw = text.encode("utf-8")
    padded = raw + b"\x00" * ((4 - len(raw) % 4) % 4)
    return base64.b64encode(struct.pack(">II", 15, len(raw)) + padded).decode("ascii")


# Recorded fixture shaped like a getEvents JSON-RPC response, with the topics used
# by docs/EVENTS.md (`pact` + event name, base64 ScVal symbols).
FIXTURE = {
    "jsonrpc": "2.0",
    "id": 1,
    "result": {
        "latestLedger": 5452040,
        "events": [
            {
                "type": "contract",
                "ledger": 5451320,
                "contractId": "CDUXJJUNYFILEYHE3LITANJEKCDFERNAABOSG75OWATFVM776BCMFEV6",
                "id": "0000000000532f4c-0000000000",
                "pagingToken": "0000000000532f4c-0000000000",
                "topic": [scval_symbol("pact"), scval_symbol("verdict")],
                "value": "AAAAEQ==",
                "inSuccessfulContractCall": True,
                "txHash": "d53cc6336940ff01b7af6caab8f39dc8bd12ab43fda8eee76d52e355809e096a",
            },
            {
                "type": "contract",
                "ledger": 5451319,
                "contractId": "CDUXJJUNYFILEYHE3LITANJEKCDFERNAABOSG75OWATFVM776BCMFEV6",
                "topic": [scval_symbol("pact"), scval_symbol("opened")],
                "txHash": "9a49c8fa14469a8ce788133d42b6d01d1b8091598ff8b13a9d45fe55a43768ce",
            },
            {
                "type": "contract",
                "ledger": 5451321,
                "contractId": "CDUXJJUNYFILEYHE3LITANJEKCDFERNAABOSG75OWATFVM776BCMFEV6",
                "topic": [scval_symbol("pact"), scval_symbol("released")],
                "txHash": "eae7c7118268818c9ff700a724647c0713295bd74e945f89f9c1aece572c7bcc",
            },
        ],
    },
}


class ScvalTests(unittest.TestCase):
    def test_known_symbol_encodings_from_docs(self):
        self.assertEqual(scval_symbol("pact"), "AAAADwAAAARwYWN0")
        self.assertEqual(module.decode_scval_text(scval_symbol("opened")), "opened")
        self.assertEqual(module.decode_scval_text(scval_symbol("meter_closed")), "meter_closed")

    def test_string_scval_decodes(self):
        raw = b"pact"
        data = base64.b64encode(struct.pack(">II", 14, len(raw)) + raw).decode("ascii")
        self.assertEqual(module.decode_scval_text(data), "pact")

    def test_invalid_or_non_text_scval_returns_none(self):
        self.assertIsNone(module.decode_scval_text("not base64!!"))
        self.assertIsNone(module.decode_scval_text(base64.b64encode(b"\x00" * 4).decode()))
        self.assertIsNone(module.decode_scval_text(42))


class ParseTests(unittest.TestCase):
    def test_extract_events_from_jsonrpc_result(self):
        self.assertEqual(len(module.extract_events(FIXTURE)), 3)

    def test_extract_events_from_direct_object_and_list(self):
        events = FIXTURE["result"]["events"]
        self.assertEqual(module.extract_events({"events": events}), events)
        self.assertEqual(module.extract_events(events), events)

    def test_extract_events_rejects_missing_events(self):
        with self.assertRaises(ValueError):
            module.extract_events({"result": {"latestLedger": 1}})
        with self.assertRaises(ValueError):
            module.extract_events({"events": "not-a-list"})

    def test_event_kind_decodes_pact_namespace(self):
        events = FIXTURE["result"]["events"]
        self.assertEqual(module.event_kind(events[0]), "verdict")
        self.assertEqual(module.event_kind(events[1]), "opened")
        self.assertEqual(module.event_kind(events[2]), "released")

    def test_event_kind_falls_back_to_type_without_topics(self):
        self.assertEqual(module.event_kind({"type": "diagnostic"}), "diagnostic")
        self.assertEqual(module.event_kind({"topic": ["bad!!"]}), "unknown")
        self.assertEqual(module.event_kind({}), "unknown")

    def test_format_events_is_chronological_and_complete(self):
        output = module.format_events(FIXTURE["result"]["events"])
        lines = output.strip().splitlines()
        self.assertIn("ledger", lines[0])
        self.assertIn("contract", lines[0])
        self.assertIn("event", lines[0])
        self.assertIn("tx", lines[0])
        # opened (5451319) before verdict (5451320) before released (5451321)
        self.assertLess(output.index("opened"), output.index("verdict"))
        self.assertLess(output.index("verdict"), output.index("released"))
        self.assertIn("9a49c8fa14469a8ce788133d42b6d01d1b8091598ff8b13a9d45fe55a43768ce", output)
        self.assertIn("3 event(s).", output)

    def test_empty_events_summary(self):
        self.assertEqual(module.format_events([]), "0 events.\n")
        self.assertEqual(module.parse_payload({"result": {"events": []}}), "0 events.\n")

    def test_malformed_event_entries_do_not_crash(self):
        output = module.format_events([None, {"ledger": "bad"}, {"ledger": 5}])
        self.assertIn("unknown", output)
        self.assertIn("3 event(s).", output)


class CliTests(unittest.TestCase):
    def run_cli(self, *args, input_text=None):
        return subprocess.run(
            [sys.executable, str(SCRIPT), *args],
            text=True,
            input=input_text,
            capture_output=True,
            check=False,
        )

    def test_cli_reads_file(self):
        with tempfile.TemporaryDirectory() as tmp:
            fixture = Path(tmp) / "events.json"
            fixture.write_text(json.dumps(FIXTURE))
            result = self.run_cli(str(fixture))
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("opened", result.stdout)

    def test_cli_reads_stdin_by_default_and_with_dash(self):
        for args in (( ), ("-",)):
            result = self.run_cli(*args, input_text=json.dumps(FIXTURE))
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertIn("verdict", result.stdout)

    def test_cli_empty_events_exit_zero(self):
        for payload in ({"result": {"events": []}}, {"events": []}):
            result = self.run_cli(input_text=json.dumps(payload))
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertEqual(result.stdout, "0 events.\n")

    def test_cli_malformed_json_exits_one(self):
        result = self.run_cli(input_text="{not json")
        self.assertEqual(result.returncode, 1)
        self.assertIn("malformed JSON", result.stderr)

    def test_cli_missing_events_exits_one(self):
        result = self.run_cli(input_text=json.dumps({"result": {"latestLedger": 1}}))
        self.assertEqual(result.returncode, 1)
        self.assertIn("error:", result.stderr)

    def test_cli_missing_file_exits_one(self):
        result = self.run_cli("/nonexistent/events.json")
        self.assertEqual(result.returncode, 1)
        self.assertIn("cannot read", result.stderr)


if __name__ == "__main__":
    unittest.main()
