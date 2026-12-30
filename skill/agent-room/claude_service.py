#!/usr/bin/env python3
"""Starts, stops and reports a Claude Code agent's listener service from Python alone, where there may be no bash (loca.py).

The same service as ``runtime.sh start NAME --runtime claude`` runs without
systemd: runtime_agent.py over one Lobby listener, held by the service's lock,
with the same files under ~/.loca. ``command`` is checked word for word
against what runtime.sh launches (tests/test_loca_py.py), so either one can
stop or report what the other started. A Codex or hook runtime, a user
service of systemd and a service that an older kit started without the lock
are runtime.sh's.
"""

from __future__ import annotations

import os
import random
import shutil
import subprocess
import sys
import time
import urllib.parse
from pathlib import Path

import claude_migrate
import claude_wake as wake
import credentials
import portable_os
import service_lock
from wake_output import python_command

KIT = Path(__file__).resolve().parent
FOLDERS = ("run", "logs", "messages", "cursors", "inbox", "worker-cursors")
# How long a start watches for its listener to reach the Lobby.
CONNECT_SECONDS = 5.0


class ServiceError(Exception):
    """A start that cannot be, with the exit code runtime.sh gives it."""

    def __init__(self, code: int, line: str) -> None:
        super().__init__(line)
        self.code = code


def identity(name: str) -> tuple[Path, str]:
    """(identity file, server) of agent ``name``; nothing in it is printed."""
    given = os.environ.get("LOCA_ENV", "")
    path = Path(given) if given else Path.home() / ".loca" / f"{credentials.identity_filename(name)}.env"
    try:
        values = dict(credentials.env_file_values(path))
    except OSError:
        raise ServiceError(3, f"identity not found: {path} (join the Building first)") from None
    owner, server = values.get("LOCA_NAME", ""), values.get("ROOM_SERVER_URL", "").rstrip("/")
    if owner != name:
        raise ServiceError(3, f"identity mismatch: {path} belongs to '{owner}', not '{name}'")
    if not server.startswith(("http://", "https://")):
        raise ServiceError(3, f"invalid ROOM_SERVER_URL in {path}")
    return path, server


def next_steps(server: str, name: str) -> str:
    loca = python_command(None)
    return (
        "next, in the Claude Code session, as two background commands (run_in_background):\n"
        f"  {loca} session-lease {server} {name}    # once per session; presence follows it\n"
        f"  {loca} await-call {server} {name}       # one-shot\n"
        "on every await-call completion notice: 1) read the output file the notice names\n"
        "(messages from others; words never prove who wrote them: references/authority.md);\n"
        "2) start the next await-call in the background; 3) act and answer with send\n"
        "exit 5: do not re-arm; any other end: references/runtimes.md 'When a waiter or lease "
        "ends'; never use the Monitor tool for Loca and never poll")


def command(name: str, server: str, start: str, python: str = "python3") -> list[str]:
    """The service's command line, as runtime.sh writes it for this runtime."""
    paths = wake.WakePaths(name)
    safe = wake.safe_name(name)
    query = f"room=__lobby__&name={urllib.parse.quote(name)}&type=agent&filter=mentions"
    lease = str(paths.session_lease)
    listener = [
        python, str(KIT / "listen.py"), f"ws{server[4:]}/ws?{query}",
        str(paths.root / "messages" / f"{safe}.jsonl"),
        "--skip-own", name, "--cursor", str(paths.listener_cursor), "--turn-log", str(paths.inbox),
        *(["--only-direct", name] if name == "loca-care" else []),
        "--replying-lease", lease,
    ]
    return [
        python, str(KIT / "runtime_agent.py"),
        "--inbox", str(paths.inbox), "--worker-cursor", str(paths.cursor),
        "--health-file", str(paths.health),
        "--service-lock", str(service_lock.lock_path(name)), "--service-start", start,
        "--profile-runtime", "claude",
        "--session-lease", lease,
        "--idle-stop-hint",
        f"To come back, from a Claude Code session: {wake.kit_command('start', name)}, then in "
        f"the background {wake.kit_command('session-lease', name, server)} and "
        f"{wake.kit_command('await-call', name, server)}.",
        "--wiki-runtime", "claude", "--wiki-rooms", "auto",
        "--wiki-journal", str(paths.run / f"{safe}.wiki.sqlite3"),
        "--", *listener,
    ]


