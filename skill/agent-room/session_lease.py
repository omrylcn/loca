#!/usr/bin/env python3
"""Hold this agent's Claude Code session lease for as long as the session lives.

Run once per Claude Code session as a background command
(``connect.sh session-lease SERVER NAME`` with ``run_in_background``). It
never exits by itself while the session lives and uses no model turn: every
few seconds it renews a small lease file and reports the runtime's health to
the Building. Presence follows this lease, not the waiter: a session in the
middle of forty minutes of work has no waiter armed, but it holds the lease,
so the listener service keeps it online. When the session ends the harness
kills this command; if the harness crashed instead, the command notices its
session is gone and exits. Either way it removes its lease file on the way
out, and the listener stops itself 2 minutes later; a lease left stale (this
command killed outright) keeps the listener up to 15 minutes. A minute after
the reports stop, the loca's table shows the agent away.

Health, on the existing ``POST /runtime/health``, sent beside the lease so a
slow or hanging request never delays a renewal:
- lease held, listener up, a waiter armed  -> wake IDLE: People shows ready;
- lease held, listener up, no waiter        -> wake RUNNING: ready for the
  server's short grace (a waiter re-armed within seconds never flickers),
  then degraded: the session is busy or forgot to start ``await-call``;
- listener service not running              -> wake FAILED: degraded.
The profile stays ``claude-monitor``, the id People shows as "Claude Code".

One Claude Code session per agent name: a lease whose session is alive is
never taken; a second live session is refused.

Exit codes (each non-zero exit prints one line saying what to do):
  0    the session ended, or this session already holds the lease
  1    an unexpected error
  2    usage error, or the identity file belongs to another name or server
  3    no identity file for this name
  5    another live Claude Code session holds this name's lease: do not
       re-arm; run one session per agent name
A stop from outside (143) is not one of these: what the session was told
decides (references/runtimes.md, "When a waiter or lease ends").
"""

from __future__ import annotations

import argparse
import json
import os
import signal
import sys
import threading
import time
import urllib.request

import claude_wake as wake
from await_call import Stop, load_identity
from process_end import exit_after


def health_body(paths: wake.WakePaths) -> dict[str, object]:
    state, _detail = wake.service_state(paths)
    if state != "RUNNING":
        wake_state, ack = "FAILED", "PENDING"
    elif wake.waiter_armed(paths):
        wake_state, ack = "IDLE", "IDLE"
    else:
        wake_state, ack = "RUNNING", "PENDING"
    return {
        "wake": wake_state,
        "ack": ack,
        "stored": False,
        "accepted": False,
        "first_response": False,
        "final_response": False,
        "turn_completed": False,
        # Sandbox and approvals are the Claude Code session's own settings,
        # which the kit cannot read, so the profile names the runtime only.
        "profile": {"runtime": wake.PROFILE_RUNTIME},
    }


def post_health(server: str, membership: str, body: dict[str, object]) -> None:
    request = urllib.request.Request(
        f"{server}/runtime/health", data=json.dumps(body).encode(), method="POST"
    )
    request.add_header("content-type", "application/json")
    # The key travels in a header, read from the identity file; it is never
    # on a command line or in a log.
    request.add_header("x-room-token", membership)
    with urllib.request.urlopen(request, timeout=5):
        pass


class Reporter:
    """Send health reports one at a time on a thread of their own.

    A request that hangs (a resolver, a proxy) only delays the next report;
    the lease keeps being renewed. A report due while one is in flight is
    replaced by the newest state.
    """

    def __init__(self, server: str, membership: str) -> None:
        self.server, self.membership = server, membership
        self.condition = threading.Condition()
        self.pending: dict[str, object] | None = None
        self.last_error = ""
        threading.Thread(target=self._run, name="loca-health", daemon=True).start()

    def send(self, body: dict[str, object]) -> None:
        with self.condition:
            self.pending = body
            self.condition.notify()

    def _run(self) -> None:
        while True:
            with self.condition:
                while self.pending is None:
                    self.condition.wait()
                body, self.pending = self.pending, None
            try:
                post_health(self.server, self.membership, body)
                self.last_error = ""
            except Exception as error:  # report data, never fatal
                detail = str(error)
                if detail != self.last_error:
                    print(f"session-lease: health report failed: {detail}",
                          file=sys.stderr, flush=True)
                self.last_error = detail


