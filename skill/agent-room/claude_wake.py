"""Shared state for the Claude Code wake path: files, leases and locks.

Claude Code has no persistent wake tool, so its runtime is split in three:

- the listener service (``runtime.sh start NAME --runtime claude``) keeps
  presence and writes the durable inbox; it runs no model;
- the session lease holder (``connect.sh session-lease``) is one background
  command that lives exactly as long as the Claude Code session and keeps a
  lease file fresh; presence follows it, never a timer;
- the waiter (``connect.sh await-call``) is a one-shot background command:
  it prints the turns the session has not been given yet and exits, which is
  what makes the harness wake the same session.

Everything here is a small file under ``~/.loca`` so the three processes, the
supervisor, ``runtime.sh status`` and ``doctor`` read one truth. Standard
library only: it must run wherever Claude Code runs (Linux, macOS, Windows).
"""

from __future__ import annotations

import hashlib
import json
import os
import re
import sys
import time
from pathlib import Path
from typing import Any

from portable_lock import held_elsewhere, lock_file
from portable_os import patiently, pid_alive, replace_file

# The People view's profile id for Claude Code, whatever bridge runs it.
# Kept as it was so an older server or web shows a newer kit correctly.
PROFILE_RUNTIME = "claude-monitor"
# A lease is renewed every HEALTH_INTERVAL seconds; it counts as fresh for
# LEASE_TTL so one slow write is not mistaken for a closed session.
HEALTH_INTERVAL_SECONDS = 5.0
LEASE_TTL_SECONDS = 30.0
# A waiter refreshes its marker this often while it blocks.
WAITER_REFRESH_SECONDS = 2.0
WAITER_TTL_SECONDS = 10.0
# The supervisor writes its heartbeat every HEALTH_INTERVAL seconds.
SERVICE_TTL_SECONDS = 20.0
# Presence follows the session: with no fresh session lease for this long the
# session is gone and the listener stops itself. A lease left stale (a crash,
# a suspended laptop) keeps the long window: the session may come back.
IDLE_STOP_SECONDS = 900.0
# A lease its holder removed on the way out (the session ended, or Claude Code
# stopped the command) means nobody is coming back to it; the listener stops
# this soon after, so the agent does not look present with nobody home.
ENDED_STOP_SECONDS = 120.0
# An input pipe that closes sooner than this after start meant "no input".
STDIN_GRACE_SECONDS = 2.0


def safe_name(name: str) -> str:
    """The file stem runtime.sh uses (``tr -c 'A-Za-z0-9_-' '_'``)."""
    return re.sub(r"[^A-Za-z0-9_-]", "_", name)


class WakePaths:
    """Every file one identity's Claude Code wake path reads or writes."""

    def __init__(self, name: str, home: Path | None = None) -> None:
        root = (home or Path.home()) / ".loca"
        safe = safe_name(name)
        self.root = root
        self.run = root / "run"
        self.pid = self.run / f"{safe}.pid"
        self.runtime = self.run / f"{safe}.runtime"
        self.health = self.run / f"{safe}.health.json"
        self.session_lease = self.run / f"{safe}.session-lease.json"
        self.session_lock = self.run / f"{safe}.session-lease.lock"
        self.waiter = self.run / f"{safe}.waiter.json"
        self.inbox = root / "inbox" / f"{safe}.jsonl"
        # The listener's own delivery cursor (runtime.sh --cursor).
        self.listener_cursor = root / "cursors" / f"{safe}.json"
        self.cursor = root / "worker-cursors" / f"{safe}.json"
        # The same lock file runtime_consumer.py takes: a hook consumer and a
        # waiter can never own one identity's inbox at once.
        self.waiter_lock = self.cursor.with_name(self.cursor.name + ".lock")
        self.printed = self.cursor.with_name(self.cursor.name + ".printed")
        # Building notices already given to the current session.
        self.notices = self.cursor.with_name(self.cursor.name + ".notices")
        # The Goal each loca's Lead was told in the current session.
        self.goals = self.cursor.with_name(self.cursor.name + ".goals")
        self.listener_log = root / "logs" / f"{safe}.listener.log"


