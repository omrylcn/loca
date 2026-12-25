"""What the server delivers to an agent reaches its model, in every runtime.

The server decides who a message is for (crates/server/src/ws.rs:
`msg_addresses`, then Live mode, the Lead and the mentat room). The kit must
reach the same answer wherever it decides on its own: the delivery priority,
the `--only-direct` policy, the Lobby rule and the REST backfill after an
outage. These tests pin each of those to the server's rule, and pin what the
Codex adapter shows its model for events that carry no message id.

Nothing here touches the real ~/.loca, a keyring or a real server.
"""

import inspect
import io
import json
import os
import subprocess
import sys
import tempfile
import threading
import time
import unittest
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from unittest import mock
from urllib.parse import urlparse


SKILL_DIR = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(SKILL_DIR))

import listen  # noqa: E402
import listen_addressing  # noqa: E402
from listen_addressing import DIRECT, EVERYONE  # noqa: E402
from attention_store import AttentionStore  # noqa: E402
from codex_adapter_v2 import ContextProvider, attention_prompt  # noqa: E402

SERVER = "https://loca.example"


def message(message_id, **fields):
    base = {
        "id": message_id,
        "room": "reviewer",
        "sender": "operator",
        "sender_type": "user",
        "text": "plain words",
        "ts": message_id,
    }
    base.update(fields)
    return base


def ingest(record, identity="worker"):
    """Run one listener delivery through the Codex attention store."""
    tmp = tempfile.TemporaryDirectory()
    root = Path(tmp.name)
    inbox = root / "inbox.jsonl"
    inbox.write_text(json.dumps(record, ensure_ascii=False) + "\n", encoding="utf-8")
    store = AttentionStore(root / "ledger.sqlite3")
    result = store.ingest_inbox(inbox, identity)
    pending = store.next_pending(identity)
    tmp.cleanup()
    return result, pending


def backfill(messages, name="worker", **state):
    response = io.BytesIO(json.dumps(messages).encode())
    with mock.patch.object(listen.urllib.request, "urlopen", return_value=response):
        pages = list(
            listen.backfill_pages(
                f"wss://loca.example/ws?room=reviewer&name={name}&filter=mentions",
                100,
                name,
                **state,
            )
        )
    return [m["id"] for _, page in pages for m in page]


class ReplyIsAddressedTests(unittest.TestCase):
    """Defect 1: the server delivers a reply to the agent as addressed to it
    (`reply_to_sender`); the kit treated it as nobody's business."""

    reply = message(301, text="yes, go ahead", reply_to=290, reply_to_sender="worker")

    def test_a_reply_from_a_person_is_a_direct_call(self):
        delivery = listen.make_delivery("reviewer", self.reply, "worker", SERVER)
        self.assertEqual(delivery["priority"], "direct_user")

    def test_a_reply_from_an_agent_is_an_agent_call(self):
        reply = dict(self.reply, sender="builder", sender_type="agent")
        delivery = listen.make_delivery("reviewer", reply, "worker", SERVER)
        self.assertEqual(delivery["priority"], "addressed_agent")

    def test_codex_turns_a_reply_into_an_attention_that_wants_an_answer(self):
        record = listen.make_delivery("reviewer", self.reply, "worker", SERVER)
        result, pending = ingest(record)
        self.assertEqual(result["inserted"], 1)
        self.assertEqual(result["context_only"], 0)
        self.assertEqual(pending["reply_required"], 1)

    def test_only_direct_keeps_a_reply_to_the_caretaker(self):
        reply = dict(self.reply, reply_to_sender="loca-care")
        self.assertTrue(
            listen.should_deliver_message(
                reply, skip_own="loca-care", only_direct="loca-care", current_lead=False
            )
        )

    def test_a_reply_to_someone_else_is_not_a_call(self):
        other = dict(self.reply, reply_to_sender="builder")
        self.assertFalse(
            listen.should_deliver_message(
                other, skip_own="worker", only_direct="worker", current_lead=False
            )
        )


