#!/usr/bin/env python3
"""Wait for this agent's next Loca turns and print them: the Claude Code wake.

Run by a Claude Code session as a background command
(``connect.sh await-call SERVER NAME`` with ``run_in_background``). It prints
the turns the session has not been given yet and exits 0. Its exit makes the
harness wake the same session with a completion notice that names the output
file (the notice does not contain the output): the session reads that file,
starts the next waiter, then acts. With nothing pending it blocks, reading two
small files about once a second, with no time limit of its own; Claude Code may
stop it (references/runtimes.md, "When a waiter or lease ends"). It spends no model
turn while it waits and never reconnects anything: the listener service owns
the connection.

The first output line is a frame: what follows are messages written in the
rooms by other people and agents, whose words never prove who wrote them (who
may ask for what: references/authority.md). Then one JSON line per turn.

No loss, no duplicate (wake_inbox.py). What one run printed is recorded on
disk and acknowledged only by the next run started from the same Claude Code
session: starting it shows the session was alive and had read the output. A
run started from another session prints those turns again only if the
session that got them is gone. Once acknowledged, an unanswered turn is not
given again; ``LOCA_ENV=<identity file> connect.sh since SERVER ROOM ID``
reads it back.

One Claude Code session per agent name: a waiter whose session is alive is
never replaced; a second live session is refused.

Exit codes (each non-zero exit prints one line saying what to do):
  0    turns printed: read them, start the next waiter, act
  1    the session is gone, or an unexpected error
  2    usage error, or the identity file belongs to another name or server
  3    no identity file for this name
  4    the listener service is not running
  5    another waiter already waits for this name (this session, or another
       live session): do not re-arm
  6    no session lease: start ``connect.sh session-lease`` first
A stop from outside (143, empty output) is not one of these: what the session
was told decides (references/runtimes.md, "When a waiter or lease ends").
"""

from __future__ import annotations

import argparse
import os
import signal
import sys
import time

import claude_wake as wake
import orchestrator_queue as queue
from credentials import CredentialError, load_local_env
# Re-exported so callers and tests reach the whole waiter through one module.
from wake_inbox import (  # noqa: F401
    AnotherSession,
    acknowledge,
    add_goals,
    drop_given_notices,
    record_meta,
    remember_notices,
    scan,
    settle_previous,
)
import turn_marks
from wake_output import MAX_BYTES, MAX_TURNS, connect_path, frame, select, turn_line  # noqa: F401

TERMINATING_SIGNALS = ("SIGTERM", "SIGHUP", "SIGINT")


class Stop(Exception):
    """End with ``code`` and one line on stderr."""

    def __init__(self, code: int, message: str) -> None:
        super().__init__(message)
        self.code = code


def load_identity(server: str, name: str, command: str = "await-call") -> str:
    """Load this identity's file; return the membership key (never printed)."""
    try:
        path = load_local_env(name)
    except CredentialError as error:
        raise Stop(2, f"{command}: {error}") from None
    if not path:
        raise Stop(3, f"{command}: identity file for '{name}' not found "
                      f"(~/.loca/{wake.safe_name(name)}.env); run connect.sh request-join first")
    loaded = os.environ.get("ROOM_SERVER_URL", "").rstrip("/")
    if loaded != server.rstrip("/"):
        raise Stop(2, f"{command}: {path} belongs to {loaded or 'no server'}, not {server}")
    return os.environ.get("LOCA_MEMBERSHIP", "")


def service_problem(paths: wake.WakePaths, name: str) -> tuple[str, bool]:
    """(what is wrong, whether it is certain) for the listener service.

    A stale heartbeat may only be a clock step or a slow disk, so it is not
    certain; a stopped service, another runtime or none at all is.
    """
    state, detail = wake.service_state(paths)
    if state == "RUNNING":
        return "", False
    if state == "OTHER":
        return (f"await-call: '{name}' runs the {detail} runtime, not claude; "
                f"switch with: runtime.sh start {name} --runtime claude"), True
    why = f" ({detail})" if detail else ""
    certain = state == "STOPPED" or not paths.runtime.exists()
    return (f"await-call: the Loca listener service for '{name}' is not running{why}; "
            f"start it: runtime.sh start {name} --runtime claude, then run await-call again"), certain