def kit_command(verb: str, name: str, server: str = "") -> str:
    """How a printed sentence names one of the kit's commands: loca.py's where
    loca.py started this process (LOCA_PY: there may be no bash), else the
    shell script's."""
    if os.environ.get("LOCA_PY"):
        return " ".join(filter(None, ("loca.py", verb, server, name)))
    if verb in ("start", "stop"):
        return f"runtime.sh {verb} {name}" + (" --runtime claude" if verb == "start" else "")
    return " ".join(filter(None, ("connect.sh", verb, server, name)))


def now_ms() -> int:
    return int(time.time() * 1000)


def owner_key(environ: dict[str, str] | None = None) -> str:
    """Name the Claude Code session this process belongs to.

    Claude Code exports its session id and its own pid to every command it
    runs. Both are folded in: a resumed or restarted session has a new pid,
    and turns printed to the dead one are then given again rather than
    lost. Only a digest is kept on disk. An unknown harness yields "", which
    treats every start as the same session.
    """
    env = os.environ if environ is None else environ
    session = env.get("CLAUDE_CODE_SESSION_ID", "")
    pid = env.get("CLAUDE_PID", "")
    if not session and not pid:
        return ""
    return hashlib.sha256(f"{session}|{pid}".encode()).hexdigest()[:16]


def read_json(path: Path) -> dict[str, Any] | None:
    try:
        value = json.loads(patiently(lambda: path.read_text(encoding="utf-8")))
    except (OSError, ValueError):
        return None
    return value if isinstance(value, dict) else None


def write_json(path: Path, value: dict[str, Any]) -> None:
    """Atomically replace a private JSON file (0600, parent 0700)."""
    path.parent.mkdir(parents=True, exist_ok=True, mode=0o700)
    temp = path.with_name(f".{path.name}.{os.getpid()}.tmp")
    fd = os.open(temp, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600)
    try:
        with os.fdopen(fd, "w", encoding="utf-8") as handle:
            json.dump(value, handle, sort_keys=True)
            handle.write("\n")
            handle.flush()
            os.fsync(handle.fileno())
        replace_file(temp, path)
    finally:
        try:
            temp.unlink()
        except FileNotFoundError:
            pass


class SignOfLife:
    """The file a session's lease or waiter rewrites to say that it lives.

    A write that fails does not end the process: a full or slow disk, or on
    Windows a program that keeps the file open, is no reason to end the
    session's presence or its wait. It is said once on stderr, and the next
    renewal tries again.
    """

    def __init__(self, path: Path, command: str, what: str) -> None:
        self.path, self.command, self.what, self.said = path, command, what, ""

    def renew(self, owner: str) -> None:
        try:
            write_json(self.path, {
                "pid": os.getpid(), "owner": owner,
                "claude_pid": session_pid(), "updated_at_ms": now_ms(),
            })
            self.said = ""
        except OSError as error:
            if str(error) != self.said:
                print(f"{self.command}: could not renew the {self.what} file: {error}",
                      file=sys.stderr, flush=True)
            self.said = str(error)


def remove(path: Path) -> None:
    try:
        patiently(path.unlink)
    except FileNotFoundError:
        pass


def fresh(record: dict[str, Any] | None, ttl: float, now: int | None = None) -> bool:
    """A record written within ``ttl`` seconds (a future stamp is not fresh)."""
    if not record:
        return False
    try:
        updated = int(record.get("updated_at_ms") or 0)
    except (TypeError, ValueError):
        return False
    current = now_ms() if now is None else now
    return 0 <= current - updated <= ttl * 1000


def session_lease_fresh(paths: WakePaths, now: int | None = None) -> bool:
    return fresh(read_json(paths.session_lease), LEASE_TTL_SECONDS, now)


def waiter_armed(paths: WakePaths, now: int | None = None) -> bool:
    return fresh(read_json(paths.waiter), WAITER_TTL_SECONDS, now)


