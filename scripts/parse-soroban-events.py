#!/usr/bin/env python3
"""Decode raw Soroban RPC `getEvents` JSON into a chronological event table.

Usage:
    scripts/parse-soroban-events.py events.json
    cat events.json | scripts/parse-soroban-events.py
    scripts/parse-soroban-events.py -    # read stdin explicitly

Reads a local `getEvents` JSON response (the JSON-RPC envelope, the `result`
object, or a bare `{"events": [...]}` object) and prints ledger, contract ID,
decoded event kind and transaction hash for each event.

Python 3 stdlib only. Makes no RPC calls.
"""

from __future__ import annotations

import argparse
import base64
import json
import struct
import sys
from pathlib import Path

# ScVal discriminants from Stellar XDR (StellarProtocol: SCValType).
SCV_STRING = 14
SCV_SYMBOL = 15


def decode_scval_text(raw_b64: str) -> str | None:
    """Decode a base64 ScVal symbol/string into text, or None when not decodable."""
    if not isinstance(raw_b64, str):
        return None
    try:
        data = base64.b64decode(raw_b64, validate=True)
    except Exception:
        return None
    if len(data) < 8:
        return None
    scv_type = struct.unpack(">I", data[:4])[0]
    if scv_type not in (SCV_STRING, SCV_SYMBOL):
        return None
    length = struct.unpack(">I", data[4:8])[0]
    if length > len(data) - 8:
        return None
    try:
        return data[8 : 8 + length].decode("utf-8")
    except UnicodeDecodeError:
        return None


def extract_events(payload: object) -> list:
    """Return the event list from a getEvents response."""
    if isinstance(payload, dict) and "result" in payload:
        result = payload["result"]
        if isinstance(result, dict):
            payload = result
    if isinstance(payload, list):
        events = payload
    elif isinstance(payload, dict):
        events = payload.get("events")
    else:
        raise ValueError("expected a JSON object with an 'events' array")
    if not isinstance(events, list):
        raise ValueError("missing or non-array 'events' field")
    return events


def event_kind(event: object) -> str:
    """Return the event name decoded from its topics, else its type or 'unknown'."""
    if not isinstance(event, dict):
        return "unknown"
    topics = event.get("topic", event.get("topics", []))
    names: list[str] = []
    if isinstance(topics, list):
        for topic in topics:
            decoded = decode_scval_text(topic)
            if decoded is not None:
                names.append(decoded)
    # topic[0] is the contract event namespace ("pact"), topic[1] the event name.
    if len(names) >= 2:
        return names[1]
    if names:
        return names[0]
    event_type = event.get("type")
    return event_type if isinstance(event_type, str) else "unknown"


def _event_row(index: int, event: object) -> tuple[int, int, str, str, str]:
    if not isinstance(event, dict):
        return (0, index, "", "unknown", "")
    raw_ledger = event.get("ledger", 0)
    try:
        ledger = int(raw_ledger)
    except (TypeError, ValueError):
        ledger = 0
    contract = event.get("contractId", event.get("contract_id", ""))
    tx_hash = event.get(
        "txHash", event.get("tx_hash", event.get("transactionHash", ""))
    )
    return (
        ledger,
        index,
        str(contract or ""),
        event_kind(event),
        str(tx_hash or ""),
    )


def format_events(events: list) -> str:
    """Format events as a chronological table ordered by ledger."""
    if not events:
        return "0 events.\n"

    rows = sorted(
        (_event_row(index, event) for index, event in enumerate(events)),
        key=lambda row: (row[0], row[1]),
    )
    headers = ("ledger", "contract", "event", "tx")
    table = [(str(row[0]), row[2] or "-", row[3], row[4] or "-") for row in rows]
    widths = [
        max(len(headers[col]), *(len(line[col]) for line in table))
        for col in range(len(headers))
    ]

    def line(values: tuple[str, ...]) -> str:
        return "  ".join(value.ljust(widths[col]) for col, value in enumerate(values)).rstrip()

    output = [line(headers), line(tuple("-" * width for width in widths))]
    output.extend(line(row) for row in table)
    output.append(f"{len(rows)} event(s).")
    return "\n".join(output) + "\n"


def parse_payload(payload: object) -> str:
    return format_events(extract_events(payload))


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description="Decode Soroban RPC getEvents JSON into a chronological table."
    )
    parser.add_argument(
        "path",
        nargs="?",
        default="-",
        help="getEvents JSON file, or '-' / omitted for stdin",
    )
    args = parser.parse_args(argv)

    try:
        if args.path == "-":
            raw = sys.stdin.read()
        else:
            raw = Path(args.path).read_text(encoding="utf-8")
    except OSError as exc:
        print(f"error: cannot read {args.path}: {exc}", file=sys.stderr)
        return 1

    try:
        payload = json.loads(raw)
    except json.JSONDecodeError as exc:
        print(f"error: malformed JSON: {exc}", file=sys.stderr)
        return 1

    try:
        print(parse_payload(payload), end="")
    except ValueError as exc:
        print(f"error: {exc}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