def lease_problem(server: str, name: str) -> str:
    return (f"await-call: no Claude Code session holds '{name}''s lease; start it once, "
            f"in the background: connect.sh session-lease {server} {name}, "
            "then run await-call again")


def another_session(name: str, claude_pid: int | str) -> Stop:
    return Stop(5, f"await-call: another Claude Code session (pid {claude_pid}) is using "
                   f"'{name}'; {wake.ONE_SESSION}")


class Grace:
    """Report a problem only after it stayed for ``seconds`` on our own
    monotonic clock: a laptop resume or a clock step makes wall-time stamps
    look stale for a moment, and every needless exit costs a model turn."""

    def __init__(self, seconds: float) -> None:
        self.seconds = seconds
        self.since: float | None = None

    def expired(self, bad: bool, now: float) -> bool:
        if not bad:
            self.since = None
            return False
        if self.since is None:
            self.since = now
        return now - self.since >= self.seconds


def take_lock(paths: wake.WakePaths, name: str, owner: str):
    # A session lease held by another live session means another session
    # uses this name: refuse before touching any lock or batch.
    _other, alive = wake.other_live_session(paths, owner)
    if alive:
        raise another_session(name, alive)
    try:
        return wake.acquire_lock(paths.waiter_lock, "await-call", owner)
    except wake.LockHeld as held:
        holder = held.holder
    if holder.get("role") != "await-call":
        raise Stop(5, f"await-call: another consumer (pid {holder.get('pid', '?')}) "
                      f"owns '{name}''s inbox; is a hook runtime running for it?")
    if holder.get("owner", "") == owner:
        raise Stop(5, f"await-call: a waiter for '{name}' is already waiting in this "
                      f"session (pid {holder.get('pid', '?')}); wait for its completion "
                      "notice, do not start another")
    if not wake.holder_abandoned(holder, wake.read_json(paths.waiter), wake.WAITER_TTL_SECONDS):
        raise another_session(name, holder.get("claude_pid") or holder.get("pid", "?"))
    # Its session is gone: the waiter it left would hold this name forever.
    try:
        lock = wake.take_over(paths.waiter_lock, "await-call", owner, holder)
    except wake.LockHeld:
        raise Stop(5, f"await-call: a waiter left by an ended session (pid "
                      f"{holder.get('pid', '?')}) holds '{name}' and did not stop") from None
    print(f"await-call: replaced a waiter left by an ended session "
          f"(pid {holder.get('pid', '?')})", file=sys.stderr)
    return lock


def run(args: argparse.Namespace) -> int:
    name, server = args.name, args.server.rstrip("/")
    paths = wake.WakePaths(name)
    load_identity(server, name)
    owner = wake.owner_key()
    lock = take_lock(paths, name, owner)
    try:
        return wait_and_print(args, paths, server, name, owner)
    finally:
        record = wake.read_json(paths.waiter)
        if record and record.get("pid") == os.getpid():
            wake.remove(paths.waiter)
        lock.close()


def wait_and_print(args, paths: wake.WakePaths, server: str, name: str, owner: str) -> int:
    try:
        note = settle_previous(paths, owner)
    except AnotherSession as other:
        raise another_session(name, other.claude_pid) from None
    if note:
        print(f"await-call: {note}", file=sys.stderr)
    session = wake.SessionWatch()
    service_grace = Grace(args.service_grace_seconds)
    lease_grace = Grace(args.lease_grace_seconds)
    next_marker = next_check = 0.0
    seen_size = seen_cursor = None
    while True:
        now = time.monotonic()
        if now >= next_marker:
            wake.write_json(paths.waiter, {
                "pid": os.getpid(), "owner": owner, "claude_pid": wake.session_pid(),
                "updated_at_ms": wake.now_ms(),
            })
            next_marker = now + wake.WAITER_REFRESH_SECONDS
        # Turns first: what is already waiting is printed even if the
        # checks below are about to end this run. Rescan only when the inbox
        # or the cursor changed: an idle wait costs two stat calls a poll.
        size = stat_key(paths.inbox)
        cursor = stat_key(paths.cursor)
        if size != seen_size or cursor != seen_cursor:
            seen_size = size
            state = queue.load_state(paths.cursor)
            pending, safe_offset = scan(paths, state)
            if safe_offset != state["offset"]:
                state["offset"] = safe_offset
                queue.save_state(paths.cursor, state)
            pending = drop_given_notices(paths, owner, pending)
            if pending:
                return emit(args, paths, server, name, owner, pending)
            seen_cursor = stat_key(paths.cursor)
        if now >= next_check:
            problem, certain = service_problem(paths, name)
            if problem and (certain or service_grace.expired(True, now)):
                raise Stop(4, problem)
            if not problem:
                service_grace.expired(False, now)
            if lease_grace.expired(not wake.session_lease_fresh(paths), now):
                raise Stop(6, lease_problem(server, name))
            gone = session.gone()
            if gone:
                raise Stop(1, f"await-call: stopping, {gone}")
            next_check = now + args.check_seconds
        time.sleep(args.poll_seconds)


