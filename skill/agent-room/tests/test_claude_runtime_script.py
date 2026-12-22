"""runtime.sh and doctor for the Claude Code runtime (--runtime claude).

Fake systemctl, fake Building, temporary HOME. The identity name is unique
to these tests so the process scans can never match a real agent.
"""

import json
import os
import shlex
import shutil
import stat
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

import claude_wake  # noqa: E402

NAME = "wake-probe-7f3"


def fake_process(argv):
    """A sleeping process whose command line reads as ``argv``."""
    process = subprocess.Popen(["bash", "-c", 'exec -a "$1" sleep 30', "bash", argv])
    # On a loaded machine the exec can take seconds to show; a test that went
    # on before it showed would fail for the wrong reason, so wait or say so.
    deadline = time.monotonic() + 20
    while time.monotonic() < deadline:
        probe = subprocess.run(["ps", "-o", "args=", "-p", str(process.pid)],
                               capture_output=True, text=True, check=False)
        if probe.stdout.startswith(argv[:40]):
            return process
        time.sleep(0.02)
    process.kill()
    process.wait()
    raise AssertionError(f"the fake process never showed its command line: {argv[:40]}")


def legacy_monitor(name=NAME, host="127.0.0.1"):
    return fake_process(
        f"python3 -u /tmp/monitor_listener.py --name {name} --log /tmp/x.log -- "
        f"python3 -u /tmp/listen.py ws://{host}:9/ws?room=&name={name}&type=agent -"
    )


class ClaudeHome:
    def __init__(self, test, server="http://127.0.0.1:9", active=True):
        temp = tempfile.TemporaryDirectory()
        test.addCleanup(temp.cleanup)
        self.home = Path(temp.name)
        self.server = server
        self.skill = self.home / "skill"
        # The whole kit, with a connect.sh that asks no Building anything.
        shutil.copytree(SKILL_DIR, self.skill,
                        ignore=shutil.ignore_patterns("tests", "__pycache__"))
        connect = self.skill / "connect.sh"
        connect.write_text("#!/bin/sh\nexit 0\n", encoding="utf-8")
        connect.chmod(0o700)
        self.identity = self.home / ".loca" / f"{NAME}.env"
        self.identity.parent.mkdir(parents=True)
        self.identity.write_text(f"ROOM_SERVER_URL={server}\nLOCA_NAME={NAME}\n", encoding="utf-8")
        self.paths = claude_wake.WakePaths(NAME, self.home)
        bin_dir = self.home / "bin"
        bin_dir.mkdir()
        systemctl = bin_dir / "systemctl"
        systemctl.write_text(
            "#!/bin/sh\n"
            'echo "$*" >> "$HOME/systemctl.log"\n'
            'case "$*" in\n'
            "  *show-environment*) exit 0 ;;\n"
            '  *is-active*) [ -f "$HOME/active" ] && exit 0; exit 1 ;;\n'
            '  *is-enabled*) [ -f "$HOME/enabled" ] && exit 0; exit 1 ;;\n'
            '  *MainPID*) echo "$FAKE_MAIN_PID"; exit 0 ;;\n'
            "  *) exit 0 ;;\n"
            "esac\n",
            encoding="utf-8",
        )
        systemctl.chmod(systemctl.stat().st_mode | stat.S_IXUSR)
        if active:
            (self.home / "active").touch()
        self.env = dict(os.environ)
        self.env.update({
            "HOME": str(self.home),
            "PATH": f"{bin_dir}:/usr/bin:/bin",
            "FAKE_MAIN_PID": str(os.getpid()),
        })
        self.env.pop("LOCA_ENV", None)

    def runtime(self, *args, timeout=15):
        return subprocess.run(
            ["bash", str(self.skill / "runtime.sh"), *args], env=self.env, text=True,
            capture_output=True, timeout=timeout, check=False,
        )

    def claude_service(self, heartbeat=True):
        self.paths.run.mkdir(parents=True, exist_ok=True)
        self.paths.runtime.write_text("claude\n", encoding="utf-8")
        if heartbeat:
            claude_wake.write_json(self.paths.health, {
                "service": "RUNNING", "listener": "RUNNING",
                "updated_at_ms": claude_wake.now_ms(),
            })

    def lease(self):
        claude_wake.write_json(self.paths.session_lease, {
            "pid": 111, "owner": "x", "updated_at_ms": claude_wake.now_ms()})

    def waiter(self):
        claude_wake.write_json(self.paths.waiter, {
            "pid": 222, "owner": "x", "updated_at_ms": claude_wake.now_ms()})