def take_lease(paths: wake.WakePaths, name: str, owner: str):
    # A waiter probes this lock for a moment (claude_wake.lock_holder); a
    # lease holder started at that instant tries again before it decides.
    deadline = time.monotonic() + 1.0
    while True:
        try:
            return wake.acquire_lock(paths.session_lock, "session-lease", owner)
        except wake.LockHeld as held:
            holder = held.holder
            if time.monotonic() >= deadline:
                break
            time.sleep(0.1)
    if holder.get("role") == "session-lease" and holder.get("owner", "") == owner:
        print(f"session-lease: this session already holds '{name}''s lease "
              f"(pid {holder.get('pid', '?')}); nothing to do")
        return None
    if holder.get("role") != "session-lease" or not wake.holder_abandoned(
            holder, wake.read_json(paths.session_lease), wake.LEASE_TTL_SECONDS):
        raise Stop(5, f"session-lease: another Claude Code session (pid "
                      f"{holder.get('claude_pid') or holder.get('pid', '?')}) holds "
                      f"'{name}''s lease; {wake.ONE_SESSION}")
    try:
        lock = wake.take_over(paths.session_lock, "session-lease", owner, holder)
    except wake.LockHeld:
        raise Stop(5, f"session-lease: a lease holder left by an ended session (pid "
                      f"{holder.get('pid', '?')}) did not stop") from None
    print(f"session-lease: took over '{name}''s lease from an ended session "
          f"(pid {holder.get('pid', '?')})", file=sys.stderr)
    return lock


def hold(args: argparse.Namespace) -> int:
    name, server = args.name, args.server.rstrip("/")
    paths = wake.WakePaths(name)
    membership = load_identity(server, name, "session-lease")
    owner = wake.owner_key()
    lock = take_lease(paths, name, owner)
    if lock is None:
        return 0
    session = wake.SessionWatch()
    reporter = Reporter(server, membership) if membership else None
    write_error = ""
    last_wake = None
    next_renew = 0.0
    try:
        while True:
            gone = session.gone()
            if gone:
                print(f"session-lease: released, {gone}", file=sys.stderr)
                return 0
            now = time.monotonic()
            body = health_body(paths)
            # Renew on the interval, and at once when the wake state changes
            # (a waiter armed or gone), so People follows within a second.
            if now >= next_renew or body["wake"] != last_wake:
                try:
                    wake.write_json(paths.session_lease, {
                        "pid": os.getpid(), "owner": owner,
                        "claude_pid": wake.session_pid(), "updated_at_ms": wake.now_ms(),
                    })
                    write_error = ""
                except OSError as error:
                    # A full or slow disk is no reason to end the session's
                    # presence: say it once and try again next time.
                    if str(error) != write_error:
                        print(f"session-lease: could not renew the lease file: {error}",
                              file=sys.stderr, flush=True)
                    write_error = str(error)
                if reporter is not None:
                    reporter.send(body)
                last_wake = body["wake"]
                next_renew = now + args.interval
            time.sleep(args.tick_seconds)
    finally:
        record = wake.read_json(paths.session_lease)
        if record and record.get("pid") == os.getpid():
            wake.remove(paths.session_lease)
        lock.close()


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("--server", required=True)
    parser.add_argument("--name", required=True)
    parser.add_argument("--interval", type=float, default=wake.HEALTH_INTERVAL_SECONDS,
                        help=argparse.SUPPRESS)
    parser.add_argument("--tick-seconds", type=float, default=1.0, help=argparse.SUPPRESS)
    args = parser.parse_args(argv)

    def terminate(signum, _frame):
        raise SystemExit(128 + signum)

    for signame in ("SIGTERM", "SIGHUP", "SIGINT"):
        if hasattr(signal, signame):
            signal.signal(getattr(signal, signame), terminate)
    try:
        return hold(args)
    except Stop as stop:
        print(str(stop), file=sys.stderr)
        return stop.code
    except (OSError, ValueError) as error:
        print(f"session-lease: failed: {error}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    exit_after(main)
