"""Offline behavior checks. No listening socket, agent, or real telemetry required."""
import io
import json
import tempfile
import unittest
from collections import Counter
from pathlib import Path
from types import SimpleNamespace

from skill_meter import Receiver, open_meter, ratio, score


def record(name="pdf", mode="implicit", turn="turn1", conversation="conv1", plugin=""):
    fields = {
        "event.name": "codex.skill_invocation", "conversation.id": conversation,
        "turn.id": turn, "skill.name": name, "skill.scope": "user",
        "skill.invocation_type": mode, "skill.plugin_id": plugin,
        "user.id": "sensitive-id", "prompt": "private-text",
    }
    return {"timeUnixNano": "1746000000000000000", "attributes": [
        {"key": k, "value": {"stringValue": v}} for k, v in fields.items()
    ]}


class Wire:
    def __init__(self, data):
        self.raw = io.BytesIO(data)
        self.response = bytearray()

    def makefile(self, *args):
        return self.raw

    def sendall(self, data):
        self.response.extend(data)


class MeterTests(unittest.TestCase):
    def setUp(self):
        root = tempfile.TemporaryDirectory()
        self.addCleanup(root.cleanup)
        self.path = Path(root.name) / "meter.sqlite3"
        self.server = SimpleNamespace(route="/isolated/v1/logs", dbpath=self.path, counts=Counter())
        self.db = open_meter(self.path)
        self.addCleanup(self.db.close)

    def send(self, records, path="/isolated/v1/logs"):
        body = json.dumps({"resourceLogs": [{"scopeLogs": [{"logRecords": records}]}]}).encode()
        request = (f"POST {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\n"
                   f"Content-Length: {len(body)}\r\n\r\n").encode() + body
        wire = Wire(request)
        Receiver(wire, ("127.0.0.1", 10000), self.server)
        return int(wire.response.split()[1])

    def count(self):
        return self.db.execute("SELECT count(*) FROM activation").fetchone()[0]

    def test_retry_and_both_triggers(self):
        for _ in range(3):
            self.assertEqual(self.send([record(), record(mode="explicit")]), 200)
        self.assertEqual(self.count(), 1)
        self.assertEqual(self.db.execute("SELECT modes FROM activation").fetchone()[0], 3)

    def test_scopes_and_turns(self):
        self.send([record(), record(turn="turn2"), record(conversation="other"),
                   record(plugin="tools"), record(name="html")])
        self.assertEqual(self.count(), 5)

    def test_only_native_skill_events(self):
        read = record()
        read["attributes"][0]["value"]["stringValue"] = "codex.tool_result"
        self.send([read, record(turn=""), record(mode="other"), record(name="")])
        self.assertEqual(self.count(), 0)
        self.assertEqual(self.server.counts["invalid"], 3)

    def test_no_raw_fields_saved(self):
        self.send([record()])
        raw = self.path.read_bytes()
        for private in (b"private-text", b"sensitive-id", b"conv1", b"turn1"):
            self.assertNotIn(private, raw)

    def test_unknown_route(self):
        self.assertEqual(self.send([record()], "/v1/logs"), 404)
        self.assertEqual(self.count(), 0)

    def test_scoring(self):
        csv = self.path.with_suffix(".csv")
        rows = "task,skill,expected,outcome\n1,pdf,yes,auto\n2,pdf,yes,none\n3,pdf,no,auto\n" \
               "4,pdf,no,none\n5,pdf,yes,manual\n6,pdf,yes,unknown\n"
        csv.write_text(rows)
        self.assertEqual(score(csv)["pdf"], dict(TP=1, TN=1, FP=1, FN=1, manual=1, unknown=1))
        self.assertEqual(ratio(0, 0), "未知")
        csv.write_text(rows+"1,pdf,yes,auto\n")
        with self.assertRaises(ValueError):
            score(csv)


if __name__ == "__main__":
    unittest.main()
