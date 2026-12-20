"""How a kit runtime reads connect.sh send's Outbox answers: a held message is done, a dropped one is never sent again.

An agent whose messages ask for approval gets 202 and a held receipt from
the server: the words wait in its Outbox for its approver, who sends, edits
or discards them; the outcome comes back as an ``Outbox: ...`` Building
notice. ``connect.sh send`` exits 0 on a held receipt (and writes the reply
receipt), and exits ``EXIT_DROPPED`` when the server answers 410: the same
operation was held earlier and then discarded or let expire, so neither this
operation id nor a new one may carry those words again
(references/door-answers.md, "Your Outbox").
"""

from __future__ import annotations

import subprocess
import sys
from typing import Any

# connect.sh send's exit code for a dropped message (410).
EXIT_DROPPED = 9


def held_receipt(answer: Any, room: str, sender: str) -> bool:
    """``answer``, printed by a ``connect.sh send`` that exited 0, is a held
    receipt for this sender's post in ``room``.

    connect.sh already checked the receipt (connect.d/outbox.sh) before it
    exited 0; this tells a held receipt from a message, and never judges the
    hold id again by another rule.
    """
    return (
        isinstance(answer, dict)
        and answer.get("held") is True
        and answer.get("room") == room
        and answer.get("sender") == sender
    )


def send_reply(command: list[str], *, env: dict[str, str], timeout: float) -> None:
    """Run ``connect.sh send`` for a runtime that ACKs its delivery on return.

    Posted or held: done. Dropped by the Outbox: done as well, said on
    stderr, because a retried delivery would only meet the same 410. Any
    other failure raises ``CalledProcessError`` so the delivery is retried
    with the same operation id.
    """
    result = subprocess.run(command, env=env, check=False, timeout=timeout)
    if result.returncode == EXIT_DROPPED:
        print(
            "reply dropped by the Outbox (its approver discarded it or it "
            "expired); not sending it again",
            file=sys.stderr,
            flush=True,
        )
        return
    if result.returncode:
        raise subprocess.CalledProcessError(result.returncode, command)