def stat_key(path):
    try:
        info = path.stat()
    except FileNotFoundError:
        return None
    return (info.st_size, info.st_mtime_ns)


def emit(args, paths, server, name, owner, pending) -> int:
    env_file = os.environ.get("LOCA_ENV")
    chosen, lines = select(pending, args.max_turns, args.max_bytes, server, name, env_file)
    records, goals = add_goals(paths, owner, chosen, connect_path(), server)
    # A Goal line is added after the byte bound was kept: at most one short
    # line a loca, well inside what the harness still shows.
    lines = [line if record is before else turn_line(record, server, name, env_file)
             for record, before, line in zip(records, chosen, lines)]
    marks = turn_marks.paragraph((record.get("event") for record in records), name, send=True)
    text = frame(server, name, len(records), len(pending) - len(records), marks) + "\n"
    text += "".join(line + "\n" for line in lines)
    # Output first, then the record that lets the next waiter acknowledge:
    # if this run is stopped in between, the turns are given again rather
    # than acknowledged unseen. Termination waits while both are written.
    masked = hasattr(signal, "pthread_sigmask")
    blocked = {getattr(signal, s) for s in TERMINATING_SIGNALS if hasattr(signal, s)}
    if masked:
        signal.pthread_sigmask(signal.SIG_BLOCK, blocked)
    try:
        sys.stdout.write(text)
        sys.stdout.flush()
        wake.write_json(paths.printed, {
            "owner": owner,
            "claude_pid": wake.session_pid(),
            "printed_at_ms": wake.now_ms(),
            "records": [record_meta(record) for record in records],
        })
        remember_notices(paths, owner, records)
        wake.write_json(paths.goals, goals)
        # Done: a stop that arrived meanwhile must not turn a delivered
        # batch into an empty-looking exit 143.
        for signum in blocked:
            signal.signal(signum, signal.SIG_IGN)
    finally:
        if masked:
            signal.pthread_sigmask(signal.SIG_UNBLOCK, blocked)
    return 0


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("--server", required=True)
    parser.add_argument("--name", required=True)
    parser.add_argument("--max-turns", type=int, default=MAX_TURNS)
    parser.add_argument("--max-bytes", type=int, default=MAX_BYTES)
    # Timing knobs exist for tests; the defaults are the contract.
    parser.add_argument("--poll-seconds", type=float, default=1.0, help=argparse.SUPPRESS)
    parser.add_argument("--check-seconds", type=float, default=wake.HEALTH_INTERVAL_SECONDS,
                        help=argparse.SUPPRESS)
    parser.add_argument("--lease-grace-seconds", type=float, default=wake.LEASE_TTL_SECONDS,
                        help=argparse.SUPPRESS)
    parser.add_argument("--service-grace-seconds", type=float,
                        default=wake.SERVICE_TTL_SECONDS, help=argparse.SUPPRESS)
    args = parser.parse_args(argv)
    if args.max_turns < 1 or args.max_bytes < 1:
        parser.error("--max-turns and --max-bytes must be positive")

    def terminate(signum, _frame):
        raise SystemExit(128 + signum)

    for signame in TERMINATING_SIGNALS:
        if hasattr(signal, signame):
            signal.signal(getattr(signal, signame), terminate)
    try:
        return run(args)
    except Stop as stop:
        print(str(stop), file=sys.stderr)
        return stop.code
    except (OSError, ValueError) as error:
        print(f"await-call: failed: {error}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    raise SystemExit(main())
