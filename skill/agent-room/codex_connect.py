"""The Codex adapter's two calls to ``connect.sh``: relaying a message
(``send``, ``--more`` for commentary) and saying "replying".

A relay is done when Loca accepted it: posted (the message's identity), or
held in the agent's Outbox for its approver (a held receipt, never retried:
a resend only queues a second copy). A message the Outbox dropped (410) is
refused for good, as a 409 is.
"""

from __future__ import annotations

import json
import os
import subprocess
import threading
from pathlib import Path
from typing import Any

from outbox_send import EXIT_DROPPED, held_receipt


class RelayRefused(RuntimeError):
    """The server will never post this operation id (409, or 410).

    409: it cannot prove that an earlier use of the id was this sender's, so
    it posted nothing; retrying the same id can only meet the same answer,
    and a new id could duplicate a message that did land under the old one.
    410: the id's message waited in the Outbox and was discarded or expired.
    """


# connect.sh send's line for a 409 (exit 8 is shared with other failures).
SEND_NOT_POSTED_409 = "NOT POSTED (409)"


class ConnectShRelay:
    def __init__(self, connect_sh: Path):
        self.connect_sh = connect_sh

    def __call__(self, relay: dict[str, Any]) -> None:
        env = dict(os.environ)
        env["LOCA_OP_ID"] = str(relay["op_id"])
        env.pop("LOCA_REPLY_TO", None)
        if type(relay.get("reply_to")) is int:
            # The message this relay answers (relay_target's): display only.
            env["LOCA_REPLY_TO"] = str(relay["reply_to"])
        result = subprocess.run(
            [
                str(self.connect_sh),
                "send",
                str(relay["server"]),
                str(relay["room"]),
                str(relay["identity"]),
                str(relay["target"]),
                str(relay["text"]),
                *(["--more"] if relay.get("relay_kind") == "commentary" else []),  # protocol.md "More"
            ],
            env=env,
            text=True,
            capture_output=True,
            timeout=20,
            check=False,
        )
        if result.returncode:
            detail = (result.stderr or result.stdout or "send failed").strip()
            if result.returncode == EXIT_DROPPED or SEND_NOT_POSTED_409 in (result.stderr or ""):
                raise RelayRefused(detail[-500:])
            raise RuntimeError(detail[-500:])
        try:
            message = json.loads(result.stdout)
        except (ValueError, TypeError) as error:
            raise RuntimeError("send returned no verifiable message receipt") from error
        if held_receipt(message, relay["room"], relay["identity"]):
            return
        if (
            not isinstance(message, dict)
            or type(message.get("id")) is not int
            or message["id"] <= 0
            or message.get("room") != relay["room"]
            or message.get("sender") != relay["identity"]
        ):
            raise RuntimeError("send receipt does not identify this relay's accepted message")


class ConnectShReplying:
    """Say "replying" (or stop saying it) through ``connect.sh replying``.

    Fire and forget: a background thread runs the call so a slow or absent
    server never holds up a model turn, and a refusal is not retried."""

    def __init__(self, connect_sh: Path):
        self.connect_sh = connect_sh

    def send(self, server: str, room: str, identity: str, on: bool) -> None:
        subprocess.run(
            [
                str(self.connect_sh),
                "replying",
                server,
                room,
                identity,
                "on" if on else "off",
            ],
            text=True,
            capture_output=True,
            timeout=10,
            check=False,
        )

    def __call__(self, server: str, room: str, identity: str, on: bool) -> None:
        threading.Thread(
            target=self.send, args=(server, room, identity, on), daemon=True
        ).start()