def service_state(paths: WakePaths, now: int | None = None) -> tuple[str, str]:
    """("RUNNING"|"STOPPED"|"DOWN"|"OTHER", detail) for the listener service.

    The supervisor's heartbeat file is the platform-neutral signal: a pid
    file means little on Windows (Git Bash pids are not Windows pids) and
    under systemd, which restarts with a new pid.
    """
    try:
        runtime = paths.runtime.read_text(encoding="utf-8").strip()
    except OSError:
        runtime = ""
    if runtime and runtime != "claude":
        return "OTHER", runtime
    health = read_json(paths.health)
    if health and health.get("service") == "STOPPED":
        return "STOPPED", str(health.get("stop_reason") or "stopped")
    if not runtime or not fresh(health, SERVICE_TTL_SECONDS, now):
        return "DOWN", ""
    if health.get("service") != "RUNNING":
        return "DOWN", ""
    return "RUNNING", str(health.get("listener") or "")


class LockHeld(RuntimeError):
    """Another process owns the lock; ``holder`` is what it wrote in it."""

    def __init__(self, holder: dict[str, str]) -> None:
        super().__init__("lock held")
        self.holder = holder


def read_lock_holder(path: Path) -> dict[str, str]:
    """``{"pid", "role", "owner", "claude_pid"}`` as the holder wrote them.

    The dict may be partial. A runtime_consumer.py writes only its pid, so a
    holder without a role is never one of ours and is never taken over.
    """
    try:
        with path.open("rb") as handle:
            # Byte zero is the one Windows locks (and cannot be read by
            # another process); the holder's lines start after it.
            handle.seek(1)
            lines = handle.read(512).decode("utf-8", "replace").splitlines()
    except OSError:
        return {}
    keys = ("pid", "role", "owner", "claude_pid")
    return {key: value.strip() for key, value in zip(keys, lines)}


def session_pid(environ: dict[str, str] | None = None) -> int:
    """The Claude Code process this command belongs to (CLAUDE_PID), or 0."""
    env = os.environ if environ is None else environ
    try:
        return max(0, int(env.get("CLAUDE_PID") or 0))
    except ValueError:
        return 0


def acquire_lock(path: Path, role: str, owner: str):
    """Take a non-blocking exclusive lock for this process's lifetime.

    Returns the open handle (closing it releases the lock) or raises
    LockHeld with what the current holder wrote. The holder's lines name
    its own pid, its role, its session and that session's Claude Code pid,
    so another session can tell a live holder from one left behind.
    """
    path.parent.mkdir(parents=True, exist_ok=True, mode=0o700)
    fd = os.open(path, os.O_RDWR | os.O_CREAT, 0o600)
    # Binary: Windows text mode would write \r\n and break the parse.
    handle = os.fdopen(fd, "r+b")
    try:
        lock_file(handle.fileno(), blocking=False)
    except OSError as error:
        handle.close()
        if held_elsewhere(error):
            raise LockHeld(read_lock_holder(path)) from None
        raise
    # Byte zero stays a newline: Windows locks it, so another process reads
    # the holder's lines from byte one on every platform.
    handle.seek(0)
    handle.truncate()
    handle.write(f"\n{os.getpid()}\n{role}\n{owner}\n{session_pid()}\n".encode())
    handle.flush()
    os.fsync(handle.fileno())
    return handle


def holder_abandoned(holder: dict[str, str], heartbeat: dict[str, Any] | None,
                     ttl: float, now: int | None = None) -> bool:
    """Whether a lock holder from another session may be replaced.

    Only when its session is gone: the Claude Code process it recorded has
    exited, or, for a holder that recorded none (another harness), its own
    heartbeat has not been renewed for ``ttl`` seconds. A holder whose
    session is alive is never replaced: two live sessions on one name are
    refused, not left to take turns killing each other.
    """
    try:
        claude = int(holder.get("claude_pid") or 0)
    except ValueError:
        claude = 0
    if claude > 0 and claude == session_pid():
        # The same Claude Code process under a new session id (a /clear or
        # a new conversation): the same harness, so the new session wins.
        return True
    if claude > 0:
        return not pid_alive(claude)
    return not fresh(heartbeat, ttl, now)


