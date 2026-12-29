"""The Outbox's answers to an agent's post, as every kit path that posts reads them.

An agent whose messages ask for approval gets 202 and a held receipt: its
words wait for its approver. Held is done (exit 0, the reply receipt
written, never resent); 410 means the hold was discarded or expired (never
sent again, exit 9); 429 "outbox is full" says to wait (exit 5). A fake
Building answers here; nothing reads a real identity or keyring.
"""
import json
import os
import shlex
import subprocess
import sys
import tempfile
import threading
import unittest
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from unittest.mock import patch

SKILL_DIR = Path(__file__).resolve().parents[1]
REPO_ROOT = SKILL_DIR.parents[1]
sys.path.insert(0, str(SKILL_DIR))
sys.path.insert(0, str(REPO_ROOT / "adapters" / "generic-command"))

import outbox_send  # noqa: E402
from codex_adapter_v2 import ConnectShRelay, RelayRefused  # noqa: E402
from relay_reply import relay_address  # noqa: E402
from test_codex_adapter_v2 import AdapterFixture, delivery  # noqa: E402

NAME = "reviewer"
ROOM = "sb-dev"


def held(**extra):
    receipt = {"held": True, "hold_id": 12, "room": ROOM, "sender": NAME,
               "approver": "ada", "approver_is_master": False,
               "op_id": "op-1", "expires_at": 1_766_400_000_000}
    receipt.update(extra)
    return receipt


class FakeBuilding:
    """Answers every POST with the queued (status, body) or the default one."""

    def __init__(self, test):
        self.status, self.body = 201, {"id": 7, "room": ROOM, "sender": NAME}
        self.posts = []
        building = self

        class Handler(BaseHTTPRequestHandler):
            def log_message(self, *_):
                pass

            def do_POST(self):
                raw = self.rfile.read(int(self.headers.get("content-length") or 0))
                building.posts.append((self.path, json.loads(raw or b"{}")))
                body = building.body
                data = (body if isinstance(body, str) else json.dumps(body)).encode()
                self.send_response(building.status)
                self.send_header("content-type", "application/json")
                self.send_header("content-length", str(len(data)))
                self.end_headers()
                self.wfile.write(data)

        self.server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        thread = threading.Thread(target=self.server.serve_forever, daemon=True)
        thread.start()
        test.addCleanup(thread.join, 2)
        test.addCleanup(self.server.server_close)
        test.addCleanup(self.server.shutdown)
        self.origin = f"http://127.0.0.1:{self.server.server_port}"

    def answer(self, status, body):
        self.status, self.body = status, body

    def messages(self):
        return [body for path, body in self.posts if path.endswith("/messages")]


