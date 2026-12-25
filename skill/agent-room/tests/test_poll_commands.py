"""connect.sh poll, vote, poll-add and polls: the documented routes, the agent's own session, option numbers as the poll's
text shows them, a refusal that is never data, and the turn's hint for a poll (turn_marks.py)."""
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

import turn_marks  # noqa: E402

INVITE = "dv_reviewerPOLLFIXTURE"
SESSION = "st_reviewerPOLLFIXTURE"
REFUSED = (b"opening a poll takes the loca's Operator, the Master, a Smaster or an agent "
           b"of this loca; ask one of them")

POLL = {
    "id": 12, "room": "sb-dev", "question": "Which day\nsuits the release?",
    "options": [
        {"text": "Monday", "count": 1, "voters": ["ana"]},
        {"text": "Tuesday", "count": 2, "voters": ["bo", "reviewer"]},
    ],
    "multiple": False, "anonymous": False, "opened_by": "deniz", "opened_at": 1_800_000_000_000,
    "voters": 3, "voted": True, "mine": [1],
}
ANONYMOUS = {
    "id": 14, "room": "sb-dev", "question": "Run the gate nightly?",
    "options": [{"text": "Yes", "count": 0}, {"text": "No", "count": 1}],
    "multiple": True, "anonymous": True, "opened_by": "deniz", "opened_at": 1_800_000_000_000,
    "closed_at": 1_800_000_100_000, "closed_by": "deniz", "voters": 1, "voted": False, "mine": [],
}


class PollCommandTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.root = Path(self.tmp.name)
        self.answer = (201, json.dumps(POLL).encode())
        self.unauthorized_once = False
        self.seen = []
        case = self

        class Handler(BaseHTTPRequestHandler):
            def log_message(self, *_):
                pass

            def _send(self, status, body):
                self.send_response(status)
                plain = not body.startswith((b"[", b"{"))
                self.send_header("content-type", "text/plain" if plain else "application/json")
                self.send_header("content-length", str(len(body)))
                self.end_headers()
                self.wfile.write(body)

            def _answer(self):
                length = int(self.headers.get("content-length") or 0)
                sent = self.rfile.read(length) if length else b""
                case.seen.append({
                    "method": self.command, "path": self.path,
                    "invite": self.headers.get("x-room-token"),
                    "session": self.headers.get("x-session-token"),
                    "body": json.loads(sent) if sent else None,
                })
                if self.command == "POST" and self.path == "/sessions":
                    return self._send(201, json.dumps({"session_token": SESSION}).encode())
                if self.path.startswith("/rooms/sb-dev/polls"):
                    if case.unauthorized_once:
                        case.unauthorized_once = False
                        return self._send(401, b"invalid or missing session")
                    if self.command == "GET":
                        return self._send(200, json.dumps([POLL, ANONYMOUS]).encode())
                    return self._send(*case.answer)
                return self._send(404, b"not found")

            do_GET = do_POST = _answer

        self.server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        self.thread = threading.Thread(target=self.server.serve_forever, daemon=True)
        self.thread.start()
        self.origin = f"http://127.0.0.1:{self.server.server_port}"
        self.env = {key: value for key, value in os.environ.items()
                    if not key.startswith(("LOCA_", "DAVET_", "ROOM_"))}
        self.env["HOME"] = str(self.root)
        # Another agent's default file, and this agent's own, selected by name.
        self.identity(self.root / ".loca" / "env", "other-agent", "dv_otherPOLLFIXTURE")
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
        return subprocess.run([str(CONNECT), *args], env=self.env,
                              capture_output=True, text=True, timeout=30)

    def polls_calls(self):
        return [r for r in self.seen if r["path"].startswith("/rooms/sb-dev/polls")]

    def assert_no_secret(self, result):
        for secret in (INVITE, SESSION):
            self.assertNotIn(secret, result.stdout)
            self.assertNotIn(secret, result.stderr)

    def test_poll_opens_one_with_its_options_and_flags_as_the_agent(self):
        result = self.run_connect("poll", self.origin, "sb-dev", "reviewer", "Which day suits the release?",
                                  "Monday", "Tuesday", "--multiple", "--anonymous", "--closes-in", "90")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("poll #12 opened in sb-dev", result.stdout)
        [call] = self.polls_calls()
        self.assertEqual((call["method"], call["path"]), ("POST", "/rooms/sb-dev/polls"))
        body = call["body"]
        self.assertEqual(body["question"], "Which day suits the release?")
        self.assertEqual(body["options"], ["Monday", "Tuesday"])
        self.assertIs(body["multiple"], True)
        self.assertIs(body["anonymous"], True)
        self.assertIsInstance(body["closes_at"], int)
        # The agent's own invite and a session taken with it, never the default file's.
        self.assertEqual(call["invite"], INVITE)
        self.assertEqual(call["session"], SESSION)
        self.assert_no_secret(result)

    def test_poll_without_flags_sends_one_choice_named_and_no_closing_time(self):
        result = self.run_connect("poll", self.origin, "sb-dev", "reviewer", "Lunch?", "Yes", "No")
        self.assertEqual(result.returncode, 0, result.stderr)
        body = self.polls_calls()[0]["body"]
        self.assertEqual(body, {"question": "Lunch?", "options": ["Yes", "No"], "multiple": False, "anonymous": False})

    def test_poll_needs_a_question_and_two_options_before_any_request(self):
        for args in (["Lunch?", "Yes"], ["", "Yes", "No"], ["Lunch?", "Yes", "No", "--closes-in", "soon"],
                     # A mistyped flag is refused, never taken for an option of a named poll.
                     ["Lunch?", "Yes", "No", "--anonymus"], ["Lunch?", "Yes", "No", "--anonymous=true"],
                     ["Lunch?", "Yes", "No", "--closes-in"]):
            with self.subTest(args=args):
                result = self.run_connect("poll", self.origin, "sb-dev", "reviewer", *args)
                self.assertEqual(result.returncode, 2)
                self.assertEqual(result.stdout, "")
        self.assertEqual(self.polls_calls(), [])

    def test_a_refused_poll_says_the_servers_sentence_and_is_not_data(self):
        self.answer = (403, REFUSED)
        result = self.run_connect("poll", self.origin, "sb-dev", "reviewer", "Lunch?", "Yes", "No")
        self.assertEqual(result.returncode, 4)
        self.assertEqual(result.stdout, "")
        self.assertIn("opening a poll takes the loca's Operator", result.stderr)
        self.answer = (409, b"this loca already has 20 open polls; close one first")
        result = self.run_connect("poll", self.origin, "sb-dev", "reviewer", "Lunch?", "Yes", "No")
        self.assertEqual(result.returncode, 6)
        self.assertIn("20 open polls", result.stderr)

    def test_vote_sends_the_option_numbers_of_the_text_as_indexes(self):
        self.answer = (200, json.dumps(POLL).encode())
        result = self.run_connect("vote", self.origin, "sb-dev", "reviewer", "12", "2")
        self.assertEqual(result.returncode, 0, result.stderr)
        [call] = self.polls_calls()
        self.assertEqual((call["method"], call["path"]), ("POST", "/rooms/sb-dev/polls/12/vote"))
        self.assertEqual(call["body"], {"choices": [1]})
        self.assertIn("voted in poll #12: 2. Tuesday", result.stdout)
        self.seen.clear()
        self.run_connect("vote", self.origin, "sb-dev", "reviewer", "12", "1,2")
        self.assertEqual(self.polls_calls()[0]["body"], {"choices": [0, 1]})

    def test_after_two_dashes_an_option_may_start_with_dashes_and_the_answer_says_how_it_opened(self):
        result = self.run_connect("poll", self.origin, "sb-dev", "reviewer", "Which flag?", "--", "--fast", "--safe")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(self.polls_calls()[0]["body"]["options"], ["--fast", "--safe"])
        self.assertRegex(result.stdout, r"(names shown|anonymous), (one choice|several choices)")

    def test_poll_close_closes_the_agents_poll(self):
        self.answer = (200, json.dumps({**POLL, "closed_at": 5}).encode())
        result = self.run_connect("poll-close", self.origin, "sb-dev", "reviewer", "12")
        self.assertEqual(result.returncode, 0, result.stderr)
        [call] = self.polls_calls()
        self.assertEqual((call["method"], call["path"]), ("POST", "/rooms/sb-dev/polls/12/close"))
        self.assertIn("poll #12 closed", result.stdout)
        self.assertEqual(self.run_connect("poll-close", self.origin, "sb-dev", "reviewer", "x").returncode, 2)

    def test_poll_add_adds_one_option_as_the_agent_and_says_its_number(self):
        added = {**POLL, "added": True,
                 "options": POLL["options"] + [{"text": "Next Friday", "count": 0, "added_by": "reviewer"}]}
        self.answer = (200, json.dumps(added).encode())
        result = self.run_connect("poll-add", self.origin, "sb-dev", "reviewer", "12", " Next Friday ")
        self.assertEqual(result.returncode, 0, result.stderr)
        [call] = self.polls_calls()
        self.assertEqual((call["method"], call["path"]), ("POST", "/rooms/sb-dev/polls/12/options"))
        self.assertEqual(call["body"], {"text": " Next Friday "})
        self.assertEqual(call["invite"], INVITE)
        self.assertEqual(call["session"], SESSION)
        self.assertIn("option 3 added to poll #12: Next Friday", result.stdout)
        self.assert_no_secret(result)

    def test_poll_add_needs_a_poll_number_and_words_and_a_refusal_is_not_data(self):
        for args in (["x", "Friday"], ["12"], ["12", "   "]):
            with self.subTest(args=args):
                result = self.run_connect("poll-add", self.origin, "sb-dev", "reviewer", *args)
                self.assertEqual(result.returncode, 2)
                self.assertEqual(result.stdout, "")
        self.assertEqual(self.polls_calls(), [])
        self.answer = (409, b"you have added an option to this poll already; each person adds one")
        result = self.run_connect("poll-add", self.origin, "sb-dev", "reviewer", "12", "Friday")
        self.assertEqual(result.returncode, 6)
        self.assertEqual(result.stdout, "")
        self.assertIn("each person adds one", result.stderr)

    def test_vote_none_takes_the_ballot_back(self):
        self.answer = (200, json.dumps({**POLL, "voted": False, "mine": []}).encode())
        result = self.run_connect("vote", self.origin, "sb-dev", "reviewer", "12", "none")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(self.polls_calls()[0]["body"], {"choices": []})
        self.assertIn("vote taken back", result.stdout)

    def test_vote_refuses_a_bad_number_before_any_request(self):
        for choice in ("0", "two", "1,,2", "-1", ""):
            with self.subTest(choice=choice):
                result = self.run_connect("vote", self.origin, "sb-dev", "reviewer", "12", choice)
                self.assertEqual(result.returncode, 2)
        result = self.run_connect("vote", self.origin, "sb-dev", "reviewer", "x", "1")
        self.assertEqual(result.returncode, 2)
        self.assertEqual(self.polls_calls(), [])

    def test_vote_renews_a_refused_session_once(self):
        self.answer = (200, json.dumps(POLL).encode())
        self.unauthorized_once = True
        result = self.run_connect("vote", self.origin, "sb-dev", "reviewer", "12", "2")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(len(self.polls_calls()), 2)

    def test_polls_reads_each_poll_on_one_line_per_option_with_the_agents_own_vote(self):
        result = self.run_connect("polls", self.origin, "sb-dev", "reviewer")
        self.assertEqual(result.returncode, 0, result.stderr)
        out = result.stdout
        # A line break in the room's words never opens a line of its own.
        self.assertIn("poll #12 · open · One choice · names shown · 3 voted · by deniz: Which day suits the release?", out)
        self.assertIn("  1. Monday · 1 (ana)", out)
        self.assertIn("  2. Tuesday · 2 (bo, reviewer) · your vote", out)
        self.assertIn("poll #14 · closed · Several choices · anonymous · 1 voted · by deniz: Run the gate nightly?", out)
        self.assertIn("  2. No · 1\n", out)
        self.assertIn("vote: connect.sh vote", out)
        [call] = self.polls_calls()
        self.assertEqual((call["method"], call["path"]), ("GET", "/rooms/sb-dev/polls"))
        self.assert_no_secret(result)


def message(id_, kind=None, target="all"):
    m = {"id": id_, "room": "sb-dev", "sender": "deniz", "sender_type": "user",
         "target": target, "text": "Poll: Lunch?\n1. Yes\n2. No\nOne choice · names shown", "ts": id_}
    if kind:
        m["kind"] = kind
    return m


class PollTurnTest(unittest.TestCase):
    def test_a_turn_with_a_poll_names_it_and_how_to_vote(self):
        turn = {"t": "turn", "room": "sb-dev", "messages": [message(7), message(9, kind="poll")]}
        text = turn_marks.paragraph([turn], "reviewer", send=True)
        self.assertIn("#9", text)
        self.assertIn("connect.sh vote", text)
        self.assertNotIn("#7", text)

    def test_a_turn_without_a_poll_says_nothing_of_polls(self):
        self.assertEqual(turn_marks.paragraph([message(7), message(8, kind="announce")], "reviewer"), "")
        self.assertEqual(turn_marks.turn_text({"t": "turn", "messages": [message(7)]}, "reviewer"), "")


if __name__ == "__main__":
    unittest.main()
