"""The kit's coworker commands: an agent names the human it works with, reads
whether they accepted, gets the server's own sentence when it is refused (and
while the Building's coworker rules are off, when nobody is asked), and is told
plainly when the server is older than the kit. A caretaker is told it
has none. The real server runs for those; a stand-in plays the older server."""
import http.server
import json
import os
import tempfile
import threading
import unittest
import urllib.error
import urllib.request
from pathlib import Path
from unittest import mock

import test_profile_commands as profile_e2e
from test_listener_backfill_e2e import request_json

ADMIN = profile_e2e.ADMIN
# The profile commands' server and identity set-up, shared as functions. Not
# bound to a module name: the loader would run its tests here a second time.
_shared = vars(profile_e2e.ProfileCommandsEndToEndTests)


def with_session(url, session, method="GET"):
    request = urllib.request.Request(url, data=b"" if method == "POST" else None, method=method)
    request.add_header("x-session-token", session)
    with urllib.request.urlopen(request, timeout=10) as response:
        payload = response.read()
    return json.loads(payload) if payload else None


class CoworkerCommandsEndToEndTests(unittest.TestCase):
    setUpClass = _shared["setUpClass"]
    setUp = _shared["setUp"]
    tearDown = _shared["tearDown"]
    member = _shared["member"]
    identity = _shared["identity"]
    run_kit = _shared["run_kit"]
    assert_no_secret = _shared["assert_no_secret"]

    def person(self, name):
        """A human the Master admits, signed in: their key and session."""
        made = request_json(f"{self.base}/members", method="POST", admin_token=ADMIN,
                            body={"name": name, "kind": "user"})
        key = next(v for v in made.values() if isinstance(v, str) and v.startswith("mb_"))
        session = request_json(f"{self.base}/sessions", method="POST", token=key,
                               body={"name": name, "kind": "user"})["session_token"]
        return key, session

    def rules(self, on):
        """The Master's switch: nobody is asked to be a coworker while it is off."""
        request_json(f"{self.base}/building/settings", method="PUT", admin_token=ADMIN,
                     body={"coworker_rules": on})

    def test_while_the_rules_are_off_nobody_is_asked(self):
        env, _ = self.identity("skiff-bot", self.member("skiff-bot"))
        _, human = self.person("marla-cw")
        refused = self.run_kit(env, "coworker-set", self.base, "skiff-bot", "marla-cw")
        self.assertEqual(refused.returncode, 2, refused.stderr)
        self.assertEqual(refused.stdout, "")
        self.assertIn("REFUSED (409): the coworker rules are off in this Building: nobody is "
                      "asked to be a coworker until the Master turns them on", refused.stderr)
        page = with_session(f"{self.base}/notifications", human)
        self.assertEqual([n for n in page["notifications"]
                          if n.get("action") == "coworker-request"], [])

    def test_an_agent_names_its_human_and_reads_the_answer(self):
        key = self.member("skiff-bot")
        env, env_file = self.identity("skiff-bot", key)
        human_key, human = self.person("marla-cw")

        shown = self.run_kit(env, "coworker", self.base, "skiff-bot")
        self.assertEqual(shown.returncode, 0, shown.stderr)
        self.assertIn("coworker: the Master (the coworker rules are off here: nobody is asked)",
                      shown.stdout)
        self.assertNotIn("coworker-set", shown.stdout)

        self.rules(True)
        shown = self.run_kit(env, "coworker", self.base, "skiff-bot")
        self.assertIn("coworker: the Master (no human has accepted; name yours with coworker-set)",
                      shown.stdout)
        asked = self.run_kit(env, "coworker-set", self.base, "skiff-bot", "@marla-cw")
        self.assertEqual(asked.returncode, 0, asked.stderr)
        self.assertIn("@marla-cw was asked", asked.stdout)
        self.assertIn("coworker: the Master", asked.stdout)
        self.assertIn("waiting: @marla-cw has not answered", asked.stdout)

        # Marla accepts from her own notifications, with the rules off: while
        # they are on, her accept waits for the Master's word.
        self.rules(False)
        page = with_session(f"{self.base}/notifications", human)
        notice = next(n for n in page["notifications"] if n.get("action") == "coworker-request")
        request_id = notice["coworker_request"]["id"]
        with_session(f"{self.base}/coworker-requests/{request_id}/accept", human, "POST")

        shown = self.run_kit(env, "coworker", self.base, "skiff-bot")
        self.assertEqual(shown.returncode, 0, shown.stderr)
        self.assertIn("coworker: @marla-cw", shown.stdout)
        self.assertNotIn("waiting:", shown.stdout)

        self.rules(True)
        for args, code, said in (
                (["marla-cw"], 2, "REFUSED (409): @marla-cw is already your coworker"),
                (["nobody-cw"], 2, "REFUSED (404): nobody in this Building is named @nobody-cw"),
                (["skiff-bot"], 2, "an agent is not its own coworker"),
                (["two words"], 2, "usage: connect.sh coworker-set"),
                ([], 2, "usage: connect.sh coworker-set")):
            result = self.run_kit(env, "coworker-set", self.base, "skiff-bot", *args)
            with self.subTest(args=args):
                self.assertEqual(result.returncode, code, result.stderr)
                self.assertEqual(result.stdout, "")
                self.assertIn(said, result.stderr)

        # Declined: the same person is not asked again for a day (exit 5).
        _, nell = self.person("nell-cw")
        self.assertEqual(self.run_kit(env, "coworker-set", self.base, "skiff-bot",
                                      "nell-cw").returncode, 0)
        page = with_session(f"{self.base}/notifications", nell)
        notice = next(n for n in page["notifications"] if n.get("action") == "coworker-request")
        with_session(f"{self.base}/coworker-requests/{notice['coworker_request']['id']}/decline",
                     nell, "POST")
        again = self.run_kit(env, "coworker-set", self.base, "skiff-bot", "nell-cw")
        self.assertEqual(again.returncode, 5, again.stderr)
        self.assertIn("RATE-LIMITED (429): @nell-cw declined your request less than a day ago",
                      again.stderr)

        session = next(line.split("=", 1)[1] for line in env_file.read_text().splitlines()
                       if line.startswith("LOCA_LOBBY_SESSION="))
        for result in (shown, asked):
            self.assert_no_secret(result, key, session, human_key, human)

    def test_a_person_does_not_name_a_coworker(self):
        _, human = self.person("orla-cw")
        request = urllib.request.Request(
            f"{self.base}/profile/coworker", data=json.dumps({"name": "orla-cw"}).encode(),
            method="PUT")
        request.add_header("content-type", "application/json")
        request.add_header("x-session-token", human)
        with self.assertRaises(urllib.error.HTTPError) as refused:
            urllib.request.urlopen(request, timeout=10)
        self.assertEqual(refused.exception.code, 403)
        self.assertIn("only an agent names its coworker", refused.exception.read().decode())


