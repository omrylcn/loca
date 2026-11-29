import json
import contextlib
import io
import importlib.util
import os
import socket
import subprocess
import sys
import tempfile
import threading
import time
import unittest
from unittest import mock
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from urllib.parse import parse_qs, urlparse


SKILL_DIR = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(SKILL_DIR))
LISTENER_SPEC = importlib.util.spec_from_file_location(
    "loca_listener", SKILL_DIR / "listen.py"
)
assert LISTENER_SPEC and LISTENER_SPEC.loader
LISTENER = importlib.util.module_from_spec(LISTENER_SPEC)
LISTENER_SPEC.loader.exec_module(LISTENER)


def stop_listener(process):
    if process.poll() is None:
        process.terminate()
        try:
            process.wait(timeout=2)
        except subprocess.TimeoutExpired:
            process.kill()
            process.wait(timeout=2)


@contextlib.contextmanager
def listener_workspace():
    # The writer must exit before TemporaryDirectory starts removing files.
    # Register callbacks immediately after acquiring each process/stream.
    with tempfile.TemporaryDirectory() as tmp:
        with contextlib.ExitStack() as cleanup:
            yield Path(tmp), cleanup


class TurnServer(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, *_):
        pass

    def do_GET(self):
        if urlparse(self.path).path != "/ws":
            self.send_response(404)
            self.end_headers()
            return
        self.send_response(101, "Switching Protocols")
        self.send_header("Upgrade", "websocket")
        self.send_header("Connection", "Upgrade")
        self.end_headers()
        event = {
            "t": "turn",
            "messages": [
                {
                    "id": 201,
                    "room": "reviewer",
                    "sender": "operator",
                    "sender_type": "user",
                    "target": "worker",
                    "text": "one",
                    "ts": 1,
                },
                {
                    "id": 202,
                    "room": "reviewer",
                    "sender": "operator",
                    "sender_type": "user",
                    "target": "worker",
                    "text": "two",
                    "ts": 2,
                },
                {
                    "id": 203,
                    "room": "reviewer",
                    "sender": "operator",
                    "sender_type": "user",
                    "target": "worker",
                    "text": "three",
                    "ts": 3,
                },
            ],
        }
        payload = json.dumps(event).encode()
        assert len(payload) < 65536
        header = bytes([0x81, 126]) + len(payload).to_bytes(2, "big")
        self.wfile.write(header + payload)
        self.wfile.flush()
        time.sleep(1)


class ReconnectBackfillServer(BaseHTTPRequestHandler):
    """Fail one REST resync; the listener must reconnect and try it again."""

    protocol_version = "HTTP/1.1"

    def log_message(self, *_):
        pass

    def reply(self, status, body, content_type="application/json"):
        self.send_response(status)
        self.send_header("content-type", content_type)
        self.send_header("content-length", str(len(body)))
        self.send_header("connection", "close")
        self.end_headers()
        self.wfile.write(body)
        self.wfile.flush()

    def do_POST(self):
        self.reply(404, b"not found", "text/plain")

    def do_GET(self):
        path = urlparse(self.path).path
        if path == "/rooms/reviewer/settings":
            self.reply(200, b'{"lead":null}')
            return
        if path == "/rooms/reviewer/memory/snapshot":
            self.reply(200, b'{"t":"memory","room":"reviewer","status":"ready","owner":"worker","short":"state changed while offline","long":"decision","version":7}')
            return
        if path == "/rooms/reviewer/messages":
            self.server.backfill_calls += 1
            if self.server.backfill_calls == 1:
                self.reply(503, b"retry", "text/plain")
                return
            self.reply(
                200,
                json.dumps(
                    [
                        {
                            "id": 101,
                            "room": "reviewer",
                            "sender": "operator",
                            "sender_type": "user",
                            "target": "worker",
                            "text": "missed while disconnected",
                            "ts": 3,
                        }
                    ]
                ).encode(),
            )
            return
        if path != "/ws":
            self.reply(404, b"not found", "text/plain")
            return
        self.server.ws_connections += 1
        self.send_response(101, "Switching Protocols")
        self.send_header("Upgrade", "websocket")
        self.send_header("Connection", "Upgrade")
        self.end_headers()
        self.wfile.flush()
        time.sleep(0.5)


