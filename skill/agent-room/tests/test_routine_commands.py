"""connect.sh routines, routine-done and routine-undone: the agent's own session, the period named or read, times in the routine's own local time, a title that
stays one quoted line, a refusal that is never data, and the card shown only while the extension is on."""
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

INVITE = "dv_reviewerROUTINEFIXTURE"
SESSION = "st_reviewerROUTINEFIXTURE"
# Monday 21 December 2026, 06:00 UTC: 09:00 where the routine lives.
DUE = 1_797_832_800_000
WEEK = 7 * 86_400_000

REPORT = {
    "id": 7, "room": "sb-dev", "title": "Weekly\nreport", "owner": "pr_me", "cadence": "weekly", "day": 1,
    "due_minute": 540, "utc_offset_min": 180, "watchers": ["pr_ana"], "created_by": "deniz", "paused": False,
    "created_at": 1, "rev": 3, "next_due_at": DUE + WEEK, "history": [], "can_finish": True,
    "period": {"key": "2026-W52", "due_at": DUE, "state": "overdue"},
}
INVOICE = {
    **REPORT, "id": 8, "title": "Invoice", "owner": "pr_gone", "cadence": "monthly", "day": 31, "due_minute": 5,
    "utc_offset_min": -210, "can_finish": False,
    "period": {"key": "2026-12", "due_at": DUE, "state": "done", "done_by": "pr_ana", "done_at": DUE, "note": "sent"},
}
PAUSED = {**REPORT, "id": 9, "title": "Backup", "paused": True, "paused_reason": "owner_left", "utc_offset_min": 0}
for _gone in ("period", "next_due_at"):
    PAUSED.pop(_gone)
PEOPLE = [{"principal_id": "pr_me", "name": "reviewer", "kind": "agent", "seated": True},
          {"principal_id": "pr_ana", "name": "ana", "kind": "user", "seated": True}]


class RoutineCommandTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.root = Path(self.tmp.name)
        self.listed = [REPORT, INVOICE, PAUSED]
        self.answer = (200, json.dumps(REPORT).encode())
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
                elif self.command == "GET":
                    status, body = 200, json.dumps(
                        {"routines": case.listed, "can_manage": False, "people": PEOPLE}).encode()
                else:
                    status, body = case.answer
                self.send_response(status)
                self.send_header("content-length", str(len(body)))
                self.end_headers()
                self.wfile.write(body)

            do_GET = do_POST = _answer

        self.server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        self.thread = threading.Thread(target=self.server.serve_forever, daemon=True)
        self.thread.start()
        self.origin = f"http://127.0.0.1:{self.server.server_port}"
        self.env = {key: value for key, value in os.environ.items()
                    if not key.startswith(("LOCA_", "DAVET_", "ROOM_"))}
        self.env["HOME"] = str(self.root)
        # Another agent's default file, and this agent's own, selected by name.
        self.identity(self.root / ".loca" / "env", "other-agent", "dv_otherROUTINEFIXTURE")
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

    def run_connect(self, command, *args):
        result = subprocess.run([str(CONNECT), command, self.origin, "sb-dev", "reviewer", *args],
                                env=self.env, capture_output=True, text=True, timeout=30)
        for secret in (INVITE, SESSION):
            self.assertNotIn(secret, result.stdout + result.stderr)
        return result

    def calls(self):
        return [call for call in self.seen if call[1].startswith("/rooms/sb-dev/routines")]

    def test_routines_says_whose_each_is_and_when_in_its_own_local_time(self):
        result = self.run_connect("routines")
        self.assertEqual(result.returncode, 0, result.stderr)
        out = result.stdout
        # A line break in the title never opens a line of its own.
        self.assertIn("routine #7 · every Monday, 09:00 (UTC+3) · owner reviewer: Weekly report\n", out)
        self.assertIn("  2026-W52 · overdue · due Mon 21 Dec 2026 09:00 · you may mark it done\n", out)
        self.assertIn("routine #8 · monthly on day 31, 00:05 (UTC-3:30) · owner someone gone: Invoice\n", out)
        self.assertIn("  2026-12 · done · done by ana (sent)\n", out)
        self.assertIn("(UTC) · owner reviewer: Backup\n  paused: its owner has left\n", out)
        self.assertEqual(self.calls(), [("GET", "/rooms/sb-dev/routines", None, INVITE, SESSION)])

    def test_a_loca_without_routines_says_so(self):
        self.listed = []
        self.assertEqual(self.run_connect("routines").stdout, "no routine in sb-dev\n")

    def done(self, key, listed_next="2026-W53"):
        """REPORT after the week rolled over: `key` done and in the past, the next one shown."""
        return {**REPORT, "period": {"key": listed_next, "due_at": DUE + WEEK, "state": "upcoming"},
                "history": [{"key": key, "due_at": DUE, "state": "done", "done_by": "pr_me"}]}

    def test_routine_done_marks_the_period_named_as_the_agent_and_prints_that_one(self):
        self.answer = (200, json.dumps(self.done("2026-W52")).encode())
        result = self.run_connect("routine-done", "7@2026-W52", 'sent; "all" of it')
        self.assertEqual(result.returncode, 0, result.stderr)
        # The period named goes straight to the server: nothing is read first.
        self.assertEqual(self.calls(), [("POST", "/rooms/sb-dev/routines/7/done",
                                         {"period": "2026-W52", "note": 'sent; "all" of it'}, INVITE, SESSION)])
        self.assertEqual(result.stdout, "routine #7 Weekly report: 2026-W52 is done, "
                                        "next due Mon 28 Dec 2026 09:00 (UTC+3)\n")

    def test_without_a_period_the_one_the_list_shows_is_sent(self):
        self.answer = (200, json.dumps(
            {**REPORT, "period": {**REPORT["period"], "state": "done", "done_by": "pr_me"}}).encode())
        result = self.run_connect("routine-done", "7")
        self.assertEqual([call[:3] for call in self.calls()], [
            ("GET", "/rooms/sb-dev/routines", None),
            ("POST", "/rooms/sb-dev/routines/7/done", {"period": "2026-W52"})])
        self.assertIn("2026-W52 is done", result.stdout)

    def test_a_repeat_after_the_week_rolled_over_marks_nothing(self):
        self.listed = [self.done("2026-W52"), PAUSED]
        result = self.run_connect("routine-done", "7")
        self.assertEqual((result.returncode, result.stdout), (6, ""))
        self.assertIn("2026-W53 is upcoming", result.stderr)
        self.assertIn("7@2026-W53", result.stderr)
        for unknown in ("9", "404"):
            self.assertEqual(self.run_connect("routine-done", unknown).returncode, 6)
        self.assertEqual([call for call in self.calls() if call[0] == "POST"], [])

    def test_routine_undone_takes_back_the_period_named_or_shown(self):
        # Not done as listed: nothing to take back, and nothing is asked. A period that is named is the server's to judge.
        result = self.run_connect("routine-undone", "7")
        self.assertEqual((result.returncode, result.stdout), (6, ""))
        self.assertIn("NOT UNDONE: routine #7: 2026-W52 is overdue, not done", result.stderr)
        self.assertEqual([call for call in self.calls() if call[0] == "POST"], [])
        done = {**REPORT, "period": {**REPORT["period"], "state": "done", "done_by": "pr_me", "done_at": DUE}}
        for given, listed in (("7@2026-W52", REPORT), ("7", done)):
            with self.subTest(given=given):
                self.listed = [listed]
                self.seen.clear()
                result = self.run_connect("routine-undone", given)
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assertEqual(self.calls()[-1][:3],
                                 ("POST", "/rooms/sb-dev/routines/7/undone", {"period": "2026-W52"}))
                self.assertIn("2026-W52 is overdue", result.stdout)
        self.assertEqual(self.run_connect("routine-undone", "7", "a note").returncode, 2)

    def test_a_wrong_number_or_period_asks_nothing_and_a_refusal_is_not_data(self):
        for args in ([], ["x"], ["7/../8"], ["7@"], ["7@last"], ["7@2026-W52/../x"], ["7@2026-W52\n"]):
            for command in ("routine-done", "routine-undone"):
                with self.subTest(command=command, args=args):
                    self.assertEqual(self.run_connect(command, *args).returncode, 2)
        self.assertEqual(self.calls(), [])
        for status, code in ((403, 4), (404, 6), (409, 6), (429, 5), (503, 8)):
            with self.subTest(status=status):
                self.answer = (status, b"only its owner marks a routine done")
                result = self.run_connect("routine-done", "7@2026-12")
                self.assertEqual((result.returncode, result.stdout), (code, ""))
                self.assertIn("only its owner", result.stderr)

    def test_the_card_is_given_only_where_routines_are_on(self):
        cards = json.loads((Path(role_context.CARDS_DIR) / "manifest.json").read_text(encoding="utf-8"))["cards"]
        [card] = [card for card in cards if card["file"] == "routines.md"]
        self.assertEqual(card["when"], {"extension": "routines"})


if __name__ == "__main__":
    unittest.main()