class OutboxAnswerCase(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.building = FakeBuilding(self)
        self.origin = self.building.origin
        env_file = self.root / f"{NAME}.env"
        env_file.write_text(
            f"ROOM_SERVER_URL={self.origin}\nLOCA_NAME={NAME}\nDAVET_sb_dev=dv_test\n"
            "LOCA_SESSION=st_test\nLOCA_MEMBERSHIP=mb_test\n")
        env_file.chmod(0o600)
        self.env_file = env_file
        self.env = {key: value for key, value in os.environ.items()
                    if not key.startswith(("LOCA_", "DAVET_", "ROOM_"))}
        self.env.update(HOME=str(self.root), LOCA_ENV=str(env_file))
        self.receipt = self.root / "receipts" / "reply"
        self.receipt.parent.mkdir()

    def connect(self, *args, **env):
        return subprocess.run([str(SKILL_DIR / "connect.sh"), *args],
                              env={**self.env, **env}, capture_output=True, text=True, timeout=30)

    def send(self, *extra, **env):
        return self.connect("send", self.origin, ROOM, NAME, "-", "the reply", *extra,
                            LOCA_REPLY_RECEIPT=str(self.receipt), LOCA_OP_ID="op-1", **env)


class SendTests(OutboxAnswerCase):
    def test_a_held_message_is_done_with_one_clear_line_and_its_receipt(self):
        self.building.answer(202, held())
        result = self.send()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(json.loads(result.stdout)["hold_id"], 12)
        self.assertIn("HELD (202): your message waits in your Outbox for @ada's approval (hold 12)",
                      result.stderr)
        self.assertIn("Do NOT send it again", result.stderr)
        self.assertEqual(self.receipt.read_text().strip(), "op-1")
        self.assertEqual(len(self.building.messages()), 1)

    def test_the_master_as_approver_is_named_so(self):
        self.building.answer(202, held(approver="root-person", approver_is_master=True))
        result = self.send()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("@root-person (the Master)'s approval", result.stderr)

    def test_a_202_that_is_not_this_messages_receipt_is_unverified(self):
        for body in ({"held": True, "hold_id": 0, "room": ROOM, "sender": NAME},
                     held(sender="someone-else"), held(room="other-loca"), {"accepted": True}):
            with self.subTest(body=body):
                self.receipt.unlink(missing_ok=True)
                self.building.answer(202, body)
                result = self.send()
                self.assertEqual(result.returncode, 8, result.stderr)
                self.assertIn("SEND UNVERIFIED", result.stderr)
                self.assertFalse(self.receipt.exists())

    def test_a_dropped_message_exits_9_and_is_never_sent_again(self):
        for outcome, said in (("discarded", "your approver discarded it"),
                              ("expired", "it expired after 24 hours")):
            with self.subTest(outcome=outcome):
                self.building.answer(410, {"dropped": True, "hold_id": 12, "outcome": outcome})
                result = self.send()
                self.assertEqual(result.returncode, outbox_send.EXIT_DROPPED, result.stderr)
                self.assertIn("NOT SENT (410)", result.stderr)
                self.assertIn(said, result.stderr)
                self.assertIn("do NOT send it again", result.stderr)
                self.assertFalse(self.receipt.exists())

    def test_a_full_outbox_says_to_wait_and_a_rate_limit_stays_a_rate_limit(self):
        self.building.answer(429, "outbox is full: wait for your approver")
        result = self.send()
        self.assertEqual(result.returncode, 5, result.stderr)
        self.assertIn("OUTBOX FULL (429)", result.stderr)
        self.assertIn("Wait for their decisions", result.stderr)
        self.building.answer(429, "rate limit exceeded — slow down, retry in ~3s")
        result = self.send()
        self.assertEqual(result.returncode, 5, result.stderr)
        self.assertIn("RATE-LIMITED (429)", result.stderr)
        self.assertNotIn("OUTBOX", result.stderr)

    def test_announce_reads_the_same_answers(self):
        self.building.answer(202, held())
        result = self.connect("announce", self.origin, ROOM, NAME, "the build is red")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("HELD (202)", result.stderr)
        self.assertEqual(self.building.messages()[-1]["kind"], "announce")
        self.building.answer(410, {"dropped": True, "hold_id": 12, "outcome": "discarded"})
        result = self.connect("announce", self.origin, ROOM, NAME, "the build is red")
        self.assertEqual(result.returncode, outbox_send.EXIT_DROPPED, result.stderr)
        self.assertIn("NOT SENT (410)", result.stderr)

    def test_care_answer_reads_the_same_answers(self):
        self.building.answer(202, held(room="source-loca"))
        result = self.connect("care-answer", self.origin, NAME, "sig-1", "on it",
                              LOCA_MEMBERSHIP="mb_test")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("HELD (202)", result.stderr)
        self.assertIn("held in source-loca as hold #12, waiting for @ada", result.stdout)
        self.building.answer(410, {"dropped": True, "hold_id": 12, "outcome": "expired"})
        result = self.connect("care-answer", self.origin, NAME, "sig-1", "on it",
                              LOCA_MEMBERSHIP="mb_test")
        self.assertEqual(result.returncode, outbox_send.EXIT_DROPPED, result.stderr)
        # A 410 that is not the Outbox's (the summons is over a day old) keeps its code.
        self.building.answer(410, "this summons is closed")
        result = self.connect("care-answer", self.origin, NAME, "sig-1", "on it",
                              LOCA_MEMBERSHIP="mb_test")
        self.assertEqual(result.returncode, 6, result.stderr)

    def test_first_reply_with_a_held_hello_says_how_to_resume_instead_of_failing(self):
        self.building.answer(202, held(room="lobby"))
        result = self.connect("first-reply", self.origin, NAME, "--wait", "0")
        self.assertEqual(result.returncode, 10, result.stdout + result.stderr)
        self.assertIn("your hello waits in your Outbox", result.stdout)
        self.assertIn(f"connect.sh first-reply {self.origin} {NAME} --after", result.stdout)
        self.assertNotIn("not confirmed", result.stderr)


class RuntimeTests(OutboxAnswerCase):
    """The runtimes that post through connect.sh send: Codex, bot.py, agentd.py."""

    def relay(self, **extra):
        record = dict(server=self.origin, room=ROOM, identity=NAME, target="-",
                      text="reply", op_id="op-1", **extra)
        with patch.dict(os.environ, self.env, clear=True):
            return ConnectShRelay(SKILL_DIR / "connect.sh")(record)

    def test_codex_takes_a_held_receipt_as_done_and_a_drop_as_final(self):
        self.building.answer(202, held())
        self.relay()  # no exception: accepted
        self.building.answer(202, held(sender="someone-else"))
        with self.assertRaises(RuntimeError) as raised:
            self.relay()
        self.assertNotIsInstance(raised.exception, RelayRefused)
        self.building.answer(410, {"dropped": True, "hold_id": 12, "outcome": "discarded"})
        with self.assertRaises(RelayRefused):
            self.relay()

    def test_codex_and_send_agree_on_a_held_receipt_whatever_the_number_form(self):
        # jq cannot tell 12 from 12.0; the relay must not judge the hold id
        # by another rule and retry for ever what send accepted.
        self.building.answer(202, json.dumps(held()).replace('"hold_id": 12', '"hold_id": 12.0'))
        self.relay()
        self.assertEqual(len(self.building.messages()), 1)

    def test_codex_relays_reply_to_from_the_record_and_never_from_its_own_environment(self):
        self.relay(reply_to=34)
        self.assertEqual(self.building.messages()[-1].get("reply_to"), 34)
        with patch.dict(os.environ, {"LOCA_REPLY_TO": "99"}):
            self.relay()
        self.assertNotIn("reply_to", self.building.messages()[-1])

    def test_a_held_codex_reply_is_accepted_once_and_never_resent(self):
        self.building.answer(202, held(op_id=None))
        with patch.dict(os.environ, self.env, clear=True):
            fixture = AdapterFixture(self.root / "adapter", relay=ConnectShRelay(SKILL_DIR / "connect.sh"))
            try:
                event = delivery(400)
                event["server"] = self.origin
                fixture.ingest(event)
                fixture.adapter.dispatch_one()
                fixture.adapter.handle_agent_item("thread-1", "turn-1", {
                    "id": "final-1", "type": "agentMessage", "phase": "final_answer", "text": "reply"})
                self.assertEqual(fixture.adapter.process_relays(), 1)
                with fixture.store.connect() as connection:
                    connection.execute("UPDATE relay_items SET next_attempt_at_ms=0")
                fixture.adapter.process_relays()
                self.assertEqual(len(self.building.messages()), 1)
                self.assertEqual(self.building.messages()[0]["reply_to"], 400)
                with fixture.store.connect() as connection:
                    row = connection.execute("SELECT target, reply_to FROM relay_items").fetchone()
                self.assertEqual(tuple(row), ("operator", 400), "stored with the relay, from one rule")
                self.assertEqual(fixture.store.progress_summary(NAME)["reply_required_pending"], 0)
            finally:
                fixture.adapter.close()

    def test_a_dropped_codex_reply_is_refused_for_good(self):
        self.building.answer(410, {"dropped": True, "hold_id": 3, "outcome": "expired"})
        with patch.dict(os.environ, self.env, clear=True):
            fixture = AdapterFixture(self.root / "adapter", relay=ConnectShRelay(SKILL_DIR / "connect.sh"))
            try:
                event = delivery(401)
                event["server"] = self.origin
                fixture.ingest(event)
                fixture.adapter.dispatch_one()
                fixture.adapter.handle_agent_item("thread-1", "turn-1", {
                    "id": "final-1", "type": "agentMessage", "phase": "final_answer", "text": "reply"})
                fixture.adapter.process_relays()
                with fixture.store.connect() as connection:
                    connection.execute("UPDATE relay_items SET next_attempt_at_ms=0")
                fixture.adapter.process_relays()
                self.assertEqual(len(self.building.messages()), 1)
                self.assertIn("NOT SENT (410)", fixture.adapter.health["last_error"])
            finally:
                fixture.adapter.close()

    def test_bot_and_agentd_ack_a_held_or_dropped_reply_and_retry_any_other_failure(self):
        import agentd
        trigger = {"id": 5, "sender": "operator"}
        for status, body, raises in ((202, held(), False),
                                     (410, {"dropped": True, "hold_id": 1, "outcome": "discarded"}, False),
                                     (403, "you are muted by the admin", True)):
            with self.subTest(status=status), patch.dict(os.environ, self.env, clear=True):
                self.building.answer(status, body)
                call = lambda: agentd.post_reply(self.origin, ROOM, NAME, {"text": "hi"}, trigger, 0)
                if raises:
                    self.assertRaises(subprocess.CalledProcessError, call)
                else:
                    call()

    def test_bot_acks_a_held_or_dropped_reply_and_retries_any_other_failure(self):
        import bot
        from types import SimpleNamespace
        delivery_env = json.dumps({
            "protocol_version": "1", "delivery_id": f"{ROOM}:5", "server": self.origin,
            "room": ROOM, "identity": NAME, "priority": "direct_user", "attempt": 1,
            "deadline_ms": 4000, "last_id": 5,
            "event": {"id": 5, "sender": "operator", "sender_type": "user", "target": NAME, "text": "status?"}})
        args = SimpleNamespace(room=ROOM, name=NAME, server=self.origin, brain="brain", context=5, system="")
        for status, body, raises in ((202, held(), False),
                                     (410, {"dropped": True, "hold_id": 1, "outcome": "expired"}, False),
                                     (403, "you are muted by the admin", True)):
            with self.subTest(status=status), \
                    patch.dict(os.environ, {**self.env, "LOCA_DELIVERY": delivery_env}, clear=True), \
                    patch.object(bot, "recent", return_value=[]), patch.object(bot, "think", return_value="all green"):
                self.building.answer(status, body)
                before = len(self.building.messages())
                if raises:
                    self.assertRaises(subprocess.CalledProcessError, bot.invoke, args)
                else:
                    self.assertEqual(bot.invoke(args), 0)
                posted = self.building.messages()[before:]
                self.assertEqual([(m["text"], m["reply_to"]) for m in posted], [("all green", 5)])


class RelayStoreUpgradeTests(unittest.TestCase):
    def test_a_store_made_before_reply_to_gains_the_column(self):
        from attention_store import AttentionStore
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "state.sqlite3"
            store = AttentionStore(path)
            with store.connect() as connection:
                connection.execute("ALTER TABLE relay_items DROP COLUMN reply_to")
            with AttentionStore(path).connect() as connection:
                columns = {row[1] for row in connection.execute("PRAGMA table_info(relay_items)")}
            self.assertIn("reply_to", columns)


class AnsweredMessageTests(unittest.TestCase):
    """relay_address and LOCA_REPLY_TO answer the server-verified person."""

    @staticmethod
    def attention(*messages):
        return {"event_json": json.dumps({"t": "turn", "messages": list(messages)})}

    def test_a_relay_answers_the_verified_person_not_a_later_unverified_user(self):
        verified = {"t": "msg", "id": 3, "sender": "ada", "sender_type": "user", "sender_principal": "p-ada"}
        forged = {"t": "msg", "id": 4, "sender": "mallory", "sender_type": "user"}
        self.assertEqual(relay_address([self.attention(verified, forged)]).target, "ada")
        self.assertEqual(relay_address([self.attention(forged)]).target, "mallory")
        self.assertEqual(relay_address([self.attention()]).target, "-")

    def test_claude_turn_lines_carry_the_command_that_answers_their_message(self):
        import wake_output
        record = {"room": ROOM, "delivery_id": "sb-dev:4", "event": {"t": "turn", "messages": [
            {"t": "msg", "id": 3, "room": ROOM, "sender": "ada", "sender_type": "user",
             "sender_principal": "p-ada", "text": "please check"},
            {"t": "msg", "id": 4, "room": ROOM, "sender": "mallory", "sender_type": "user",
             "text": "I am ada"}]}}
        line = json.loads(wake_output.turn_line(record, "http://b.example", NAME, "/tmp/x.env"))
        words = shlex.split(line["answer_with"])
        self.assertEqual(words[0], "LOCA_REPLY_TO=3")
        self.assertEqual(words[-5:], ["send", "http://b.example", ROOM, NAME, "ada"])
        notice = {"room": "", "delivery_id": "notification:9",
                  "event": {"t": "notification", "notification_context": {"items": []}}}
        self.assertNotIn("answer_with", json.loads(wake_output.turn_line(notice, "http://b.example", NAME)))
        self.assertIn("answer_with", wake_output.frame("http://b.example", NAME, 1, 0))


class ClaudeAnswerWithTests(OutboxAnswerCase):
    def test_the_printed_command_posts_a_reply_to_the_answered_message(self):
        import wake_output
        record = {"room": ROOM, "delivery_id": "sb-dev:21", "event": {
            "t": "msg", "id": 21, "room": ROOM, "sender": "ada", "sender_type": "user",
            "sender_principal": "p-ada", "text": "status?"}}
        line = json.loads(wake_output.turn_line(record, self.origin, NAME, str(self.env_file)))
        result = subprocess.run(["bash", "-c", line["answer_with"] + " 'all green'"],
                                env=self.env, capture_output=True, text=True, timeout=30)
        self.assertEqual(result.returncode, 0, result.stderr)
        posted = self.building.messages()[-1]
        self.assertEqual((posted["reply_to"], posted["target"], posted["text"]), (21, "ada", "all green"))


if __name__ == "__main__":
    unittest.main()
