"""The Claude Code wake path, fourth round: notes of the third review.

Temporary HOME, fake harness processes; nothing reads a real identity.
"""

import json
import signal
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
import wake_output  # noqa: E402
from test_claude_runtime_script import ClaudeHome  # noqa: E402
from test_claude_wake import (  # noqa: E402
    NAME, WakeHome, envelope, live_harness, turn_lines, wait_for,
)


class StalledLeaseHolderTests(unittest.TestCase):
    """Note 1 (the reviewer's stalewindow.py): a lease holder that is alive
    but stalled past the lease TTL still holds the name."""

    def test_a_stalled_holder_of_a_live_session_still_refuses_a_second_session(self):
        home = WakeHome(self)
        home.service_up()
        harness_a, harness_b = live_harness(self), live_harness(self)
        holder = subprocess.Popen(
            [sys.executable, str(SKILL_DIR / "session_lease.py"), "--server", home.server,
             "--name", NAME, "--interval", "0.2", "--tick-seconds", "0.05"],
            env=home.env("A", harness_a.pid), text=True, stdin=subprocess.DEVNULL,
            stdout=subprocess.PIPE, stderr=subprocess.PIPE)
        home.processes.append(holder)
        wait_for(lambda: claude_wake.session_lease_fresh(home.paths), what="A's lease")
        home.append(envelope("sb-dev", 1, text="a call for A"))
        printed = home.run_waiter(session="A", claude_pid=harness_a.pid)
        self.assertEqual(printed.returncode, 0, printed.stderr)
        # A's lease holder stalls (a hung disk); its lease reads stale.
        holder.send_signal(signal.SIGSTOP)
        self.addCleanup(lambda: holder.poll() is None and holder.send_signal(signal.SIGCONT))
        record = claude_wake.read_json(home.paths.session_lease)
        record["updated_at_ms"] -= 3_600_000
        claude_wake.write_json(home.paths.session_lease, record)
        self.assertFalse(claude_wake.session_lease_fresh(home.paths))
        second = home.run_waiter(session="B", claude_pid=harness_b.pid)
        self.assertEqual(second.returncode, 5, second.stderr)
        self.assertIn(f"another Claude Code session (pid {harness_a.pid})", second.stderr)
        self.assertNotIn("a call for A", second.stdout)
        self.assertTrue(home.paths.printed.exists())  # still A's, unacknowledged
        holder.send_signal(signal.SIGCONT)


class CutMarkerTests(unittest.TestCase):
    """Note 2: a cut field names the right command, or none."""

    def test_a_task_field_points_at_the_task_command(self):
        event = {"t": "task", "task": {"id": 12, "title": "t" * 5000}}
        title = wake_output.bounded_event(event, "sb-dev", "https://h", "worker",
                                          "/x/worker.env")["task"]["title"]
        self.assertTrue(title.endswith(
            f"read the whole of it with: LOCA_ENV=/x/worker.env {wake_output.connect_path()} "
            "task https://h sb-dev 12]"), title[-160:])
        self.assertNotIn(" since ", title)

    def test_a_care_signal_gets_no_read_command(self):
        event = {"t": "care", "id": 9, "text": "c" * 5000}
        text = wake_output.bounded_event(event, "sb-dev", "https://h")["text"]
        self.assertTrue(text.endswith("[… 1000 more bytes cut]"), text[-80:])

    def test_a_room_message_still_points_at_since(self):
        event = {"id": 30, "sender": "op", "room": "sb-dev", "text": "m" * 5000}
        text = wake_output.bounded_event(event, "sb-dev", "https://h")["text"]
        self.assertIn(" since https://h sb-dev 29]", text)


class SkippedCursorTests(unittest.TestCase):
    """Note 3: a cursor file left alone is named for a person to merge."""

    def test_prepare_names_a_file_it_left_alone(self):
        with tempfile.TemporaryDirectory() as tmp:
            home = Path(tmp)
            cursors = home / ".loca" / "cursors"
            cursors.mkdir(parents=True)
            (home / ".loca" / "reviewer-2.env").write_text("LOCA_NAME=reviewer-2\n")
            (cursors / "reviewer-2-lobby.json").write_text('{"sb-dev": 900}\n')
            lines = claude_migrate.prepare("reviewer", home)
            self.assertTrue(any(line.startswith(f"left alone: {cursors / 'reviewer-2-lobby.json'}")
                                and "may belong to reviewer-2" in line
                                and "by hand" in line for line in lines), lines)
            self.assertFalse((cursors / "reviewer.json").exists())

    def test_runtime_start_prints_it(self):
        home = ClaudeHome(self, active=False)
        name = "wake-probe-7f3"
        cursors = home.home / ".loca" / "cursors"
        cursors.mkdir(parents=True)
        (home.home / ".loca" / f"{name}-x.env").write_text(f"LOCA_NAME={name}-x\n")
        (cursors / f"{name}-x-lobby.json").write_text('{"sb-dev": 5}\n')
        result = home.runtime("start", name, "--runtime", "claude", "--env", str(home.identity))
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn(f"left alone: {cursors / (name + '-x-lobby.json')}", result.stdout)


class DocsRoundFourTests(unittest.TestCase):
    def test_the_same_harness_assumption_is_written_down(self):
        text = " ".join((SKILL_DIR / "references/runtimes.md").read_text().split())
        self.assertIn("this assumes child agents share their parent's session id", text)
        self.assertIn("named in `runtime.sh start`'s output", text)
        source = (SKILL_DIR / "claude_migrate.py").read_text()
        self.assertNotIn("can only make a call be delivered again", source)


if __name__ == "__main__":
    unittest.main()