class BackfillAgreesWithTheServerTests(unittest.TestCase):
    """Defect 2: REST backfill after an outage must keep what the server would
    have delivered, by the same rule the live path uses."""

    def test_backfill_recovers_a_reply_given_while_the_agent_was_away(self):
        reply = message(101, text="done, merged", reply_to=90, reply_to_sender="worker")
        self.assertEqual(backfill([reply]), [101])

    def test_backfill_does_not_take_all_in_an_announcement_as_a_call(self):
        rows = [
            message(101, kind="announce", text="@all release at five"),
            message(102, kind="announce", target="all", text="release at five"),
            message(103, text="@all standup"),
            message(104, kind="announce", target="worker", text="op assigned task #3 to @worker."),
        ]
        self.assertEqual(backfill(rows), [103, 104])

    def test_backfill_keeps_the_lead_and_mentat_share_and_never_replays_live(self):
        rows = [
            message(101, text="anyone around?"),
            message(102, sender="loca", text="the line moved"),
        ]
        self.assertEqual(backfill(rows), [])
        self.assertEqual(backfill(rows, is_lead=True), [101, 102])
        # The server's mentat_hears never counts the server's own lines.
        self.assertEqual(backfill(rows, mentat=True), [101])
        # Live is the table while it is on; an agent that was away was not
        # at it, so the recovery takes no Live input at all.
        self.assertNotIn("live", inspect.signature(listen.backfill_pages).parameters)


    def test_backfill_leaves_an_added_options_line_out_of_the_leads_share(self):
        # crates/server/src/hub/admission/arrivals.rs `overview_hears`: a line
        # from loca that replies to a message and calls nobody is passive.
        line = message(101, sender="loca", kind="announce", target=None, reply_to=90,
                       text="Option 4 added: Saturday")
        self.assertEqual(backfill([line], is_lead=True), [])
        # Only that line: the result of a poll calls its opener, another
        # server line and a person's reply stay the Lead's.
        rows = [
            dict(line, id=102, target="worker", text="Poll closed: Which day?"),
            dict(line, id=103, reply_to=None, text="Meeting · 3 people · 12 min"),
            message(104, text="I would take Saturday", reply_to=90),
            message(105, kind="announce", text="release at five", reply_to=90),
        ]
        self.assertEqual(backfill(rows, is_lead=True), [102, 103, 104, 105])

    def test_an_added_options_line_is_informational_to_the_lead_too(self):
        line = message(101, t="msg", sender="loca", kind="announce", target=None, reply_to=90,
                       text="Option 4 added: Saturday")
        said = message(102, t="msg", text="I would take Saturday", reply_to=90)
        priority = listen_addressing.delivery_priority
        for filtered in (True, False):
            self.assertEqual(priority(line, "worker", is_lead=True, server_filtered=filtered), "informational")
        self.assertEqual(priority(said, "worker", is_lead=True), "lead_room")
        turn = {"t": "turn", "messages": [line, said]}
        self.assertEqual(priority(turn, "worker", is_lead=True), "lead_room")
        self.assertEqual(priority(dict(turn, messages=[line]), "worker", is_lead=True), "informational")


