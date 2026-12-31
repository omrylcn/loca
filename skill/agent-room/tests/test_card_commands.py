"""connect.sh cards and card: the cards that apply in a loca, as the server serves them, with the kit's own
for an older server; one card's text by its id; the agent's own credentials, and a refusal that is never data."""
import hashlib
import json
import os
import subprocess
import sys
import tempfile
import threading
import unittest
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

SKILL_DIR = Path(__file__).resolve().parents[1]
CONNECT = SKILL_DIR / "connect.sh"
sys.path.insert(0, str(SKILL_DIR))

import role_context  # noqa: E402

INVITE = "dv_reviewerCARDSFIXTURE"
SESSION = "st_reviewerCARDSFIXTURE"
SERVED = [
    {"id": "board", "title": "Loca Board", "body": "The board, in the server's words.",
     "version": hashlib.sha256(b"The board, in the server's words.").hexdigest()[:16], "lost": "The board is off."},
    {"id": "leaderboard", "title": "Leaderboard", "body": "Post your score:\n  connect.sh score ...",
     "version": hashlib.sha256(b"Post your score:\n  connect.sh score ...").hexdigest()[:16],
     "lost": "Scores are off."},
]


class CardCommandTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.root = Path(self.tmp.name)
        self.cards = (200, json.dumps(SERVED).encode())
        self.settings = {"extensions": ["board", "notes"], "lead": "reviewer"}
        self.pin = (404, b"no such route")
        self.seen = []
        case = self

        class Handler(BaseHTTPRequestHandler):
            def log_message(self, *_):
                pass

            def do_GET(self):  # noqa: N802 — the stdlib's name
                case.seen.append((self.path, self.headers.get("x-room-token")))
                if self.path.startswith("/rooms/sb-dev/cards"):
                    status, body = case.cards
                elif self.path == "/rooms/sb-dev/settings":
                    status, body = 200, json.dumps(case.settings).encode()
                elif self.path == "/rooms/sb-dev/pin":
                    status, body = case.pin
                else:
                    status, body = 404, b"no such route"
                self.send_response(status)
                self.send_header("content-length", str(len(body)))
                self.end_headers()
                self.wfile.write(body)

            def do_POST(self):  # noqa: N802 — the stdlib's name
                body = json.dumps({"session_token": SESSION}).encode()
                self.send_response(201)
                self.send_header("content-length", str(len(body)))
                self.end_headers()
                self.wfile.write(body)

        self.server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        self.thread = threading.Thread(target=self.server.serve_forever, daemon=True)
        self.thread.start()
        self.origin = f"http://127.0.0.1:{self.server.server_port}"
        self.env = {key: value for key, value in os.environ.items()
                    if not key.startswith(("LOCA_", "DAVET_", "ROOM_"))}
        self.env["HOME"] = str(self.root)
        identity = self.root / ".loca" / "reviewer.env"
        identity.parent.mkdir(parents=True)
        identity.write_text(f"ROOM_SERVER_URL={self.origin}\nLOCA_NAME=reviewer\nDAVET_sb_dev={INVITE}\n")
        identity.chmod(0o600)

    def tearDown(self):
        self.server.shutdown()
        self.server.server_close()
        self.thread.join(timeout=2)
        self.tmp.cleanup()

    def run_connect(self, command, *args):
        result = subprocess.run([str(CONNECT), command, self.origin, "sb-dev", "reviewer", *args],
                                env=self.env, capture_output=True, text=True, timeout=30)
        for secret in (INVITE, SESSION):
            self.assertNotIn(secret, result.stdout + result.stderr)
        return result

    def test_cards_lists_what_the_server_serves_here(self):
        result = self.run_connect("cards")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(result.stdout, (
            f"board · Loca Board · {SERVED[0]['version']}\n"
            f"leaderboard · Leaderboard · {SERVED[1]['version']}\n"
            "Read one: connect.sh card SERVER sb-dev reviewer <id>\n"))
        self.assertIn(("/rooms/sb-dev/cards?name=reviewer", INVITE), self.seen)

    def test_card_prints_one_cards_text_from_the_server(self):
        result = self.run_connect("card", "leaderboard")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(result.stdout, f"[Leaderboard · {SERVED[1]['version']}]\n"
                                        "Post your score:\n  connect.sh score ...\n")
        missing = self.run_connect("card", "vault")
        self.assertEqual((missing.returncode, missing.stdout), (6, ""))
        self.assertIn("no card vault applies in sb-dev", missing.stderr)
        self.assertEqual(self.run_connect("card").returncode, 2)

    def test_an_older_server_gives_the_kits_own_cards(self):
        self.cards = (404, b"no such route")
        result = self.run_connect("cards")
        self.assertEqual(result.returncode, 0, result.stderr)
        text = (Path(role_context.CARDS_DIR) / "board.md").read_text(encoding="utf-8").strip()
        version = hashlib.sha256(text.encode()).hexdigest()[:16]
        self.assertIn(f"board · Loca Board · {version}\n", result.stdout)
        self.assertTrue(result.stdout.startswith("lead · "), result.stdout)
        self.assertIn("notes · Notes · ", result.stdout)
        self.assertIn("The server's cards could not be read here: these are the kit's own.", result.stderr)
        one = self.run_connect("card", "board")
        self.assertEqual(one.returncode, 0, one.stderr)
        self.assertEqual(one.stdout, f"[Loca Board · {version}]\n{text}\n")

    def test_context_gives_the_servers_cards_and_says_when_it_cannot(self):
        read = self.run_connect("context")
        self.assertEqual(read.returncode, 0, read.stderr)
        self.assertIn("The board, in the server's words.", read.stdout)
        self.assertNotIn("the kit's own", read.stderr)
        # Longer than one environment string may be, and still read.
        self.cards = (200, json.dumps([{"id": "x" + chr(97 + i), "body": "word " * 1500} for i in range(26)]).encode())
        self.assertIn("[xz]", self.run_connect("context").stdout)
        for unread in ((403, b"no cards here"), (200, b"<html>"), (200, b""), (200, b'[{"id": 7}]'), (200, b'[{"\xe9')):
            self.cards = unread
            own = self.run_connect("context")
            self.assertEqual(own.returncode, 0, own.stderr)
            self.assertIn("[Notes]", own.stdout)
            self.assertIn("these are the kit's own", own.stderr)

    def test_context_ends_with_the_locas_pin_when_there_is_one(self):
        self.assertNotIn("Pinned", self.run_connect("context").stdout, "an older server: no pin")
        self.pin = (200, b'{"pin": null, "can_manage": false}')
        self.assertNotIn("Pinned", self.run_connect("context").stdout)
        pinned = {"by": "ayse", "at": 1, "message": {
            "id": 42, "sender": "bora", "text": "\n Release plan\x1b[31m:\u202e tag, then notes\nstep 2"}}
        self.pin = (200, json.dumps({"pin": pinned, "can_manage": False}).encode())
        read = self.run_connect("context")
        self.assertEqual(read.returncode, 0, read.stderr)
        self.assertIn("The board, in the server's words.", read.stdout)
        self.assertTrue(read.stdout.endswith(
            "Pinned for everyone here by ayse: #42 bora: Release plan[31m: tag, then notes\n"), read.stdout)
        pinned["message"]["text"] = "x" * 900
        self.pin = (200, json.dumps({"pin": pinned}).encode())
        self.assertTrue(self.run_connect("context").stdout.endswith("x" * 200 + " …\n"))
        pinned["message"].update(text="", attachments=[{"name": "plan.pdf"}, {"name": "costs\n.csv"}, {}, 7])
        self.pin = (200, json.dumps({"pin": pinned}).encode())
        self.assertRegex(self.run_connect("context").stdout, r"#42 bora: plan\.pdf, costs ?\.csv\n$")
        for unread in ((403, b"no pin here"), (200, b"<html>"), (200, b'{"pin": {"message": 7}}')):
            self.pin = unread
            read = self.run_connect("context")
            self.assertEqual(read.returncode, 0, read.stderr)
            self.assertNotIn("Pinned", read.stdout)

    def test_what_a_card_hides_is_not_printed(self):
        self.cards = (200, json.dumps([{"id": "board", "title": "Board\x1b[31m", "body": "Do\u202e it\x07."}]).encode())
        self.assertIn("board · Board[31m · ", self.run_connect("cards").stdout)
        self.assertTrue(self.run_connect("card", "board").stdout.endswith("]\nDo it.\n"))

    def test_an_answer_that_is_no_card_list_gives_the_kits_own_and_says_so(self):
        # An object is no loca's settings here: Focus is off, and stays unnamed.
        for answer in (b"<html>not cards</html>", b'{"error": "busy"}', b"{}", b""):
            self.cards = (200, answer)
            listed = self.run_connect("cards")
            self.assertEqual(listed.returncode, 0, listed.stderr)
            self.assertIn("board · Loca Board · ", listed.stdout)
            self.assertNotIn("Focus", listed.stdout)
            self.assertIn("these are the kit's own", listed.stderr)
            one = self.run_connect("card", "board")
            self.assertTrue(one.stdout.startswith("[Loca Board · "), one.stdout + one.stderr)
            self.assertEqual(self.run_connect("card", "focus").returncode, 6)

    def test_without_settings_no_card_is_guessed(self):
        self.cards = (403, b"no cards here")
        self.settings = None
        for command in (("cards",), ("card", "board"), ("context",)):
            result = self.run_connect(*command)
            self.assertEqual(result.returncode, 1, result.stdout)
            self.assertIn("settings could not be read", result.stderr)
            self.assertNotIn("Notes", result.stdout)

    def test_a_refusal_is_never_data(self):
        self.cards = (429, b"slow down")
        result = self.run_connect("cards")
        self.assertEqual((result.returncode, result.stdout), (5, ""))
        self.assertIn("RATE-LIMITED", result.stderr)


if __name__ == "__main__":
    unittest.main()
