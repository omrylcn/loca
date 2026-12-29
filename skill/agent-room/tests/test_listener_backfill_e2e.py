import json
import os
import socket
import subprocess
import tempfile
import time
import unittest
import urllib.request
from pathlib import Path

from e2e_waits import WAIT_SECONDS, until, wait_healthy


SKILL_DIR = Path(__file__).resolve().parents[1]
REPO_ROOT = SKILL_DIR.parents[1]
SERVER_BIN = REPO_ROOT / "target" / "debug" / "room-server"


def free_port():
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        return sock.getsockname()[1]


def request_json(url, *, method="GET", token=None, admin_token=None, body=None):
    encoded = None if body is None else json.dumps(body).encode()
    request = urllib.request.Request(url, data=encoded, method=method)
    if encoded is not None:
        request.add_header("content-type", "application/json")
    if token:
        request.add_header("x-room-token", token)
    if admin_token:
        request.add_header("x-admin-token", admin_token)
    with urllib.request.urlopen(request, timeout=10) as response:
        payload = response.read()
    return json.loads(payload.decode()) if payload else None


def lobby_invite(base, membership, room, timeout=WAIT_SECONDS):
    """The invite for `room` as the agent holding `membership` receives it:
    over its own Lobby socket, the only place a server gives an agent's
    invite. Reads `called` frames until the one for `room`, within `timeout`
    seconds."""
    import sys
    if str(SKILL_DIR) not in sys.path:
        sys.path.insert(0, str(SKILL_DIR))
    import listen_ws
    url = base.replace("http://", "ws://", 1) + "/lobby/ws"
    sock, leftover = listen_ws.connect(url, ["loca.v1", f"loca.membership.{membership}"])
    deadline = time.monotonic() + timeout
    missing = AssertionError(f"no invite for {room} reached the Lobby within {timeout}s")

    def within_deadline():
        # Asked at every read, a ping included: the server's pings keep the
        # socket from timing out, so the deadline is checked here too.
        if time.monotonic() > deadline:
            raise missing

    try:
        sock.settimeout(timeout)
        for text in listen_ws.frames(sock, leftover, on_activity=within_deadline):
            frame = json.loads(text)
            if frame.get("t") == "called" and frame.get("room") == room:
                return frame["token"]
    except TimeoutError:
        pass
    finally:
        sock.close()
    raise missing


class DurableBackfillEndToEndTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        if SERVER_BIN.is_file():
            return
        subprocess.run(
            ["cargo", "build", "-q", "-p", "server"],
            cwd=REPO_ROOT,
            check=True,
            timeout=180,
        )

    def start_server(self, port, database, log, extra_env=None):
        env = dict(os.environ)
        env.update(
            {
                "PORT": str(port),
                "BIND_ADDR": "127.0.0.1",
                "DB_PATH": str(database),
                "ADMIN_TOKEN": "e2e-admin",
                "ROOM_TOKEN": "e2e-room",
                "RATE_LIMIT": "0",
                # One server sends 57 notifications as the Master (the
                # notification recovery e2e); the default is six per 10 min.
                "NOTIFICATION_RATE_LIMIT": "1000",
                "REQUIRE_SESSIONS": "0",
                "LEGACY_WS_QUERY_AUTH": "0",
                "RUST_LOG": "warn",
            }
        )
        env.update(extra_env or {})
        handle = log.open("ab")
        process = subprocess.Popen(
            [str(SERVER_BIN)],
            cwd=REPO_ROOT,
            env=env,
            stdout=handle,
            stderr=subprocess.STDOUT,
        )
        try:
            wait_healthy(f"http://127.0.0.1:{port}", process, log)
        except AssertionError:
            handle.close()
            raise
        return process, handle

    @staticmethod
    def stop_process(process, handle=None):
        if process is not None and process.poll() is None:
            process.terminate()
            try:
                process.wait(timeout=3)
            except subprocess.TimeoutExpired:
                process.kill()
                process.wait(timeout=3)
        if handle is not None:
            handle.close()

    def test_restart_gap_is_bounded_checkpointed_and_not_replayed(self):
        """A 1,005-row outage becomes 252 durable turns, never one giant turn."""
        server = listener = None
        server_log_handle = None
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            port = free_port()
            base = f"http://127.0.0.1:{port}"
            database = root / "loca.sqlite3"
            server_log = root / "server.log"
            listener_log = root / "listener.log"
            history = root / "messages.jsonl"
            inbox = root / "inbox.jsonl"
            cursor = root / "cursor.json"
            identity = root / "worker.env"

            try:
                server, server_log_handle = self.start_server(
                    port, database, server_log
                )
                request_json(f"{base}/rooms", method="POST", admin_token="e2e-admin",
                             body={"name": "reviewer"})
                endpoint = f"{base}/rooms/reviewer/messages"
                baseline = request_json(
                    endpoint,
                    method="POST",
                    token="e2e-room",
                    body={
                        "sender": "operator",
                        "sender_type": "user",
                        "target": "worker",
                        "text": "cursor baseline",
                    },
                )
                cursor.write_text(
                    json.dumps({"reviewer": baseline["id"]}) + "\n",
                    encoding="utf-8",
                )

                expected_ids = []
                payload = "x" * 1024
                for index in range(1005):
                    message = request_json(
                        endpoint,
                        method="POST",
                        token="e2e-room",
                        body={
                            "sender": "operator",
                            "sender_type": "user",
                            "target": "worker",
                            "text": f"missed-{index:04d} {payload}",
                        },
                    )
                    expected_ids.append(message["id"])

                # Prove the REST archive, not an in-memory hot tail, owns the
                # recovery by restarting the actual Rust server before listen.
                self.stop_process(server, server_log_handle)
                server = server_log_handle = None
                server, server_log_handle = self.start_server(
                    port, database, server_log
                )

                identity.write_text(
                    "\n".join(
                        [
                            f"ROOM_SERVER_URL={base}",
                            "LOCA_NAME=worker",
                            "ROOM_TOKEN=e2e-room",
                            "",
                        ]
                    ),
                    encoding="utf-8",
                )
                identity.chmod(0o600)
                env = dict(os.environ)
                env["LOCA_ENV"] = str(identity)
                log_handle = listener_log.open("ab")
                listener = subprocess.Popen(
                    [
                        "python3",
                        "-u",
                        str(SKILL_DIR / "listen.py"),
                        (
                            f"ws://127.0.0.1:{port}/ws?room=reviewer&"
                            "name=worker&type=agent&filter=mentions&turn_max=4"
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

                def checkpointed():
                    try:
                        state = json.loads(cursor.read_text(encoding="utf-8"))
                    except (FileNotFoundError, json.JSONDecodeError):
                        state = {}
                    if state.get("reviewer") == expected_ids[-1]:
                        return True
                    if listener.poll() is not None:
                        self.fail(
                            "listener exited during backfill:\n"
                            + listener_log.read_text(
                                encoding="utf-8", errors="replace"
                            )
                        )
                    return False

                until(
                    checkpointed,
                    lambda: "listener did not checkpoint the complete durable gap:\n"
                    + listener_log.read_text(encoding="utf-8", errors="replace"),
                )

                self.stop_process(listener, log_handle)
                listener = None
                history_rows = [
                    json.loads(line)
                    for line in history.read_text(encoding="utf-8").splitlines()
                ]
                deliveries = [
                    json.loads(line)
                    for line in inbox.read_text(encoding="utf-8").splitlines()
                ]
                chat_deliveries = [
                    delivery
                    for delivery in deliveries
                    if delivery["event"].get("t") == "turn"
                    or delivery["event"].get("t") is None
                ]
                memory_deliveries = [
                    delivery
                    for delivery in deliveries
                    if delivery["event"].get("t") == "memory"
                ]
                delivered_ids = [
                    message["id"]
                    for delivery in chat_deliveries
                    for message in delivery["event"].get(
                        "messages", [delivery["event"]]
                    )
                ]
                self.assertEqual(
                    [message["id"] for message in history_rows], expected_ids
                )
                self.assertEqual(delivered_ids, expected_ids)
                self.assertEqual(len(chat_deliveries), 252)
                self.assertEqual(len(memory_deliveries), 0)
                self.assertTrue(all("memory" not in d["event"] for d in chat_deliveries))
                self.assertTrue(
                    all(
                        len(delivery["event"].get("messages", [])) <= 4
                        for delivery in chat_deliveries
                    )
                )
                # The loca's cards come once, with the first turn, and have a
                # limit of their own (role_context.PACKET_CHAR_LIMIT).
                cards = [d["event"].pop("role_context", None) for d in deliveries]
                self.assertEqual([i for i, given in enumerate(cards) if given], [0])
                self.assertLess(
                    max(len(json.dumps(delivery)) for delivery in deliveries),
                    5_000,
                )

                # The persisted cursor is the chat replay boundary. A clean
                # restart must not append duplicate chat or wake a model for
                # retired knowledge metadata. Wiki is read explicitly.
                history_size = history.stat().st_size
                inbox_size = inbox.stat().st_size
                log_handle = listener_log.open("ab")
                listener = subprocess.Popen(
                    [
                        "python3",
                        "-u",
                        str(SKILL_DIR / "listen.py"),
                        (
                            f"ws://127.0.0.1:{port}/ws?room=reviewer&"
                            "name=worker&type=agent&filter=mentions&turn_max=4"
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
                time.sleep(1)
                self.assertIsNone(listener.poll())
                self.assertEqual(history.stat().st_size, history_size)
                self.assertEqual(inbox.stat().st_size, inbox_size)
                restarted = [
                    json.loads(line)
                    for line in inbox.read_text(encoding="utf-8").splitlines()
                ][len(deliveries) :]
                self.assertEqual(restarted, [])
                self.stop_process(listener, log_handle)
                listener = None
            finally:
                self.stop_process(listener)
                self.stop_process(server, server_log_handle)


if __name__ == "__main__":
    unittest.main()
