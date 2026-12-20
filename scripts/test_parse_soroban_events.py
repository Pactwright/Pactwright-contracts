#!/usr/bin/env python3
"""Tests for scripts/parse-soroban-events.py.

Run from the repository root:

    python3 -m unittest scripts/test_parse_soroban_events.py
"""

import base64
import importlib.util
import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent
SCRIPT = HERE / "parse-soroban-events.py"
FIXTURE = HERE / "fixtures" / "soroban_get_events.json"

PACT = "CDUXJJUNYFILEYHE3LITANJEKCDFERNAABOSG75OWATFVM776BCMFEV6"
BUYER = "GAVALZ3QDIMYPBCGPYPWKV62RKA4MU7GQLQDR37HV4LWOBBLAVMPL4D6"


def load_script():
    spec = importlib.util.spec_from_file_location("parse_soroban_events", SCRIPT)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


parse = load_script()


def run_cli(*args, stdin_text=None):
    return subprocess.run(
        [sys.executable, str(SCRIPT)] + list(args),
        cwd=str(ROOT), capture_output=True, text=True,
        input=stdin_text,
    )


def fixture_payload():
    return json.loads(FIXTURE.read_text(encoding="utf-8"))


def symbol(text):
    raw = (15).to_bytes(4, "big") + len(text).to_bytes(4, "big") + text.encode("ascii")
    raw += b"\x00" * ((-len(raw)) % 4)
    return base64.b64encode(raw).decode("ascii")


