"""The Claude Code waiter's inbox discipline: what is pending, what is done.

Turns come from the listener's durable inbox under the worker cursor that
runtime_consumer.py also uses (orchestrator_queue's state file). What one
waiter printed is recorded on disk and acknowledged by the next waiter of
the same Claude Code session; nothing here prints or blocks.
"""

from __future__ import annotations

import sys
from typing import Any

import claude_wake as wake
import goal_context
import orchestrator_queue as queue

# Inbox lines this process already reported as unreadable (said once each).
_REPORTED_BAD: set[tuple[str, int]] = set()


def scan(paths: wake.WakePaths, state: dict[str, Any]) -> tuple[list[dict[str, Any]], int]:
    """Unacknowledged records in inbox order, and the safe new cursor offset.

    Stops at a partial last line (the listener may be mid-write). Moves the
    offset only over a leading run of records that are done. A record whose
    delivery id is already pending is a replay of the same turn (the listener
    re-delivered it after a restart): only the first copy is kept. An
    unreadable line is skipped, said once, and counts as done.
    """
    try:
        size = paths.inbox.stat().st_size
    except FileNotFoundError:
        return [], 0
    offset = state["offset"]
    if offset > size:
        # The inbox was rotated; per-room watermarks still drop replays.
        offset = 0
    acked = set(state["acked_delivery_ids"])
    pending: list[dict[str, Any]] = []
    pending_ids: set[str] = set()
    safe_offset = offset
    with paths.inbox.open("rb") as handle:
        handle.seek(offset)
        position = offset
        while raw := handle.readline():
            if not raw.endswith(b"\n"):
                break
            next_position = handle.tell()
            try:
                record = queue.parse_record(raw, position, next_position)
            except ValueError as error:
                key = (str(paths.inbox), position)
                if key not in _REPORTED_BAD:
                    _REPORTED_BAD.add(key)
                    print(f"await-call: skipped an unreadable inbox line ({error})",
                          file=sys.stderr)
                record = None
            if record is None:
                done = True
            else:
                delivery_id = str(record.get("delivery_id"))
                done = delivery_id in acked or queue.is_already_acked(record, state)
                if not done and delivery_id in pending_ids:
                    # A duplicate of a pending turn: never printed twice, and
                    # it holds the offset until the first copy is acknowledged.
                    position = next_position
                    continue
            if done:
                if not pending:
                    safe_offset = next_position
            else:
                pending.append(record)
                pending_ids.add(delivery_id)
            position = next_position
    return pending, safe_offset


def record_meta(record: dict[str, Any]) -> dict[str, Any]:
    last_id = record.get("last_id")
    return {
        "delivery_id": record["delivery_id"],
        "room": record.get("room") or "",
        "last_id": last_id if isinstance(last_id, int) else None,
    }


def acknowledge(paths: wake.WakePaths, printed: list[dict[str, Any]]) -> None:
    """Mark what the previous run printed as handled, without skipping others.

    Delivery ids are always recorded. The byte offset moves only over a
    leading run of handled records, and a room's watermark only up to just
    below the oldest same-room record that is still waiting, so a less
    urgent turn left for later is never hidden by a newer one acknowledged.
    """
    state = queue.load_state(paths.cursor)
    ids = [str(item.get("delivery_id")) for item in printed if item.get("delivery_id")]
    history = [existing for existing in state["acked_delivery_ids"] if existing not in ids]
    state["acked_delivery_ids"] = (history + ids)[-queue.ACK_HISTORY_LIMIT:]
    remaining, safe_offset = scan(paths, state)
    state["offset"] = safe_offset
    for item in printed:
        room = str(item.get("room") or "")
        last_id = item.get("last_id")
        if not room or not isinstance(last_id, int):
            continue
        blockers = [
            record["last_id"]
            for record in remaining
            if str(record.get("room") or "") == room
            and isinstance(record.get("last_id"), int)
            and record["last_id"] <= last_id
            and queue.record_priority(record) not in queue.PROTECTED_PRIORITIES
        ]
        mark = min(blockers) - 1 if blockers else last_id
        state["rooms"][room] = max(int(state["rooms"].get(room, 0)), mark)
    if ids:
        state["delivery_id"] = ids[-1]
    queue.save_state(paths.cursor, state)


class AnotherSession(RuntimeError):
    """The last batch belongs to another Claude Code session that is alive."""

    def __init__(self, claude_pid: int | str) -> None:
        super().__init__(f"another live session (Claude Code pid {claude_pid})")
        self.claude_pid = claude_pid


