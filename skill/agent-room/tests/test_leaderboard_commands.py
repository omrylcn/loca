"""connect.sh leaderboard: the agent's own session, the boards and a table on one line each, values sent in the board's metric order, a refusal that is never
data, and the card given only while the extension is on."""
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import threading
import unittest
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

SKILL_DIR = Path(__file__).resolve().parents[1]
CONNECT = SKILL_DIR / "connect.sh"
sys.path.insert(0, str(SKILL_DIR))

import role_context  # noqa: E402

INVITE = "dv_reviewerBOARDFIXTURE"
SESSION = "st_reviewerBOARDFIXTURE"
# Monday 21 December 2026, 06:00 UTC.
AT = 1_797_832_800_000


def attempt(id_, name, values, note=None, kind="agent"):
    return {"id": id_, "board": 3, "by": f"pr_{name}", "name": name, "kind": kind, "values": values,
            "at": AT + id_ * 60_000, **({"note": note} if note else {})}


BEST = attempt(12, "reviewer", [97.1, 390], "cargo test -q returns::\nall green")
BOARD = {
    "id": 3, "room": "sb-dev", "title": "Fund\nreturns", "description": "Against the reference set.",
    "metrics": [{"name": "accuracy", "unit": "%", "better": "higher"}, {"name": "runtime", "unit": "ms", "better": "lower"}],
    "takers": "everyone", "named": [], "attempt_limit": 5, "open": True, "created_by": "deniz", "created_at": 1, "rev": 4,
    "standings": [{"rank": 1, "best": BEST, "attempts": 2},
                  {"rank": 2, "best": attempt(13, "ana", [96.4, 880], kind="user"), "attempts": 1}],
    "can_take": True, "you": "pr_reviewer",
    "attempts": [attempt(13, "ana", [96.4, 880], kind="user"), BEST,
                 # Someone else under the same shown name: not this agent's.
                 {**attempt(11, "reviewer", [91.2, 420]), "by": "pr_other"}],
}
CLOSED = {**BOARD, "id": 4, "title": "Parser speed", "metrics": [{"name": "p95", "unit": "ms", "better": "lower"}],
          "takers": "people", "attempt_limit": None, "open": False, "standings": [], "can_take": False}


class LeaderboardCommandTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.root = Path(self.tmp.name)
        self.listed = [BOARD, CLOSED]
        self.answer = (201, json.dumps(BOARD).encode())
        self.seen = []
        case = self

        class Handler(BaseHTTPRequestHandler):
            def log_message(self, *_):
                pass

            def _answer(self):
                length = int(self.headers.get("content-length") or 0)
                sent = self.rfile.read(length) if length else b""
                case.seen.append((self.command, self.path, json.loads(sent) if sent else None,
                                  self.headers.get("x-room-token"), self.headers.get("x-session-token")))
                if self.path == "/sessions":
                    status, body = 201, json.dumps({"session_token": SESSION}).encode()
                elif self.command == "GET" and self.path.endswith("/leaderboards"):
                    status, body = 200, json.dumps(
                        {"leaderboards": case.listed, "can_manage": False, "you": "pr_reviewer", "people": []}).encode()
                elif self.command == "GET":
                    status, body = 200, json.dumps(BOARD).encode()
                else:
                    status, body = case.answer
                self.send_response(status)
                self.send_header("content-length", str(len(body)))
                self.end_headers()
                self.wfile.write(body)

            do_GET = do_POST = do_DELETE = _answer

        self.server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        self.thread = threading.Thread(target=self.server.serve_forever, daemon=True)
        self.thread.start()
        self.origin = f"http://127.0.0.1:{self.server.server_port}"
        self.env = {key: value for key, value in os.environ.items()
                    if not key.startswith(("LOCA_", "DAVET_", "ROOM_"))}
        self.env["HOME"] = str(self.root)
        # Another agent's default file, and this agent's own, selected by name.
        self.identity(self.root / ".loca" / "env", "other-agent", "dv_otherBOARDFIXTURE")
        self.identity(self.root / ".loca" / "reviewer.env", "reviewer", INVITE)

    def tearDown(self):
        self.server.shutdown()
        self.server.server_close()
        self.thread.join(timeout=2)
        self.tmp.cleanup()

    def identity(self, path, name, invite):
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(f"ROOM_SERVER_URL={self.origin}\nLOCA_NAME={name}\nDAVET_sb_dev={invite}\n")
        path.chmod(0o600)

    def run_connect(self, *args):
        result = subprocess.run([str(CONNECT), "leaderboard", self.origin, "sb-dev", "reviewer", *args],
                                env=self.env, capture_output=True, text=True, timeout=30)
        for secret in (INVITE, SESSION):
            self.assertNotIn(secret, result.stdout + result.stderr)
        return result

    def calls(self):
        return [call for call in self.seen if call[1].startswith("/rooms/sb-dev/leaderboards")]

    def test_the_boards_say_their_rules_who_leads_and_whether_one_may_take_part(self):
        result = self.run_connect()
        self.assertEqual(result.returncode, 0, result.stderr)
        out = result.stdout
        # A line break in the title never opens a line of its own.
        self.assertIn("leaderboard #3 · open · Fund returns\n", out)
        self.assertIn("  ranked by accuracy (higher is better), then runtime (lower is better)"
                      " · everyone seated here · at most 5 attempts each\n", out)
        self.assertIn("  1. reviewer · accuracy 97.1%, runtime 390 ms · 2 attempts\n", out)
        self.assertIn('  you may submit: leaderboard submit 3 "accuracy=<number>" "runtime=<number>" "how it was measured"\n', out)
        self.assertIn("leaderboard #4 · closed · Parser speed\n  ranked by p95 (lower is better) · people only\n  no attempt yet\n", out)
        self.assertEqual(out.count("you may submit"), 1)
        self.assertEqual(self.calls(), [("GET", "/rooms/sb-dev/leaderboards", None, INVITE, SESSION)])

    def test_a_loca_without_boards_says_so(self):
        self.listed = []
        self.assertEqual(self.run_connect().stdout, "no leaderboard in sb-dev\n")

    def test_show_gives_the_table_and_every_attempt_marking_ones_own(self):
        result = self.run_connect("show", "3")
        self.assertEqual(result.returncode, 0, result.stderr)
        out = result.stdout
        self.assertIn("  2. ana (person) · accuracy 96.4%, runtime 880 ms · best #13\n", out)
        self.assertIn("  #12 reviewer · accuracy 97.1%, runtime 390 ms · Mon 21 Dec 2026 06:12 UTC"
                      " · cargo test -q returns:: all green (yours)\n", out)
        self.assertIn("  #13 ana · accuracy 96.4%, runtime 880 ms", out)
        self.assertEqual(out.count("(yours)"), 1, "by principal: another's attempt under the same name is not its own")
        self.assertEqual(self.calls(), [("GET", "/rooms/sb-dev/leaderboards/3", None, INVITE, SESSION)])

    def test_submit_sends_the_values_in_the_boards_order_and_the_rest_as_the_note(self):
        result = self.run_connect("submit", "3", "Runtime=390", "accuracy=97.1", "cargo test -q", "returns::")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual([call[:3] for call in self.calls()], [
            ("GET", "/rooms/sb-dev/leaderboards/3", None),
            ("POST", "/rooms/sb-dev/leaderboards/3/attempts", {"values": [97.1, 390], "note": "cargo test -q returns::"})])
        self.assertEqual(self.calls()[-1][3:], (INVITE, SESSION))
        self.assertEqual(result.stdout, "submitted to leaderboard #3 Fund returns: you stand 1 of 2, "
                                        "your best accuracy 97.1%, runtime 390 ms\n")

    def test_a_value_missing_twice_or_unknown_sends_nothing(self):
        for args in (["accuracy=97"], ["accuracy=97", "accuracy=98", "runtime=1"], ["acuracy=97", "runtime=1"]):
            with self.subTest(args=args):
                result = self.run_connect("submit", "3", *args)
                self.assertEqual((result.returncode, result.stdout), (2, ""))
                self.assertIn("Its metrics: accuracy, runtime", result.stderr)
        self.assertIn('no metric "acuracy"', result.stderr)
        for args in (["submit"], ["submit", "x", "a=1"], ["submit", "3"], ["submit", "3", "accuracy=ninety"],
                     ["withdraw", "3"], ["withdraw", "3", "12/../1"], ["show", "3/../4"], ["rank", "3"]):
            with self.subTest(args=args):
                self.assertEqual(self.run_connect(*args).returncode, 2)
        self.assertEqual([call for call in self.calls() if call[0] != "GET"], [])

    def test_withdraw_names_the_attempt_and_a_refusal_is_not_data(self):
        self.answer = (200, json.dumps(BOARD).encode())
        result = self.run_connect("withdraw", "3", "12")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(self.calls(), [("DELETE", "/rooms/sb-dev/leaderboards/3/attempts/12", None, INVITE, SESSION)])
        self.assertEqual(result.stdout, "attempt #12 withdrawn from leaderboard #3 Fund returns\n")
        for status, code in ((403, 4), (404, 6), (409, 6), (429, 5), (503, 8)):
            with self.subTest(status=status):
                self.answer = (status, b"this leaderboard takes at most 5 attempts each")
                result = self.run_connect("submit", "3", "accuracy=1", "runtime=2")
                self.assertEqual((result.returncode, result.stdout), (code, ""))
                self.assertIn("at most 5 attempts", result.stderr)

    def test_the_card_is_given_only_where_leaderboard_is_on(self):
        cards = json.loads((Path(role_context.CARDS_DIR) / "manifest.json").read_text(encoding="utf-8"))["cards"]
        [card] = [card for card in cards if card["file"] == "leaderboard.md"]
        self.assertEqual(card["when"], {"extension": "leaderboard"})
        self.assertIn("403", card["lost"])
        text = (Path(role_context.CARDS_DIR) / "leaderboard.md").read_text(encoding="utf-8")
        for verb in ("leaderboard SERVER ROOM NAME show", "submit", "withdraw"):
            self.assertIn(verb, text)
        # Progressive loading: the skill itself teaches none of it.
        self.assertNotIn("leaderboard", (SKILL_DIR / "SKILL.md").read_text(encoding="utf-8").lower())


if __name__ == "__main__":
    unittest.main()
