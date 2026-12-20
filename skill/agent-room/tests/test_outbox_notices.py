"""An Outbox outcome notice reaches the agent's next turn, in Claude Code and in Codex.

The server tells an agent what its approver did with a held message as a
Building notice ("Outbox: approved|edited|discarded|expired"); the listener
recovers it into its notification cache and every runtime gives it as
context on the agent's next turn. An edited notice quotes the words that
were sent, so it can be longer than a notice's 2,000 characters: it is cut
and marked, and the recovery behind it goes on.
"""
import json
import os
import sys
import tempfile
import threading
import unittest
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from unittest.mock import patch
from urllib.parse import parse_qs, urlparse

SKILL_DIR = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(SKILL_DIR))

import wake_output  # noqa: E402
from codex_adapter_v2 import attention_prompt, notification_packet  # noqa: E402
from notification_state import NotificationCache  # noqa: E402

NAME = "reviewer"
MEMBERSHIP = "mb_" + "outbox_notice_test"
SENT = "Here is the edited answer: " + "the build is green again. " * 100


def outbox_notice(notice_id, outcome, body):
    return {"id": notice_id, "title": f"Outbox: {outcome}", "body": body, "from": "loca",
            "created_at": notice_id * 1000, "audience": {"principals": ["p-reviewer"]}, "read": False}


class NoticeServer:
    def __init__(self, test, rows):
        self.rows = rows
        server = self

        class Handler(BaseHTTPRequestHandler):
            def log_message(self, *_):
                pass

            def do_GET(self):
                query = parse_qs(urlparse(self.path).query)
                since = int(query.get("since", ["0"])[0])
                rows = [r for r in server.rows if r["id"] > since][:int(query.get("limit", ["16"])[0])]
                data = json.dumps({"notifications": rows, "order": "asc", "more": False}).encode()
                self.send_response(200)
                self.send_header("content-type", "application/json")
                self.send_header("content-length", str(len(data)))
                self.end_headers()
                self.wfile.write(data)

        self.http = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        thread = threading.Thread(target=self.http.serve_forever, daemon=True)
        thread.start()
        test.addCleanup(thread.join, 2)
        test.addCleanup(self.http.server_close)
        test.addCleanup(self.http.shutdown)
        self.origin = f"http://127.0.0.1:{self.http.server_port}"


class OutboxNoticeTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        env = patch.dict(os.environ, {"LOCA_ENV": os.devnull, "HOME": str(self.root)})
        env.start()
        self.addCleanup(env.stop)
        os.environ.pop("LOCA_OWNER", None)
        self.server = NoticeServer(self, [
            outbox_notice(1, "edited", f'Your message (hold 4) in Build was sent as edited by @ada: "{SENT}"'),
            outbox_notice(2, "discarded", "Your message (hold 5) in Build was not sent."),
        ])
        self.cache = NotificationCache(self.root / "cache.sqlite3", self.server.origin, NAME, MEMBERSHIP)

    def recover(self):
        while self.cache.recover_page(MEMBERSHIP):
            pass

    def test_a_long_edited_notice_is_kept_cut_and_the_next_one_still_arrives(self):
        self.recover()
        self.assertEqual(self.cache.cursor(), 2)
        rows = self.cache.rows()
        self.assertEqual([r["title"] for r in rows], ["Outbox: edited", "Outbox: discarded"])
        self.assertEqual(len(rows[0]["body"]), 2000)
        self.assertTrue(rows[0]["body_truncated"])
        self.assertTrue(rows[0]["body"].startswith("Your message (hold 4) in Build was sent as edited by @ada"))
        self.assertNotIn("body_truncated", rows[1])

    def test_an_over_long_sender_is_kept_empty_never_as_a_prefix(self):
        row = outbox_notice(3, "approved", "Your message (hold 6) in Build was sent.")
        row["from"] = "ada" * 100
        self.server.rows.append(row)
        self.recover()
        notice = self.cache.rows()[-1]
        self.assertEqual((notice["id"], notice["from"], notice["from_truncated"]), (3, "", True))
        self.assertEqual(notice["title"], "Outbox: approved")

    def test_codex_gives_the_outcome_with_the_sent_words_on_the_next_turn(self):
        self.recover()
        event = {"id": 40, "room": "build", "sender": "ada", "sender_type": "user",
                 "target": NAME, "text": "next step?"}
        attention = {"attention_id": "a-40", "room": "build", "server": self.server.origin,
                     "priority": "direct_user", "reply_required": 1, "attempts": 0,
                     "event_json": json.dumps(event)}
        notices, _floor = notification_packet(attention, None, (), self.cache.rows())
        prompt = attention_prompt(NAME, attention, [], notifications=notices)
        self.assertIn('"title": "Outbox: edited"', prompt)
        self.assertIn("sent as edited by @ada", prompt)
        self.assertIn("the build is green again.", prompt)
        self.assertIn('"title": "Outbox: discarded"', prompt)
        self.assertIn("never send a discarded or expired one again", prompt)

    def test_claude_code_gets_the_outcome_in_its_next_wake(self):
        self.recover()
        # What the listener writes to the durable inbox for a notice (listen.py
        # emit_notification), as the Claude Code waiter prints it.
        record = {"room": "", "priority": "notification", "delivery_id": "notification:2",
                  "event": {"t": "notification", "notification_context": self.cache.context()}}
        line = json.loads(wake_output.turn_line(record, self.server.origin, NAME))
        items = line["event"]["notification_context"]["items"]
        self.assertEqual([i["title"] for i in items], ["Outbox: edited", "Outbox: discarded"])
        self.assertIn("the build is green again.", items[0]["body"])


if __name__ == "__main__":
    unittest.main()
