"""The kit on a machine that lacks what Linux gives: files others hold open, a ps without arguments, no /proc, no process groups.

No Windows runs here. Each lack is made on this machine (a ps that refuses
``-o``, an ``os.replace`` that is refused while a reader is at the file), so
the paths Windows takes are run, not only read.
"""
import contextlib
import errno
import io
import os
import re
import shutil
import signal
import subprocess
import sys
import tempfile
import threading
import time
import unittest
from pathlib import Path
from unittest import mock

SKILL_DIR = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(SKILL_DIR))

import attention_store  # noqa: E402
import claude_wake  # noqa: E402
import portable_lock  # noqa: E402
import portable_os  # noqa: E402
import runtime_agent  # noqa: E402
import runtime_consumer  # noqa: E402
import service_lock  # noqa: E402
import stop_listener  # noqa: E402
import wiki_worker  # noqa: E402

DEADLINE = 30


def until(condition, what):
    deadline = time.monotonic() + DEADLINE
    while time.monotonic() < deadline:
        value = condition()
        if value:
            return value
        time.sleep(0.05)
    raise AssertionError(f"never happened: {what}")


class FilesOthersRead(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.dir = Path(temp.name)

    def refused(self, times):
        """os.replace as Windows answers while a reader has the target open."""
        real, left = os.replace, [times]

        def replace(source, target):
            if left[0]:
                left[0] -= 1
                raise PermissionError(13, "Access is denied", str(source))
            real(source, target)

        return mock.patch.object(portable_os.os, "replace", replace)

    def test_a_waiter_record_is_written_once_the_reader_lets_go(self):
        path = self.dir / "worker.waiter.json"
        claude_wake.write_json(path, {"pid": 1})
        with mock.patch.object(portable_os, "WINDOWS", True), \
                mock.patch.object(portable_os.time, "sleep"), self.refused(3):
            claude_wake.write_json(path, {"pid": 2})
        self.assertEqual(claude_wake.read_json(path), {"pid": 2})
        self.assertEqual([p.name for p in self.dir.iterdir()], [path.name])

    def test_a_waiter_outlives_a_refusal_that_lasts(self):
        marker = claude_wake.SignOfLife(self.dir / "worker.waiter.json", "await-call", "waiter")
        said = io.StringIO()
        with mock.patch.object(portable_os, "WINDOWS", True), contextlib.redirect_stderr(said), \
                mock.patch.object(portable_os.time, "sleep"), self.refused(20):
            marker.renew("session")
            marker.renew("session")
            self.assertEqual(said.getvalue().count("could not renew the waiter file"), 1)
            marker.renew("session")
        self.assertEqual(claude_wake.read_json(marker.path)["owner"], "session")

    def test_a_refusal_that_lasts_is_raised(self):
        with mock.patch.object(portable_os, "WINDOWS", True), \
                mock.patch.object(portable_os.time, "sleep") as sleep, self.refused(99):
            with self.assertRaises(PermissionError):
                claude_wake.write_json(self.dir / "a.json", {})
        self.assertLess(sum(call.args[0] for call in sleep.call_args_list), 2)

    def test_posix_does_not_wait_for_a_right_it_does_not_have(self):
        with mock.patch.object(portable_os, "WINDOWS", False), \
                mock.patch.object(portable_os.time, "sleep") as sleep, self.refused(1):
            with self.assertRaises(PermissionError):
                claude_wake.write_json(self.dir / "a.json", {})
        sleep.assert_not_called()

    def test_every_kit_file_goes_through_the_shared_calls(self):
        offenders = []
        for path in sorted(SKILL_DIR.glob("*.py")):
            if path.name == "portable_os.py":
                continue
            for number, line in enumerate(path.read_text(encoding="utf-8").splitlines(), 1):
                if re.search(r"\bos\.replace\(|\bos\.killpg\(|\bos\.kill\([^,]+, 0\)", line):
                    offenders.append(f"{path.name}:{number}: {line.strip()}")
        self.assertEqual(offenders, [])


class ProcessesTest(unittest.TestCase):
    def test_a_lease_whose_owner_ended_is_known_dead(self):
        ended = subprocess.Popen([sys.executable, "-c", ""])
        ended.wait(timeout=DEADLINE)
        self.assertFalse(attention_store.lease_owner_process_alive(f"{ended.pid}-x"))
        self.assertTrue(attention_store.lease_owner_process_alive(f"{os.getpid()}-x"))
        self.assertTrue(attention_store.lease_owner_process_alive("elsewhere-x"))

    def test_windows_ends_the_whole_tree_and_never_calls_killpg(self):
        with mock.patch.object(portable_os, "WINDOWS", True), \
                mock.patch.object(portable_os.subprocess, "run", return_value=mock.Mock(returncode=0)) as run, \
                mock.patch.object(portable_os.os, "killpg", side_effect=AssertionError):
            self.assertTrue(portable_os.end_group(4242))
        self.assertEqual(run.call_args.args[0], ["taskkill", "/PID", "4242", "/T", "/F"])

    # A command that starts another, and says which: both must end.
    FAMILY = "sleep 600 & echo $! > '{}'; wait"

    def grandchild(self, path):
        pid = int(until(lambda: path.exists() and path.read_text(encoding="utf-8").strip(),
                        "the command starts its child"))
        self.addCleanup(lambda: portable_os.pid_alive(pid) and os.kill(pid, signal.SIGKILL))
        return pid

    def test_a_wake_out_of_time_ends_with_what_it_started(self):
        with tempfile.TemporaryDirectory() as temp:
            path = Path(temp) / "pid"
            record = {"room": "dev", "delivery_id": "dev:1", "event": {"type": "msg", "from": "a", "text": "hi", "id": 1}}
            with self.assertRaises(subprocess.TimeoutExpired):
                runtime_consumer.run_delivery(self.FAMILY.format(path), record, 1, 1.0)
            pid = self.grandchild(path)
        until(lambda: not portable_os.pid_alive(pid), "the grandchild ends")

    def test_a_wiki_writer_is_stopped_with_what_it_started(self):
        with tempfile.TemporaryDirectory() as temp:
            path = Path(temp) / "pid"
            process = subprocess.Popen(["sh", "-c", self.FAMILY.format(path)], start_new_session=True)
            pid = self.grandchild(path)
            wiki_worker.stop_process(process, group=True)
        self.assertIsNotNone(process.returncode)
        until(lambda: not portable_os.pid_alive(pid), "the grandchild ends")

    def test_posix_ends_a_group_already_gone_quietly(self):
        gone = subprocess.Popen([sys.executable, "-c", ""], start_new_session=True)
        gone.wait(timeout=DEADLINE)
        self.assertFalse(portable_os.end_group(gone.pid, force=True))


class ServiceLock(unittest.TestCase):
    """The lock says which process is the service, and lets one be it."""

    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.home = Path(temp.name)
        self.lock = self.home / ".loca" / "run" / "worker.service.lock"
        self.child = self.home / "child.pid"

    def supervisor(self, start=""):
        """A real runtime_agent.py over a listener that only waits."""
        listener = ("import os,pathlib,time;"
                    f"pathlib.Path({str(self.child)!r}).write_text(str(os.getpid()));"
                    "time.sleep(600)")
        process = subprocess.Popen(
            [sys.executable, str(SKILL_DIR / "runtime_agent.py"),
             "--inbox", str(self.home / "inbox"), "--worker-cursor", str(self.home / "cursor"),
             "--service-lock", str(self.lock), "--service-start", start,
             "--", sys.executable, "-c", listener],
            env={**os.environ, "HOME": str(self.home), "LOCA_ENV": str(self.home / "none")},
            stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, text=True,
        )
        self.addCleanup(process.stderr.close)
        self.addCleanup(process.wait)
        self.addCleanup(process.terminate)
        return process

    def run_lock(self, verb, *more):
        return subprocess.run(
            [sys.executable, str(SKILL_DIR / "service_lock.py"), verb, str(self.lock), *more],
            capture_output=True, text=True, timeout=DEADLINE, check=False,
        )

    def test_it_names_the_service_refuses_a_second_and_stops_the_first(self):
        self.assertEqual(self.run_lock("pid").returncode, 3)
        first = self.supervisor()
        until(self.child.exists, "the listener starts")
        self.assertEqual(self.run_lock("pid").stdout, f"{first.pid}\n")

        second = self.supervisor()
        _, said = second.communicate(timeout=DEADLINE)
        self.assertEqual(second.returncode, 0, "a clean end: systemd restarts failures")
        self.assertIn(f"already runs (pid {first.pid})", said)
        self.assertIsNone(first.poll())

        # Reap in step with stop: a zombie would not hold the lock anyway.
        self.assertEqual(self.run_lock("stop").returncode, 0)
        first.wait(timeout=DEADLINE)
        listener = int(self.child.read_text())
        until(lambda: not portable_os.pid_alive(listener), "the listener ends with it")
        self.assertEqual(self.run_lock("stop").returncode, 3)

    def test_a_start_learns_whether_the_service_is_its_own(self):
        self.assertEqual(service_lock.started(self.lock, "one", self.ended()), (3, 0))
        first = self.supervisor("one")
        mine = self.run_lock("started", "one", str(first.pid))
        self.assertEqual((mine.returncode, mine.stdout), (0, f"{first.pid}\n"))
        other = self.run_lock("started", "two", str(os.getpid()))
        self.assertEqual((other.returncode, other.stdout), (4, f"{first.pid}\n"))

    def ended(self):
        process = subprocess.Popen([sys.executable, "-c", ""])
        process.wait(timeout=DEADLINE)
        return process.pid

    def written(self, pid):
        """The lock file as service ``pid`` left it."""
        self.lock.parent.mkdir(parents=True, exist_ok=True)
        self.lock.write_text(f"\n{pid}\nservice\n\n0\n", encoding="utf-8")

    def looked_at(self):
        """Another process is looking: it holds the lock and writes nothing."""
        handle = self.lock.open("r+b")
        self.addCleanup(handle.close)
        portable_lock.lock_file(handle.fileno(), blocking=False)

    def test_a_look_by_another_process_is_not_the_service_that_ended(self):
        self.written(os.getpid())  # a live pid: only the lock says it is not the service
        self.assertEqual(service_lock.running_pid(self.lock), 0)
        self.looked_at()
        self.assertEqual(service_lock.running_pid(self.lock), 0)

    def test_a_dead_pid_is_never_the_service(self):
        self.written(self.ended())
        self.looked_at()
        self.assertEqual(service_lock.running_pid(self.lock), 0)

    def test_a_file_system_without_locks_does_not_keep_the_service_down(self):
        none_here = mock.Mock(side_effect=OSError(errno.ENOLCK, "No locks available"))
        said = io.StringIO()
        with mock.patch.object(claude_wake, "lock_file", none_here), contextlib.redirect_stderr(said):
            self.assertEqual(runtime_agent.own_service(self.lock, "one"), (True, None))
            self.assertEqual(service_lock.running_pid(self.lock), 0)
        self.assertIn("No locks available", said.getvalue())

    def test_stop_on_windows_ends_the_tree_of_the_holder(self):
        first = self.supervisor()
        until(lambda: service_lock.running_pid(self.lock), "the service holds the lock")

        def end(pid):
            self.assertEqual(pid, first.pid)
            first.terminate()
            first.wait(timeout=DEADLINE)

        with mock.patch.object(portable_os, "WINDOWS", True), \
                mock.patch.object(portable_os, "end_group", side_effect=end) as ended:
            self.assertEqual(service_lock.stop(self.lock), 0)
        ended.assert_called_once()

    def test_the_path_is_the_one_runtime_sh_uses(self):
        names = ["worker", "a.b", "Ayşe-1", "x y"]
        shell = subprocess.run(
            ["bash", "-c", 'for n in "$@"; do printf "%s" "$n" | tr -c "A-Za-z0-9_-" "_"; echo; done',
             "_", *names[:2], names[3]],
            capture_output=True, text=True, check=True, env={**os.environ, "LC_ALL": "C"},
        ).stdout.split("\n")[:-1]
        ours = [service_lock.lock_path(n).name.removesuffix(".service.lock")
                for n in (*names[:2], names[3])]
        self.assertEqual(ours, shell)

    def test_stop_listener_without_proc_stops_the_service_or_says_unknown(self):
        def stop(*options):
            out, err = io.StringIO(), io.StringIO()
            with mock.patch.object(stop_listener.os.path, "isdir", return_value=False), \
                    mock.patch.object(service_lock.Path, "home", return_value=self.home), \
                    contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
                code = stop_listener.main(["stop_listener.py", "loca.example", "worker", *options])
            return code, out.getvalue(), err.getvalue()

        code, out, err = stop()
        self.assertEqual((code, out), (3, ""))
        self.assertIn("UNKNOWN", err)
        first = self.supervisor()
        # Its listener runs, so it has its signal handlers: a TERM before that
        # ends any Python with -15.
        until(self.child.exists, "the listener starts")
        self.assertIn(f"would stop the listener service pid={first.pid}", stop("--dry-run")[1])
        self.assertIsNone(first.poll())
        self.assertEqual(stop()[0], 0)
        self.assertEqual(first.wait(timeout=DEADLINE), 0)


class RuntimeScriptWithoutPs(unittest.TestCase):
    """runtime.sh start, start, status, stop where ps lists no arguments."""

    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.home = Path(temp.name)
        self.skill = self.home / "skill"
        shutil.copytree(SKILL_DIR, self.skill, ignore=shutil.ignore_patterns("tests", "__pycache__"))
        (self.skill / "connect.sh").write_text("#!/bin/sh\nexit 0\n", encoding="utf-8")
        # The real listener ends at once for an identity with no membership.
        (self.skill / "listen.py").write_text(
            'import time\nprint("[lobby] connected", flush=True)\ntime.sleep(600)\n', encoding="utf-8")
        (self.home / ".loca").mkdir()
        (self.home / ".loca" / "worker.env").write_text(
            "ROOM_SERVER_URL=http://127.0.0.1:9\nLOCA_NAME=worker\n", encoding="utf-8")
        tools = self.home / "bin"
        tools.mkdir()
        self.tools = tools
        self.tool("ps", 'echo "ps: unknown option -- o" >&2; exit 1')
        self.tool("systemctl", "exit 1")
        self.env = {k: v for k, v in os.environ.items()
                    if not k.startswith(("LOCA_", "CLAUDE", "CODEX"))}
        self.env.update(HOME=str(self.home), PATH=f"{tools}:{os.environ['PATH']}")
        self.addCleanup(self.end_what_is_left)

    def tool(self, name, body):
        """A program of this name, found before the machine's own."""
        (self.tools / name).write_text(f"#!/bin/sh\n{body}\n", encoding="utf-8")
        (self.tools / name).chmod(0o755)

    def end_what_is_left(self):
        for pid in self.supervisors():
            with contextlib.suppress(ProcessLookupError):
                os.kill(pid, signal.SIGTERM)

    def supervisors(self):
        """Live runtime_agent.py processes of this test's own copy of the kit."""
        listing = subprocess.run(["/bin/ps", "-eo", "pid=,args="], capture_output=True,
                                 text=True, check=True).stdout
        mark = str(self.skill / "runtime_agent.py")
        return [int(line.split()[0]) for line in listing.splitlines() if mark in line]

    def runtime(self, *args):
        return subprocess.run(["bash", str(self.skill / "runtime.sh"), *args], env=self.env,
                              capture_output=True, text=True, timeout=60, check=False)

    def test_one_service_is_kept_seen_and_stopped(self):
        first = self.runtime("start", "worker", "--runtime", "manual")
        self.assertEqual(first.returncode, 0, first.stderr)
        (pid,) = self.supervisors()

        again = self.runtime("start", "worker", "--runtime", "manual")
        self.assertEqual(again.returncode, 0, again.stderr)
        self.assertIn(f"already running: pid={pid}", again.stdout)
        self.assertEqual(self.supervisors(), [pid])

        status = self.runtime("status", "worker")
        self.assertIn(f"process: running (pid={pid})", status.stdout)

        stopped = self.runtime("stop", "worker")
        self.assertEqual((stopped.returncode, stopped.stdout), (0, "stopped: worker\n"), stopped.stderr)
        until(lambda: not self.supervisors(), "the service is gone")
        self.assertEqual(self.runtime("stop", "worker").stdout, "not running: worker\n")

    def test_a_pid_file_left_from_before_a_restart_does_not_block_start(self):
        run = self.home / ".loca" / "run"
        run.mkdir()
        (run / "worker.pid").write_text(f"{os.getpid()}\n", encoding="utf-8")
        started = self.runtime("start", "worker", "--runtime", "manual")
        self.assertEqual(started.returncode, 0, started.stderr)
        self.assertEqual(len(self.supervisors()), 1)
        self.assertEqual(self.runtime("stop", "worker").returncode, 0)


    def run_file(self, name):
        path = self.home / ".loca" / "run" / name
        path.parent.mkdir(exist_ok=True)
        return path

    def older_service(self):
        """A service as a kit before 0.40.2 left it: a pid file, no lock."""
        old = subprocess.Popen(
            [sys.executable, "-c", "import time; time.sleep(600)", "runtime_agent.py", "worker"])
        self.addCleanup(old.wait)
        self.addCleanup(old.kill)
        # Reaped at once, as an agent's service is: a zombie still has its pid.
        threading.Thread(target=old.wait, daemon=True).start()
        self.run_file("worker.pid").write_text(f"{old.pid}\n", encoding="utf-8")
        return old

    def test_a_lost_pid_file_hides_no_service(self):
        self.assertEqual(self.runtime("start", "worker", "--runtime", "manual").returncode, 0)
        (pid,) = self.supervisors()
        self.run_file("worker.pid").unlink()
        self.assertIn(f"process: running (pid={pid})", self.runtime("status", "worker").stdout)
        again = self.runtime("start", "worker", "--runtime", "manual")
        self.assertIn(f"already running: pid={pid}", again.stdout)
        self.assertEqual(self.run_file("worker.pid").read_text(encoding="utf-8"), f"{pid}\n")
        self.run_file("worker.pid").unlink()
        self.assertEqual(self.runtime("stop", "worker").stdout, "stopped: worker\n")

    def test_of_two_starts_at_once_one_service_is_left_and_both_name_it(self):
        starts = [subprocess.Popen(
            ["bash", str(self.skill / "runtime.sh"), "start", "worker", "--runtime", "manual"],
            env=self.env, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True) for _ in range(2)]
        said = [start.communicate(timeout=60) for start in starts]
        self.assertEqual([start.returncode for start in starts], [0, 0], said)
        (pid,) = until(lambda: len(self.supervisors()) == 1 and self.supervisors(), "the second one ends")
        for out, _ in said:
            self.assertIn(f"pid={pid}", out)
        self.assertEqual(self.run_file("worker.pid").read_text(encoding="utf-8"), f"{pid}\n")

    @unittest.skipIf(os.name == "nt" or os.geteuid() == 0, "root opens every file")
    def test_a_lock_file_nobody_here_may_open_does_not_keep_the_service_up(self):
        self.run_file("worker.service.lock").touch(mode=0o000)
        started = self.runtime("start", "worker", "--runtime", "manual")
        self.assertEqual(started.returncode, 0, started.stderr)
        (pid,) = self.supervisors()
        self.assertIn(f"process: running (pid={pid})", self.runtime("status", "worker").stdout)
        self.assertIn(f"already running: pid={pid}",
                      self.runtime("start", "worker", "--runtime", "manual").stdout)
        stopped = self.runtime("stop", "worker")
        self.assertEqual((stopped.returncode, stopped.stdout), (0, "stopped: worker\n"), stopped.stderr)
        until(lambda: not self.supervisors(), "the service is gone")

    def test_an_old_log_line_is_not_this_listener(self):
        (self.home / ".loca" / "logs").mkdir()
        (self.home / ".loca" / "logs" / "worker.listener.log").write_text(
            "[lobby] connected\n", encoding="utf-8")
        (self.skill / "runtime_agent.py").write_text(
            'import sys\nsys.exit("broken here")\n', encoding="utf-8")
        started = self.runtime("start", "worker", "--runtime", "manual")
        self.assertEqual(started.returncode, 1, started.stdout)
        self.assertIn("listener exited", started.stderr)
        self.assertIn("broken here", started.stderr)

    @unittest.skipUnless(Path("/proc/self/cmdline").exists(), "/proc says what a pid is")
    def test_an_older_kits_service_is_found_and_ended_without_ps(self):
        old = self.older_service()
        self.assertIn(f"process: running (pid={old.pid})", self.runtime("status", "worker").stdout)
        self.assertEqual(self.runtime("stop", "worker").stdout, "stopped: worker\n")
        self.assertEqual(old.wait(timeout=DEADLINE), -signal.SIGTERM)

    def test_what_nobody_can_identify_is_unknown_and_left_alone(self):
        old = self.older_service()
        self.tool("ps", "echo '<defunct>'")  # as Git Bash answers for a Windows program
        status = self.runtime("status", "worker").stdout
        self.assertIn(f"process: UNKNOWN (pid={old.pid} runs", status)
        self.assertIn("delivery health: UNKNOWN", status)
        for command in (("stop", "worker"), ("start", "worker", "--runtime", "manual")):
            with self.subTest(command=command[0]):
                refused = self.runtime(*command)
                self.assertEqual(refused.returncode, 4, refused.stdout)
                self.assertIn(f"refusing to stop pid={old.pid}", refused.stderr)
                self.assertIn(f"by hand: kill {old.pid}\n", refused.stderr)
        self.assertIsNone(old.poll())
        self.assertEqual(self.supervisors(), [])
        # Where a kit with the lock has run, the same pid file is a leftover.
        self.run_file("worker.service.lock").write_text("\n", encoding="utf-8")
        self.assertEqual(self.runtime("stop", "worker").stdout, "not running: worker\n")
        self.assertIsNone(old.poll())

    def test_a_foreign_process_is_never_shown_as_the_listener(self):
        self.run_file("worker.pid").write_text(f"{os.getpid()}\n", encoding="utf-8")
        status = self.runtime("status", "worker").stdout
        self.assertIn(f"process: stopped (stale pid={os.getpid()})", status)
        self.assertIn("delivery health: DEGRADED", status)

    def test_a_system_that_lists_no_processes_says_so(self):
        # The question whether two listeners run is put to /proc by a script
        # on Python's stdin.
        self.tool("python3", f'''[ "$1" = - ] || exec {sys.executable} "$@"
shift; sed "s#/proc/self#/no-proc/self#" | {sys.executable} - "$@"''')
        self.assertIn("duplicate: UNKNOWN", self.runtime("status", "worker").stdout)


class NeededPrograms(unittest.TestCase):
    def needs(self, body, path):
        return subprocess.run(
            ["/bin/bash", "-c", f'. "{SKILL_DIR}/connect.d/needs.sh"; {body}'],
            env={"PATH": str(path)}, capture_output=True, text=True, check=False)

    def tools(self, **bodies):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        for name, code in bodies.items():
            tool = Path(temp.name) / name
            tool.write_text(f"#!/bin/sh\nexit {code}\n", encoding="utf-8")
            tool.chmod(0o755)
        return temp.name

    def test_a_missing_program_is_named_before_the_command(self):
        result = self.needs("loca_needs_for send", self.tools(python3=0, curl=0))
        self.assertEqual(result.returncode, 127)
        self.assertEqual(result.stderr, "the Loca kit needs, and does not find here: jq\n")

    def test_what_reads_no_json_needs_no_jq(self):
        python = self.tools(python3=0)
        both = self.tools(python3=0, curl=0)
        for command, tools in (("", python), ("help", python), ("await-call", python), ("listen", python),
                               ("notifications", python), ("recent s dev", both), ("journal s dev", both)):
            with self.subTest(command=command):
                self.assertEqual(self.needs(f"loca_needs_for {command}", tools).returncode, 0)
        self.assertEqual(self.needs("loca_needs_for journal s dev worker done", both).returncode, 127)

    def test_a_command_named_here_as_free_of_jq_has_none(self):
        needs = (SKILL_DIR / "connect.d/needs.sh").read_text(encoding="utf-8")
        named = re.search(r"^    (rooms\|.*)\)$", needs, re.MULTILINE)[1].split("|")
        sources = [SKILL_DIR / "connect.sh", *(SKILL_DIR / f"connect.d/{n}.sh" for n in ("content", "work"))]
        branches = {}
        for source in sources:
            for branch in re.finditer(r"^  ([a-z|-]+)\)\n(.*?)^    ;;", source.read_text(encoding="utf-8"),
                                      re.MULTILINE | re.DOTALL):
                for name in branch[1].split("|"):
                    branches[name] = branch[2]  # the file a command is handed to comes later
        for name in named:
            with self.subTest(command=name):
                self.assertNotRegex(branches[name], r"\bjq\b|_jq_raw|_task_by_id")

    def test_runtime_sh_names_a_missing_program_too(self):
        tools = self.tools(python3=0, curl=0)
        (Path(tools) / "dirname").symlink_to(shutil.which("dirname"))
        result = subprocess.run(["/bin/bash", str(SKILL_DIR / "runtime.sh"), "status", "worker"],
                                env={"PATH": tools, "HOME": "/nowhere"},
                                capture_output=True, text=True, check=False)
        self.assertEqual((result.returncode, result.stdout), (127, ""), result.stderr)
        self.assertIn("does not find here: jq\n", result.stderr)

    def test_the_store_shortcut_is_not_python_on_windows(self):
        shortcut = self.tools(python3=49, curl=0, jq=0)
        result = self.needs("OSTYPE=msys; loca_needs_for send", shortcut)
        self.assertEqual(result.returncode, 127)
        self.assertIn("does not find here: python3\n", result.stderr)
        self.assertIn("uv python install --default; uv python update-shell", result.stderr)

    def test_python_writes_utf8_on_windows_whatever_the_code_page(self):
        python = "import sys; print(sys.flags.utf8_mode)"
        for system, mode in (("msys", "1"), ("cygwin", "1"), ("linux-gnu", "0")):
            with self.subTest(system=system):
                result = subprocess.run(
                    ["/bin/bash", "-c",
                     f'. "{SKILL_DIR}/connect.d/needs.sh"; exec "$0" -c "$1"', sys.executable, python],
                    env={"PATH": os.defpath, "OSTYPE": system, "LANG": "C.UTF-8"},
                    capture_output=True, text=True, check=True)
                self.assertEqual(result.stdout.strip(), mode)

    def test_connect_sh_and_the_windows_setup_look_first(self):
        connect = (SKILL_DIR / "connect.sh").read_text(encoding="utf-8")
        self.assertLess(connect.index("loca_needs_for"), connect.index('cmd="${1:-}"'))
        setup = (SKILL_DIR / "setup.ps1").read_bytes().decode("ascii")  # 5.1 reads it as ANSI
        self.assertLess(setup.index("$python = Find-Python"), setup.index("Read-Host"))


if __name__ == "__main__":
    unittest.main()