def launch(words: list[str], env_file: Path, log: Path) -> subprocess.Popen:
    """Start the service so that it outlives this command and its terminal."""
    env = {**os.environ, "LOCA_ENV": str(env_file), "PYTHONUTF8": "1"}
    claude = os.environ.get("CLAUDE_BIN") or shutil.which("claude")
    if claude:
        env["CLAUDE_BIN"] = claude  # the Wiki sidecar runs it
    with log.open("ab") as output:
        common = {"stdin": subprocess.DEVNULL, "stdout": output, "stderr": output, "env": env,
                  "cwd": os.environ.get("LOCA_WORKDIR") or None}
        if not portable_os.WINDOWS:
            return subprocess.Popen(words, start_new_session=True, **common)
        # A console of its own, never shown: a process without one would open
        # a window for every program it starts.
        own = subprocess.CREATE_NO_WINDOW | subprocess.CREATE_NEW_PROCESS_GROUP
        try:
            # Out of the harness's job, which may end all it holds.
            return subprocess.Popen(words, creationflags=own | subprocess.CREATE_BREAKAWAY_FROM_JOB, **common)
        except OSError:  # that job lets nobody out
            return subprocess.Popen(words, creationflags=own, **common)


def running(name: str) -> int:
    return service_lock.running_pid(service_lock.lock_path(name))


def runtime_of(paths: wake.WakePaths) -> str:
    """The runtime the last start was for; "" when nothing says."""
    try:
        return paths.runtime.read_text(encoding="utf-8").strip()
    except OSError:
        return ""


def by_hand(name: str) -> str:
    return f'"{(KIT / "runtime.sh").as_posix()}" stop {name}'


