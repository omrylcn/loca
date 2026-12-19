"""The loca's active Goal for its Lead's model: one short line, once per model context, whatever the runtime (PRINCIPLES "Goal").

The listener marks what it delivers to a loca's Lead (`lead` in the event).
The runtime that hands such a delivery to the model reads the Goal then
(`connect.sh goals`), so it is the Goal of that moment, and adds it to the
same turn: never a turn of its own. `owed` decides for both runtimes whose
Goal it is and whether it is told:

- a delivery to the Lead brings its own loca's Goal, unless the model was
  told that Goal already. Before it is told, the settings are read too: a
  turn queued for a Lead and read after the Lead changed brings nothing;
- a goal reminder always brings the Goal it is about, and names the Lead:
  its reader may be someone else. One relayed into Care while the Lead is
  away is about its source loca, never Care.

The line costs tokens, so what the model holds is kept by each runtime and
compared by the Goal, not by its words: Codex forgets at a compaction, which
it sees; Claude Code's cannot be seen, so a session hears it again an hour
later. A Goal that cannot be read changes nothing, and all reads of one wake
share one deadline.
"""

from __future__ import annotations

import json
import os
import subprocess
import time
from pathlib import Path
from typing import Any, Iterable, NamedTuple

from credentials import CredentialError, read_value
from role_context import room_state
from room_lines import one_line

SENDER = "loca-goal"
NO_GOAL = "This loca has no active Goal now."
# A flaky network must not hold deliveries that already arrived.
READS_SECONDS = 3
MAX_OUTCOME, MAX_PROOF, MAX_LINE = 280, 180, 640
TELL_AGAIN_MS = 60 * 60 * 1000
STALE = "told long ago"  # no Goal's identity, which is JSON


class Told(NamedTuple):
    """A Goal line to give: whose Goal, which one ("" for none), the words."""
    loca: str
    goal: str
    text: str


class Reads:
    """One wake's reads through connect.sh: each made once, all of them
    within READS_SECONDS together. None is what could not be read."""

    def __init__(self, connect_sh: Path | str, server: str) -> None:
        self.connect_sh, self.server = str(connect_sh), server
        self.until = time.monotonic() + READS_SECONDS
        self.kept: dict[tuple[str, str], Any] = {}

    def __call__(self, command: str, loca: str) -> Any:
        if (command, loca) not in self.kept:
            self.kept[command, loca] = self._read(command, loca)
        return self.kept[command, loca]

    def _read(self, command: str, loca: str) -> Any:
        left = self.until - time.monotonic()
        if left <= 0:
            return None
        try:
            result = subprocess.run([self.connect_sh, command, self.server, loca], text=True,
                                    capture_output=True, timeout=left, check=False)
            return json.loads(result.stdout) if result.returncode == 0 else None
        except (OSError, ValueError, subprocess.TimeoutExpired):
            return None


def bounded(value: Any, limit: int) -> str:
    text = one_line(value)
    return text if len(text) <= limit else text[: limit - 1].rstrip() + "…"


def my_name(given: Any) -> str:
    """This agent's name: the delivery's, else its identity file's."""
    if given:
        return str(given)
    try:
        return read_value(os.environ.get("LOCA_ENV") or "", "LOCA_NAME") or ""
    except (OSError, CredentialError):
        return ""


def is_reminder(event: Any) -> bool:
    signal = event.get("signal") if isinstance(event, dict) and event.get("t") == "care" else None
    return isinstance(signal, dict) and signal.get("reason") == "goal_reminder"


def for_lead(event: Any) -> bool:
    return isinstance(event, dict) and event.get("lead") is True


def whose(event: Any, room: str) -> str:
    """The loca an event is about: the one a care signal was relayed from,
    else the one it was delivered in."""
    signal = event.get("signal") if isinstance(event, dict) and event.get("t") == "care" else None
    source = signal.get("source_room") if isinstance(signal, dict) else None
    return str(source or "").strip() or room


def owed(reads: Reads, event: Any, room: str, name: Any, held: dict[str, str]) -> Told | None:
    """The Goal line this delivery brings to the model of agent `name`, which
    holds the Goals in `held` (by loca; "" or absent: none). None: nothing."""
    loca, reminder = whose(event, room), is_reminder(event)
    # A relayed signal is about a loca its reader does not lead.
    if not reminder and not (for_lead(event) and loca == room):
        return None
    goals = reads("goals", loca)
    if not isinstance(goals, list):
        return None
    goal = next((g for g in goals if isinstance(g, dict) and g.get("status") == "active"), None)
    mark, known = identity(goal), held.get(loca) or ""
    if mark == known and not (reminder and goal):
        return None
    # Read only when there is something to tell: a Lead's turn costs one read.
    settings = reads("settings", loca) if goal or not reminder else None
    if not reminder and not room_state(settings, my_name(name))["lead"]:
        return None
    if goal is None:
        return Told(loca, mark, NO_GOAL if loca == room else f"{loca} has no active Goal now.")
    return Told(loca, mark, words(goal, "" if loca == room else loca,
                                  settings if reminder else None))