def take_over(path: Path, role: str, owner: str, holder: dict[str, str],
              timeout: float = 5.0):
    """Stop a holder whose session is gone and take its lock.

    The caller has decided with ``holder_abandoned``. Safe against pid
    reuse: the pid is read while the holder still holds the lock, so it
    names that live process. Only a holder of the same role is stopped.
    """
    if holder.get("role") != role:
        raise LockHeld(holder)
    try:
        pid = int(holder.get("pid") or 0)
    except ValueError:
        raise LockHeld(holder) from None
    if pid <= 0 or pid == os.getpid():
        raise LockHeld(holder)
    import signal

    try:
        os.kill(pid, signal.SIGTERM)
    except (ProcessLookupError, PermissionError, OSError):
        pass
    deadline = time.monotonic() + timeout
    while True:
        try:
            return acquire_lock(path, role, owner)
        except LockHeld as again:
            if time.monotonic() >= deadline:
                raise again
            time.sleep(0.1)


def live_lease_of_other(lease: dict[str, Any] | None, owner: str,
                        now: int | None = None) -> str:
    """Who holds the lease when it is another session that is alive, or "".

    Alive means the lease is fresh (renewed within LEASE_TTL): a lease left
    by a killed holder, a reboot or a crash goes stale, whatever became of
    the pid it names (pids are reused, and one we may not signal still
    "exists"). A fresh lease whose recorded Claude Code process is gone, or
    is our own process under a new session id, is not another session.
    """
    if not lease or lease.get("owner", "") == owner:
        return ""
    if not fresh(lease, LEASE_TTL_SECONDS, now):
        return ""
    try:
        claude = int(lease.get("claude_pid") or 0)
    except (TypeError, ValueError):
        claude = 0
    if claude > 0 and (claude == session_pid() or not pid_alive(claude)):
        return ""
    return str(claude or lease.get("pid") or "?")


def lock_holder(path: Path, clear: bool = False) -> dict[str, str] | None:
    """What the current holder of a lock wrote, or None when nobody holds it.

    Probes without writing: the lock is taken and released at once, and the
    file is left as it was. With ``clear``, what a holder that ended had
    written is removed: whoever looks while this probe holds the lock would
    read it as the present holder's. A file this user may not open (left by a
    start under sudo) says nothing, as if it were not there.
    """
    try:
        fd = patiently(lambda: os.open(path, os.O_RDWR))
    except (FileNotFoundError, PermissionError):
        return None
    try:
        lock_file(fd, blocking=False)
        if clear:
            os.ftruncate(fd, 1)  # byte zero is the one that is locked
    except OSError as error:
        return read_lock_holder(path) if held_elsewhere(error) else None
    finally:
        os.close(fd)
    return None


def other_live_session(paths: WakePaths, owner: str) -> tuple[str, str]:
    """(owner, label) of another Claude Code session that is alive, or ("", "").

    A held session lock always means a live lease holder, whatever its lease
    file says: a holder stalled for longer than the lease TTL (a slow disk, a
    stopped process) still counts, and a reused pid cannot fake one. It is
    another session when its owner is not ours and the Claude Code process it
    recorded is alive and is not our own (the same process under a new
    session id is the same harness). Only when nobody holds the lock does
    the lease file's freshness decide.
    """
    holder = lock_holder(paths.session_lock)
    if holder is not None:
        if holder.get("owner", "") == owner:
            return "", ""
        try:
            claude = int(holder.get("claude_pid") or 0)
        except ValueError:
            claude = 0
        if claude > 0 and (claude == session_pid() or not pid_alive(claude)):
            return "", ""
        return holder.get("owner", ""), str(claude or holder.get("pid") or "?")
    lease = read_json(paths.session_lease)
    label = live_lease_of_other(lease, owner)
    return ((lease or {}).get("owner", ""), label) if label else ("", "")


ONE_SESSION = ("run one Claude Code session per agent name; do not re-arm this "
               "command in this session")


