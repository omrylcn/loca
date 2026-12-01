"""What wakes the persistent Codex adapter, so that an idle one does almost nothing.

The adapter (codex_adapter_v2.py) used to read its ledger ten times a second
whether or not anything had happened. New work can reach it in only these ways,
and it reads the ledger only after one of them:

(a) The inbox file changed: the listener appended a delivery, or rotated or
    truncated the file. Seen by one stat of the file per poll.
(b) The Codex app server sent a message. The main loop blocks on it
    (``IdleGate.wait``), and every cycle drains it.
(c) Another connection committed to the ledger. Every store call of this
    adapter opens its own connection, so this covers the adapter's own writes
    (an app-server event that created a relay, an ingested delivery, a lease
    renewal) as well as other processes: another identity's adapter sharing the
    same ledger file, or a script. ``PRAGMA data_version`` on one long-lived
    connection changes exactly when another connection commits.
(d) A timer.
    - The ledger's only time-based transitions: an attention deferred or
      requeued until ``next_attempt_at_ms`` (``next_pending``), and a failed
      relay retried at its ``next_attempt_at_ms`` (``pending_relays``).
      ``TIMED_WORK`` reads the earliest of them after every ledger pass.
      (Lease expiry and the missing-turn grace in the store are not new work:
      the adapter renews its own lease on a timer, and the grace is applied
      while a dispatch resumes a thread.)
    - The adapter's own timers, which check themselves on every cycle: lease
      renewal, turn reconciliation, the "replying" refresh, and the health
      heartbeat below.

``SAFETY_NET_MS`` reads the inbox and the ledger at least that often whatever
the stat, the version and the retry times say. It is a net, not a wake
condition: a condition missing from the list above delays work by at most that
long and never loses it.

Clocks: every interval (the net, the heartbeat, and the adapter's lease
renewal, turn reconciliation and "replying" refresh) runs on the monotonic
clock (``Every``, ``monotonic_ms``), so a step of the wall clock can neither
suspend nor bunch them. Only the ledger's retry times are wall-clock times,
because the ledger stores them so; they are compared with the wall clock.

The adapter owns its loop and the app server owns its message queue; the gate
only answers "is anything due" and "until when may the loop wait".
"""

from __future__ import annotations

import os
import sqlite3
import time
from pathlib import Path
from typing import Any

SAFETY_NET_MS = 5_000
# An idle adapter writes its health file this often; readers call it stale
# after 360 s (runtime.sh). A cycle that did something writes it at once.
HEALTH_HEARTBEAT_MS = 15_000
# A stream of app-server messages (a model writing a long answer) wakes the
# loop at most this often; each wake handles every message already queued.
MIN_CYCLE_GAP_S = 0.02

# (d) The earliest time a pending row becomes due with no commit. The
# statements mirror the time filters of next_pending and pending_relays.
TIMED_WORK = {
    "attentions": """
        SELECT MIN(next_attempt_at_ms) FROM attentions
        WHERE identity = ? AND accepted_at_ms IS NULL AND terminal_status IS NULL
    """,
    "relays": """
        SELECT MIN(next_attempt_at_ms) FROM relay_items
        WHERE identity = ? AND status = 'pending'
    """,
}

_UNSEEN = object()


def monotonic_ms() -> int:
    return int(time.monotonic() * 1000)


class Every:
    """A repeating interval on the monotonic clock. Due at once when made."""

    def __init__(self, period_ms: int):
        self.period_ms = period_ms
        self.due_ms = 0

    def due(self) -> bool:
        """Whether the interval has passed; if so, start the next one."""
        now = monotonic_ms()
        if now < self.due_ms:
            return False
        self.due_ms = now + self.period_ms
        return True

    def restart(self) -> None:
        self.due_ms = monotonic_ms() + self.period_ms


class IdleGate:
    """Says when a cycle must read the inbox and the ledger, and until when
    the loop may wait. ``relays`` is false when the adapter relays nothing
    (shadow mode), so a pending relay is not work for it."""

    def __init__(self, ledger: Path, inbox: Path, identity: str, *, relays: bool):
        self.inbox = inbox
        self.identity = identity
        self.timed = [TIMED_WORK["attentions"]] + ([TIMED_WORK["relays"]] if relays else [])
        # One connection for the life of the adapter, only ever in autocommit:
        # it never holds a read transaction open between statements.
        self.connection = sqlite3.connect(ledger, timeout=10, isolation_level=None)
        self.inbox_seen: Any = _UNSEEN
        self.version_seen: Any = _UNSEEN
        self.timed_due_ms: int | None = 0
        self.inbox_net = Every(SAFETY_NET_MS)
        self.ledger_net = Every(SAFETY_NET_MS)
        self.heartbeat = Every(HEALTH_HEARTBEAT_MS)

    def inbox_due(self) -> bool:
        """Whether to read the inbox: its stat changed, or the net is due. The
        stat is taken now, so a line appended after this call is seen next."""
        try:
            stat = os.stat(self.inbox)
            signature: Any = (stat.st_dev, stat.st_ino, stat.st_size, stat.st_mtime_ns)
        except FileNotFoundError:
            signature = None
        changed = signature != self.inbox_seen
        self.inbox_seen = signature
        return self.inbox_net.due() or changed

    def ledger_version(self) -> int:
        return self.connection.execute("PRAGMA data_version").fetchall()[0][0]

    def ledger_due(self, now_ms: int) -> bool:
        """Whether to read the ledger: another connection committed since the
        last call, a retry time (wall clock, ``now_ms``) has come, or the net
        is due. The version is read before the pass it allows, so a commit
        during that pass wakes the next cycle."""
        version = self.ledger_version()
        changed = version != self.version_seen
        self.version_seen = version
        timed = self.timed_due_ms is not None and now_ms >= self.timed_due_ms
        return self.ledger_net.due() or changed or timed

    def settle(self) -> None:
        """After a ledger pass: remember when the next timed transition is due."""
        due = [
            row[0]
            for query in self.timed
            for row in self.connection.execute(query, (self.identity,)).fetchall()
            if row[0] is not None
        ]
        self.timed_due_ms = min(due) if due else None

    def health_due(self, active: bool) -> bool:
        """Whether to refresh and write the health file: after a cycle that
        did something, and otherwise every ``HEALTH_HEARTBEAT_MS``."""
        if active:
            self.heartbeat.restart()
            return True
        return self.heartbeat.due()

    def wait_until(self, cycle_started: float, poll_seconds: float, now_ms: int) -> float:
        """Until when (``time.monotonic``) the loop may wait for the app
        server: one poll interval after the cycle started (the inbox has no
        notification), or a nearer deadline. Work already due waits the poll
        interval, as every cycle did before."""
        now = time.monotonic()
        ahead = [
            (due_ms - now * 1000) / 1000
            for due_ms in (self.inbox_net.due_ms, self.ledger_net.due_ms, self.heartbeat.due_ms)
        ]
        if self.timed_due_ms is not None:
            ahead.append((self.timed_due_ms - now_ms) / 1000)
        return min([cycle_started + max(MIN_CYCLE_GAP_S, poll_seconds)]
                   + [now + seconds for seconds in ahead if seconds > 0])

    def close(self) -> None:
        self.connection.close()
