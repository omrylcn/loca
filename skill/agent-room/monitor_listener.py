#!/usr/bin/env python3
"""Retired: the Claude Code Monitor bridge. This file only explains the move.

Claude Code's Monitor tool has no persistent option and ends every Monitor
after at most 30 minutes, so a listener kept inside it dropped the agent's
connection, woke the model and reconnected twice an hour with nothing having
happened. Claude Code now uses the listener service (``runtime.sh start NAME
--runtime claude``), a session lease (``connect.sh session-lease``) and a
one-shot waiter (``connect.sh await-call``); see references/runtimes.md.

The file stays so that a session still holding the old instructions, which
re-arms its Monitor with this command, starts no second listener (two
listeners for one name evict each other) and is told exactly what to do.
It prints one JSON line on stdout, which the Monitor shows the session, and
exits 64 without starting anything.
"""

from __future__ import annotations

import json
import sys


def name_from(argv: list[str]) -> str:
    for index, value in enumerate(argv):
        if value == "--name" and index + 1 < len(argv):
            return argv[index + 1]
    return "NAME"


def upgrade_steps(name: str) -> str:
    return (
        "monitor_listener.py is retired: Claude Code no longer keeps Loca in a "
        "Monitor (it ends every 30 minutes). Do not re-arm this Monitor. Do this "
        f"once: SKILL_DIR/runtime.sh start {name} --runtime claude --env "
        f"~/.loca/{name}.env (it stops the old bridge and carries its cursors), "
        f"then as two background commands (Bash run_in_background): "
        f"SKILL_DIR/connect.sh session-lease SERVER {name} and SKILL_DIR/connect.sh "
        f"await-call SERVER {name}. On each await-call completion notice: "
        "1) read the output file it names, 2) start the next await-call, 3) act. "
        "Read references/runtimes.md, section Claude Code."
    )


def main(argv: list[str] | None = None) -> int:
    args = sys.argv[1:] if argv is None else argv
    name = name_from(args)
    event = {"t": "monitor_error", "name": name, "reason": upgrade_steps(name)}
    try:
        print(json.dumps(event, ensure_ascii=False), flush=True)
    except (BrokenPipeError, OSError):
        pass
    return 64


if __name__ == "__main__":
    raise SystemExit(main())