def settle_previous(paths: wake.WakePaths, owner: str) -> str:
    """Acknowledge the last run's output, or let it be printed again.

    Same session: it started this run, so it had that output; acknowledge.
    A session that is gone: give the turns again. A different session that
    is still alive: raise AnotherSession and touch nothing, so two sessions
    on one name never both answer the same call.
    """
    record = wake.read_json(paths.printed)
    if not record:
        return ""
    printed = [item for item in record.get("records") or [] if isinstance(item, dict)]
    if record.get("owner", "") == owner:
        acknowledge(paths, printed)
        note = ""
    else:
        # The batch's session is alive only while it holds the lease (a
        # held lock), or its lease is still fresh when nobody holds it.
        other, alive = wake.other_live_session(paths, owner)
        if alive and other == record.get("owner", ""):
            raise AnotherSession(alive)
        note = (
            f"giving again {len(printed)} turn(s) printed to an earlier session "
            "that never started its next waiter"
        )
    wake.remove(paths.printed)
    return note


def notice_ids(event: Any) -> list[int]:
    context = event.get("notification_context") if isinstance(event, dict) else None
    items = context.get("items") if isinstance(context, dict) else None
    return [item["id"] for item in items or []
            if isinstance(item, dict) and type(item.get("id")) is int]


def given_notices(paths: wake.WakePaths, owner: str) -> set[int]:
    record = wake.read_json(paths.notices)
    if not record or record.get("owner", "") != owner:
        # A new session holds none of them: it gets the recent ones again.
        return set()
    return {value for value in record.get("given") or [] if type(value) is int}


def is_notification_only(record: dict[str, Any]) -> bool:
    event = record.get("event")
    return isinstance(event, dict) and event.get("t") == "notification"


def drop_given_notices(paths: wake.WakePaths, owner: str, pending: list[dict[str, Any]]):
    """Give each Building notification to this session once.

    Every durable delivery carries the recent notices as context, so one
    notice reaches the waiter many times: in the batches of earlier wakes,
    and in one batch both as its own notification record and inside the
    turns that landed after it. A notice given in an earlier wake is taken
    out of the printed event. In one batch, a notification-only record whose
    notices a turn of the batch also carries is acknowledged without being
    printed (the notice rides with that turn), and of the records left, the
    first in the order ``select`` ranks them keeps each notice and every
    later one drops it. A notification-only record left with no notice wakes
    nobody. A new session starts from an empty given set and gets the recent
    ones again.
    """
    given = given_notices(paths, owner)
    in_turns = {value for record in pending if not is_notification_only(record)
                for value in notice_ids(record.get("event"))}
    carried = set(given)
    cut: dict[int, set[int]] = {}
    for record in sorted(pending, key=lambda r: (queue.record_priority(r), r.get("_queue_offset", 0))):
        ids = set(notice_ids(record.get("event")))
        if is_notification_only(record) and ids - given <= in_turns:
            cut[id(record)] = ids
            continue
        cut[id(record)] = ids & carried
        carried |= ids
    useful, silent = [], []
    for record in pending:
        event = record.get("event")
        ids = notice_ids(event)
        drop = cut[id(record)]
        if is_notification_only(record) and not set(ids) - drop:
            silent.append(record)
            continue
        if drop:
            context = dict(event["notification_context"])
            context["items"] = [item for item in context.get("items") or []
                                if not (isinstance(item, dict) and item.get("id") in drop)]
            event = dict(event)
            if context["items"]:
                event["notification_context"] = context
            else:
                event.pop("notification_context")
            record = dict(record, event=event)
        useful.append(record)
    if silent:
        acknowledge(paths, [record_meta(record) for record in silent])
    return useful


def remember_notices(paths: wake.WakePaths, owner: str, records) -> None:
    given = given_notices(paths, owner)
    for record in records:
        given.update(notice_ids(record.get("event")))
    # Bounded like the listener's own cache of 128 notices.
    wake.write_json(paths.notices, {"owner": owner, "given": sorted(given)[-256:]})


def add_goals(paths: wake.WakePaths, owner: str, records, connect_sh: str, server: str):
    """``records`` with the Goal each loca's Lead is owed (goal_context.py),
    and what to remember once they are printed."""
    held = wake.read_json(paths.goals)
    told = held.get("told") if held and held.get("owner", "") == owner else None
    records, told = goal_context.attach(
        records, told if isinstance(told, dict) else {}, connect_sh, server, wake.now_ms())
    return records, {"owner": owner, "told": told}