class ServerAddressingRuleTests(unittest.TestCase):
    """Each field is matched the way crates/server/src/ws.rs `msg_addresses`
    matches it, and nothing more forgiving."""

    def test_target_is_compared_exactly(self):
        # msg_addresses: `m.target.as_deref() == Some(name)`.
        self.assertEqual(listen_addressing.calls({"target": "reviewer"}, "reviewer"), DIRECT)
        self.assertIsNone(listen_addressing.calls({"target": "Reviewer"}, "reviewer"))

    def test_reply_to_sender_is_compared_exactly(self):
        # msg_addresses: `m.reply_to_sender.as_deref() == Some(name)`.
        self.assertEqual(
            listen_addressing.calls({"reply_to_sender": "reviewer"}, "reviewer"), DIRECT)
        self.assertIsNone(listen_addressing.calls({"reply_to_sender": "Reviewer"}, "reviewer"))

    def test_only_target_all_in_lowercase_calls_everyone(self):
        # msg_addresses: `m.target.as_deref() == Some("all")`.
        self.assertEqual(listen_addressing.calls({"target": "all"}, "worker"), EVERYONE)
        self.assertIsNone(listen_addressing.calls({"target": "ALL"}, "worker"))
        self.assertFalse(listen_addressing.broadcasts({"target": "All"}))

    def test_an_at_name_in_the_text_is_matched_by_lowercasing_both_sides(self):
        # msg_addresses: `mentioned_names` lowercases each @name and the name
        # is lowercased (Rust to_lowercase, Python str.lower): `@ALL` and
        # `@Reviewer` call, but no wider case folding (`ß` is not `ss`).
        self.assertEqual(listen_addressing.calls({"text": "@REVIEWER look"}, "reviewer"), DIRECT)
        self.assertEqual(listen_addressing.calls({"text": "@reviewer look"}, "Reviewer"), DIRECT)
        self.assertEqual(listen_addressing.calls({"text": "@ALL standup"}, "worker"), EVERYONE)
        self.assertIsNone(listen_addressing.calls({"text": "@STRASSE look"}, "straße"))

    def test_known_difference_a_caretaker_hears_all_outside_its_home_loca(self):
        # ws.rs `ws_session`: `accepts_all = !is_caretaker || room ==
        # hub.home_room()`. The listener does not know the caretaker's home
        # loca (/health `loca_agent_room`) without a call it does not make,
        # so `hears` keeps `@all` for a caretaker everywhere. On the live
        # socket the server already filtered it; this shows in a backfill.
        self.assertEqual(
            listen_addressing.hears({"text": "@all hi"}, "loca-care", room="sb"), EVERYONE)


class ReactionsAndIdlessEventsTests(unittest.TestCase):
    """Defect 3: reactions and care signals in the Codex adapter."""

    reaction_event = {
        "t": "reaction",
        "room": "reviewer",
        "reaction": {
            "message_id": 9,
            "owner": "worker",
            "reactor": "operator",
            "emoji": "\U0001F44D",
            "ts": 123,
        },
    }

    def test_a_reaction_reaches_the_model_and_never_requires_a_reply(self):
        record = listen.make_delivery("reviewer", self.reaction_event, "worker", SERVER)
        result, pending = ingest(record)
        self.assertEqual(result["inserted"], 1)
        self.assertEqual(pending["reply_required"], 0)
        context = [message(9, sender="worker", sender_type="agent", text="the build is green")]
        prompt = attention_prompt("worker", pending, context)
        self.assertNotIn("A user-visible reply is required", prompt)
        self.assertIn("operator", prompt)
        self.assertIn("\U0001F44D", prompt)
        self.assertIn("#9", prompt)
        self.assertIn("the build is green", prompt)

    def provider_calls(self, attention):
        with tempfile.TemporaryDirectory() as tmp:
            script = Path(tmp) / "connect.sh"
            calls = Path(tmp) / "calls"
            script.write_text(
                "#!/bin/sh\n"
                f"printf '%s\\n' \"$*\" >> '{calls}'\n"
                "printf '%s\\n' '[{\"id\":500,\"sender\":\"operator\",\"text\":\"recent words\"}]'\n",
                encoding="utf-8",
            )
            script.chmod(0o700)
            context = ContextProvider(script, "worker")(attention)
            return calls.read_text(encoding="utf-8").splitlines(), context

    def test_events_without_a_message_id_read_the_recent_window(self):
        care = {"t": "care", "signal": {"id": "c1", "room": "reviewer", "owner": "worker",
                                        "reason": "wait_timeout", "context": []}}
        for event in (self.reaction_event, care):
            with self.subTest(kind=event["t"]):
                calls, context = self.provider_calls({
                    "server": SERVER,
                    "room": "reviewer",
                    "context_from_id": None,
                    "context_to_id": None,
                    "attention_id": "attention:x",
                    "event_json": json.dumps(event),
                })
                self.assertEqual(calls, [f"recent {SERVER} reviewer 20"])
                self.assertEqual([row["text"] for row in context], ["recent words"])

    def test_a_message_still_reads_the_window_before_its_id(self):
        calls, _ = self.provider_calls({
            "server": SERVER,
            "room": "reviewer",
            "context_from_id": 50,
            "context_to_id": 50,
            "attention_id": "attention:y",
            "event_json": json.dumps(message(50)),
        })
        self.assertEqual(calls, [f"since {SERVER} reviewer 29"])


