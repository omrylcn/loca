"""`connect.sh meeting-show` and `meeting-show-end`: what they send for a Meeting's screen, what they refuse before sending, and their exit codes."""
import json
import os
import subprocess
import tempfile
import threading
import unittest
from http.server import BaseHTTPRequestHandler, HTTPServer
from pathlib import Path

SKILL_DIR = Path(__file__).resolve().parents[1]
MADE_UP_INVITE = "made-up-invite"


class FakeLoca:
    """Answers the stage's route with the codes it is given, in order."""

    def __init__(self, codes):
        self.codes, self.asked = list(codes), []
        fake = self

        class Handler(BaseHTTPRequestHandler):
            def _answer(self):
                size = int(self.headers.get("content-length") or 0)
                body = self.rfile.read(size).decode()
                if self.path == "/sessions":
                    fake.asked.append(("session", None, None))
                    self._write(201, json.dumps({"session_token": "made-up-new"}))
                    return
                fake.asked.append((self.command, self.path, json.loads(body) if body else None))
                code = fake.codes.pop(0)
                self._write(code, "" if code == 204 else "you do not have the screen here")

            def _write(self, code, text):
                self.send_response(code)
                self.send_header("content-length", str(len(text)))
                self.end_headers()
                self.wfile.write(text.encode())

            do_POST = do_DELETE = _answer

            def log_message(self, *_):
                pass

        self.http = HTTPServer(("127.0.0.1", 0), Handler)
        self.url = f"http://127.0.0.1:{self.http.server_port}"
        threading.Thread(target=self.http.serve_forever, daemon=True).start()

    def close(self):
        self.http.shutdown()
        self.http.server_close()


class MeetingShowTests(unittest.TestCase):
    def run_kit(self, codes, *args, body=None):
        fake = FakeLoca(codes)
        self.addCleanup(fake.close)
        with tempfile.TemporaryDirectory() as home:
            env_file = Path(home) / "nova.env"
            env_file.write_text(
                f"ROOM_SERVER_URL={fake.url}\nLOCA_NAME=nova\nDAVET_desk={MADE_UP_INVITE}\n"
                "LOCA_SESSION=made-up-session\nLOCA_SESSION_LOCA=desk\n", encoding="utf-8")
            env_file.chmod(0o600)
            done = subprocess.run(
                ["bash", str(SKILL_DIR / "connect.sh"), args[0], fake.url, "desk", "nova", *args[1:]],
                env={**os.environ, "LOCA_ENV": str(env_file), "HOME": home},
                input=body, capture_output=True, timeout=30)
        return done, fake.asked

    def test_a_view_is_sent_as_it_is_without_a_terminals_colours(self):
        body = "\x1b[31m-eski\x1b[0m\n+yeni şğı \"q\" $HOME `id`\n\x1b]0;title\x07 last\n".encode()
        done, asked = self.run_kit([204], "meeting-show", "diff", "The fix; `id`", body=body)
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertEqual(asked, [("POST", "/rooms/desk/meeting/stage", {
            "kind": "diff", "title": "The fix; `id`",
            "body": "-eski\n+yeni şğı \"q\" $HOME `id`\n last\n"})])
        self.assertIn(b"shown to everyone in the meeting", done.stdout)

    def test_the_largest_view_goes_and_a_larger_or_empty_one_is_not_sent(self):
        done, asked = self.run_kit([204], "meeting-show", "text", "Large", body=b"x" * 65536)
        self.assertEqual((done.returncode, len(asked[0][2]["body"])), (0, 65536))
        for body, says in ((b"x" * 65537, b"64 KiB"), (b" \n", b"empty")):
            done, asked = self.run_kit([204], "meeting-show", "text", "No", body=body)
            self.assertEqual((done.returncode, asked), (2, []))
            self.assertIn(says, done.stderr)

    def test_a_wrong_kind_or_no_title_is_not_sent(self):
        for args in (("html", "T"), ("text",), ("text", "two", "words")):
            done, asked = self.run_kit([204], "meeting-show", *args, body=b"x")
            self.assertEqual((done.returncode, asked), (2, []), args)

    def test_a_refusal_exits_as_send_does_and_says_the_servers_sentence(self):
        for code, exit_code in ((403, 4), (429, 5), (503, 8)):
            done, _ = self.run_kit([code], "meeting-show", "text", "T", body=b"x")
            self.assertEqual(done.returncode, exit_code)
            self.assertIn(b"NOT SHOWN (HTTP %d): you do not have" % code, done.stderr)
            self.assertEqual(done.stdout, b"")

    def test_an_expired_session_is_taken_anew_once(self):
        done, asked = self.run_kit([401, 204], "meeting-show", "text", "T", body=b"x")
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertEqual([a[0] for a in asked], ["POST", "session", "POST"])
        done, _ = self.run_kit([401, 401], "meeting-show", "text", "T", body=b"x")
        self.assertEqual(done.returncode, 7)

    def test_the_screen_is_given_back(self):
        done, asked = self.run_kit([204], "meeting-show-end")
        self.assertEqual((done.returncode, asked), (0, [("DELETE", "/rooms/desk/meeting/stage", None)]))
        done, _ = self.run_kit([403], "meeting-show-end")
        self.assertEqual(done.returncode, 4)
        self.assertIn(b"NOT ENDED", done.stderr)


if __name__ == "__main__":
    unittest.main()