class IdleWatch:
    """Decide when the listener service should stop because the session left.

    The clock is injected so the windows are testable in milliseconds. The
    service gets the full idle window from its own start: a session that is
    still starting its lease holder is not cut off. Once this watch has seen
    a fresh lease, a lease file that is then gone was removed by its holder
    on a clean exit, and the shorter ended window applies; a lease that is
    only stale keeps the full one.
    """

    def __init__(self, lease: Path, idle_seconds: float = IDLE_STOP_SECONDS,
                 clock=time.monotonic, wall_ms=now_ms,
                 ended_seconds: float = ENDED_STOP_SECONDS) -> None:
        self.lease = lease
        self.idle_seconds = idle_seconds
        self.ended_seconds = min(ended_seconds, idle_seconds)
        self.clock = clock
        self.wall_ms = wall_ms
        self.last_fresh = clock()
        self.seen_fresh = False

    def window(self) -> float:
        """The window that applies now: ended after a clean exit, else idle."""
        if self.seen_fresh and not self.lease.exists():
            return self.ended_seconds
        return self.idle_seconds

    def reason(self) -> str:
        """Why the listener stops, in the words its log and health file keep."""
        window = self.window()
        ended = " (its session ended)" if window < self.idle_seconds else ""
        return f"no Claude Code session has held the lease for {window / 60:g} minutes{ended}"

    def expired(self) -> bool:
        if fresh(read_json(self.lease), LEASE_TTL_SECONDS, self.wall_ms()):
            self.last_fresh = self.clock()
            self.seen_fresh = True
            return False
        return self.clock() - self.last_fresh >= self.window()


class SessionWatch:
    """Notice that the Claude Code session that started us is gone.

    A background command is the harness's child and normally dies with it.
    If the harness crashed instead, three signs remain: the pid Claude Code
    exported (CLAUDE_PID) is gone, we were re-parented, or the pipe on our
    stdin closed. Any one of them ends a lease holder or a waiter, so a dead
    session cannot keep an agent looking present.
    """

    def __init__(self, environ: dict[str, str] | None = None) -> None:
        env = os.environ if environ is None else environ
        try:
            self.claude_pid = int(env.get("CLAUDE_PID") or 0)
        except ValueError:
            self.claude_pid = 0
        self.parent = os.getppid()
        self.stdin_closed = False
        self._watch_stdin()

    def _watch_stdin(self) -> None:
        import stat
        import sys
        import threading

        try:
            fd = sys.stdin.fileno()
            mode = os.fstat(fd).st_mode
        except (OSError, ValueError, AttributeError):
            return
        # Only a pipe or socket says anything when it closes; /dev/null and
        # a terminal read as end-of-file or block, and mean nothing here.
        if not (stat.S_ISFIFO(mode) or stat.S_ISSOCK(mode)):
            return

        opened = time.monotonic()

        def drain() -> None:
            # The raw descriptor, not sys.stdin.buffer: a daemon thread blocked
            # inside a buffered reader aborts the interpreter at exit.
            try:
                while os.read(fd, 4096):
                    pass
            except OSError:
                pass
            # A pipe that is empty and closed from the start is a harness
            # giving no input, not a session ending.
            if time.monotonic() - opened >= STDIN_GRACE_SECONDS:
                self.stdin_closed = True

        threading.Thread(target=drain, name="loca-stdin-watch", daemon=True).start()

    def gone(self) -> str:
        """Why the session is gone, or "" while it lives."""
        if self.claude_pid and not pid_alive(self.claude_pid):
            return f"the Claude Code process (pid {self.claude_pid}) has exited"
        if os.name != "nt":
            parent = os.getppid()
            if parent != self.parent or parent == 1:
                return "the session that started this command is gone (re-parented)"
        if self.stdin_closed:
            return "the session closed this command's input"
        return ""


def _age(record: dict[str, Any] | None, now: int) -> str:
    try:
        return f"{max(0, now - int((record or {}).get('updated_at_ms') or 0)) // 1000}s"
    except (TypeError, ValueError):
        return "?"