class LiveAndMentatTrafficTests(unittest.TestCase):
    """Defect 4: what the server delivers because a loca is live, or because
    the agent is in a mentat room, reaches the model as work that needs no
    reply. `--only-direct` drops only Live mode's traffic."""

    def test_heard_room_traffic_becomes_codex_work_without_a_required_reply(self):
        record = listen.make_delivery("reviewer", message(301, text="what do we think?"), "worker", SERVER)
        self.assertEqual(record["priority"], "room_event")
        result, pending = ingest(record)
        self.assertEqual(result["inserted"], 1)
        self.assertEqual(pending["reply_required"], 0)

    def test_only_direct_keeps_calls_and_roles_and_drops_live_traffic(self):
        mentat_room = {"extensions": [], "lead": False, "mentat": True, "asker": False}
        asker = {"extensions": [], "lead": False, "mentat": False, "asker": True}
        cases = [
            (message(1, target="worker"), None, False, True),
            (message(2, text="@worker look"), None, False, True),
            (message(3, reply_to_sender="worker"), None, False, True),
            (message(4, target="all", text="@all standup"), None, False, True),
            (message(5, text="live chatter"), None, False, False),
            (message(6, text="live chatter"), None, True, True),
            (message(7, text="a question for the mentat"), mentat_room, False, True),
            (message(8, text="the mentat answers"), asker, False, True),
        ]
        for row, state, lead, kept in cases:
            with self.subTest(id=row["id"]):
                self.assertEqual(
                    listen.should_deliver_message(
                        row, skip_own="worker", only_direct="worker",
                        current_lead=lead, room_state=state,
                    ),
                    kept,
                )


def ws_frame(payload):
    data = json.dumps(payload).encode()
    if len(data) < 126:
        return bytes([0x81, len(data)]) + data
    return bytes([0x81, 126]) + len(data).to_bytes(2, "big") + data


