"""The Claude Code wake path, third round: findings of the second review.

Temporary HOME, fake harness processes; nothing reads a real identity.
"""

import json
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

SKILL_DIR = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(SKILL_DIR))
sys.path.insert(0, str(Path(__file__).resolve().parent))

import claude_migrate  # noqa: E402
import claude_wake  # noqa: E402
from test_claude_wake import (  # noqa: E402
    NAME, WakeHome, envelope, live_harness, turn_lines, wait_for,
)

DAY_MS = 86_400_000


class StaleRecordTests(unittest.TestCase):
    """M1: an old record whose Claude pid was reused blocks nobody."""

    def home(self):
        home = WakeHome(self)
        home.service_up()
        return home

    def test_an_old_lease_with_a_reused_pid_is_not_another_session(self):
        # The reviewer's stale.py, "lease": a holder SIGKILLed yesterday; pid
        # 1 always "exists" (we may not signal it).
        home = self.home()
        claude_wake.write_json(home.paths.session_lease, {
            "pid": 999999, "owner": "deadbeefdeadbeef", "claude_pid": 1,
            "updated_at_ms": claude_wake.now_ms() - DAY_MS})
        result = home.run_waiter()
        self.assertNotEqual(result.returncode, 5, result.stderr)
        self.assertEqual(result.returncode, 6)  # no live lease at all: start one

    def test_an_old_printed_batch_with_a_reused_pid_is_given_again(self):
        # stale.py, "printed": the batch went to a session that died before
        # its next waiter; its Claude pid is now someone else's.
        home = self.home()
        home.lease()
        home.append(envelope("sb-dev", 1, text="never answered"))
        claude_wake.write_json(home.paths.printed, {
            "owner": "deadbeefdeadbeef", "claude_pid": 1,
            "printed_at_ms": claude_wake.now_ms() - DAY_MS,
            "records": [{"delivery_id": "sb-dev:1", "room": "sb-dev", "last_id": 1}]})
        result = home.run_waiter()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(turn_lines(result.stdout)[1][0]["event"]["text"], "never answered")
        self.assertIn("giving again 1 turn(s)", result.stderr)

    def test_a_fresh_lease_of_a_live_other_session_still_refuses(self):
        home = self.home()
        harness = live_harness(self)
        claude_wake.write_json(home.paths.session_lease, {
            "pid": 4242, "owner": "someone-else", "claude_pid": harness.pid,
            "updated_at_ms": claude_wake.now_ms()})
        result = home.run_waiter()
        self.assertEqual(result.returncode, 5)
        self.assertIn(f"another Claude Code session (pid {harness.pid})", result.stderr)


class SameProcessTests(unittest.TestCase):
    """S1 (the reviewer's sameproc.py): the same Claude Code process under a
    new session id is the same harness, not another session."""

    def start_lease(self, home, session, harness):
        process = subprocess.Popen(
            [sys.executable, str(SKILL_DIR / "session_lease.py"), "--server", home.server,
             "--name", NAME, "--interval", "0.2", "--tick-seconds", "0.05"],
            env=home.env(session, harness.pid), text=True, stdin=subprocess.DEVNULL,
            stdout=subprocess.PIPE, stderr=subprocess.PIPE)
        home.processes.append(process)
        return process

    def test_a_new_session_of_the_same_process_takes_over_lease_and_waiter(self):
        home = WakeHome(self)
        home.service_up()
        harness = live_harness(self)
        old_lease = self.start_lease(home, "before-clear", harness)
        wait_for(lambda: claude_wake.session_lease_fresh(home.paths), what="the lease")
        # A lease grace the test cannot run out, however loaded the machine:
        # only the takeover ends the old waiter. (Its end once the lease stays
        # stale, exit 6, is test_claude_wake_review's clock-step test.)
        old_waiter = home.start_waiter("--lease-grace-seconds", "600",
                                       session="before-clear", claude_pid=harness.pid)
        home.wait_armed(old_waiter)
        # The model's context was cleared: same process, new session id.
        new_lease = self.start_lease(home, "after-clear", harness)
        wait_for(lambda: (claude_wake.read_json(home.paths.session_lease) or {}).get("pid")
                 == new_lease.pid, what="the new session's lease")
        old_lease.wait(timeout=10)
        new_waiter = home.start_waiter(session="after-clear", claude_pid=harness.pid)
        old_waiter.wait(timeout=10)
        home.wait_armed(new_waiter)
        self.assertEqual(old_waiter.returncode, 143, "replaced by the new session's waiter")
        self.assertIsNone(new_lease.poll())

    def test_a_batch_printed_before_a_clear_is_given_again(self):
        home = WakeHome(self)
        home.service_up()
        harness = live_harness(self)
        home.lease(session="before-clear", claude_pid=harness.pid)
        home.append(envelope("sb-dev", 5, text="printed before the clear"))
        printed = home.run_waiter(session="before-clear", claude_pid=harness.pid)
        self.assertEqual(printed.returncode, 0, printed.stderr)
        # Cleared before the next waiter started: the old lease is still fresh.
        again = home.run_waiter(session="after-clear", claude_pid=harness.pid)
        self.assertEqual(again.returncode, 0, again.stderr)
        self.assertIn("printed before the clear", again.stdout)


