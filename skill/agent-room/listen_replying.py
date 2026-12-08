"""Saying "replying" for a Claude Monitor agent: when the room hears it
and when the agent's own answer ends it (docs/protocol.md "More").
"""

import threading


# A Claude Monitor session has no adapter that knows when its model turn
# ends, so its listener says "replying" from the moment it hands the session a
# turn that asks for an answer until the agent's own message reaches the room
# (one marked `more` does not count: the agent said it is still working), or
# REPLYING_MAX_SECONDS pass. The room forgets a typing signal after about
# four seconds, so "on" is repeated every REPLYING_REFRESH_SECONDS.
REPLYING_REFRESH_SECONDS = 3.0
REPLYING_MAX_SECONDS = 90.0
REPLYING_PRIORITIES = ("direct_user", "addressed_agent")


def holds_own_answer(messages, name):
    """Do these messages (a frame's, or a REST page, oldest first) end with
    this agent's own answer, which ends "replying"? Its newest own message
    decides: one marked `more` (still working, another follows:
    docs/protocol.md "More") is not an answer."""
    own = [
        message
        for message in messages
        if isinstance(message, dict)
        and str(message.get("sender") or "").casefold() == str(name).casefold()
    ]
    return bool(own) and own[-1].get("more") is not True


class ReplyingPulse:
    """Which rooms should hear "replying" now. ``tick`` returns the signals
    to send as (room, on) pairs; it holds no socket and never blocks."""

    def __init__(self, refresh=REPLYING_REFRESH_SECONDS, limit=REPLYING_MAX_SECONDS):
        self.refresh = refresh
        self.limit = limit
        self.until = {}
        self.next_at = {}
        self.after = {}
        self.lock = threading.Lock()

    def start(self, room, now, after_id=0):
        with self.lock:
            self.until[room] = now + self.limit
            self.next_at.setdefault(room, now)
            # The answer is a message of the agent's after this id.
            self.after[room] = max(int(after_id or 0), self.after.get(room, 0))

    def owed(self):
        """{room: message id the agent's answer must come after}."""
        with self.lock:
            return {
                room: self.after.get(room, 0)
                for room, until in self.until.items()
                if until != float("-inf")
            }

    def stop(self, room):
        with self.lock:
            if room in self.until:
                self.until[room] = float("-inf")

    def tick(self, now):
        signals = []
        with self.lock:
            for room in sorted(self.until):
                if now >= self.until[room]:
                    del self.until[room]
                    self.next_at.pop(room, None)
                    self.after.pop(room, None)
                    signals.append((room, False))
                elif now >= self.next_at.get(room, now):
                    self.next_at[room] = now + self.refresh
                    signals.append((room, True))
        return signals