class ParseSorobanEventsTest(unittest.TestCase):
    def test_fixture_file_prints_events_in_ledger_order(self):
        result = run_cli(str(FIXTURE))
        self.assertEqual(result.returncode, 0, result.stderr)
        lines = result.stdout.strip().splitlines()
        self.assertEqual(lines[0].split(), ["Ledger", "Contract", "Event", "Tx"])
        rows = [line.split() for line in lines[2:-1]]
        self.assertEqual([row[0] for row in rows],
                         ["5451317", "5451317", "5451319", "5451320", "5451321"])
        self.assertEqual([row[2] for row in rows],
                         ["settled", "transfer", "opened", "verdict", "released"])
        self.assertEqual(rows[0][1], PACT)
        self.assertEqual(rows[1][1], "CBIELTK6YBZJU5UP2WWQEUCYKLPU6AUNZ2BQ4WWFEIE3USCIHMXQDAMA")
        self.assertEqual(rows[2][3], "9a49c8fa14469a8ce788133d42b6d01d1b8091598ff8b13a9d45fe55a43768ce")
        self.assertIn("5 event(s), ledgers 5451317-5451321:", lines[-1])

    def test_reads_stdin_when_no_file_is_given(self):
        result = run_cli(stdin_text=FIXTURE.read_text(encoding="utf-8"))
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("5 event(s)", result.stdout)
        dash = run_cli("-", stdin_text=FIXTURE.read_text(encoding="utf-8"))
        self.assertEqual(dash.stdout, result.stdout)

    def test_accepts_bare_result_object_and_topics_alias(self):
        payload = fixture_payload()
        result_object = payload["result"]
        for event in result_object["events"]:
            event["topics"] = event.pop("topic")
        result = run_cli(stdin_text=json.dumps(result_object))
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("5 event(s)", result.stdout)

    def test_input_order_does_not_decide_output_order(self):
        payload = fixture_payload()
        payload["result"]["events"].reverse()
        rows = parse.parse_events(payload)
        self.assertEqual([row.ledger for row in rows],
                         [5451317, 5451317, 5451319, 5451320, 5451321])
        self.assertEqual([row.kind for row in rows],
                         ["settled", "transfer", "opened", "verdict", "released"])

    def test_empty_events_array_is_a_clean_empty_summary(self):
        result = run_cli(stdin_text='{"jsonrpc":"2.0","id":1,"result":{"events":[],"latestLedger":9}}')
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(result.stdout.strip(),
                         "0 events: the response has an empty `events` array.")

    def test_malformed_json_fails_closed(self):
        result = run_cli(stdin_text='{"result": {"events": [')
        self.assertEqual(result.returncode, 1)
        self.assertEqual(result.stdout, "")
        self.assertIn("invalid JSON in stdin", result.stderr)

    def test_empty_input_fails_closed(self):
        result = run_cli(stdin_text="   \n")
        self.assertEqual(result.returncode, 1)
        self.assertIn("empty input on stdin", result.stderr)

    def test_non_get_events_payloads_fail_closed(self):
        for payload in (
            {"jsonrpc": "2.0", "result": {"sequence": 1}},
            {"jsonrpc": "2.0", "result": {"events": "none"}},
            {"jsonrpc": "2.0", "result": []},
            [1, 2, 3],
        ):
            result = run_cli(stdin_text=json.dumps(payload))
            self.assertEqual(result.returncode, 1, payload)
            self.assertEqual(result.stdout, "")
            self.assertIn("error: stdin:", result.stderr)

    def test_event_without_a_valid_ledger_fails_closed(self):
        for bad in ({"topic": []}, {"ledger": "5451317", "topic": []},
                    {"ledger": True, "topic": []}):
            result = run_cli(stdin_text=json.dumps({"result": {"events": [bad]}}))
            self.assertEqual(result.returncode, 1, bad)
            self.assertIn("events[0].ledger", result.stderr)

    def test_event_without_topics_fails_closed(self):
        result = run_cli(stdin_text=json.dumps({"result": {"events": [{"ledger": 1}]}}))
        self.assertEqual(result.returncode, 1)
        self.assertIn("events[0] has no topic array", result.stderr)

    def test_malformed_topics_fail_closed_with_the_event_index(self):
        cases = {
            "not base64 at all!!": "not valid base64",
            "": "zero bytes",
            base64.b64encode(b"\x00\x00\x00\x03").decode(): "truncated XDR",
            base64.b64encode((3).to_bytes(4, "big") + (7).to_bytes(4, "big") + b"\x00").decode(): "trailing byte",
            base64.b64encode((99).to_bytes(4, "big")).decode(): "unsupported ScVal type 99",
        }
        for topic, expected in cases.items():
            payload = {"result": {"events": [
                {"ledger": 5, "contractId": PACT, "txHash": "ab", "topic": [symbol("pact"), symbol("opened")]},
                {"ledger": 6, "contractId": PACT, "txHash": "cd", "topic": [topic]},
            ]}}
            result = run_cli(stdin_text=json.dumps(payload))
            self.assertEqual(result.returncode, 1, topic)
            self.assertEqual(result.stdout, "")
            self.assertIn("events[1] (ledger 6)", result.stderr)
            self.assertIn(expected, result.stderr)

    def test_unreadable_file_exits_2(self):
        result = run_cli(str(HERE / "no-such-file.json"))
        self.assertEqual(result.returncode, 2)
        self.assertEqual(result.stdout, "")
        self.assertIn("cannot read", result.stderr)

    def test_decode_topic_matches_the_documented_cli_example(self):
        # docs/EVENTS.md: echo 'AAAADwAAAAh0cmFuc2Zlcg==' | stellar xdr decode ...
        self.assertEqual(parse.decode_topic("AAAADwAAAAh0cmFuc2Zlcg=="), "transfer")
        self.assertEqual(parse.decode_topic(base64.b64encode(
            (3).to_bytes(4, "big") + (7).to_bytes(4, "big")).decode()), "7")

    def test_decode_topic_renders_strkey_addresses(self):
        payload = fixture_payload()
        transfer = [e for e in payload["result"]["events"] if e["topic"][0] == symbol("transfer")][0]
        self.assertEqual(
            [parse.decode_topic(topic) for topic in transfer["topic"]],
            ["transfer", PACT, BUYER],
        )

    def test_decode_topic_reads_a_real_contracttype_map(self):
        vectors = ROOT / "test-vectors" / "verdict_attestation.json"
        xdr = json.loads(vectors.read_text(encoding="utf-8"))["cases"][0]["xdr"]
        decoded = parse.decode_topic(base64.b64encode(bytes.fromhex(xdr)).decode())
        self.assertIn("amount: 7500000", decoded)
        self.assertIn("verdict: 1", decoded)
        self.assertIn("pact_id: " + "01" * 32, decoded)
        self.assertIn("issued_ledger: 123456", decoded)

    def test_decode_topic_rejects_trailing_bytes_and_truncation(self):
        with self.assertRaises(parse.XdrError):
            parse.decode_topic(base64.b64encode(b"\x00\x00\x00\x01\x00").decode())
        with self.assertRaises(parse.XdrError):
            parse.decode_topic(base64.b64encode(b"\x00\x00\x00").decode())

    def test_render_summary_counts_kinds(self):
        rows = parse.parse_events(fixture_payload())
        summary = parse.render_summary(rows)
        self.assertEqual(
            summary,
            "5 event(s), ledgers 5451317-5451321: opened 1, released 1, settled 1, transfer 1, verdict 1",
        )

    def test_file_and_stdin_agree(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "events.json"
            path.write_text(FIXTURE.read_text(encoding="utf-8"), encoding="utf-8")
            from_file = run_cli(str(path))
            from_stdin = run_cli(stdin_text=FIXTURE.read_text(encoding="utf-8"))
            self.assertEqual(from_file.returncode, 0)
            self.assertEqual(from_file.stdout, from_stdin.stdout)


if __name__ == "__main__":
    unittest.main()
