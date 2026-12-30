"""loca.py: the kit from Python alone, with no bash, curl or jq on the PATH, and the same service as runtime.sh starts."""
import contextlib
import io
import json
import os
import re
import shlex
import shutil
import signal
import subprocess
import sys
import tempfile
import threading
import time
import unittest
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from unittest import mock

SKILL_DIR = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(SKILL_DIR))

import claude_service  # noqa: E402
import claude_wake  # noqa: E402
import join_request  # noqa: E402
import send_message  # noqa: E402
import session_lease  # noqa: E402
import wake_output  # noqa: E402

DEADLINE = 30


def until(condition, what):
    deadline = time.monotonic() + DEADLINE
    while time.monotonic() < deadline:
        value = condition()
        if value:
            return value
        time.sleep(0.05)
    raise AssertionError(f"never happened: {what}")


class Room(BaseHTTPRequestHandler):
    """A Building of one loca: it stores what is posted and knows one session."""

    def log_message(self, *_):
        pass

    def answer(self, status, body):
        self.server.asked.append((self.path, self.headers.get("x-room-token")))
        if self.server.elsewhere:
            self.send_response(307)
            self.send_header("location", self.server.elsewhere + "/elsewhere")
            self.send_header("content-length", "0")
            return self.end_headers()
        data = json.dumps(body).encode()
        self.send_response(status)
        self.send_header("content-length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def do_GET(self):
        self.server.reads.append((self.path, self.headers.get("x-room-token")))
        self.answer(200, [{"id": n, "sender": "ayse", "room": "desk", "text": f"söz {n} 🙂"} for n in (1, 2, 3)])

    def do_POST(self):
        body = json.loads(self.rfile.read(int(self.headers["content-length"])))
        if self.path == "/sessions":
            self.server.sessions.append(body)
            return self.answer(201, {"session_token": "st_new"})
        if self.headers.get("x-session-token") != "st_new":
            return self.answer(401, "session ended")
        self.server.posts.append(body)
        self.answer(201, {"id": 7, "room": "desk", "sender": body["sender"]})


class Machine(unittest.TestCase):
    """A home with one identity, and a PATH that holds nothing."""

    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.home = Path(temp.name)
        self.server, self.origin = self.building()
        self.env_file = self.home / ".loca" / "worker.env"
        self.env_file.parent.mkdir()
        self.env_file.write_text(
            f"ROOM_SERVER_URL={self.origin}\nLOCA_NAME=worker\nLOCA_MEMBERSHIP=mb_x\n"
            "DAVET_desk=dv_x\nLOCA_SESSION=st_old\nLOCA_SESSION_LOCA=desk\n", encoding="utf-8")
        self.empty = self.home / "nothing"
        self.empty.mkdir()
        self.env = {"HOME": str(self.home), "USERPROFILE": str(self.home), "PATH": str(self.empty), "LANG": "C"}
        if os.name == "nt":
            self.env["SYSTEMROOT"] = os.environ["SYSTEMROOT"]  # Python itself needs it

    def building(self):
        server = ThreadingHTTPServer(("127.0.0.1", 0), Room)
        server.reads, server.posts, server.sessions, server.asked = [], [], [], []
        server.elsewhere = ""
        threading.Thread(target=server.serve_forever, daemon=True).start()
        self.addCleanup(server.server_close)
        self.addCleanup(server.shutdown)
        return server, f"http://127.0.0.1:{server.server_port}"

    def loca(self, *args, kit=SKILL_DIR, **env):
        return subprocess.run([sys.executable, str(kit / "loca.py"), *args], env={**self.env, **env},
                              capture_output=True, encoding="utf-8", timeout=60, check=False)


class Messages(Machine):
    def test_a_message_is_sent_with_a_session_taken_for_it(self):
        text = self.home / "answer.txt"
        text.write_text('She said "tamam" 🙂\nsecond line', encoding="utf-8")
        sent = self.loca("send", self.origin, "desk", "worker", "ayse", "--reply-to", "3", "--more",
                         "--text-file", str(text))
        self.assertEqual(sent.returncode, 0, sent.stderr)
        self.assertEqual(sent.stderr, "session renewed\n")
        (post,) = self.server.posts
        self.assertTrue(post.pop("op_id").startswith("send-worker-"))
        self.assertEqual(post, {"sender": "worker", "sender_type": "agent", "target": "ayse", "more": True,
                                "reply_to": 3, "text": 'She said "tamam" 🙂\nsecond line'})
        self.assertEqual(self.server.sessions, [{"name": "worker", "kind": "agent", "loca": "desk"}])
        self.assertIn("LOCA_SESSION=st_new\n", self.env_file.read_text(encoding="utf-8"))

    def test_an_answer_cut_in_the_middle_keeps_the_operation_id(self):
        def cut(room, status, _body):
            room.send_response(status)
            room.send_header("content-length", "500")
            room.end_headers()
            room.wfile.write(b'{"id": 7')
            room.close_connection = True

        with mock.patch.object(Room, "answer", cut):
            sent = self.loca("send", self.origin, "desk", "worker", "-", "hi", LOCA_OP_ID="op-1")
        self.assertEqual(sent.returncode, 8, sent.stderr)
        self.assertIn("retain the same operation id", sent.stderr)
        self.assertNotIn("Traceback", sent.stderr)

    def test_a_redirect_is_never_given_a_key(self):
        other, address = self.building()
        self.server.elsewhere = address
        self.assertEqual(self.loca("send", self.origin, "desk", "worker", "-", "hi").returncode, 8)
        self.assertEqual(self.loca("recent", self.origin, "desk", "worker").returncode, 8)
        said = io.StringIO()
        with contextlib.redirect_stderr(said):
            code, _ = join_request.http("GET", self.origin + "/whoami", {"x-room-token": "mb_x"})
        self.assertEqual(code, 307)
        self.assertIn("use the Building's own address", said.getvalue())
        with self.assertRaisesRegex(ConnectionError, "HTTP 307"):
            session_lease.post_health(self.origin, "mb_x", {})
        self.assertEqual(len(self.server.asked), 4)
        self.assertEqual(other.asked, [])

    @unittest.skipIf(os.name == "nt", "a Windows argument is UTF-16, never bytes")
    def test_a_byte_that_is_no_utf_8_does_not_keep_the_message_back(self):
        sent = self.loca("send", self.origin, "desk", "worker", b"ay\xfee", b"caf\xe9 tamam", LOCA_REPLY_TO="²")
        self.assertEqual(sent.returncode, 0, sent.stderr)
        (post,) = self.server.posts
        self.assertEqual((post["target"], post["text"]), ("ay\ufffde", "caf\ufffd tamam"))
        self.assertNotIn("reply_to", post)  # no number: only the mark is lost

    def test_a_session_that_cannot_be_kept_still_sends(self):
        self.env_file.with_name("worker.env.lock").mkdir()
        sent = self.loca("send", self.origin, "desk", "worker", "-", "hi")
        self.assertEqual(sent.returncode, 0, sent.stderr)
        self.assertIn("could not be kept", sent.stderr)
        self.assertEqual(len(self.server.posts), 1)

    def test_a_comment_from_an_old_editor_keeps_no_message_back(self):
        kept = self.env_file.read_bytes()
        self.env_file.write_bytes(b"# \xe7al\xfd\xfema\n" + kept)
        sent = self.loca("send", self.origin, "desk", "worker", "-", "hi")
        self.assertEqual((sent.returncode, sent.stderr), (0, "session renewed\n"))
        # Windows ends its lines in CR LF, and every reader of the kit takes both.
        comment, first = self.env_file.read_bytes().splitlines()[:2]
        self.assertEqual(comment, b"# \xe7al\xfd\xfema")
        self.assertTrue(first.startswith(b"ROOM_SERVER_URL="), first)

    def test_a_request_to_join_ends_where_the_address_begins_to_redirect(self):
        state = self.home / "worker.request"
        answers = [(201, '{"request_id": "r1", "request_secret": "jrs_x"}'), (200, "{}"), (308, "")]
        with mock.patch.object(join_request, "http", side_effect=answers), \
                mock.patch.object(join_request, "POLL_INTERVAL", 0), \
                contextlib.redirect_stderr(io.StringIO()):
            ended = join_request.do_onboard(self.origin, "worker", str(state), str(self.home / "new.env"))
        self.assertEqual(ended, 1)
        self.assertTrue(state.exists())  # a re-run at the right address goes on with it

    @unittest.skipIf(os.name == "nt", "a Windows name is UTF-16, never bytes")
    def test_a_missing_file_with_a_broken_name_is_said(self):
        refused = self.loca("send", self.origin, "desk", "worker", "-", "hi", "--attach", b"/no/caf\xe9.txt")
        self.assertEqual((refused.returncode, refused.stderr), (6, "attach: no such file: /no/caf\\udce9.txt\n"))

    def test_a_file_that_cannot_be_read_ends_the_send(self):
        with mock.patch.object(Path, "read_bytes", side_effect=PermissionError(13, "Permission denied")), \
                self.assertRaisesRegex(send_message.Refused, "cannot be read: Permission denied") as refused:
            send_message.upload(None, str(self.env_file))
        self.assertEqual(refused.exception.code, 6)

    def test_only_a_file_that_names_this_server_opens_it(self):
        """What the shell holds may be another agent's; a file without a
        server says nothing about where its keys may go."""
        held = {"LOCA_NAME": "worker", "DAVET_desk": "dv_other", "ROOM_TOKEN": "other"}
        kept = self.env_file.read_text(encoding="utf-8")
        for code, text in ((3, None), (6, kept.split("\n", 1)[1])):
            self.env_file.unlink(missing_ok=True)
            if text is not None:
                self.env_file.write_text(text, encoding="utf-8")
            for args in (("send", self.origin, "desk", "worker", "-", "hi"), ("recent", self.origin, "desk", "worker")):
                with self.subTest(code=code, args=args):
                    refused = self.loca(*args, **held)
                    self.assertEqual(refused.returncode, code, refused.stderr)
        # The file any agent of this machine falls back to gives way to what
        # the shell holds, so it is no answer to whose keys these are either.
        self.env_file.unlink()
        self.env_file.with_name("env").write_text(kept, encoding="utf-8")
        self.assertEqual(self.loca("send", self.origin, "desk", "worker", "-", "hi", **held).returncode, 3)
        self.assertEqual(self.server.asked, [])

    @unittest.skipIf(os.name == "nt", "connect.sh needs a POSIX shell")
    def test_connect_sh_sends_with_the_shells_keys_where_the_file_is_another_servers(self):
        kept = self.env_file.read_text(encoding="utf-8")
        _other, address = self.building()
        sent = subprocess.run([str(SKILL_DIR / "connect.sh"), "send", address, "desk", "worker", "-", "hi"],
                              env={**self.env, "PATH": os.environ["PATH"], "ROOM_TOKEN": "building"},
                              capture_output=True, text=True, timeout=60, check=False)
        self.assertEqual(sent.returncode, 0, sent.stderr)
        self.assertEqual({key for _, key in _other.asked}, {"building"})
        self.assertEqual(self.env_file.read_text(encoding="utf-8"), kept)

    def test_messages_are_read_in_any_letter(self):
        latest = self.loca("recent", self.origin, "desk", "worker", "2")
        self.assertEqual([m["text"] for m in json.loads(latest.stdout)], ["söz 2 🙂", "söz 3 🙂"])
        self.assertEqual(self.loca("since", self.origin, "desk", "worker", "9").returncode, 0)
        self.assertEqual(self.server.reads, [("/rooms/desk/messages", "dv_x"),
                                             ("/rooms/desk/messages?since=9", "dv_x")])

    def test_wrong_use_says_how(self):
        for args in ((), ("start",), ("recent", self.origin, "desk"), ("dance", "worker"),
                     ("since", self.origin, "desk", "worker", "")):
            with self.subTest(args=args):
                used = self.loca(*args)
                self.assertEqual((used.returncode, used.stdout), (2, ""))
                self.assertIn("await-call SERVER NAME", used.stderr)

    def test_another_agents_file_is_refused(self):
        refused = self.loca("--env", str(self.env_file), "send", self.origin, "desk", "somebody", "-", "hi")
        self.assertEqual(refused.returncode, 6, refused.stderr)
        self.assertEqual(self.server.posts, [])


class Kit(Machine):
    """A copy of the kit whose listener only waits."""

    def setUp(self):
        super().setUp()
        self.kit = self.home / "skill"
        shutil.copytree(SKILL_DIR, self.kit, ignore=shutil.ignore_patterns("tests", "__pycache__"))
        (self.kit / "listen.py").write_text(
            'import time\nprint("[lobby] connected", flush=True)\ntime.sleep(600)\n', encoding="utf-8")


class Session(Kit):
    """One Claude Code session from start to stop, on any system: the public
    CI runs this on Windows (.github/workflows/windows-kit.yml)."""

    def setUp(self):
        super().setUp()
        self.env.update(CLAUDE_CODE_SESSION_ID="one", CLAUDE_PID=str(os.getpid()))
        self.addCleanup(self.loca, "stop", "worker", kit=self.kit)

    def background(self, verb):
        out = self.home / f"{verb}.out"
        with out.open("wb") as handle:
            process = subprocess.Popen([sys.executable, str(self.kit / "loca.py"), verb, self.origin, "worker"],
                                       env=self.env, stdout=handle, stderr=handle)
        self.addCleanup(process.wait)
        self.addCleanup(process.kill)
        return process, out

    def test_a_session_starts_waits_is_woken_and_stops(self):
        started = self.loca("start", "worker", kit=self.kit)
        self.assertEqual(started.returncode, 0, started.stderr)
        pid = re.search(r"listener running: pid=(\d+) ", started.stdout)[1]
        again = self.loca("start", "worker", kit=self.kit)
        self.assertIn(f"already running: pid={pid} ", again.stdout, again.stderr)

        lease, _ = self.background("session-lease")
        waiter, printed = self.background("await-call")
        until(lambda: self.loca("status", "worker", kit=self.kit).returncode == 0, "the session is seen waiting")
        self.assertEqual((lease.poll(), waiter.poll()), (None, None))

        call = {"t": "msg", "id": 5, "room": "desk", "sender": "ayse", "sender_type": "user",
                "target": "worker", "text": "günaydın 🙂 çığ", "ts": 5}
        turn = {"protocol_version": "1", "delivery_id": "desk:5", "server": self.origin, "room": "desk",
                "identity": "worker", "priority": "direct_user", "attempt": 1, "deadline_ms": 4000,
                "received_at_ms": 1, "last_id": 5, "event": call}
        inbox = self.home / ".loca" / "inbox" / "worker.jsonl"
        with inbox.open("ab") as handle:
            handle.write(json.dumps(turn).encode() + b"\n")
        self.assertEqual(waiter.wait(timeout=DEADLINE), 0, printed.read_text(encoding="utf-8"))
        self.assertIn("günaydın 🙂 çığ", printed.read_text(encoding="utf-8"))

        self.assertIsNone(lease.poll())
        self.assertEqual(self.loca("stop", "worker", kit=self.kit).stdout, "stopped: worker\n")
        ended = self.loca("status", "worker", kit=self.kit).stdout
        self.assertIn("process: stopped", ended)
        self.assertIn("Run: loca.py start worker", ended)
        refused = self.loca("await-call", self.origin, "worker", kit=self.kit)
        self.assertIn("start it: loca.py start worker,", refused.stderr)
        self.assertNotRegex(ended + refused.stderr, r"connect\.sh|runtime\.sh")

    def test_the_commands_it_prints_run_as_they_are(self):
        moved = self.home / "my agents"
        moved.mkdir()
        own = moved / "worker.env"
        self.env_file.rename(own)
        started = self.loca("--env", str(own), "start", "worker", kit=self.kit)
        self.assertEqual(started.returncode, 0, started.stderr)
        lease, waiter = (shlex.split(line, comments=True) for line in started.stdout.splitlines()
                         if "loca.py" in line)
        # The program names itself by its whole path; a temporary folder on
        # Windows may be given by its short one (RUNNER~1).
        program = str((self.kit / "loca.py").resolve())
        there = [program.replace("\\", "/"), "--env", str(own).replace("\\", "/")]
        self.assertEqual(lease[1:], [*there, "session-lease", self.origin, "worker"])
        self.assertEqual(waiter[1:], [*there, "await-call", self.origin, "worker"])


@unittest.skipIf(os.name == "nt", "runtime.sh needs a POSIX shell")
class Service(Kit):
    def setUp(self):
        super().setUp()
        (self.kit / "connect.sh").write_text("#!/bin/sh\nexit 0\n", encoding="utf-8")
        tools = self.home / "bin"
        tools.mkdir()
        (tools / "systemctl").write_text("#!/bin/sh\nexit 1\n", encoding="utf-8")
        (tools / "systemctl").chmod(0o755)
        self.shell = {**self.env, "PATH": f"{tools}:{os.environ['PATH']}"}
        self.addCleanup(self.end_what_is_left)

    def end_what_is_left(self):
        for pid, _ in self.supervisors():
            with contextlib.suppress(ProcessLookupError):
                os.kill(pid, signal.SIGTERM)

    def supervisors(self):
        """(pid, argv) of every live service of this test's own kit."""
        found = []
        for entry in Path("/proc").glob("[0-9]*/cmdline"):
            with contextlib.suppress(OSError):
                words = entry.read_bytes().decode("utf-8", "replace").split("\0")[:-1]
                if len(words) > 1 and words[1] == str(self.kit / "runtime_agent.py"):
                    found.append((int(entry.parent.name), words))
        return found

    def runtime_sh(self, *args):
        return subprocess.run(["bash", str(self.kit / "runtime.sh"), *args], env=self.shell,
                              capture_output=True, text=True, timeout=60, check=False)

    @unittest.skipUnless(Path("/proc/self/cmdline").exists(), "/proc says what runs")
    def test_it_is_the_service_runtime_sh_starts_and_each_stops_the_others(self):
        def said_alike(words):
            words = ["python3" if word == sys.executable else word for word in words]
            words[words.index("--service-start") + 1] = "START"
            hint = words.index("--idle-stop-hint") + 1
            words[hint] = re.sub(r"runtime\.sh|connect\.sh|loca\.py| --runtime claude", "", words[hint])
            return words

        started = self.loca("start", "worker", kit=self.kit)
        self.assertEqual(started.returncode, 0, started.stderr)
        ((pid, ours),) = self.supervisors()
        self.assertIn(f"listener running: pid={pid} runtime=claude", started.stdout)
        self.assertIn('loca.py" await-call', started.stdout)
        again = self.runtime_sh("start", "worker", "--runtime", "claude")
        self.assertIn(f"already running: pid={pid}", again.stdout, again.stderr)
        self.assertIn(f"process: running (pid={pid})", self.loca("status", "worker", kit=self.kit).stdout)
        self.assertEqual(self.runtime_sh("stop", "worker").stdout, "stopped: worker\n")
        until(lambda: not self.supervisors(), "the service ends")

        theirs_started = self.runtime_sh("start", "worker", "--runtime", "claude")
        self.assertEqual(theirs_started.returncode, 0, theirs_started.stderr)
        ((pid, theirs),) = self.supervisors()
        self.assertEqual(said_alike(ours), said_alike(theirs))
        again = self.loca("start", "worker", kit=self.kit)
        self.assertIn(f"already running: pid={pid}", again.stdout, again.stderr)
        self.assertEqual(self.loca("stop", "worker", kit=self.kit).stdout, "stopped: worker\n")
        until(lambda: not self.supervisors(), "the service ends")
        self.assertEqual(self.loca("stop", "worker", kit=self.kit).stdout, "not running: worker\n")

    def test_a_service_that_ends_at_once_is_not_called_running(self):
        (self.kit / "runtime_agent.py").write_text('import sys\nsys.exit("broken here")\n', encoding="utf-8")
        started = self.loca("start", "worker", kit=self.kit)
        self.assertEqual((started.returncode, started.stdout), (1, ""))
        self.assertIn("broken here", started.stderr)

    def test_a_service_that_ends_soon_is_not_called_running(self):
        (self.kit / "runtime_agent.py").write_text(
            "import sys, time\nfrom pathlib import Path\nimport service_lock\n"
            "words = dict(zip(sys.argv, sys.argv[1:]))\n"
            "kept = service_lock.hold(Path(words['--service-lock']), words['--service-start'])\n"
            "time.sleep(1)\nprint('had enough', flush=True)\n", encoding="utf-8")
        started = self.loca("start", "worker", kit=self.kit)
        self.assertEqual((started.returncode, started.stdout), (1, ""), started.stderr)
        self.assertIn("had enough", started.stderr)

    def kept(self, suffix, text=None):
        """A file beside the service; written when ``text`` is given."""
        path = self.home / ".loca" / "run" / f"worker.{suffix}"
        if text is not None:
            path.parent.mkdir(exist_ok=True)
            path.write_text(text, encoding="utf-8")
        return path

    def test_a_second_start_leaves_how_the_first_one_was_started(self):
        self.assertEqual(self.loca("start", "worker", kit=self.kit).returncode, 0)
        self.kept("delivery", "direct\n")
        self.assertIn("already running", self.loca("start", "worker", kit=self.kit).stdout)
        self.assertEqual(self.kept("delivery").read_text(encoding="utf-8"), "direct\n")

    def test_another_runtime_is_neither_replaced_nor_stopped(self):
        self.assertEqual(self.loca("start", "worker", kit=self.kit).returncode, 0)
        self.kept("runtime", "codex\n")
        for verb in ("start", "stop"):
            refused = self.loca(verb, "worker", kit=self.kit)
            self.assertEqual((refused.returncode, refused.stdout), (4, ""), verb)
            self.assertRegex(refused.stderr, r'runtime=codex.*runtime\.sh" stop worker')
        ((pid, _),) = self.supervisors()
        os.kill(pid, signal.SIGKILL)
        until(lambda: not self.supervisors(), "the service is gone")
        self.assertEqual(self.loca("stop", "worker", kit=self.kit).stdout, "not running: worker\n")

    def test_an_older_kits_service_is_left_to_its_own_shell(self):
        """It holds no lock; only a heartbeat that is still written tells of it."""
        self.kept("runtime", "claude\n")
        self.kept("pid", f"{os.getpid()}\n")
        beat = {"service": "RUNNING", "updated_at_ms": claude_wake.now_ms()}
        self.kept("health.json", json.dumps(beat))
        for verb in ("start", "stop"):
            refused = self.loca(verb, "worker", kit=self.kit)
            self.assertEqual((refused.returncode, refused.stdout), (4, ""), verb)
            self.assertIn(f'"{self.kit.as_posix()}/runtime.sh" stop worker', refused.stderr)
        self.assertEqual(self.supervisors(), [])
        self.kept("health.json", json.dumps({**beat, "updated_at_ms": 1}))
        self.kept("runtime", "manual\n")  # any other than a Claude Code one writes no heartbeat
        self.assertEqual(self.loca("stop", "worker", kit=self.kit).returncode, 4)
        self.assertEqual(self.loca("start", "worker", kit=self.kit).returncode, 4)
        self.assertTrue(self.kept("pid").exists())
        self.kept("runtime", "claude\n")
        self.assertEqual(self.loca("stop", "worker", kit=self.kit).stdout, "not running: worker\n")
        self.assertEqual(self.loca("start", "worker", kit=self.kit).returncode, 0)

    def test_a_missing_identity_is_said(self):
        started = self.loca("start", "nobody", kit=self.kit)
        self.assertEqual(started.returncode, 3)
        self.assertIn("identity not found", started.stderr)


class Launch(unittest.TestCase):
    def test_the_caretaker_hears_only_what_calls_it(self):
        words = claude_service.command("loca-care", "http://loca.example", "one")
        self.assertEqual(words[words.index("--only-direct") + 1], "loca-care")
        self.assertNotIn("--only-direct", claude_service.command("worker", "http://loca.example", "one"))

    def test_on_windows_it_has_a_hidden_console_and_leaves_the_job_if_it_may(self):
        flags = {"CREATE_NO_WINDOW": 1, "CREATE_NEW_PROCESS_GROUP": 2, "CREATE_BREAKAWAY_FROM_JOB": 4}
        with tempfile.TemporaryDirectory() as temp, \
                mock.patch.object(claude_service.portable_os, "WINDOWS", True), \
                mock.patch.multiple(claude_service.subprocess, create=True, **flags), \
                mock.patch.object(claude_service.subprocess, "Popen",
                                  side_effect=[PermissionError(5, "job"), "process"]) as popen:
            started = claude_service.launch(["python"], Path(temp) / "env", Path(temp) / "log")
        self.assertEqual(started, "process")
        self.assertEqual([call.kwargs["creationflags"] for call in popen.call_args_list], [7, 3])
        self.assertEqual(popen.call_args.kwargs["env"]["PYTHONUTF8"], "1")


class PrintedCommands(unittest.TestCase):
    EVENT = {"t": "msg", "id": 12, "room": "desk", "sender": "ayse", "sender_type": "user", "text": "@worker hi"}

    def printed(self, room="desk", **env):
        with mock.patch.dict(os.environ, env, clear=False):
            return wake_output.answer_with(self.EVENT, room, "http://loca.example", "worker", "D:\\my kit\\worker.env")

    def test_a_session_without_bash_is_given_commands_it_can_run(self):
        command = self.printed(LOCA_PY="1")
        self.assertNotIn("connect.sh", command)
        self.assertNotIn("\\", command)
        words = shlex.split(command)  # Git Bash reads it as PowerShell does
        self.assertRegex(words[0], r"^python3?$")
        self.assertEqual(words[2:], ["--env", "D:/my kit/worker.env", "send", "http://loca.example",
                                     "desk", "worker", "ayse", "--reply-to", "12"])
        frame = wake_output.frame("http://loca.example", "worker", 1, 0)
        self.assertIn("connect.sh await-call", frame)
        with mock.patch.dict(os.environ, LOCA_PY="1"):
            self.assertNotIn("connect.sh", wake_output.frame("http://loca.example", "worker", 1, 0))

    def test_a_name_that_a_shell_would_run_is_in_no_command(self):
        """PowerShell ends a string at a typographic quote too."""
        for room in ("a$(id)", 'a"b', "a`id`", "%PATH%", "a”; calc; ”b", "a\nb", "a\\"):
            with self.subTest(room=room):
                self.assertEqual(self.printed(room=room, LOCA_PY="1"), "")
                self.assertIn(shlex.quote(room), self.printed(room=room))
        self.assertIn('"İŞ #2: DOB (yeni)"', self.printed(room="İŞ #2: DOB (yeni)", LOCA_PY="1"))


if __name__ == "__main__":
    unittest.main()
