"""A read is not refused for a session the server no longer accepts.

A read needs no session: the loca's invite opens it. The identity file may
still hold a session the server refused after it restarted (the listener
renews its own and keeps it to itself). The read used to send that session
with the invite, meet 401 "davet required" and read nothing, while `send`
renewed and went through. It now drops the session and reads once more with
the invite alone.
"""
import json
import os
from pathlib import Path
import subprocess
import tempfile
import threading
import unittest
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

SKILL_DIR = Path(__file__).resolve().parents[1]


class ReadWithStaleSessionTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.root = Path(self.tmp.name)
        self.requests = []
        self.invite_opens = True
        case = self

        class Handler(BaseHTTPRequestHandler):
            def log_message(self, *_):
                pass

            def do_GET(self):
                session = self.headers.get("x-session-token")
                invite = self.headers.get("x-room-token")
                case.requests.append((self.path, invite, session))
                if session is None and invite == "dv_test" and case.invite_opens:
                    status, body = 200, json.dumps([{"id": 9, "room": "sb-dev", "text": "hi"}])
                else:
                    status, body = 401, "davet required for this loca"
                raw = body.encode()
                self.send_response(status)
                self.send_header("content-length", str(len(raw)))
                self.end_headers()
                self.wfile.write(raw)

        self.server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        threading.Thread(target=self.server.serve_forever, daemon=True).start()
        self.origin = f"http://127.0.0.1:{self.server.server_port}"
        self.env_file = self.root / "reviewer.env"
        self.env_file.write_text(
            f"ROOM_SERVER_URL={self.origin}\nLOCA_NAME=reviewer\nDAVET_sb_dev=dv_test\n"
            "LOCA_SESSION=st_stale\nLOCA_SESSION_LOCA=sb-dev\n")
        self.env_file.chmod(0o600)
        self.env = {key: value for key, value in os.environ.items()
                    if not key.startswith(("LOCA_", "DAVET_", "ROOM_"))}
        self.env.update(HOME=str(self.root), LOCA_ENV=str(self.env_file))

    def tearDown(self):
        self.server.shutdown()
        self.server.server_close()
        self.tmp.cleanup()

    def since(self):
        return subprocess.run(
            [str(SKILL_DIR / "connect.sh"), "since", self.origin, "sb-dev", "0"],
            env=self.env, capture_output=True, text=True, timeout=15)

    def test_a_refused_session_is_dropped_and_the_invite_reads(self):
        kept = self.env_file.read_text()
        result = self.since()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(json.loads(result.stdout)[0]["id"], 9)
        self.assertEqual([(invite, session) for _, invite, session in self.requests],
                         [("dv_test", "st_stale"), ("dv_test", None)])
        self.assertEqual(self.env_file.read_text(), kept, "a read writes nothing")

    def test_a_refused_invite_is_still_refused_once(self):
        self.invite_opens = False
        result = self.since()
        self.assertEqual(result.returncode, 7, result.stderr)
        self.assertIn("UNAUTHORIZED (401)", result.stderr)
        self.assertEqual(len(self.requests), 2, "one retry, never a loop")


if __name__ == "__main__":
    unittest.main()
