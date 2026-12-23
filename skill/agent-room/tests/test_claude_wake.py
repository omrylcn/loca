"""The Claude Code wake path: the await-call waiter and the session lease.

Every test runs in a temporary HOME with a fake Building; nothing here reads
a real identity. Waiting is driven by files (the waiter's marker, the lease)
and process exits, never by sleeping for a guessed time.
"""

import json
import os
import signal
import subprocess
import sys
import tempfile
import threading
import time
import unittest
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

SKILL_DIR = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(SKILL_DIR))
sys.path.insert(0, str(Path(__file__).resolve().parent))

import claude_wake  # noqa: E402
from e2e_waits import until  # noqa: E402

NAME = "worker"


class HealthServer(BaseHTTPRequestHandler):
    """Records every POST /runtime/health with the key it carried."""

    def log_message(self, *_):
        pass

    def do_POST(self):
        length = int(self.headers.get("content-length") or 0)
        body = json.loads(self.rfile.read(length) or b"{}")
        if self.path == "/runtime/health":
            self.server.posts.append((body, self.headers.get("x-room-token")))
        payload = b"{}"
        self.send_response(200)
        self.send_header("content-type", "application/json")
        self.send_header("content-length", str(len(payload)))
        self.end_headers()
        self.wfile.write(payload)


def wait_for(predicate, timeout=None, what="condition"):
    until(predicate, f"timed out waiting for {what}", timeout=timeout, interval=0.02, not_yet=())


def envelope(room, last_id, priority="direct_user", text="hello", sender_type="user"):
    message = {
        "t": "msg", "id": last_id, "room": room, "sender": "operator",
        "sender_type": sender_type, "target": NAME, "text": text, "ts": last_id,
    }
    return {
        "protocol_version": "1", "delivery_id": f"{room}:{last_id}",
        "server": "http://x", "room": room, "identity": NAME, "priority": priority,
        "attempt": 1, "deadline_ms": 4000, "received_at_ms": 1, "last_id": last_id,
        "event": message,
    }


class WakeHome:
    """A temporary HOME holding one identity and its wake-path files."""

    def __init__(self, test, server_url="http://127.0.0.1:9"):
        self.temp = tempfile.TemporaryDirectory()
        test.addCleanup(self.temp.cleanup)
        self.home = Path(self.temp.name)
        self.server = server_url
        self.paths = claude_wake.WakePaths(NAME, self.home)
        self.identity = self.home / ".loca" / f"{NAME}.env"
        self.identity.parent.mkdir(parents=True)
        self.identity.write_text(
            f"ROOM_SERVER_URL={server_url}\nLOCA_NAME={NAME}\nLOCA_MEMBERSHIP=mb_wake_test\n",
            encoding="utf-8",
        )
        self.processes = []
        test.addCleanup(self.stop_all)

    def env(self, session="session-one", claude_pid=None):
        env = dict(os.environ)
        env.update({
            "HOME": str(self.home),
            "USERPROFILE": str(self.home),
            "LOCA_ENV": str(self.identity),
            "CLAUDE_CODE_SESSION_ID": session,
            # The test runner plays the Claude Code process.
            "CLAUDE_PID": str(claude_pid or os.getpid()),
        })
        return env

    def service_up(self):
        self.paths.run.mkdir(parents=True, exist_ok=True)
        self.paths.runtime.write_text("claude\n", encoding="utf-8")
        claude_wake.write_json(self.paths.health, {
            "service": "RUNNING", "listener": "RUNNING",
            "updated_at_ms": claude_wake.now_ms(),
        })

    def service_stopped(self):
        claude_wake.write_json(self.paths.health, {
            "service": "STOPPED", "stop_reason": "no Claude Code session for 15 minutes",
            "updated_at_ms": claude_wake.now_ms(),
        })

    def lease(self, pid=None, session="session-one", claude_pid=None):
        """A fresh lease as that session's holder writes it."""
        claude_pid = claude_pid or os.getpid()
        owner = claude_wake.owner_key({"CLAUDE_CODE_SESSION_ID": session,
                                       "CLAUDE_PID": str(claude_pid)})
        claude_wake.write_json(self.paths.session_lease, {
            "pid": pid or os.getpid(), "owner": owner, "claude_pid": claude_pid,
            "updated_at_ms": claude_wake.now_ms(),
        })

    def arm_waiter_marker(self, pid=4242):
        claude_wake.write_json(self.paths.waiter, {
            "pid": pid, "owner": "x", "updated_at_ms": claude_wake.now_ms(),
        })

    def append(self, *records):
        self.paths.inbox.parent.mkdir(parents=True, exist_ok=True)
        with self.paths.inbox.open("a", encoding="utf-8") as handle:
            for record in records:
                handle.write(json.dumps(record) + "\n")

    def waiter_args(self, *extra):
        return [
            sys.executable, str(SKILL_DIR / "await_call.py"),
            "--server", self.server, "--name", NAME,
            "--poll-seconds", "0.05", "--check-seconds", "0.1",
            "--lease-grace-seconds", "0.3", "--service-grace-seconds", "0.3", *extra,
        ]

    def run_waiter(self, *extra, session="session-one", claude_pid=None, timeout=10):
        return subprocess.run(
            self.waiter_args(*extra), env=self.env(session, claude_pid), text=True,
            stdin=subprocess.DEVNULL, capture_output=True, timeout=timeout, check=False,
        )

    def start_waiter(self, *extra, session="session-one", claude_pid=None):
        process = subprocess.Popen(
            self.waiter_args(*extra), env=self.env(session, claude_pid), text=True,
            stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
        )
        self.processes.append(process)
        return process

    def wait_armed(self, process):
        def armed():
            record = claude_wake.read_json(self.paths.waiter)
            if process.poll() is not None:
                raise AssertionError("waiter exited early: " + process.stderr.read())
            return bool(record and record.get("pid") == process.pid)
        wait_for(armed, what="the waiter's marker")

    def cursor(self):
        return json.loads(self.paths.cursor.read_text(encoding="utf-8"))

    def stop_all(self):
        for process in self.processes:
            if process.poll() is None:
                process.terminate()
                try:
                    process.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    process.kill()
                    process.wait(timeout=5)
            for stream in (process.stdout, process.stderr):
                if stream:
                    stream.close()