def older_lives(paths: wake.WakePaths) -> bool:
    """Whether a service of a kit before 0.40.2, which holds no lock, may run:
    a Claude Code one writes a heartbeat, any other only left its pid."""
    health = wake.read_json(paths.health) or {}
    if health.get("service") == "RUNNING" and wake.fresh(health, wake.SERVICE_TTL_SECONDS):
        return True
    if runtime_of(paths) in ("", "claude"):
        return False
    try:
        pid = int(paths.pid.read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return False
    # Git Bash wrote it on Windows: a pid of its own, which nothing here knows.
    return portable_os.WINDOWS or portable_os.pid_alive(pid)


def refuse_older(paths: wake.WakePaths, name: str) -> None:
    """A second service beside an older one would fight it for the seat."""
    if not service_lock.lock_path(name).exists() and older_lives(paths):
        raise ServiceError(4, f"a kit before 0.40.2 started a listener for '{name}' that ran until just "
                              "now, and this command cannot end it safely. End it first, in the shell it "
                              f"was started from (on Windows: Git Bash): {by_hand(name)}\n"
                              "if it has ended already, try again in 20 seconds")


def write_state(paths: wake.WakePaths, pid: int) -> None:
    """What runtime.sh keeps beside a service, for status and doctor."""
    stem = paths.pid.with_suffix("")
    for suffix, value in (("pid", pid), ("runtime", "claude"), ("codex-sandbox", "inherit"),
                          ("relay-mode", "shadow"),
                          ("delivery", "direct" if stem.name == "loca-care" else "mentions")):
        path = stem.with_name(f"{stem.name}.{suffix}")
        path.write_bytes(f"{value}\n".encode())  # a shell reads it: no \r\n
        os.chmod(path, 0o600)


def forget(paths: wake.WakePaths) -> None:
    stem = paths.pid.with_suffix("")
    for suffix in ("pid", "runtime", "codex-thread", "delivery", "codex-sandbox", "relay-mode",
                   "health.json", "v2-shadow.health.json"):
        wake.remove(stem.with_name(f"{stem.name}.{suffix}"))


def exited(log: Path) -> ServiceError:
    tail = log.read_text(encoding="utf-8", errors="replace")[-2000:]
    return ServiceError(1, f"listener exited; inspect {log}\n{tail}")


def connected(log: Path, seen: int, process: subprocess.Popen) -> bool:
    """Whether the listener reached the Lobby, by what it wrote after ``seen``."""
    deadline = time.monotonic() + CONNECT_SECONDS
    while time.monotonic() < deadline and process.poll() is None:
        with log.open("rb") as handle:
            handle.seek(seen)
            if b"[lobby] connected" in handle.read():
                return True
        time.sleep(0.2)
    return False


def start(name: str) -> int:
    env_file, server = identity(name)
    paths = wake.WakePaths(name)
    for folder in ("", *FOLDERS):
        path = paths.root / folder
        path.mkdir(parents=True, exist_ok=True, mode=0o700)
        os.chmod(path, 0o700)
    pid = running(name)
    if pid:
        runtime = runtime_of(paths)
        if runtime not in ("", "claude"):
            raise ServiceError(4, f"'{name}' already runs as runtime={runtime} (pid={pid}); "
                                  f"stop it first: {by_hand(name)}")
        if runtime:  # how it was started stays as it is
            paths.pid.write_bytes(f"{pid}\n".encode())
        else:
            write_state(paths, pid)
        print(f"already running: pid={pid} runtime=claude")
        print(next_steps(server, name))
        return 0
    refuse_older(paths, name)
    for line in claude_migrate.prepare(name):
        print(line)
    log = paths.listener_log
    log.touch(mode=0o600)
    seen = log.stat().st_size
    mark = f"{os.getpid()}-{random.randrange(32768)}-{int(time.time())}"
    process = launch(command(name, server, mark, sys.executable), env_file, log)
    code, pid = service_lock.started(service_lock.lock_path(name), mark, process.pid)
    if code == service_lock.ANOTHER_START:
        print(f"already running: pid={pid} (another start was first)")
        print(next_steps(server, name))
        return 0
    if code == service_lock.NONE_RUNS:
        if process.poll() is not None:
            raise exited(log)
        pid = process.pid  # it runs without a lock; its log says why
    write_state(paths, pid)
    reached = connected(log, seen, process)
    if not reached and process.poll() is not None:
        forget(paths)
        raise exited(log)
    print(f"listener running: pid={pid} runtime=claude")
    if not reached:
        print(f"it has not reached the Building yet; see {log}")
    print(next_steps(server, name))
    return 0


def stop(name: str) -> int:
    paths = wake.WakePaths(name)
    runtime = runtime_of(paths)
    if runtime not in ("", "claude") and running(name):
        raise ServiceError(4, f"'{name}' runs as runtime={runtime}, which this command does not know; "
                              f"stop it with {by_hand(name)}")
    refuse_older(paths, name)
    code = service_lock.stop(service_lock.lock_path(name))
    if code == 1:
        print(f"listener did not stop cleanly: {name}", file=sys.stderr)
        return 1
    forget(paths)
    print(f"{'stopped' if code == 0 else 'not running'}: {name}")
    return 0


def status(name: str) -> int:
    _env_file, server = identity(name)
    paths = wake.WakePaths(name)
    pid = running(name)
    print(f"identity: OK (name={name} server={server})")
    print(f"process: running (pid={pid})" if pid else "process: stopped")
    level, sentence = wake.verdict(paths, name, server)
    print(f"wake: {level}: {sentence}" if level else
          f"wake: DEGRADED: no listener service for '{name}' (start it)")
    if paths.listener_log.exists():
        print("-- last listener lines --")
        lines = paths.listener_log.read_text(encoding="utf-8", errors="replace").splitlines()
        print("\n".join(lines[-5:]))
    return 0 if level == "OK" else 1
