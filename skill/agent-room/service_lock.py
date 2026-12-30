#!/usr/bin/env python3
"""Says which process is an agent's listener service, by the lock that service holds, and stops it.

runtime_agent.py holds the lock for as long as it runs. A held lock is a
running service on every platform, whatever became of its pid file, and no
reused pid can be taken for one. runtime.sh asks here first;
stop_listener.py asks where there is no /proc.

  service_lock.py pid     LOCK             print the running service's pid
  service_lock.py stop    LOCK             end the service and what it started
  service_lock.py started LOCK START PID   wait for a service just launched
      (as process PID, with --service-start START) and print who holds the lock

Exit 0: done; 3: no service holds the lock; 4: started: another start's
service holds it; 1: it did not end in time.
"""

from __future__ import annotations

import os
import signal
import sys
import time
from pathlib import Path

import portable_os
from claude_wake import LockHeld, acquire_lock, lock_holder

ROLE = "service"
NONE_RUNS = 3
ANOTHER_START = 4
# How long a service just launched may take until it holds its lock.
START_SECONDS = 5.0


def lock_path(name: str) -> Path:
    """Where runtime.sh puts the lock of agent ``name`` (its ``safe_name``)."""
    safe = "".join(c if c.isascii() and (c.isalnum() or c in "_-") else "_" for c in name)
    return Path.home() / ".loca" / "run" / f"{safe}.service.lock"


def hold(path: Path, start: str = "", wait: float = 3.0):
    """Take the lock for this service's lifetime, or raise LockHeld.

    It waits a little: a service being replaced needs a moment to end, and
    ``holder`` takes the lock while it looks.
    """
    deadline = time.monotonic() + wait
    while True:
        try:
            return acquire_lock(path, ROLE, start)
        except LockHeld:
            if time.monotonic() >= deadline:
                raise
            time.sleep(0.1)


def holder(path: Path) -> dict[str, str]:
    """What the service that holds ``path`` wrote in it, or ``{}`` when none
    runs. It is asked twice: a look by another process holds the lock too,
    for a moment, over the signature of a service that may have ended."""
    before: dict[str, str] | None = None
    for _ in range(20):
        found = lock_holder(path, clear=True)
        if found is None:
            return {}
        signed = found.get("role") == ROLE and found.get("pid", "").isdigit()
        if signed and found == before and portable_os.pid_alive(int(found["pid"])):
            return found
        before = found if signed else None
        time.sleep(0.05)
    return {}


def running_pid(path: Path) -> int:
    """The pid of the service that holds ``path``, or 0 when none runs."""
    return int(holder(path).get("pid", 0))


def stop(path: Path, timeout: float = 10.0) -> int:
    """End the service that holds ``path``, and wait until it let go."""
    pid = running_pid(path)
    if not pid:
        return NONE_RUNS
    if portable_os.WINDOWS:
        # It cannot be asked, so its listener is ended with it.
        portable_os.end_group(pid)
    else:
        try:
            os.kill(pid, signal.SIGTERM)  # it stops what it started itself
        except ProcessLookupError:
            return 0  # it ended by itself a moment ago
    deadline = time.monotonic() + timeout
    while running_pid(path) == pid:
        if time.monotonic() >= deadline:
            return 1
        time.sleep(0.1)
    return 0


def started(path: Path, start: str, pid: int) -> tuple[int, int]:
    """(exit code, the holder's pid) once a service holds ``path``.

    0 when it is the one launched as ``start``, 4 when another start was
    first; that one's launch then ends by itself. 3 when nobody took the lock
    in time, or the launched process ended.
    """
    deadline = time.monotonic() + START_SECONDS
    while True:
        found = holder(path)
        if found:
            return (0 if found.get("owner") == start else ANOTHER_START), int(found["pid"])
        # Git Bash's pids are not Windows pids, so there only time tells.
        ended = not portable_os.WINDOWS and not portable_os.pid_alive(pid)
        if ended or time.monotonic() >= deadline:
            return NONE_RUNS, 0
        time.sleep(0.1)


def main(argv: list[str]) -> int:
    verb, rest = (argv[1], argv[2:]) if len(argv) > 1 else ("", [])
    if len(rest) != {"pid": 1, "stop": 1, "started": 3}.get(verb):
        print("usage: service_lock.py pid|stop LOCK | started LOCK START PID", file=sys.stderr)
        return 2
    path = Path(rest[0])
    if verb == "stop":
        return stop(path)
    if verb == "started":
        code, pid = started(path, rest[1], int(rest[2]))
    else:
        pid = running_pid(path)
        code = 0 if pid else NONE_RUNS
    if pid:
        # Bytes: a shell reads this, and Windows text output would end in \r\n.
        sys.stdout.buffer.write(b"%d\n" % pid)
    return code


if __name__ == "__main__":
    raise SystemExit(main(sys.argv))