class ListenerDeliveryTests(unittest.TestCase):
    def test_listener_workspace_stops_writer_before_removing_directory(self):
        process = mock.Mock()
        process.poll.return_value = None
        with listener_workspace() as (root, cleanup):
            # Model the real listener's final atomic checkpoint during exit.
            process.wait.side_effect = lambda **_: (root / 'last-checkpoint').write_text('done')
            cleanup.callback(stop_listener, process)
        process.terminate.assert_called_once_with()
        process.wait.assert_called_once_with(timeout=2)
        self.assertFalse(root.exists())

    def test_restart_repairs_only_a_torn_jsonl_tail(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "inbox.jsonl"
            complete = '{"id":1,"text":"ş🦀"}\n'.encode()
            path.write_bytes(complete + b'{"id":2,"text":"\xf0\x9f')
            with LISTENER.open_durable_jsonl(path) as stream:
                stream.write('{"id":2,"text":"replayed"}\n')
                LISTENER.durable_flush((stream,))
            rows = [json.loads(line) for line in path.read_text().splitlines()]
            self.assertEqual([row["id"] for row in rows], [1, 2])
            self.assertEqual(rows[0]["text"], "ş🦀")
            if LISTENER.os.name == "posix":
                self.assertEqual(path.stat().st_mode & 0o777, 0o600)

    def test_cursor_replace_syncs_the_parent_directory(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "cursor.json"
            events = []
            fsync = LISTENER.os.fsync
            replace = LISTENER.os.replace
            def synced(fd):
                events.append("sync")
                return fsync(fd)
            def replaced(source, target):
                events.append("replace")
                return replace(source, target)
            with mock.patch.object(LISTENER.os, "fsync", side_effect=synced), mock.patch.object(LISTENER.os, "replace", side_effect=replaced):
                LISTENER.save_cursor_state(path, {"r": 7})
            self.assertEqual(events, ["sync", "replace", "sync"] if LISTENER.os.name == "posix" else ["sync", "replace"])
            self.assertEqual(json.loads(path.read_text()), {"r": 7})

    def test_output_commit_fails_before_any_checkpoint_on_disk_error(self):
        sink = mock.Mock()
        sink.fileno.return_value = 42
        checkpoint = mock.Mock()
        with mock.patch.object(LISTENER.os, "fsync", side_effect=OSError("disk full")):
            with self.assertRaises(OSError):
                LISTENER.durable_flush((sink,))
                checkpoint()
        checkpoint.assert_not_called()
        sink.flush.assert_called_once()

    def test_backfill_paginates_the_complete_durable_gap(self):
        messages = [
            {
                "id": message_id,
                "room": "reviewer",
                "sender": "operator",
                "sender_type": "user",
                "target": "worker",
                "text": f"missed {message_id}",
                "ts": message_id,
            }
            for message_id in range(101, 506)
        ]
        requested_since = []

        def page(request, timeout=10):
            del timeout
            query = parse_qs(urlparse(request.full_url).query)
            since = int(query["since"][0])
            limit = int(query["limit"][0])
            requested_since.append(since)
            body = [message for message in messages if message["id"] > since][:limit]
            return io.BytesIO(json.dumps(body).encode())

        with mock.patch.object(LISTENER.urllib.request, "urlopen", side_effect=page):
            pages = list(
                LISTENER.backfill_pages(
                    "wss://loca.example/ws?"
                    "room=reviewer&name=worker&filter=mentions",
                    100,
                    "worker",
                    False,
                )
            )

        recovered = [message for _, page in pages for message in page]
        self.assertEqual([message["id"] for message in recovered], list(range(101, 506)))
        self.assertEqual(requested_since, [100, 300, 500])
        self.assertEqual([cursor for cursor, _ in pages], [300, 500, 505])

    def test_backfill_defers_filtering_so_a_lead_recovers_plain_room_messages(self):
        messages = [
            {
                "id": 101,
                "room": "reviewer",
                "sender": "operator",
                "sender_type": "user",
                "text": "plain room context",
                "ts": 3,
            }
        ]
        response = io.BytesIO(json.dumps(messages).encode())
        with mock.patch.object(
            LISTENER.urllib.request, "urlopen", return_value=response
        ):
            pages = list(
                LISTENER.backfill_pages(
                    "wss://loca.example/ws?"
                    "room=reviewer&name=lead-engineer&filter=mentions",
                    100,
                    "lead-engineer",
                    True,
                )
            )
        recovered = [message for _, page in pages for message in page]
        self.assertEqual(recovered, messages)
        self.assertTrue(
            LISTENER.should_deliver_message(
                recovered[0],
                skip_own="lead-engineer",
                only_direct="lead-engineer",
                current_lead=True,
            )
        )

        response = io.BytesIO(json.dumps(messages).encode())
        with mock.patch.object(
            LISTENER.urllib.request, "urlopen", return_value=response
        ):
            ordinary_pages = list(
                LISTENER.backfill_pages(
                    "wss://loca.example/ws?"
                    "room=reviewer&name=worker&filter=mentions",
                    100,
                    "worker",
                    False,
                )
            )
        ordinary_agent = [message for _, page in ordinary_pages for message in page]
        self.assertEqual(ordinary_agent, [])
        self.assertEqual([cursor for cursor, _ in ordinary_pages], [101])

    def test_runtime_turn_limit_uses_query_then_settings_and_is_bounded(self):
        base = "wss://loca.example/ws?room=reviewer&name=worker"
        self.assertEqual(LISTENER.runtime_turn_max(base), 4)
        self.assertEqual(
            LISTENER.runtime_turn_max(base, {"turn_max_messages": 7}), 7
        )
        self.assertEqual(LISTENER.runtime_turn_max(base + "&turn_max=2"), 2)
        self.assertEqual(LISTENER.runtime_turn_max(base + "&turn_max=99"), 16)
        self.assertEqual(LISTENER.runtime_turn_max(base + "&turn_max=0"), 1)
        self.assertEqual(LISTENER.runtime_turn_max(base + "&turn_max=nope"), 4)

    def test_settings_carrying_a_locas_identity_read_as_before(self):
        # A server that adds the loca's identity (description, seats, icon,
        # color, labels) to its settings answer changes nothing for this kit:
        # the lead and the turn size are read as before, and the description
        # is there for an agent that asks (`connect.sh settings`).
        body = json.dumps({
            "lead": "worker", "turn_max_messages": 3, "rate_limit": 10,
            "rate_window_secs": 30, "description": "Ship release 14.",
            "seats": 5, "icon": "rocket", "color": "sky", "labels": ["backend"],
        }).encode()
        response = mock.MagicMock()
        response.__enter__.return_value.read.return_value = body
        base = "ws://127.0.0.1:9/ws?room=reviewer&name=worker"
        with mock.patch.object(LISTENER.urllib.request, "urlopen", return_value=response):
            settings = LISTENER.fetch_room_settings(base)
            lead = LISTENER.fetch_room_lead(base)
        self.assertEqual(lead, "worker")
        self.assertEqual(LISTENER.runtime_turn_max(base, settings), 3)
        self.assertEqual(settings["description"], "Ship release 14.")

    def test_a_locas_title_changes_no_key_seat_or_address(self):
        # A loca's title is what people see; its id stays the address. The
        # settings answer carrying a title reads as before, the seat list
        # (which names the id) ignores any extra field, and the invite key is
        # derived from the id alone.
        body = json.dumps({
            "lead": "worker", "turn_max_messages": 3, "title": "Release 15",
        }).encode()
        response = mock.MagicMock()
        response.__enter__.return_value.read.return_value = body
        base = "ws://127.0.0.1:9/ws?room=release-14&name=worker"
        with mock.patch.object(LISTENER.urllib.request, "urlopen", return_value=response):
            settings = LISTENER.fetch_room_settings(base)
            lead = LISTENER.fetch_room_lead(base)
        self.assertEqual(lead, "worker")
        self.assertEqual(LISTENER.runtime_turn_max(base, settings), 3)
        self.assertEqual(settings["title"], "Release 15")
        seats = LISTENER.parse_seat_snapshot(
            [{"room": "release-14", "invite_id": "ivid_x", "title": "Release 15"}]
        )
        self.assertEqual(seats, {"release-14": "ivid_x"})
        self.assertEqual(LISTENER.room_env_key("release-14"), "DAVET_release_14")

    def test_chunk_messages_preserves_order_and_bounds_every_delivery(self):
        batches = list(LISTENER.chunk_messages(list(range(11)), 4))
        self.assertEqual(batches, [[0, 1, 2, 3], [4, 5, 6, 7], [8, 9, 10]])

    def test_lobby_listener_restores_dynamic_room_cursor(self):
        with tempfile.TemporaryDirectory() as tmp:
            cursor = Path(tmp) / "cursor.json"
            cursor.write_text(
                json.dumps({"__lobby__": 0, "iye": 27602}),
                encoding="utf-8",
            )
            state = LISTENER.load_cursor_state(cursor, ["__lobby__"])
        self.assertEqual(state["__lobby__"], 0)
        self.assertEqual(state["iye"], 27602)

    def test_websocket_ping_gets_a_masked_pong(self):
        client, server = socket.socketpair()
        try:
            server.settimeout(1)
            server.sendall(b"\x89\x02hi\x81\x02ok")
            self.assertEqual(next(LISTENER.frames(client)), "ok")
            pong = server.recv(64)
            self.assertEqual(pong[0] & 0x0F, 0x0A)
            self.assertTrue(pong[1] & 0x80)
            length = pong[1] & 0x7F
            mask = pong[2:6]
            payload = bytes(
                value ^ mask[index % 4]
                for index, value in enumerate(pong[6 : 6 + length])
            )
            self.assertEqual(payload, b"hi")
        finally:
            client.close()
            server.close()

    def test_websocket_idle_timeout_is_not_swallowed(self):
        client, server = socket.socketpair()
        try:
            client.settimeout(0.02)
            with self.assertRaises(TimeoutError):
                next(LISTENER.frames(client))
        finally:
            client.close()
            server.close()

    def test_direct_name_matching_is_exact(self):
        self.assertTrue(
            LISTENER.directly_names(
                {"target": "lead-engineer", "text": ""}, "lead-engineer"
            )
        )
        self.assertTrue(
            LISTENER.directly_names(
                {"target": "", "text": "look @LEAD-engineer now"}, "lead-engineer"
            )
        )
        self.assertFalse(
            LISTENER.directly_names(
                {"target": "", "text": "@lead-engineer-old look"}, "lead-engineer"
            )
        )
        self.assertFalse(
            LISTENER.directly_names(
                {"target": "all", "text": "@all look"}, "lead-engineer"
            )
        )
        self.assertTrue(
            LISTENER.should_deliver_message(
                {"sender": "operator", "target": "all", "text": "@all look"},
                skip_own="lead-engineer",
                only_direct="lead-engineer",
                current_lead=False,
            )
        )
        self.assertTrue(
            LISTENER.directly_names(
                {
                    "target": "all",
                    "text": "@all can @lead-engineer look at the decision?",
                },
                "lead-engineer",
            )
        )
        self.assertTrue(
            LISTENER.directly_names(
                {
                    "target": "assistant-dev",
                    "text": "@lead-engineer review this one too",
                },
                "lead-engineer",
            )
        )

    def test_only_direct_does_not_hide_room_messages_from_current_lead(self):
        room_message = {
            "sender": "debug",
            "sender_type": "agent",
            "target": "assistant-dev",
            "text": "review result",
        }
        self.assertFalse(
            LISTENER.should_deliver_message(
                room_message,
                skip_own="lead-engineer",
                only_direct="lead-engineer",
                current_lead=False,
            )
        )
        self.assertTrue(
            LISTENER.should_deliver_message(
                room_message,
                skip_own="lead-engineer",
                only_direct="lead-engineer",
                current_lead=True,
            )
        )

    def test_a_task_assignment_line_is_kept_only_by_its_assignee(self):
        # The server's line for a task given to someone (Hub::create_task /
        # update_task): an announcement addressed to the assignee alone.
        line = {
            "sender": "loca",
            "sender_type": "user",
            "kind": "announce",
            "target": "worker",
            "text": "op assigned task #12 to @worker.",
        }
        self.assertTrue(
            LISTENER.should_deliver_message(
                line, skip_own="worker", only_direct="worker", current_lead=False
            )
        )
        self.assertFalse(
            LISTENER.should_deliver_message(
                line, skip_own="bystander", only_direct="bystander", current_lead=False
            )
        )

    def test_protocol_v1_priorities_distinguish_direct_broadcast_and_task(self):
        direct = LISTENER.make_delivery(
            "sb-dev",
            {
                "id": 1,
                "sender": "operator",
                "sender_type": "user",
                "target": "lead-engineer",
                "text": "hey",
            },
            "lead-engineer",
            "https://loca.example",
        )
        broadcast = LISTENER.make_delivery(
            "sb-dev",
            {
                "id": 2,
                "sender": "operator",
                "sender_type": "user",
                "target": "all",
                "text": "@all status",
            },
            "lead-engineer",
            "https://loca.example",
        )
        task = LISTENER.make_delivery(
            "sb-dev",
            {"t": "task", "task": {"id": 7}},
            "lead-engineer",
            "https://loca.example",
        )
        lead_room = LISTENER.make_delivery(
            "sb-dev",
            {
                "id": 3,
                "sender": "debug",
                "sender_type": "agent",
                "target": "assistant-dev",
                "text": "review result",
            },
            "lead-engineer",
            "https://loca.example",
            is_lead=True,
        )
        care = LISTENER.make_delivery(
            "sb-dev",
            {
                "t": "care",
                "signal": {
                    "id": "sb-dev:WaitCycle:10:1",
                    "room": "sb-dev",
                    "owner": "loca-care",
                    "reason": "wait_cycle",
                },
            },
            "loca-care",
            "https://loca.example",
        )
        reaction = LISTENER.make_delivery(
            "sb-dev",
            {
                "t": "reaction",
                "reaction": {
                    "message_id": 9,
                    "owner": "lead-engineer",
                    "reactor": "operator",
                    "emoji": "✦",
                    "ts": 123,
                },
            },
            "lead-engineer",
            "https://loca.example",
        )
        self.assertEqual(direct["protocol_version"], "1")
        self.assertEqual(direct["identity"], "lead-engineer")
        self.assertEqual(direct["server"], "https://loca.example")
        self.assertEqual(direct["priority"], "direct_user")
        self.assertEqual(broadcast["priority"], "broadcast")
        self.assertEqual(task["priority"], "explicit_task")
        self.assertEqual(lead_room["priority"], "lead_room")
        self.assertEqual(care["priority"], "care_signal")
        # A reaction is worth knowing and never a question (room_event).
        self.assertEqual(reaction["priority"], "room_event")
        self.assertEqual(
            reaction["delivery_id"], "sb-dev:reaction:9:operator:✦:123"
        )
        self.assertEqual(
            care["delivery_id"], "sb-dev:care:sb-dev:WaitCycle:10:1"
        )

    def test_archived_memory_does_not_wake_or_inject_a_product_role(self):
        memory = {
            "t": "memory",
            "status": "ready",
            "short": "fact",
            "long": "decision",
            "short_updated_at": 10,
            "long_updated_at": 20,
            "version": 2,
        }
        connection = LISTENER.with_memory(memory, None, "connection")
        self.assertIsNone(connection)

        changed = LISTENER.with_memory(memory, None, "memory_changed")
        self.assertIsNone(changed)

        turn = LISTENER.with_memory(
            {"t": "turn", "messages": [{"id": 7, "text": "wake"}]},
            memory,
            observed_version=2,
        )
        self.assertEqual(turn, {"t": "turn", "messages": [{"id": 7, "text": "wake"}]})

        stale = LISTENER.with_memory(
            {"t": "turn", "messages": [{"id": 8, "text": "wake"}]},
            memory,
            observed_version=3,
        )
        self.assertEqual(stale, {"t": "turn", "messages": [{"id": 8, "text": "wake"}]})

    def test_agent_direct_to_lead_is_attention_not_context_only(self):
        from attention_store import AttentionStore

        # Incident 145433: no target field, exact @lead-engineer in text.
        for as_turn in (False, True):
            for address in ({"text": "@lead-engineer where are you?"},
                            {"text": "where are you?", "target": "lead-engineer"}):
                with self.subTest(as_turn=as_turn, address=address), tempfile.TemporaryDirectory() as tmp:
                    event = {"id": 145433, "room": "sb-dev", "sender": "omnelo-lead",
                             "sender_type": "agent", **address}
                    if as_turn:
                        event = {"t": "turn", "messages": [event]}
                    record = LISTENER.make_delivery("sb-dev", event, "lead-engineer",
                                                   "https://loca.example", is_lead=True)
                    self.assertEqual(record["priority"], "addressed_agent")
                    root = Path(tmp)
                    inbox = root / "inbox.jsonl"
                    inbox.write_text(json.dumps(record) + "\n")
                    store = AttentionStore(root / "ledger.sqlite3")
                    result = store.ingest_inbox(inbox, "lead-engineer")
                    self.assertEqual(result["inserted"], 1)
                    self.assertEqual(result["context_only"], 0)
                    self.assertEqual(store.next_pending("lead-engineer")["delivery_id"], "sb-dev:145433")

    def test_lead_unaddressed_and_lookalike_posts_remain_context_only(self):
        for text in ("review ready", "@lead-engineer-extra ready", "@other ready"):
            event = {"id": 1, "sender": "debug", "sender_type": "agent", "text": text}
            self.assertEqual(LISTENER.delivery_priority(event, "lead-engineer", True), "lead_room")

    def test_care_delivery_rejects_a_cross_room_signal(self):
        with self.assertRaisesRegex(ValueError, "cross-room care signal"):
            LISTENER.make_delivery(
                "iye",
                {
                    "t": "care",
                    "signal": {
                        "id": "stale-delivery",
                        "room": "sb-dev",
                        "owner": "care-two",
                        "reason": "room_silence",
                    },
                },
                "care-two",
                "https://loca.example",
            )

    def test_three_messages_become_one_inbox_delivery_and_three_history_lines(self):
        server = ThreadingHTTPServer(("127.0.0.1", 0), TurnServer)
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        process = None
        try:
            with listener_workspace() as (root, cleanup):
                identity = root / "worker.env"
                history = root / "messages.jsonl"
                inbox = root / "inbox.jsonl"
                cursor = root / "listener-cursor.json"
                identity.write_text(
                    "\n".join(
                        [
                            f"ROOM_SERVER_URL=http://127.0.0.1:{server.server_port}",
                            "LOCA_NAME=worker",
                            "DAVET_reviewer=dv_worker",
                            "",
                        ]
                    ),
                    encoding="utf-8",
                )
                env = dict(os.environ)
                env["LOCA_ENV"] = str(identity)
                process = subprocess.Popen(
                    [
                        "python3",
                        str(SKILL_DIR / "listen.py"),
                        (
                            f"ws://127.0.0.1:{server.server_port}/ws?"
                            "room=reviewer&name=worker&type=agent&filter=mentions"
                        ),
                        str(history),
                        "--skip-own",
                        "worker",
                        "--cursor",
                        str(cursor),
                        "--turn-log",
                        str(inbox),
                    ],
                    env=env,
                    stdout=subprocess.DEVNULL,
                    stderr=subprocess.DEVNULL,
                )
                cleanup.callback(stop_listener, process)
                deadline = time.monotonic() + 3
                while time.monotonic() < deadline:
                    if inbox.is_file() and inbox.stat().st_size:
                        break
                    time.sleep(0.05)
                else:
                    self.fail("listener did not persist the server turn")

                deliveries = [
                    json.loads(line)
                    for line in inbox.read_text(encoding="utf-8").splitlines()
                ]
                messages = [
                    json.loads(line)
                    for line in history.read_text(encoding="utf-8").splitlines()
                ]
                self.assertEqual(len(deliveries), 1)
                self.assertEqual(deliveries[0]["delivery_id"], "reviewer:203")
                self.assertEqual(deliveries[0]["protocol_version"], "1")
                self.assertEqual(deliveries[0]["identity"], "worker")
                self.assertEqual(
                    deliveries[0]["server"],
                    f"http://127.0.0.1:{server.server_port}",
                )
                self.assertEqual(len(deliveries[0]["event"]["messages"]), 3)
                self.assertEqual([message["id"] for message in messages], [201, 202, 203])
        finally:
            if process is not None and process.poll() is None:
                process.terminate()
                process.wait(timeout=2)
            server.shutdown()
            server.server_close()
            thread.join(timeout=2)

    def test_failed_backfill_forces_reconnect_and_retries_the_gap(self):
        server = ThreadingHTTPServer(
            ("127.0.0.1", 0), ReconnectBackfillServer
        )
        server.backfill_calls = 0
        server.ws_connections = 0
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        process = None
        log_handle = None
        try:
            with listener_workspace() as (root, cleanup):
                identity = root / "worker.env"
                history = root / "messages.jsonl"
                inbox = root / "inbox.jsonl"
                cursor = root / "listener-cursor.json"
                identity.write_text(
                    "\n".join(
                        [
                            f"ROOM_SERVER_URL=http://127.0.0.1:{server.server_port}",
                            "LOCA_NAME=worker",
                            "DAVET_reviewer=dv_worker",
                            "",
                        ]
                    ),
                    encoding="utf-8",
                )
                cursor.write_text('{"reviewer":100}\n', encoding="utf-8")
                env = dict(os.environ)
                env["LOCA_ENV"] = str(identity)
                listener_log = root / "listener.log"
                log_handle = listener_log.open("wb")
                cleanup.callback(log_handle.close)
                process = subprocess.Popen(
                    [
                        "python3",
                        str(SKILL_DIR / "listen.py"),
                        (
                            f"ws://127.0.0.1:{server.server_port}/ws?"
                            "room=reviewer&name=worker&type=agent&filter=mentions"
                        ),
                        str(history),
                        "--skip-own",
                        "worker",
                        "--cursor",
                        str(cursor),
                        "--turn-log",
                        str(inbox),
                    ],
                    env=env,
                    stdout=subprocess.DEVNULL,
                    stderr=log_handle,
                )
                cleanup.callback(stop_listener, process)
                deadline = time.monotonic() + 7
                while time.monotonic() < deadline:
                    if inbox.is_file() and inbox.stat().st_size:
                        break
                    time.sleep(0.05)
                else:
                    log_handle.flush()
                    self.fail(
                        "listener did not retry the failed REST backfill:\n"
                        + listener_log.read_text(encoding="utf-8")
                    )

                delivery = json.loads(
                    inbox.read_text(encoding="utf-8").splitlines()[0]
                )
                self.assertEqual(delivery["delivery_id"], "reviewer:101")
                self.assertNotIn("memory", delivery["event"])
                self.assertNotIn("memory_trigger", delivery["event"])
                self.assertGreaterEqual(server.backfill_calls, 2)
                self.assertGreaterEqual(server.ws_connections, 2)

                # The inbox append is flushed before the cursor is advanced:
                # that ordering prevents a failed delivery from skipping the
                # message after restart.  Do not race the listener between
                # those two durable writes on fast CI runners.
                cursor_deadline = time.monotonic() + 2
                while time.monotonic() < cursor_deadline:
                    if (
                        json.loads(cursor.read_text(encoding="utf-8"))[
                            "reviewer"
                        ]
                        == 101
                    ):
                        break
                    time.sleep(0.01)
                self.assertEqual(
                    json.loads(cursor.read_text(encoding="utf-8"))["reviewer"],
                    101,
                )
                self.assertEqual(cursor.stat().st_mode & 0o777, 0o600)
        finally:
            if process is not None and process.poll() is None:
                process.terminate()
                process.wait(timeout=2)
            if log_handle is not None:
                log_handle.close()
            server.shutdown()
            server.server_close()
            thread.join(timeout=2)


if __name__ == "__main__":
    unittest.main()
