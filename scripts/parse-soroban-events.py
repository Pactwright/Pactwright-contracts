#!/usr/bin/env python3
"""Decode a Soroban RPC `getEvents` JSON response into a pact lifecycle table.

ROADMAP XC-27 (issue #226).

    python3 scripts/parse-soroban-events.py [FILE|-]

Reads a `getEvents` JSON-RPC response (or its bare `result` object) from FILE, or from stdin
when FILE is omitted or `-`, and prints one row per event in ledger order: ledger, contract
ID, event kind and transaction hash. A `pact` event is named by its second topic
(`opened`, `verdict`, `settled`, `meter_closed`, `released`, `verifier_set` — docs/EVENTS.md);
events from any other contract, such as the USDC SAC `transfer` entries in the same
invocation, are named by their first topic so they can be told apart. Topics are decoded
from base64 XDR `ScVal`s; payloads are not decoded, only counted.

Offline: no RPC call, no network, Python 3 standard library only.

Exit codes: 0 decoded (an empty `events` array prints a zero summary and exits 0); 1 the
input is not valid JSON, not a `getEvents` response, or a topic cannot be decoded; 2 the
input file cannot be read.
"""

import argparse
import base64
import binascii
import json
import sys
from pathlib import Path

BASE32_ALPHABET = "ABCDEFGHIJKLMNOPQRSTUVWXYZ234567"
STRKEY_VERSION = {"G": 6 << 3, "C": 2 << 3}
COLUMNS = ("Ledger", "Contract", "Event", "Tx")


class InputError(ValueError):
    """The JSON is not a getEvents response this tool can read."""


class XdrError(ValueError):
    """A topic is not a well-formed base64 ScVal."""


class Reader:
    """Minimal big-endian XDR reader; every read is bounds-checked and fails closed."""

    def __init__(self, data):
        self.data = data
        self.pos = 0

    def remaining(self):
        return len(self.data) - self.pos

    def take(self, count):
        if count < 0 or count > self.remaining():
            raise XdrError(
                "truncated XDR: need %d byte(s) at offset %d, have %d"
                % (count, self.pos, self.remaining())
            )
        chunk = self.data[self.pos:self.pos + count]
        self.pos += count
        return chunk

    def u32(self):
        return int.from_bytes(self.take(4), "big")

    def i32(self):
        return int.from_bytes(self.take(4), "big", signed=True)

    def u64(self):
        return int.from_bytes(self.take(8), "big")

    def i64(self):
        return int.from_bytes(self.take(8), "big", signed=True)

    def opaque(self):
        length = self.u32()
        data = self.take(length)
        padding = (-length) % 4
        if padding:
            self.take(padding)
        return data


def _crc16_xmodem(data):
    crc = 0
    for byte in data:
        crc ^= byte << 8
        for _ in range(8):
            if crc & 0x8000:
                crc = ((crc << 1) ^ 0x1021) & 0xFFFF
            else:
                crc = (crc << 1) & 0xFFFF
    return crc


def _base32(data):
    out = []
    buffer = 0
    bits = 0
    for byte in data:
        buffer = (buffer << 8) | byte
        bits += 8
        while bits >= 5:
            out.append(BASE32_ALPHABET[(buffer >> (bits - 5)) & 31])
            bits -= 5
    if bits:
        out.append(BASE32_ALPHABET[(buffer << (5 - bits)) & 31])
    return "".join(out)


def _strkey(version, payload):
    body = bytes([version]) + payload
    checksum = _crc16_xmodem(body)
    return _base32(body + checksum.to_bytes(2, "little"))