def identity(goal: dict[str, Any] | None) -> str:
    """Which Goal, as far as the line tells it: "" for none."""
    if goal is None:
        return ""
    return json.dumps([goal.get(key) for key in
                       ("id", "outcome", "checkpoint", "completion", "task_ids")], sort_keys=True)


def words(goal: dict[str, Any], of: str, settings: Any) -> str:
    """The line. `of` names the loca where it is not the delivery's own;
    `settings`, when given and read, say who leads."""
    text = f"Active goal{f' of {of}' if of else ''}: {bounded(goal.get('outcome'), MAX_OUTCOME)}."
    if isinstance(settings, dict):
        text += f" Lead: @{bounded(settings.get('lead') or 'unassigned', 80)}."
    if goal.get("completion") == "all_tasks":
        ids = goal.get("task_ids")
        text += f" Completion condition: all {len(ids) if isinstance(ids, list) else 0} linked tasks finished"
    else:
        text += " Completion condition: operator verifies the outcome"
    if proof := bounded(goal.get("checkpoint"), MAX_PROOF):
        text += f". Next observable proof: {proof}"
    return bounded(text, MAX_LINE)


# ---- Codex: a row of the turn's context, told once per thread ------------

def row(connect_sh: Path, attention: dict[str, Any], name: str = "") -> dict[str, Any] | None:
    """The context row an attention is owed. `goals_held`, set by the
    adapter, is what its thread was told (`ToldThreads.held`)."""
    told = owed(Reads(connect_sh, str(attention["server"])), json.loads(str(attention["event_json"])),
                str(attention["room"]), attention.get("identity") or name,
                attention.get("goals_held") or {})
    return told and {"sender": SENDER, "kind": "context", "text": told.text, "told": told}


def is_row(message: Any) -> bool:
    """Is this the Goal's own row? No message of the loca has that kind, so
    a member who takes the name `loca-goal` is not one."""
    return (isinstance(message, dict) and message.get("sender") == SENDER
            and message.get("kind") == "context")


def text_of(context: Iterable[Any]) -> str:
    return next((str(m.get("text") or "") for m in context if is_row(m)), "")


class ToldThreads:
    """The Goals each Codex thread holds, by loca: kept only with the
    accepted dispatch, dropped at a compaction, empty after a restart."""

    def __init__(self) -> None:
        self.threads: dict[str, dict[str, str]] = {}
        self.offered: dict[str, Told] = {}

    def held(self, thread: str) -> dict[str, str]:
        return dict(self.threads.get(thread, {}))

    def offer(self, thread: str, context: list[Any]) -> list[Any]:
        """`context`, whose Goal row this dispatch gives the thread."""
        self.offered.pop(thread, None)
        told = next((m.get("told") for m in context if is_row(m)), None)
        if told:
            self.offered[thread] = told
        return context

    def accepted(self, thread: str) -> None:
        if told := self.offered.pop(thread, None):
            self.threads.setdefault(thread, {})[told.loca] = told.goal

    def forget(self, thread: str) -> None:
        self.threads.pop(thread, None)
        self.offered.pop(thread, None)


# ---- Claude Code: in the printed event, told once per session ------------

def attach(records: list[dict[str, Any]], told: dict[str, Any], connect_sh: Path | str,
           server: str, now_ms: int) -> tuple[list[dict[str, Any]], dict[str, Any]]:
    """`records` (one wake's turns) with `goal_context` on the turn that
    brings each Goal, one a loca, and what the session will have been told
    once they are printed: `{loca: {"goal", "at_ms"}}`."""
    reads, told, said, out = Reads(connect_sh, server), dict(told), set(), []
    # A Goal told longer ago is told again, and its end is still news.
    held = {loca: str(kept["goal"]) if 0 <= now_ms - int(kept.get("at_ms") or 0) < TELL_AGAIN_MS else STALE
            for loca, kept in told.items() if isinstance(kept, dict) and kept.get("goal")}
    for record in records:
        event, room = record.get("event"), str(record.get("room") or "")
        give = None
        if whose(event, room) not in said:
            give = owed(reads, event, room, record.get("identity"), held)
        if give:
            said.add(give.loca)
            held[give.loca] = give.goal
            told[give.loca] = {"goal": give.goal, "at_ms": now_ms}
            record = dict(record, event=dict(event, goal_context=give.text))
        out.append(record)
    return out, told