class HeardRoomServer(BaseHTTPRequestHandler):
    """One loca: its settings, the stored messages a reconnect reads over
    REST (`backlog`), and a socket that sends `frames` (by default an
    unaddressed message, then one that names the agent)."""

    protocol_version = "HTTP/1.1"

    def log_message(self, *_):
        pass

    def reply_json(self, value):
        body = json.dumps(value).encode()
        self.send_response(200)
        self.send_header("content-type", "application/json")
        self.send_header("content-length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_GET(self):
        path = urlparse(self.path).path
        if path == "/rooms/reviewer/settings":
            self.reply_json(self.server.settings)
            return
        if path == "/rooms/reviewer/messages":
            self.reply_json(getattr(self.server, "backlog", []))
            return
        if path != "/ws":
            self.send_response(404)
            self.send_header("content-length", "0")
            self.end_headers()
            return
        self.send_response(101, "Switching Protocols")
        self.send_header("Upgrade", "websocket")
        self.send_header("Connection", "Upgrade")
        self.end_headers()
        frames = getattr(self.server, "frames", None) or [
            message(301, text="what do we think?"),
            message(302, target="worker", text="and you?"),
        ]
        for row in frames:
            self.wfile.write(ws_frame({"t": "msg", "message": row}))
        self.wfile.flush()
        time.sleep(2)


class ListenerRun:
    def run_listener(self, settings, only_direct, backlog=None, frames=None):
        """The deliveries the real listener writes, by message id, until
        message 302 (the socket's last) arrives. With ``backlog`` the
        listener starts from cursor 100, so it first reads the gap over
        REST the way it does after an outage."""
        server = ThreadingHTTPServer(("127.0.0.1", 0), HeardRoomServer)
        server.settings = settings
        server.backlog = backlog or []
        server.frames = frames
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            with tempfile.TemporaryDirectory() as tmp:
                root = Path(tmp)
                identity = root / "worker.env"
                identity.write_text(
                    f"ROOM_SERVER_URL=http://127.0.0.1:{server.server_port}\n"
                    "LOCA_NAME=worker\nDAVET_reviewer=dv_worker\n",
                    encoding="utf-8",
                )
                identity.chmod(0o600)
                inbox = root / "inbox.jsonl"
                env = {k: v for k, v in os.environ.items()
                       if not k.startswith(("LOCA_", "DAVET_", "ROOM_"))}
                env.update({"HOME": str(root), "LOCA_ENV": str(identity)})
                args = [
                    sys.executable, str(SKILL_DIR / "listen.py"),
                    f"ws://127.0.0.1:{server.server_port}/ws?"
                    "room=reviewer&name=worker&type=agent&filter=mentions",
                    str(root / "messages.jsonl"),
                    "--skip-own", "worker",
                    "--turn-log", str(inbox),
                ]
                if backlog is not None:
                    cursor = root / "cursor.json"
                    cursor.write_text('{"reviewer":100}\n', encoding="utf-8")
                    args += ["--cursor", str(cursor)]
                if only_direct:
                    args += ["--only-direct", "worker"]
                process = subprocess.Popen(args, env=env, stdout=subprocess.DEVNULL,
                                           stderr=subprocess.DEVNULL)
                try:
                    deadline = time.monotonic() + 5
                    deliveries = []
                    while time.monotonic() < deadline:
                        if inbox.is_file():
                            deliveries = [json.loads(line) for line in
                                          inbox.read_text(encoding="utf-8").splitlines()]
                            if any(d["last_id"] == 302 for d in deliveries):
                                break
                        time.sleep(0.05)
                    else:
                        self.fail("the addressed message never reached the inbox")
                    self.deliveries = deliveries
                    return {d["last_id"]: d["priority"] for d in deliveries}
                finally:
                    # The listener writes under this directory for as long as
                    # it lives: it must be gone before the directory is
                    # removed, or the removal meets a file written meanwhile
                    # ("Directory not empty" on a busy runner).
                    process.terminate()
                    try:
                        process.wait(timeout=5)
                    except subprocess.TimeoutExpired:
                        process.kill()
                        process.wait(timeout=5)
        finally:
            server.shutdown()
            server.server_close()
            thread.join(timeout=2)



class LiveAndMentatListenerTests(ListenerRun, unittest.TestCase):
    def test_live_traffic_reaches_a_listener_without_only_direct(self):
        self.assertEqual(
            self.run_listener({"live": True}, only_direct=False),
            {301: "room_event", 302: "direct_user"},
        )

    def test_only_direct_drops_live_traffic(self):
        self.assertEqual(
            self.run_listener({"live": True}, only_direct=True),
            {302: "direct_user"},
        )

    def test_only_direct_keeps_what_the_mentat_hears(self):
        self.assertEqual(
            self.run_listener({"mentat_room": True, "mentat": "worker"}, only_direct=True),
            {301: "room_event", 302: "direct_user"},
        )


class BackfillWiringTests(ListenerRun, unittest.TestCase):
    """The listener reads the loca's settings on reconnecting and recovers
    the gap with them: the Lead's share and the mentat's share, never Live.
    Run through the real listener, so dropping either input, or passing
    Live into the recovery, fails here."""

    backlog = [
        message(101, text="talk at the table while you were away"),
        message(102, text="done, merged", reply_to=90, reply_to_sender="worker"),
    ]
    sentinel = [message(302, target="worker", text="are you back?")]

    def recovered(self, settings):
        self.run_listener(settings, only_direct=False,
                          backlog=self.backlog, frames=self.sentinel)
        ids = []
        for delivery in self.deliveries:
            event = delivery["event"]
            rows = event["messages"] if event.get("t") == "turn" else [event]
            ids += [row["id"] for row in rows if row["id"] < 300]
        return sorted(ids)

    def test_a_live_loca_on_reconnect_does_not_replay_the_gap(self):
        self.assertEqual(self.recovered({"live": True}), [102])

    def test_the_lead_recovers_the_whole_gap(self):
        self.assertEqual(self.recovered({"lead": "worker"}), [101, 102])

    def test_the_mentat_recovers_its_room(self):
        self.assertEqual(self.recovered({"mentat_room": True, "mentat": "worker"}), [101, 102])

    def test_an_asker_recovers_only_what_calls_it(self):
        # The kit cannot see who was inside a consultation; it recovers a
        # call, and the asker reads the rest with `recent` or `since`.
        self.assertEqual(self.recovered({"mentat_room": True, "mentat": "sage"}), [102])


class KnowledgeSurfacesTests(unittest.TestCase):
    """Defect 5: the Wiki is one knowledge surface among several."""

    def test_codex_prompt_does_not_call_the_wiki_the_only_knowledge_surface(self):
        attention = {
            "attention_id": "attention:1",
            "room": "reviewer",
            "priority": "direct_user",
            "reply_required": 1,
            "attempts": 0,
            "event_json": json.dumps(message(1, target="worker")),
        }
        prompt = attention_prompt("worker", attention, [])
        self.assertNotIn("only room knowledge surface", prompt)
        for surface in ("Notes", "Journal", "Focus", "Vault", "Lessons", "Wiki"):
            self.assertIn(surface, prompt)

    def test_skill_md_does_not_call_the_wiki_the_only_knowledge_surface(self):
        text = (SKILL_DIR / "SKILL.md").read_text(encoding="utf-8")
        self.assertNotIn("only shared knowledge surface", text)


class CalledIntoALocaTests(unittest.TestCase):
    """Defect 6: a call into a loca reaches the model once, needing no reply."""

    # A made-up invite, not a secret. It is built from parts so that a secret
    # scanner reading this file does not take the literal for a key.
    invite = "dv_" + "x" * 16
    frame = {"t": "called", "room": "sb-dev", "token": invite,
             "invite_id": "ivid_0123456789abcdef"}

    def record(self):
        return listen.called_delivery(self.frame, "worker", SERVER)

    def test_the_call_is_a_delivery_without_the_invite(self):
        record = self.record()
        self.assertEqual(record["room"], "sb-dev")
        self.assertEqual(record["priority"], "notification")
        self.assertEqual(record["event"]["t"], "called")
        self.assertEqual(record["delivery_id"], "sb-dev:called:ivid_0123456789abcdef")
        self.assertNotIn(self.invite, json.dumps(record))
        self.assertIn("no reply", record["event"]["note"].lower())

    def test_the_read_command_names_this_identity_file(self):
        # Each Bash call of a Claude Code session is a fresh shell that reads
        # ~/.loca/env: the command must name this identity's file, as the
        # waiter's cut markers do (wake_output.identity_command).
        import wake_output

        with mock.patch.dict(os.environ, {"LOCA_ENV": "/home/user/.loca/worker.env"}):
            note = self.record()["event"]["note"]
        self.assertIn(
            f"LOCA_ENV=/home/user/.loca/worker.env {wake_output.connect_path()} "
            f"recent {SERVER} sb-dev",
            note,
        )

    def test_codex_makes_the_call_an_attention_that_needs_no_reply(self):
        result, pending = ingest(self.record())
        self.assertEqual(result["inserted"], 1)
        self.assertEqual(pending["room"], "sb-dev")
        self.assertEqual(pending["reply_required"], 0)
        prompt = attention_prompt("worker", pending, [])
        self.assertIn("called into", prompt)
        self.assertIn("sb-dev", prompt)
        self.assertNotIn("A user-visible reply is required", prompt)

    def test_the_claude_waiter_prints_the_call_like_any_record(self):
        import orchestrator_queue
        import wake_output

        raw = (json.dumps(self.record()) + "\n").encode()
        parsed = orchestrator_queue.parse_record(raw, 0, len(raw))
        chosen, lines = wake_output.select([parsed], 8, 24_000, SERVER, "worker")
        self.assertEqual(len(lines), 1)
        self.assertIn('"t": "called"', lines[0])
        self.assertIn("sb-dev", lines[0])


if __name__ == "__main__":
    unittest.main()