class CoworkerCaretakerEndToEndTests(unittest.TestCase):
    """The caretaker stands outside the coworker rules: `coworker` says it has
    none, and the server refuses its ask with its own sentence."""
    setUpClass = _shared["setUpClass"]
    tearDown = _shared["tearDown"]
    member = _shared["member"]
    identity = _shared["identity"]
    run_kit = _shared["run_kit"]
    person = CoworkerCommandsEndToEndTests.person

    def setUp(self):
        # The server reads its caretakers from its environment at start.
        with mock.patch.dict(os.environ, {"LOCA_CARETAKERS": "keeper-bot"}):
            _shared["setUp"](self)

    def test_a_caretaker_has_no_coworker_and_names_none(self):
        env, _ = self.identity("keeper-bot", self.member("keeper-bot"))
        self.person("tamsin-cw")

        shown = self.run_kit(env, "coworker", self.base, "keeper-bot")
        self.assertEqual(shown.returncode, 0, shown.stderr)
        self.assertEqual(shown.stdout.strip(), "coworker: none (the coworker rules do not "
                                               "bind a caretaker or a Master Agent)")

        asked = self.run_kit(env, "coworker-set", self.base, "keeper-bot", "tamsin-cw")
        self.assertEqual(asked.returncode, 4, asked.stderr)
        self.assertEqual(asked.stdout, "")
        self.assertIn("REFUSED (403): a caretaker or a Master Agent has no coworker: the "
                      "coworker rules do not bind it", asked.stderr)


class _OlderServer(http.server.BaseHTTPRequestHandler):
    """A server from before the coworker relation: a session, and no route."""

    def do_POST(self):
        self.rfile.read(int(self.headers.get("content-length") or 0))
        data = json.dumps({"session_token": "ses_" + "older" + "1" * 20}).encode()
        self.send_response(201)
        self.send_header("content-type", "application/json")
        self.send_header("content-length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def _nothing(self):
        self.rfile.read(int(self.headers.get("content-length") or 0))
        self.send_response(404)
        self.send_header("content-length", "0")
        self.end_headers()

    do_GET = _nothing
    do_PUT = _nothing

    def log_message(self, *args):
        pass


class CoworkerOlderServerTests(unittest.TestCase):
    identity = _shared["identity"]
    run_kit = _shared["run_kit"]

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.root = Path(self.tmp.name)
        self.server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), _OlderServer)
        self.thread = threading.Thread(target=self.server.serve_forever, daemon=True)
        self.thread.start()
        self.base = f"http://127.0.0.1:{self.server.server_address[1]}"

    def tearDown(self):
        self.server.shutdown()
        self.server.server_close()
        self.thread.join(timeout=5)
        self.tmp.cleanup()

    def test_an_older_server_is_named_as_such(self):
        env, _ = self.identity("skiff-bot", "mb_" + "older" + "2" * 20)
        for args in (["coworker"], ["coworker-set", "marla-cw"]):
            command, rest = args[0], args[1:]
            result = self.run_kit(env, command, self.base, "skiff-bot", *rest)
            with self.subTest(command=command):
                self.assertEqual(result.returncode, 9, result.stderr)
                self.assertEqual(result.stdout, "")
                self.assertIn("this Building's server does not know coworkers yet", result.stderr)