def decode_scval(reader):
    """Decode one ScVal and return `(kind, value)`; unknown tags raise XdrError."""
    tag = reader.u32()
    if tag == 0:
        return "bool", reader.u32() != 0
    if tag == 1:
        return "void", None
    if tag == 2:
        return "error", reader.u32()
    if tag == 3:
        return "u32", reader.u32()
    if tag == 4:
        return "i32", reader.i32()
    if tag == 5:
        return "u64", reader.u64()
    if tag == 6:
        return "i64", reader.i64()
    if tag == 7:
        return "timepoint", reader.u64()
    if tag == 8:
        return "duration", reader.u64()
    if tag == 9:
        hi, lo = reader.u64(), reader.u64()
        return "u128", (hi << 64) | lo
    if tag == 10:
        hi, lo = reader.i64(), reader.u64()
        return "i128", (hi << 64) | lo
    if tag == 13:
        return "bytes", reader.opaque()
    if tag == 14:
        return "string", reader.opaque().decode("utf-8", "replace")
    if tag == 15:
        return "symbol", reader.opaque().decode("utf-8", "replace")
    if tag == 16:
        if reader.u32() == 0:
            return "vec", []
        count = reader.u32()
        if count > reader.remaining():
            raise XdrError("ScVec declares %d elements but only %d byte(s) remain" % (count, reader.remaining()))
        return "vec", [decode_scval(reader)[1] for _ in range(count)]
    if tag == 17:
        if reader.u32() == 0:
            return "map", {}
        count = reader.u32()
        if count * 8 > reader.remaining():
            raise XdrError("ScMap declares %d entries but only %d byte(s) remain" % (count, reader.remaining()))
        values = {}
        for _ in range(count):
            _, key = decode_scval(reader)
            _, value = decode_scval(reader)
            values[key if isinstance(key, str) else _display(key)] = value
        return "map", values
    if tag == 18:
        address_type = reader.u32()
        if address_type == 0:
            # AccountId is a union of its own: PUBLIC_KEY_TYPE_ED25519 = 0, then the 32-byte key.
            if reader.u32() != 0:
                raise XdrError("unsupported public key type in account address")
            return "address", _strkey(STRKEY_VERSION["G"], reader.take(32))
        if address_type == 1:
            return "address", _strkey(STRKEY_VERSION["C"], reader.take(32))
        raise XdrError("unsupported ScAddress type %d" % address_type)
    raise XdrError("unsupported ScVal type %d" % tag)


def _display(value):
    if isinstance(value, bool):
        return "true" if value else "false"
    if value is None:
        return "void"
    if isinstance(value, bytes):
        return value.hex() if value else "(empty)"
    if isinstance(value, str):
        return value
    if isinstance(value, int):
        return str(value)
    if isinstance(value, dict):
        return "{%s}" % ", ".join("%s: %s" % (key, _display(item)) for key, item in value.items())
    if isinstance(value, (list, tuple)):
        return "[%s]" % ", ".join(_display(item) for item in value)
    return json.dumps(value, default=str)


def decode_topic(text):
    """Decode one base64 topic ScVal into its printable form."""
    try:
        raw = base64.b64decode(text, validate=True)
    except (binascii.Error, ValueError) as exc:
        raise XdrError("topic is not valid base64: %s" % exc)
    if not raw:
        raise XdrError("topic decodes to zero bytes")
    reader = Reader(raw)
    _, value = decode_scval(reader)
    if reader.remaining():
        raise XdrError("%d trailing byte(s) after the topic ScVal" % reader.remaining())
    return _display(value)


class Row:
    __slots__ = ("ledger", "contract", "kind", "tx", "event_id", "index")

    def __init__(self, ledger, contract, kind, tx, event_id, index):
        self.ledger = ledger
        self.contract = contract
        self.kind = kind
        self.tx = tx
        self.event_id = event_id
        self.index = index