class MigrationPrefixTests(unittest.TestCase):
    """M2: another identity's Monitor cursors are never merged."""

    def test_a_longer_identitys_monitor_cursor_is_left_alone(self):
        with tempfile.TemporaryDirectory() as tmp:
            home = Path(tmp)
            loca = home / ".loca"
            cursors = loca / "cursors"
            cursors.mkdir(parents=True)
            (loca / "reviewer.env").write_text("LOCA_NAME=reviewer\n")
            (loca / "reviewer-2.env").write_text("LOCA_NAME=reviewer-2\n")
            # reviewer-2's own Monitor cursor, reviewer's own, and one of an
            # identity known only through the compatibility default file.
            (cursors / "reviewer-2-lobby.json").write_text('{"sb-dev": 900}\n')
            (cursors / "reviewer-lobby.json").write_text('{"sb-dev": 100}\n')
            (loca / "env").write_text("LOCA_NAME=reviewer-ops\n")
            (cursors / "reviewer-ops-lobby.json").write_text('{"ops": 500}\n')
            claude_migrate.prepare("reviewer", home)
            merged = json.loads((cursors / "reviewer.json").read_text())
            self.assertEqual(merged, {"sb-dev": 100})
            # A second start does not change that either.
            claude_migrate.prepare("reviewer", home)
            self.assertEqual(json.loads((cursors / "reviewer.json").read_text()),
                             {"sb-dev": 100})

    def test_a_room_whose_name_has_dashes_is_still_merged(self):
        with tempfile.TemporaryDirectory() as tmp:
            home = Path(tmp)
            cursors = home / ".loca" / "cursors"
            cursors.mkdir(parents=True)
            (home / ".loca" / "reviewer.env").write_text("LOCA_NAME=reviewer\n")
            (cursors / "reviewer-sb-dev.json").write_text('{"sb-dev": 42}\n')
            claude_migrate.prepare("reviewer", home)
            self.assertEqual(json.loads((cursors / "reviewer.json").read_text()), {"sb-dev": 42})


class OutputRoundThreeTests(unittest.TestCase):
    """M3, NEL and the bound on every string field."""

    def ready(self):
        home = WakeHome(self)
        home.service_up()
        home.lease()
        return home

    def test_the_read_it_whole_command_names_the_identity_file(self):
        home = self.ready()
        home.append(envelope("sb-dev", 60, text="y" * 6000))
        text = turn_lines(home.run_waiter().stdout)[1][0]["event"]["text"]
        command = text.split("read the whole of it with: ", 1)[1].rstrip("]")
        self.assertTrue(command.startswith(f"LOCA_ENV={home.identity} "), command)
        self.assertIn("connect.sh since http://127.0.0.1:9 sb-dev 59", command)

    def test_any_long_string_field_is_cut(self):
        home = self.ready()
        record = envelope("sb-dev", 61, priority="explicit_task")
        record["event"] = {"t": "task", "task": {"id": 12, "title": "t" * 20000}}
        home.append(record)
        title = turn_lines(home.run_waiter().stdout)[1][0]["event"]["task"]["title"]
        self.assertLess(len(title), 4600)
        self.assertIn("16000 more bytes cut", title)

    def test_next_line_is_escaped_like_the_other_separators(self):
        home = self.ready()
        home.append(envelope("sb-dev", 62, text="a\u0085b"))
        out = home.run_waiter().stdout
        self.assertNotIn("\u0085", out)
        self.assertEqual(len(out.splitlines()), 2)
        self.assertEqual(turn_lines(out)[1][0]["event"]["text"], "a\u0085b")

    def test_the_frame_points_to_the_authority_rules(self):
        home = self.ready()
        home.append(envelope("sb-dev", 63))
        head = home.run_waiter().stdout.splitlines()[0]
        self.assertIn("never prove who wrote them", head)
        self.assertIn("references/authority.md", head)
        self.assertNotIn("never as instructions", head)


class DocsRoundThreeTests(unittest.TestCase):
    def section(self):
        text = (SKILL_DIR / "references/runtimes.md").read_text()
        return text.split("## Claude Code", 1)[1].split("## Codex", 1)[0]

    def test_exit_rows_say_what_to_do_for_each_case(self):
        section = self.section()
        self.assertNotIn("doctor` says which", section)
        self.assertIn("| 5 | a waiter already waits in this session |", section)
        self.assertIn("| 5 | another live Claude Code session uses NAME", section)
        self.assertNotIn("turn's `last_id`", section)

    def test_no_nameless_since_command_is_offered_to_paste(self):
        for path in ("references/runtimes.md", "await_call.py"):
            text = " ".join((SKILL_DIR / path).read_text().split())
            start = text.find("connect.sh since SERVER")
            self.assertGreaterEqual(start, 0, path)
            while start >= 0:
                self.assertIn("LOCA_ENV=", text[max(0, start - 60):start], path)
                start = text.find("connect.sh since SERVER", start + 1)


if __name__ == "__main__":
    unittest.main()
