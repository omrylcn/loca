"""The persistent Codex adapter's health report: its progress fields and the file it is written to.

The adapter (codex_adapter_v2.py) keeps the report in memory, updates it as
work moves, and writes it with ``save_health``. ``progress_report`` re-reads
the progress fields from the ledger, which is authoritative across adapter
restarts. When the file is written is adapter_idle's concern (the heartbeat);
runtime.sh reads it and calls it stale after 360 s.
"""

from __future__ import annotations

import json
import os
from pathlib import Path
from typing import Any

from attention_store import AttentionStore, wall_time_ms
from portable_os import replace_file


def save_health(path: Path | None, values: dict[str, Any]) -> None:
    if path is None:
        return
    path.parent.mkdir(parents=True, exist_ok=True, mode=0o700)
    os.chmod(path.parent, 0o700)
    payload = dict(values)
    payload["updated_at_ms"] = wall_time_ms()
    temp = path.with_name(f".{path.name}.{os.getpid()}.tmp")
    fd = os.open(temp, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600)
    try:
        with os.fdopen(fd, "w", encoding="utf-8") as handle:
            json.dump(payload, handle, sort_keys=True)
            handle.write("\n")
            handle.flush()
            os.fsync(handle.fileno())
        replace_file(temp, path)
        os.chmod(path, 0o600)
    finally:
        try:
            temp.unlink()
        except FileNotFoundError:
            pass


def progress_report(store: AttentionStore, identity: str) -> dict[str, Any]:
    """The report's progress fields, read from the ledger: open reply
    obligations, turns in progress, and the newest attention's milestones."""
    progress = store.progress_summary(identity)
    latest = store.latest_lifecycle(identity)
    pending = int(progress["reply_required_pending"])
    awaiting_first = int(progress["reply_awaiting_first"])
    if pending == 0:
        reply = (
            "FINAL"
            if latest is not None and latest["final_response_at_ms"] is not None
            else "IDLE"
        )
    elif awaiting_first:
        reply = "PENDING"
    else:
        reply = "FIRST"

    def milestone(column: str) -> bool:
        return latest is not None and latest[column] is not None

    return {
        **progress,
        "reply": reply,
        "last_attention_id": latest["attention_id"] if latest is not None else None,
        "last_accepted_attention_id": (
            latest["attention_id"] if milestone("accepted_at_ms") else None
        ),
        "last_turn_id": latest["turn_id"] if latest is not None else None,
        "stored": latest is not None,
        "accepted": milestone("accepted_at_ms"),
        "first_response": milestone("first_response_at_ms"),
        "final_response": milestone("final_response_at_ms"),
        "turn_completed": milestone("turn_completed_at_ms"),
        "terminal_status": latest["terminal_status"] if latest is not None else None,
    }