def verdict(paths: WakePaths, name: str, server: str, legacy_pids: list[str] | None = None,
            now: int | None = None) -> tuple[str, str]:
    """(LEVEL, sentence) for one identity's Claude Code wake path.

    The one place the rules live; ``doctor`` and ``runtime.sh status`` both
    print it. Each degraded sentence ends with the one command that fixes it.
    """
    current = now_ms() if now is None else now
    if legacy_pids is None:
        legacy_pids = legacy_monitor_pids(name, server)
    service, detail = service_state(paths, current)
    lease = read_json(paths.session_lease)
    waiter = read_json(paths.waiter)
    lease_ok = fresh(lease, LEASE_TTL_SECONDS, current)
    waiter_ok = fresh(waiter, WAITER_TTL_SECONDS, current)
    lease_again, wait_again = (kit_command(verb, name, server) for verb in ("session-lease", "await-call"))
    if legacy_pids:
        return "DEGRADED", (
            f"'{name}' still runs the retired Claude Monitor bridge "
            f"(monitor_listener.py pid={','.join(legacy_pids)}); it reconnects every "
            f"30 minutes and fights the service for the seat. Run: runtime.sh start "
            f"{name} --runtime claude (it stops the old bridge), then in the session, "
            f"in the background: {lease_again} and {wait_again}"
        )
    if service == "OTHER":
        return "", ""
    if service != "RUNNING":
        if lease_ok or waiter_ok:
            return "DEGRADED", (
                f"'{name}' has a Claude Code session waiting but no listener service "
                f"(no presence, no delivery). Run: {kit_command('start', name)}"
            )
        if service == "STOPPED":
            return "STOPPED", (
                f"'{name}' listener stopped itself: {detail}. To come back: "
                f"{kit_command('start', name)}, then in the session, in the background: "
                f"{lease_again} and {wait_again}"
            )
        return "", ""
    if not lease_ok:
        return "DEGRADED", (
            f"'{name}' listener is up but no Claude Code session holds its lease, so "
            f"nothing wakes and the listener stops itself after "
            f"{ENDED_STOP_SECONDS / 60:g} minutes (a session that ended) or "
            f"{IDLE_STOP_SECONDS / 60:g} (one that crashed). In the session, in the background: "
            f"{lease_again}"
        )
    if not waiter_ok:
        return "DEGRADED", (
            f"'{name}' session is alive (lease pid={lease.get('pid')}) but no waiter is "
            f"armed: the session is busy or did not re-arm, so a call waits in the inbox. "
            f"In the session, in the background: {wait_again}"
        )
    return "OK", (
        f"'{name}' wake ready: session lease held (pid={lease.get('pid')}, renewed "
        f"{_age(lease, current)} ago) and an await-call waiter armed (pid={waiter.get('pid')})"
    )


def _url_host(value: str) -> str:
    from urllib.parse import urlsplit

    try:
        return (urlsplit(value.strip('"\'')).hostname or "").lower()
    except ValueError:
        return ""


def legacy_monitor_pids(name: str, server: str, listing: str | None = None) -> list[str]:
    """Pids of the retired Monitor bridge (monitor_listener.py) for exactly
    this name on this server: ``--name NAME`` as two argv words and a ws(s)
    URL whose host is the server's. Another Building's agent of the same
    name is never matched. Uses portable ``ps``; where ps cannot list
    arguments (MSYS) it finds nothing rather than failing."""
    import subprocess

    if listing is None:
        try:
            listing = subprocess.run(["ps", "-eo", "pid=,args="], capture_output=True,
                                     text=True, timeout=10, check=False).stdout
        except (OSError, subprocess.SubprocessError):
            return []
    host = _url_host(server)
    pids = []
    for line in listing.splitlines():
        words = line.split()
        if len(words) < 3 or str(os.getpid()) == words[0]:
            continue
        argv = words[1:]
        bridge = any(word.endswith("monitor_listener.py") for word in argv)
        named = any(a == "--name" and b == name for a, b in zip(argv, argv[1:]))
        same = any(_url_host(word) == host for word in argv
                   if word.strip('"\'').startswith(("ws://", "wss://")))
        if bridge and named and same:
            pids.append(words[0])
    return pids


def main(argv: list[str] | None = None) -> int:
    import argparse

    parser = argparse.ArgumentParser(description="Report one identity's Claude Code wake path.")
    parser.add_argument("command", choices=("verdict", "legacy-pids"))
    parser.add_argument("name")
    parser.add_argument("server")
    parser.add_argument("--prefix", default="")
    args = parser.parse_args(argv)
    if args.command == "legacy-pids":
        print(" ".join(legacy_monitor_pids(args.name, args.server)))
        return 0
    level, sentence = verdict(WakePaths(args.name), args.name, args.server)
    if level:
        print(f"{args.prefix}{level}: {sentence}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
