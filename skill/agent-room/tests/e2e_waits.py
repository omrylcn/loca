"""The one deadline of the kit's end-to-end waits: on a real room-server, a listener, a kit command or their files.

A wait returns as soon as what it waits for holds, so a passing test spends
no more time than the work takes; only a failing one waits the deadline out.
The deadline is generous because the merge gate runs these tests beside a
Rust build and the browser suite: a step that takes 0.6 s alone took over
10 s there. It is not a speed check. A test about how soon something happens
asserts that with its own number (``until(..., timeout=2.5)``), and keeps it.
LOCA_TEST_WAIT_SECONDS changes the deadline.
"""
import http.client
import json
import os
import sqlite3
import time
import urllib.request

WAIT_SECONDS = float(os.environ.get("LOCA_TEST_WAIT_SECONDS", "30"))

# What a check may raise while what it reads is not there yet: a refused
# connection, a file not yet written or written in part, a database that is
# still being created.
NOT_YET = (OSError, ValueError, sqlite3.Error)


def until(check, message, *, timeout=None, interval=0.05, not_yet=NOT_YET):
    """Call `check` until it returns a true value, and return that value.

    An exception in `not_yet` counts as "not yet"; any other, such as a
    failed assertion inside `check`, ends the wait at once. Raises
    AssertionError(`message`) after `timeout` seconds (WAIT_SECONDS);
    `message` may be a function, called then, to show a log as it is at
    the end of the wait."""
    limit = WAIT_SECONDS if timeout is None else timeout
    deadline = time.monotonic() + limit
    while True:
        try:
            value = check()
            if value:
                return value
        except not_yet:
            pass
        if time.monotonic() >= deadline:
            said = message() if callable(message) else message
            raise AssertionError(f"waited {limit:g} s: {said}")
        time.sleep(interval)


def wait_healthy(base, process, log=None, timeout=None):
    """Wait until the room-server `process` answers `base`/health.

    Fails at once if the process exits, and stops it if it never answers,
    so a failed start leaves no server running; `log` (a path) is shown in
    either case."""
    def said():
        return log.read_text(encoding="utf-8", errors="replace") if log else ""

    def healthy():
        if process.poll() is not None:
            raise AssertionError(
                f"room-server exited during boot (status {process.returncode}):\n{said()}")
        with urllib.request.urlopen(f"{base}/health", timeout=5) as response:
            return json.loads(response.read()).get("ok") is True

    try:
        until(healthy, "room-server did not become healthy", timeout=timeout,
              not_yet=NOT_YET + (http.client.HTTPException,))
    except AssertionError as failure:
        if process.poll() is None:
            process.kill()
            process.wait()
            raise AssertionError(f"{failure}:\n{said()}") from None
        raise