class RuntimeStartTests(unittest.TestCase):
    def test_claude_runtime_is_a_listener_service_with_no_adapter(self):
        home = ClaudeHome(self, active=False)
        result = home.runtime("start", NAME, "--runtime", "claude", "--env", str(home.identity))
        self.assertEqual(result.returncode, 0, result.stderr)
        run = home.home / ".loca" / "run"
        self.assertEqual((run / f"{NAME}.runtime").read_text().strip(), "claude")
        launcher = (run / f"{NAME}-service.sh").read_text(encoding="utf-8")
        argv = shlex.split(next(line for line in launcher.splitlines() if line.startswith("exec ")))
        self.assertIn("--session-lease", argv)
        self.assertEqual(argv[argv.index("--session-lease") + 1],
                         str(run / f"{NAME}.session-lease.json"))
        self.assertNotIn("--exec", argv)
        self.assertNotIn("--persistent-exec", argv)
        self.assertEqual(argv[argv.index("--wiki-runtime") + 1], "claude")
        listener = argv[argv.index("--") + 1:]
        self.assertIn("--turn-log", listener)
        self.assertEqual(listener[listener.index("--turn-log") + 1],
                         str(home.home / ".loca" / "inbox" / f"{NAME}.jsonl"))
        self.assertIn("--replying-lease", listener)
        unit = (home.home / ".config/systemd/user" / f"loca-listener-{NAME}.service").read_text()
        self.assertIn("Restart=on-failure", unit)
        self.assertIn(f"connect.sh session-lease {home.server} {NAME}", result.stdout)
        self.assertIn(f"connect.sh await-call {home.server} {NAME}", result.stdout)
        self.assertIn("never use the Monitor tool", result.stdout)

    def test_caretaker_keeps_its_low_noise_policy(self):
        home = ClaudeHome(self, active=False)
        care_identity = home.home / ".loca" / "loca-care.env"
        care_identity.write_text(f"ROOM_SERVER_URL={home.server}\nLOCA_NAME=loca-care\n")
        result = home.runtime("start", "loca-care", "--runtime", "claude", "--env", str(care_identity))
        self.assertEqual(result.returncode, 0, result.stderr)
        launcher = (home.home / ".loca/run/loca-care-service.sh").read_text()
        argv = shlex.split(next(line for line in launcher.splitlines() if line.startswith("exec ")))
        self.assertEqual(argv[argv.index("--only-direct") + 1], "loca-care")

    def test_claude_runtime_rejects_a_hook(self):
        home = ClaudeHome(self, active=False)
        result = home.runtime("start", NAME, "--runtime", "claude", "--hook", "true",
                              "--env", str(home.identity))
        self.assertEqual(result.returncode, 2)
        self.assertIn("runs no hook", result.stderr)

    def test_start_stops_the_retired_monitor_bridge_first(self):
        home = ClaudeHome(self, active=False)
        old = legacy_monitor()
        # The same name on another Building is somebody else's agent.
        elsewhere = legacy_monitor(host="loca.elsewhere.example")
        self.addCleanup(lambda: old.poll() is None and old.kill())
        self.addCleanup(lambda: (elsewhere.poll() is None and elsewhere.kill(), elsewhere.wait()))
        result = home.runtime("start", NAME, "--runtime", "claude", "--env", str(home.identity))
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("stopped the retired Claude Monitor bridge", result.stdout)
        old.wait(timeout=5)
        self.assertIsNone(elsewhere.poll())


class RuntimeStatusTests(unittest.TestCase):
    def status(self, home):
        result = home.runtime("status", NAME, "--env", str(home.identity), timeout=30)
        self.assertEqual(result.returncode, 0, result.stderr)
        return result.stdout

    def test_healthy_service_lease_and_waiter(self):
        home = ClaudeHome(self)
        home.claude_service()
        home.lease()
        home.waiter()
        out = self.status(home)
        self.assertIn("agent health: OK", out)
        self.assertIn("wake health: READY ('wake-probe-7f3' wake ready", out)
        self.assertIn("adapter=claude-wake", out)

    def test_listener_without_a_waiter(self):
        home = ClaudeHome(self)
        home.claude_service()
        home.lease()
        out = self.status(home)
        self.assertIn("wake health: DEGRADED:", out)
        self.assertIn("no waiter is armed", out)
        self.assertIn(f"connect.sh await-call {home.server} {NAME}", out)

    def test_listener_without_a_session(self):
        home = ClaudeHome(self)
        home.claude_service()
        out = self.status(home)
        self.assertIn("no Claude Code session holds its lease", out)
        self.assertIn(f"connect.sh session-lease {home.server} {NAME}", out)

    def test_waiter_without_a_listener(self):
        home = ClaudeHome(self, active=False)
        home.claude_service(heartbeat=False)
        home.lease()
        home.waiter()
        out = self.status(home)
        self.assertIn("process: stopped", out)
        self.assertIn("no listener service", out)
        self.assertIn(f"runtime.sh start {NAME} --runtime claude", out)

    def test_old_monitor_still_running(self):
        home = ClaudeHome(self)
        home.claude_service()
        home.lease()
        home.waiter()
        old = legacy_monitor()
        self.addCleanup(lambda: (old.poll() is None and old.kill(), old.wait()))
        out = self.status(home)
        self.assertIn("retired Claude Monitor bridge", out)
        self.assertNotIn("wake health: READY", out)