def turn_lines(stdout):
    lines = stdout.splitlines()
    return lines[0], [json.loads(line) for line in lines[1:]]


class AwaitCallTests(unittest.TestCase):
    def ready_home(self):
        home = WakeHome(self)
        home.service_up()
        home.lease()
        return home

    def test_prints_pending_turns_at_once_and_records_them(self):
        home = self.ready_home()
        home.append(envelope("sb-dev", 11), envelope("sb-dev", 12, text="second"))
        result = home.run_waiter()
        self.assertEqual(result.returncode, 0, result.stderr)
        head, turns = turn_lines(result.stdout)
        self.assertIn("LOCA WAKE for worker: 2 turn(s) follow", head)
        self.assertIn("connect.sh await-call http://127.0.0.1:9 worker", head)
        self.assertEqual([t["delivery_id"] for t in turns], ["sb-dev:11", "sb-dev:12"])
        self.assertEqual(turns[1]["event"]["text"], "second")
        printed = claude_wake.read_json(home.paths.printed)
        self.assertEqual([r["delivery_id"] for r in printed["records"]], ["sb-dev:11", "sb-dev:12"])
        # Not acknowledged yet: the session has not shown it had them.
        self.assertFalse(home.paths.cursor.exists())

    def test_blocks_then_wakes_on_a_new_turn(self):
        home = self.ready_home()
        waiter = home.start_waiter()
        home.wait_armed(waiter)
        self.assertIsNone(waiter.poll())
        home.append(envelope("sb-dev", 21, text="are you there"))
        out, err = waiter.communicate(timeout=10)
        self.assertEqual(waiter.returncode, 0, err)
        _head, turns = turn_lines(out)
        self.assertEqual(turns[0]["event"]["text"], "are you there")
        # The marker goes with the waiter.
        self.assertFalse(home.paths.waiter.exists())

    def test_partial_line_is_not_read_until_the_listener_finishes_it(self):
        home = self.ready_home()
        waiter = home.start_waiter()
        home.wait_armed(waiter)
        line = json.dumps(envelope("sb-dev", 31)) + "\n"
        home.paths.inbox.parent.mkdir(parents=True, exist_ok=True)
        with home.paths.inbox.open("a", encoding="utf-8") as handle:
            handle.write(line[:20])
            handle.flush()
            time.sleep(0.3)
            self.assertIsNone(waiter.poll())
            handle.write(line[20:])
        out, err = waiter.communicate(timeout=10)
        self.assertEqual(waiter.returncode, 0, err)
        self.assertEqual(turn_lines(out)[1][0]["delivery_id"], "sb-dev:31")

    def test_next_start_from_the_same_session_acknowledges(self):
        home = self.ready_home()
        home.append(envelope("sb-dev", 41))
        self.assertEqual(home.run_waiter().returncode, 0)
        waiter = home.start_waiter()
        home.wait_armed(waiter)
        cursor = home.cursor()
        self.assertIn("sb-dev:41", cursor["acked_delivery_ids"])
        self.assertEqual(cursor["rooms"], {"sb-dev": 41})
        self.assertEqual(cursor["offset"], home.paths.inbox.stat().st_size)
        self.assertFalse(home.paths.printed.exists())
        # Nothing is printed twice to the same session.
        self.assertIsNone(waiter.poll())

    def test_a_new_session_gets_turns_the_dead_one_never_confirmed(self):
        home = self.ready_home()
        home.append(envelope("sb-dev", 51, text="before the crash"))
        crashed = dead_pid()
        home.lease(session="crashed-session", claude_pid=crashed)
        first = home.run_waiter(session="crashed-session", claude_pid=crashed)
        self.assertEqual(first.returncode, 0, first.stderr)
        home.lease(session="next-session")
        again = home.run_waiter(session="next-session")
        self.assertEqual(again.returncode, 0, again.stderr)
        self.assertEqual(turn_lines(again.stdout)[1][0]["event"]["text"], "before the crash")
        self.assertIn("giving again 1 turn(s)", again.stderr)

    def test_a_live_other_session_never_gets_this_sessions_batch(self):
        home = self.ready_home()
        home.append(envelope("sb-dev", 52, text="for session one"))
        harness = live_harness(self)
        home.lease(session="session-one", claude_pid=harness.pid)
        first = home.run_waiter(session="session-one", claude_pid=harness.pid)
        self.assertEqual(first.returncode, 0, first.stderr)
        printed = home.paths.printed.read_bytes()
        other = home.run_waiter(session="session-two")
        self.assertEqual(other.returncode, 5)
        self.assertIn("one Claude Code session per agent name", other.stderr)
        self.assertEqual(other.stdout, "")
        # Nothing replayed, nothing acknowledged: session one still owns it.
        self.assertEqual(home.paths.printed.read_bytes(), printed)

    def test_one_exit_is_bounded_and_the_rest_comes_next(self):
        home = self.ready_home()
        home.append(*[envelope("sb-dev", 100 + i, priority="broadcast") for i in range(10)])
        # The direct call is newest, yet it is in the first exit.
        home.append(envelope("sb-dev", 200, priority="direct_user", text="urgent"))
        first = home.run_waiter()
        head, turns = turn_lines(first.stdout)
        self.assertEqual(len(turns), claude_wake_max_turns())
        self.assertIn("3 more pending", head)
        self.assertIn("urgent", [t["event"]["text"] for t in turns])
        ids = [t["delivery_id"] for t in turns]
        self.assertEqual(ids, sorted(ids, key=lambda d: int(d.split(":")[1])))
        rest = home.run_waiter()
        _head, more = turn_lines(rest.stdout)
        self.assertEqual(len(more), 3)
        self.assertFalse(set(ids) & {t["delivery_id"] for t in more})
        # Older broadcasts left for the second exit were never hidden by the
        # room watermark of the newer direct call acknowledged first.
        third = home.start_waiter()
        home.wait_armed(third)
        self.assertEqual(home.cursor()["offset"], home.paths.inbox.stat().st_size)

    def test_byte_bound_still_prints_one_oversized_turn(self):
        home = self.ready_home()
        home.append(envelope("sb-dev", 61, text="x" * 3000), envelope("sb-dev", 62))
        result = home.run_waiter("--max-bytes", "1000")
        _head, turns = turn_lines(result.stdout)
        self.assertEqual([t["delivery_id"] for t in turns], ["sb-dev:61"])
        self.assertEqual(len(turns[0]["event"]["text"]), 3000)

    def test_turns_from_every_loca_and_the_lobby_share_one_waiter(self):
        home = self.ready_home()
        home.append(envelope("sb-dev", 71), envelope("lobby", 5), envelope("mobile", 9))
        _head, turns = turn_lines(home.run_waiter().stdout)
        self.assertEqual({t["room"] for t in turns}, {"sb-dev", "lobby", "mobile"})

    def test_a_building_notification_is_given_to_a_session_once(self):
        home = self.ready_home()
        notice = {"id": 7, "title": "maintenance", "body": "tonight"}
        context = {"recipient": NAME, "items": [notice]}
        home.append({**envelope("", 0, priority="notification"),
                     "delivery_id": "notification:7", "last_id": None,
                     "event": {"t": "notification", "notification_context": context}})
        first = home.run_waiter()
        self.assertEqual(turn_lines(first.stdout)[1][0]["event"]["notification_context"]["items"],
                         [notice])
        # The same notice riding a later room turn is not given again...
        turn = envelope("sb-dev", 91)
        turn["event"] = {**turn["event"], "notification_context": context}
        home.append(turn)
        second = home.run_waiter()
        printed = turn_lines(second.stdout)[1]
        self.assertEqual([t["delivery_id"] for t in printed], ["sb-dev:91"])
        self.assertNotIn("notification_context", printed[0]["event"])
        # ...and a notification-only delivery with nothing new wakes nobody.
        waiter = home.start_waiter()
        home.wait_armed(waiter)
        home.append({**envelope("", 0, priority="notification"),
                     "delivery_id": "notification:7b", "last_id": None,
                     "event": {"t": "notification", "notification_context": context}})
        wait_for(lambda: "notification:7b" in home.cursor()["acked_delivery_ids"],
                 what="the silent acknowledgement")
        self.assertIsNone(waiter.poll())
        # A new session holds none of them and gets the recent ones again.
        home.append({**envelope("", 0, priority="notification"),
                     "delivery_id": "notification:7c", "last_id": None,
                     "event": {"t": "notification", "notification_context": context}})
        waiter.terminate()
        waiter.wait(timeout=10)
        other = home.run_waiter(session="session-two")
        self.assertIn("notification:7c", other.stdout)

    def test_a_notice_carried_twice_in_one_batch_is_printed_once(self):
        home = self.ready_home()

        def notices(*ids):
            return {"recipient": NAME, "items": [{"id": n, "title": f"notice-{n}"} for n in ids]}

        def turn(last_id, *ids):
            record = envelope("sb-dev", last_id)
            record["event"] = {**record["event"], "notification_context": notices(*ids)}
            return record

        def notification(*ids):
            return {**envelope("", 0, priority="notification"),
                    "delivery_id": f"notification:{max(ids)}", "last_id": None,
                    "event": {"t": "notification", "notification_context": notices(*ids)}}

        # A new session (nothing given yet): the notice's own record, then
        # turns that landed after it and carry it as context too.
        home.append(notification(9), turn(92, 9), turn(93, 9, 10), notification(9, 11))
        _head, printed = turn_lines(home.run_waiter().stdout)
        shown = [item["id"] for record in printed
                 for item in (record["event"].get("notification_context") or {}).get("items", [])]
        self.assertEqual(sorted(shown), [9, 10, 11], printed)
        # The notification-only record whose notice a turn carries wakes
        # nobody and is acknowledged; the one with a notice of its own stays.
        self.assertEqual([r["delivery_id"] for r in printed],
                         ["sb-dev:92", "sb-dev:93", "notification:11"])
        self.assertIn("notification:9", home.cursor()["acked_delivery_ids"])

        # A waiter stopped after it acknowledged the notice's own record and
        # before it printed: the turn that carries the notice is still owed,
        # and the next waiter gives the notice with it.
        home = self.ready_home()
        home.append(notification(12), turn(94, 12))
        import orchestrator_queue
        import wake_inbox
        pending, _offset = wake_inbox.scan(home.paths, orchestrator_queue.load_state(home.paths.cursor))
        wake_inbox.drop_given_notices(home.paths, "stopped-waiter", pending)
        self.assertIn("notification:12", home.cursor()["acked_delivery_ids"])
        _head, printed = turn_lines(home.run_waiter().stdout)
        self.assertEqual([r["delivery_id"] for r in printed], ["sb-dev:94"])
        self.assertEqual(printed[0]["event"]["notification_context"]["items"][0]["id"], 12)

    def test_refuses_a_second_waiter_in_the_same_session(self):
        home = self.ready_home()
        first = home.start_waiter()
        home.wait_armed(first)
        second = home.run_waiter()
        self.assertEqual(second.returncode, 5)
        self.assertIn("already waiting in this session", second.stderr)
        self.assertIsNone(first.poll())

    def test_a_new_session_replaces_a_waiter_left_by_a_dead_one(self):
        home = self.ready_home()
        harness = live_harness(self)
        # A waiter that has not yet noticed its harness died (it checks
        # rarely here), holding the lock with a dead CLAUDE_PID.
        home.lease(session="dead-session", claude_pid=harness.pid)
        stale = home.start_waiter("--check-seconds", "60", session="dead-session",
                                  claude_pid=harness.pid)
        home.wait_armed(stale)
        harness.kill()
        harness.wait(timeout=5)
        home.lease(session="live-session")
        fresh = home.start_waiter(session="live-session")
        stale.wait(timeout=10)
        self.assertEqual(stale.returncode, 143)
        home.wait_armed(fresh)
        self.assertIn("replaced a waiter left by an ended session", fresh.stderr.readline())

    def test_a_live_other_session_is_refused_and_nothing_is_killed(self):
        # The reviewer's pingpong: two live sessions on one name used to
        # kill each other's waiter forever.
        home = self.ready_home()
        harness_a, harness_b = live_harness(self), live_harness(self)
        home.lease(session="A", claude_pid=harness_a.pid)
        first = home.start_waiter(session="A", claude_pid=harness_a.pid)
        home.wait_armed(first)
        for _ in range(3):
            second = home.run_waiter(session="B", claude_pid=harness_b.pid)
            self.assertEqual(second.returncode, 5)
            self.assertIn("another Claude Code session (pid", second.stderr)
            self.assertIn("one Claude Code session per agent name", second.stderr)
            self.assertEqual(second.stdout, "")
            self.assertIsNone(first.poll())
        home.append(envelope("sb-dev", 53))
        out, err = first.communicate(timeout=10)
        self.assertEqual(first.returncode, 0, err)
        self.assertIn("sb-dev:53", out)

    def test_exits_clearly_without_the_listener_service(self):
        home = WakeHome(self)
        home.lease()
        result = home.run_waiter()
        self.assertEqual(result.returncode, 4)
        self.assertIn("runtime.sh start worker --runtime claude", result.stderr)
        self.assertEqual(len(result.stderr.strip().splitlines()), 1)

    def test_exits_when_the_service_stops_while_it_waits(self):
        home = self.ready_home()
        waiter = home.start_waiter()
        home.wait_armed(waiter)
        home.service_stopped()
        _out, err = waiter.communicate(timeout=10)
        self.assertEqual(waiter.returncode, 4)
        self.assertIn("not running (no Claude Code session for 15 minutes)", err)
        self.assertFalse(home.paths.waiter.exists())

    def test_exits_clearly_without_a_session_lease(self):
        home = WakeHome(self)
        home.service_up()
        result = home.run_waiter()
        self.assertEqual(result.returncode, 6)
        self.assertIn("connect.sh session-lease http://127.0.0.1:9 worker", result.stderr)

    def test_exits_clearly_without_the_identity_file(self):
        home = WakeHome(self)
        home.identity.unlink()
        result = home.run_waiter()
        self.assertEqual(result.returncode, 3)
        self.assertIn("identity file for 'worker' not found", result.stderr)

    def test_terminated_waiter_removes_its_marker_and_acknowledges_nothing(self):
        home = self.ready_home()
        waiter = home.start_waiter()
        home.wait_armed(waiter)
        waiter.send_signal(signal.SIGTERM)
        waiter.wait(timeout=10)
        self.assertFalse(home.paths.waiter.exists())
        self.assertFalse(home.paths.printed.exists())

    def test_connect_sh_runs_the_waiter_for_the_named_identity(self):
        home = self.ready_home()
        home.append(envelope("sb-dev", 81))
        result = subprocess.run(
            [str(SKILL_DIR / "connect.sh"), "await-call", home.server, NAME],
            env=home.env(), text=True, stdin=subprocess.DEVNULL, capture_output=True,
            timeout=20, check=False,
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("sb-dev:81", result.stdout)


def dead_pid():
    """A pid that belonged to a process which has exited."""
    process = subprocess.Popen([sys.executable, "-c", "pass"])
    process.wait(timeout=10)
    return process.pid


def live_harness(test):
    """A process that plays a live Claude Code harness."""
    process = subprocess.Popen([sys.executable, "-c", "import time; time.sleep(120)"])

    def stop():
        if process.poll() is None:
            process.kill()
        process.wait(timeout=5)

    test.addCleanup(stop)
    return process


def claude_wake_max_turns():
    import await_call
    return await_call.MAX_TURNS


class SessionLeaseTests(unittest.TestCase):
    def setUp(self):
        self.server = ThreadingHTTPServer(("127.0.0.1", 0), HealthServer)
        self.server.posts = []
        thread = threading.Thread(target=self.server.serve_forever, daemon=True)
        thread.start()
        self.addCleanup(thread.join, 2)
        self.addCleanup(self.server.server_close)
        self.addCleanup(self.server.shutdown)
        self.home = WakeHome(self, f"http://127.0.0.1:{self.server.server_port}")

    def start(self, session="session-one", claude_pid=None, stdin=subprocess.DEVNULL):
        process = subprocess.Popen(
            [sys.executable, str(SKILL_DIR / "session_lease.py"),
             "--server", self.home.server, "--name", NAME,
             "--interval", "0.2", "--tick-seconds", "0.05"],
            env=self.home.env(session, claude_pid), text=True, stdin=stdin,
            stdout=subprocess.PIPE, stderr=subprocess.PIPE,
        )
        self.home.processes.append(process)
        return process

    def last_wake(self):
        return self.server.posts[-1][0]["wake"] if self.server.posts else None

    def test_reports_ready_only_while_a_waiter_is_armed(self):
        self.home.service_up()
        holder = self.start()
        wait_for(lambda: self.last_wake() == "RUNNING", what="a busy-session report")
        body, key = self.server.posts[-1]
        self.assertEqual(body["profile"], {"runtime": "claude-monitor"})
        self.assertEqual(key, "mb_wake_test")
        self.home.arm_waiter_marker()
        wait_for(lambda: self.last_wake() == "IDLE", what="a ready report")
        self.home.paths.waiter.unlink()
        wait_for(lambda: self.last_wake() == "RUNNING", what="degraded again")
        self.home.paths.health.unlink()
        wait_for(lambda: self.last_wake() == "FAILED", what="a failed report")
        self.assertTrue(claude_wake.session_lease_fresh(self.home.paths))
        holder.terminate()
        holder.wait(timeout=10)
        count = len(self.server.posts)
        self.assertFalse(self.home.paths.session_lease.exists())
        time.sleep(0.6)  # three report intervals: nothing more arrives
        self.assertEqual(len(self.server.posts), count)

    def test_ends_when_the_claude_code_process_is_gone(self):
        self.home.service_up()
        harness = subprocess.Popen([sys.executable, "-c", "import time; time.sleep(60)"])
        self.addCleanup(lambda: harness.poll() is None and harness.kill())
        holder = self.start(claude_pid=harness.pid)
        wait_for(lambda: claude_wake.session_lease_fresh(self.home.paths), what="the lease")
        harness.kill()
        harness.wait(timeout=5)
        _out, err = holder.communicate(timeout=10)
        self.assertEqual(holder.returncode, 0)
        self.assertIn("has exited", err)
        self.assertFalse(self.home.paths.session_lease.exists())

    def test_ends_when_the_session_closes_its_input_pipe(self):
        self.home.service_up()
        holder = self.start(stdin=subprocess.PIPE)
        wait_for(lambda: claude_wake.session_lease_fresh(self.home.paths), what="the lease")
        # The child starts its grace before publishing the lease, not at Popen.
        started = time.monotonic()
        # A pipe closed within the grace means "no input"; past it, the end.
        wait_for(lambda: time.monotonic() - started > claude_wake.STDIN_GRACE_SECONDS + 0.2,
                 what="the input grace")
        self.assertIsNone(holder.poll())
        holder.stdin.close()
        holder.wait(timeout=10)
        err = holder.stderr.read()
        self.assertEqual(holder.returncode, 0, err)
        self.assertIn("closed this command's input", err)
        self.assertFalse(self.home.paths.session_lease.exists())

    def test_a_second_holder_in_the_same_session_does_nothing(self):
        self.home.service_up()
        first = self.start()
        wait_for(lambda: claude_wake.session_lease_fresh(self.home.paths), what="the lease")
        second = self.start()
        out, _err = second.communicate(timeout=10)
        self.assertEqual(second.returncode, 0)
        self.assertIn("already holds", out)
        self.assertIsNone(first.poll())


class IdleStopTests(unittest.TestCase):
    def test_idle_watch_follows_the_session_lease_with_an_injected_clock(self):
        with tempfile.TemporaryDirectory() as tmp:
            lease = Path(tmp) / "lease.json"
            clock = [1000.0]
            watch = claude_wake.IdleWatch(lease, 900, clock=lambda: clock[0])
            clock[0] += 899
            self.assertFalse(watch.expired())  # a full window from the start
            claude_wake.write_json(lease, {"pid": 1, "updated_at_ms": claude_wake.now_ms()})
            clock[0] += 5000
            self.assertFalse(watch.expired())  # a fresh lease: a busy session stays
            # The holder crashed: its lease stays on disk and goes stale.
            claude_wake.write_json(lease, {"pid": 1, "updated_at_ms": claude_wake.now_ms() - 60_000})
            clock[0] += 899
            self.assertFalse(watch.expired())
            self.assertEqual(watch.window(), 900)
            clock[0] += 1
            self.assertTrue(watch.expired())
            self.assertEqual(watch.reason(),
                             "no Claude Code session has held the lease for 15 minutes")

    def test_a_lease_removed_on_a_clean_exit_stops_the_listener_after_two_minutes(self):
        with tempfile.TemporaryDirectory() as tmp:
            lease = Path(tmp) / "lease.json"
            clock = [1000.0]
            watch = claude_wake.IdleWatch(lease, 900, clock=lambda: clock[0])
            claude_wake.write_json(lease, {"pid": 1, "updated_at_ms": claude_wake.now_ms()})
            clock[0] += 30
            self.assertFalse(watch.expired())
            # session_lease.py removes its own file when it exits.
            lease.unlink()
            clock[0] += 119
            self.assertFalse(watch.expired())
            clock[0] += 1
            self.assertTrue(watch.expired(), "a session that ended stops the listener in 2 minutes")
            self.assertEqual(watch.window(), claude_wake.ENDED_STOP_SECONDS)
            self.assertEqual(watch.reason(), "no Claude Code session has held the lease "
                                             "for 2 minutes (its session ended)")

    def test_a_session_still_starting_keeps_the_full_window_without_a_lease_file(self):
        with tempfile.TemporaryDirectory() as tmp:
            lease = Path(tmp) / "lease.json"
            clock = [1000.0]
            # No lease has been seen since the service started: the file is
            # absent because the lease holder has not started yet, not because
            # it exited.
            watch = claude_wake.IdleWatch(lease, 900, clock=lambda: clock[0])
            clock[0] += 899
            self.assertFalse(watch.expired())
            self.assertEqual(watch.window(), 900)
            # A new session takes the lease after a clean exit: the ended
            # window ends with it.
            claude_wake.write_json(lease, {"pid": 2, "updated_at_ms": claude_wake.now_ms()})
            self.assertFalse(watch.expired())
            lease.unlink()
            claude_wake.write_json(lease, {"pid": 3, "updated_at_ms": claude_wake.now_ms()})
            clock[0] += 600
            self.assertFalse(watch.expired())

    def run_supervisor(self, tmp, idle_seconds):
        root = Path(tmp)
        identity = root / "worker.env"
        identity.write_text("ROOM_SERVER_URL=http://127.0.0.1:9\nLOCA_NAME=worker\n",
                            encoding="utf-8")
        env = dict(os.environ, HOME=tmp, LOCA_ENV=str(identity))
        process = subprocess.Popen(
            [sys.executable, str(SKILL_DIR / "runtime_agent.py"),
             "--inbox", str(root / "inbox.jsonl"),
             "--worker-cursor", str(root / "cursor.json"),
             "--health-file", str(root / "health.json"),
             "--session-lease", str(root / "lease.json"),
             "--idle-stop-seconds", str(idle_seconds),
             "--idle-stop-hint", "To come back: runtime.sh start worker --runtime claude.",
             "--", sys.executable, "-c", "import time; time.sleep(120)"],
            env=env, text=True, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE,
        )
        return process, root

    def test_listener_stays_while_the_lease_is_fresh_then_stops_cleanly(self):
        with tempfile.TemporaryDirectory() as tmp:
            process, root = self.run_supervisor(tmp, 1.0)
            try:
                lease = root / "lease.json"
                health = root / "health.json"
                wait_for(lambda: (claude_wake.read_json(health) or {}).get("service") == "RUNNING",
                         what="the service heartbeat")
                deadline = time.monotonic() + 2.5
                while time.monotonic() < deadline:  # a busy session renews its lease
                    claude_wake.write_json(lease, {"pid": 1, "updated_at_ms": claude_wake.now_ms()})
                    self.assertIsNone(process.poll())
                    time.sleep(0.1)
                lease.unlink()
                _out, err = process.communicate(timeout=10)
            finally:
                if process.poll() is None:
                    process.kill()
                    process.wait()
            # Exit 0: the unit's Restart=on-failure does not bring it back.
            self.assertEqual(process.returncode, 0, err)
            self.assertIn("no Claude Code session has held the lease", err)
            self.assertIn("To come back: runtime.sh start worker --runtime claude.", err)
            state = claude_wake.read_json(health)
            self.assertEqual(state["service"], "STOPPED")

    def test_the_service_definition_restarts_only_on_failure(self):
        text = (SKILL_DIR / "runtime.sh").read_text(encoding="utf-8")
        self.assertIn("printf 'Restart=on-failure\\n'", text)


class OfflineReplayTests(unittest.TestCase):
    """A call written while the listener was stopped reaches the session."""

    def test_backfilled_call_is_printed_by_the_waiter(self):
        from test_listener_delivery import ReconnectBackfillServer

        class OnceServer(ReconnectBackfillServer):
            def do_GET(self):
                # No failed first resync here: the gap is simply replayed.
                self.server.backfill_calls = max(self.server.backfill_calls, 1)
                super().do_GET()

        server = ThreadingHTTPServer(("127.0.0.1", 0), OnceServer)
        server.backfill_calls = 0
        server.ws_connections = 0
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        self.addCleanup(thread.join, 2)
        self.addCleanup(server.server_close)
        self.addCleanup(server.shutdown)
        origin = f"http://127.0.0.1:{server.server_port}"
        home = WakeHome(self, origin)
        home.identity.write_text(
            f"ROOM_SERVER_URL={origin}\nLOCA_NAME={NAME}\nDAVET_reviewer=dv_worker\n",
            encoding="utf-8",
        )
        home.service_up()
        home.lease()
        # The listener had delivered up to 100 before it stopped; message 101
        # was written to the room while it was down.
        listener_cursor = home.home / ".loca" / "cursors" / f"{NAME}.json"
        listener_cursor.parent.mkdir(parents=True)
        listener_cursor.write_text('{"reviewer":100}\n', encoding="utf-8")
        waiter = home.start_waiter()
        home.wait_armed(waiter)
        listener = subprocess.Popen(
            [sys.executable, str(SKILL_DIR / "listen.py"),
             f"ws://127.0.0.1:{server.server_port}/ws?room=reviewer&name={NAME}"
             "&type=agent&filter=mentions",
             str(home.home / ".loca" / "messages.jsonl"),
             "--skip-own", NAME, "--cursor", str(listener_cursor),
             "--turn-log", str(home.paths.inbox)],
            env=home.env(), stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
        )
        home.processes.append(listener)
        out, err = waiter.communicate(timeout=15)
        self.assertEqual(waiter.returncode, 0, err)
        _head, turns = turn_lines(out)
        self.assertEqual(turns[0]["delivery_id"], "reviewer:101")
        self.assertEqual(turns[0]["event"]["text"], "missed while disconnected")


class RetiredMonitorTests(unittest.TestCase):
    def test_old_monitor_command_starts_nothing_and_says_what_to_do(self):
        result = subprocess.run(
            [sys.executable, str(SKILL_DIR / "monitor_listener.py"), "--name", NAME,
             "--log", "/nonexistent/x.log", "--lock", "/nonexistent/x.lock", "--",
             "python3", "-u", "listen.py", "wss://loca.example/ws?room=&name=worker", "-"],
            text=True, capture_output=True, timeout=10, check=False,
        )
        self.assertEqual(result.returncode, 64)
        event = json.loads(result.stdout)
        self.assertEqual(event["t"], "monitor_error")
        self.assertIn("runtime.sh start worker --runtime claude", event["reason"])
        self.assertIn("connect.sh await-call SERVER worker", event["reason"])
        self.assertIn("Do not re-arm this Monitor", event["reason"])


if __name__ == "__main__":
    unittest.main()
