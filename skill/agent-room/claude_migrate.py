#!/usr/bin/env python3
"""Carry an identity's delivery state into the Claude Code runtime, once.

``runtime.sh start NAME --runtime claude`` runs this before the listener
starts, so nothing older than the switch is handed to the session as new:

- The retired Monitor bridge kept its listener cursors in
  ``~/.loca/cursors/NAME-ROOM.json`` (often ``NAME-lobby.json``, which holds
  every loca it served). The service reads ``~/.loca/cursors/NAME.json``,
  which may be an old file from the installer's manual service. The highest
  id per room from all of them is merged in, so the listener does not
  backfill weeks of calls that were already delivered and answered.
- A file that may belong to another identity here (a longer name with the
  same prefix) is left alone and printed, for a person to merge by hand.
- With no worker cursor yet, the waiter's cursor starts at the inbox's
  current end: deliveries the manual runtime wrote and nobody consumed are
  history, not new turns.

Calls that arrived after the old bridge last delivered (it had already
stopped) are still delivered: they were never given to anyone.
"""

from __future__ import annotations

import json
import sys
from pathlib import Path

import claude_wake as wake
import orchestrator_queue as queue
from listen_state import load_cursor_state, save_cursor_state


def known_identities(paths: wake.WakePaths) -> set[str]:
    """Every identity this machine keeps: env-file stems, and the name the
    compatibility default ``~/.loca/env`` declares."""
    names = {path.name[: -len(".env")] for path in paths.root.glob("*.env")}
    try:
        for line in (paths.root / "env").read_text(encoding="utf-8").splitlines():
            if line.startswith("LOCA_NAME="):
                names.add(wake.safe_name(line.split("=", 1)[1].strip().strip('"')))
    except OSError:
        pass
    return names


def legacy_cursor_files(paths: wake.WakePaths, name: str) -> list[tuple[Path, str]]:
    """(file, room named by its suffix) for each retired per-room cursor.

    ``NAME-x-y.json`` may instead belong to a longer identity: ``NAME-x``
    (its ``NAME-x-y`` Monitor cursor) or ``NAME-x-y`` (its runtime cursor).
    A file is skipped when any such identity exists here, for every prefix
    of the suffix that ends at a ``-``, and listed in ``skipped``.

    Skipping never marks a call delivered (merging another identity's cursor
    would mark calls nobody saw as delivered). What it does instead depends
    on ``cursors/NAME.json``: where that holds an older id for the room, the
    listener backfills from there and calls are delivered again; where it
    holds none (or does not exist), the listener does not backfill that room
    and calls the old bridge never delivered stay undelivered. So the skipped
    files are printed for a person to merge by hand.
    """
    return _legacy_cursor_files(paths, name)[0]


def _legacy_cursor_files(paths: wake.WakePaths, name: str):
    found: list[tuple[Path, str]] = []
    skipped: list[tuple[Path, list[str]]] = []
    directory = paths.listener_cursor.parent
    if not directory.is_dir():
        return found, skipped
    identities = known_identities(paths)
    for prefix in dict.fromkeys((f"{name}-", f"{wake.safe_name(name)}-")):
        for path in sorted(directory.glob(f"{prefix}*.json")):
            if path == paths.listener_cursor:
                continue
            suffix = path.name[len(prefix): -len(".json")]
            parts = suffix.split("-")
            longer = {wake.safe_name(prefix + "-".join(parts[:i])) for i in range(1, len(parts) + 1)}
            if longer & identities:
                skipped.append((path, sorted(longer & identities)))
                continue
            found.append((path, suffix))
    return found, skipped


def read_cursor(path: Path, room: str) -> dict[str, int]:
    """A listener cursor file: JSON {room: id}, or a legacy bare id."""
    try:
        raw = path.read_text(encoding="utf-8").strip()
        data = json.loads(raw) if raw.startswith("{") else {room: int(raw or 0)}
    except (OSError, ValueError):
        return {}
    if not isinstance(data, dict):
        return {}
    cursors = {}
    for key, value in data.items():
        try:
            cursors[str(key)] = max(0, int(value))
        except (TypeError, ValueError):
            continue
    return cursors


def merge_legacy_cursors(paths: wake.WakePaths, name: str) -> dict[str, int]:
    """Raise the service's listener cursor to the highest id per room."""
    current = load_cursor_state(str(paths.listener_cursor), [])
    merged = dict(current)
    found, _skipped = _legacy_cursor_files(paths, name)
    for path, room in found:
        for key, value in read_cursor(path, room).items():
            merged[key] = max(merged.get(key, 0), value)
    raised = {room: value for room, value in merged.items() if value > current.get(room, 0)}
    if raised:
        save_cursor_state(str(paths.listener_cursor), merged)
    return raised


def start_worker_cursor(paths: wake.WakePaths) -> int | None:
    """Start the waiter's cursor at the inbox end when it has none yet."""
    if paths.cursor.exists():
        return None
    try:
        end = paths.inbox.stat().st_size
    except FileNotFoundError:
        end = 0
    state = queue.empty_state()
    state["offset"] = end
    queue.save_state(paths.cursor, state)
    return end


def prepare(name: str, home: Path | None = None) -> list[str]:
    paths = wake.WakePaths(name, home)
    lines = []
    raised = merge_legacy_cursors(paths, name)
    if raised:
        rooms = ", ".join(f"{room}={value}" for room, value in sorted(raised.items()))
        lines.append(f"carried the retired Monitor's cursors into {paths.listener_cursor}: {rooms}")
    for path, owners in _legacy_cursor_files(paths, name)[1]:
        lines.append(f"left alone: {path} may belong to {', '.join(owners)}, not {name}; "
                     f"if it is {name}'s, merge its highest id per room into "
                     f"{paths.listener_cursor} by hand, then runtime.sh stop {name} "
                     "and start it again")
    end = start_worker_cursor(paths)
    if end:
        lines.append(f"worker cursor starts at the end of the existing inbox ({end} bytes): "
                     "earlier deliveries are history, not new turns")
    return lines


def main(argv: list[str]) -> int:
    if len(argv) != 2 or argv[0] != "prepare":
        print("usage: claude_migrate.py prepare NAME", file=sys.stderr)
        return 2
    for line in prepare(argv[1]):
        print(line)
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