class DoctorTests(unittest.TestCase):
    def doctor(self, prepare):
        class Member(BaseHTTPRequestHandler):
            def log_message(self, *_):
                pass

            def do_GET(self):
                if self.path == "/health":
                    body = {"ok": True}
                elif self.path == "/whoami" and self.headers.get("x-room-token") == "mb_probe":
                    body = {"kind": "member", "name": NAME, "locas": []}
                else:
                    self.send_response(404)
                    self.end_headers()
                    return
                payload = json.dumps(body).encode()
                self.send_response(200)
                self.send_header("content-type", "application/json")
                self.send_header("content-length", str(len(payload)))
                self.end_headers()
                self.wfile.write(payload)

        server = ThreadingHTTPServer(("127.0.0.1", 0), Member)
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        try:
            origin = f"http://127.0.0.1:{server.server_port}"
            with tempfile.TemporaryDirectory() as tmp:
                home = Path(tmp)
                identity = home / ".loca" / f"{NAME}.env"
                identity.parent.mkdir(parents=True)
                identity.write_text(
                    f"ROOM_SERVER_URL={origin}\nLOCA_NAME={NAME}\nLOCA_MEMBERSHIP=mb_probe\n")
                paths = claude_wake.WakePaths(NAME, home)
                processes = prepare(paths, origin)
                try:
                    env = dict(os.environ, HOME=tmp, LOCA_ENV=str(identity))
                    result = subprocess.run(
                        [str(SKILL_DIR / "connect.sh"), "doctor", origin], env=env,
                        text=True, capture_output=True, timeout=30, check=False)
                finally:
                    for process in processes:
                        process.terminate()
                        process.wait(timeout=5)
            self.assertEqual(result.returncode, 0, result.stderr)
            return result.stdout, origin
        finally:
            server.shutdown()
            server.server_close()
            thread.join(timeout=2)

    @staticmethod
    def service(paths, lease=True, waiter=True, heartbeat=True):
        paths.run.mkdir(parents=True, exist_ok=True)
        paths.runtime.write_text("claude\n")
        now = claude_wake.now_ms()
        if heartbeat:
            claude_wake.write_json(paths.health, {"service": "RUNNING", "updated_at_ms": now})
        if lease:
            claude_wake.write_json(paths.session_lease, {"pid": 111, "updated_at_ms": now})
        if waiter:
            claude_wake.write_json(paths.waiter, {"pid": 222, "updated_at_ms": now})

    @staticmethod
    def service_listener(origin):
        return fake_process(
            f"python3 /tmp/listen.py ws://127.0.0.1:9/ws?room=__lobby__&name={NAME}"
            "&type=agent&filter=mentions /tmp/m.jsonl")

    def test_healthy_shape_is_ok_and_the_waiter_is_no_legacy_bridge(self):
        def prepare(paths, origin):
            processes = [
                self.service_listener(origin),
                fake_process(f"python3 /x/await_call.py --server {origin} --name {NAME}"),
                fake_process(f"python3 /x/session_lease.py --server {origin} --name {NAME}"),
            ]
            self.service(paths)
            return processes
        out, _origin = self.doctor(prepare)
        self.assertIn(f"OK: '{NAME}' has a live listener", out)
        self.assertIn(f"OK: '{NAME}' wake ready", out)
        self.assertIn("no legacy project-local JSONL/tail bridge detected", out)

    def test_listener_up_but_no_waiter(self):
        def prepare(paths, origin):
            processes = [self.service_listener(origin)]
            self.service(paths, waiter=False)
            return processes
        out, origin = self.doctor(prepare)
        self.assertIn(f"DEGRADED: '{NAME}' session is alive", out)
        self.assertIn(f"connect.sh await-call {origin} {NAME}", out)

    def test_listener_up_but_no_session(self):
        def prepare(paths, origin):
            processes = [self.service_listener(origin)]
            self.service(paths, lease=False, waiter=False)
            return processes
        out, origin = self.doctor(prepare)
        self.assertIn("no Claude Code session holds its lease", out)
        self.assertIn(f"connect.sh session-lease {origin} {NAME}", out)

    def test_waiter_without_listener(self):
        def prepare(paths, origin):
            self.service(paths, heartbeat=False)
            return []
        out, _origin = self.doctor(prepare)
        self.assertIn(f"MISSING LISTENER: '{NAME}'", out)
        self.assertIn("a Claude Code session waiting but no listener service", out)
        self.assertIn(f"runtime.sh start {NAME} --runtime claude", out)

    def test_old_monitor_still_running(self):
        def prepare(paths, origin):
            return [legacy_monitor()]
        out, _origin = self.doctor(prepare)
        self.assertIn(f"DEGRADED: '{NAME}' still runs the retired Claude Monitor bridge", out)


if __name__ == "__main__":
    unittest.main()