def parse_events(payload):
    """Return the events of a getEvents response as rows in ledger order.

    Rows are sorted by ledger, then by the RPC event `id` when present (it carries the
    event's position in the ledger), then by their original position in the input, so an
    out-of-order response still prints chronologically.
    """
    if not isinstance(payload, dict):
        raise InputError("top-level JSON value is not an object")
    result = payload["result"] if "result" in payload else payload
    if not isinstance(result, dict):
        raise InputError("`result` is not an object")
    if "events" not in result:
        raise InputError("no `events` array: this is not a getEvents result")
    events = result["events"]
    if not isinstance(events, list):
        raise InputError("`events` is not an array")

    rows = []
    for index, event in enumerate(events):
        if not isinstance(event, dict):
            raise InputError("events[%d] is not an object" % index)
        ledger = event.get("ledger")
        if isinstance(ledger, bool) or not isinstance(ledger, int):
            raise InputError("events[%d].ledger is missing or not an integer" % index)
        topics = event["topics"] if "topics" in event else event.get("topic")
        if not isinstance(topics, list) or not all(isinstance(topic, str) for topic in topics):
            raise InputError("events[%d] has no topic array of base64 strings" % index)
        try:
            decoded = [decode_topic(topic) for topic in topics]
        except XdrError as exc:
            raise XdrError("events[%d] (ledger %d): %s" % (index, ledger, exc))
        if len(decoded) >= 2 and decoded[0] == "pact":
            kind = decoded[1]
        elif decoded:
            kind = decoded[0]
        else:
            kind = "unknown"
        contract = event.get("contractId")
        tx = event.get("txHash")
        event_id = event.get("id")
        rows.append(Row(
            ledger,
            contract if isinstance(contract, str) and contract else "-",
            kind,
            tx if isinstance(tx, str) and tx else "-",
            event_id if isinstance(event_id, str) else "",
            index,
        ))
    rows.sort(key=lambda row: (row.ledger, row.event_id, row.index))
    return rows


def render_table(rows):
    table = [[str(row.ledger), row.contract, row.kind, row.tx] for row in rows]
    widths = [len(column) for column in COLUMNS]
    for line in table:
        for i, cell in enumerate(line):
            widths[i] = max(widths[i], len(cell))

    def format_line(cells):
        return "  ".join(cell.ljust(widths[i]) for i, cell in enumerate(cells)).rstrip()

    lines = [format_line(COLUMNS), "  ".join("-" * width for width in widths)]
    lines.extend(format_line(line) for line in table)
    return "\n".join(lines)


def render_summary(rows):
    if not rows:
        return "0 events: the response has an empty `events` array."
    counts = {}
    for row in rows:
        counts[row.kind] = counts.get(row.kind, 0) + 1
    ordered = sorted(counts.items(), key=lambda item: (-item[1], item[0]))
    return "%d event(s), ledgers %d-%d: %s" % (
        len(rows), rows[0].ledger, rows[-1].ledger,
        ", ".join("%s %d" % (kind, count) for kind, count in ordered),
    )


def main(argv=None):
    parser = argparse.ArgumentParser(
        description="Decode a Soroban RPC getEvents JSON response into a ledger/contract/event/tx table."
    )
    parser.add_argument(
        "input", nargs="?", default="-",
        help="getEvents JSON file, or - to read stdin (default)",
    )
    args = parser.parse_args(argv)

    if args.input == "-":
        source = "stdin"
        text = sys.stdin.read()
    else:
        source = args.input
        try:
            text = Path(args.input).read_text(encoding="utf-8")
        except OSError as exc:
            print("error: cannot read %s: %s" % (source, exc), file=sys.stderr)
            return 2
    if not text.strip():
        print("error: empty input on %s (expected a getEvents JSON response)" % source, file=sys.stderr)
        return 1
    try:
        payload = json.loads(text)
    except json.JSONDecodeError as exc:
        print("error: invalid JSON in %s: %s" % (source, exc), file=sys.stderr)
        return 1
    try:
        rows = parse_events(payload)
    except (InputError, XdrError) as exc:
        print("error: %s: %s" % (source, exc), file=sys.stderr)
        return 1

    if rows:
        print(render_table(rows))
    print(render_summary(rows))
    return 0


if __name__ == "__main__":
    sys.exit(main())
