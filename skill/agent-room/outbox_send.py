"""Reads the server's Outbox answers for the kit: held is done, dropped is never sent again, full means wait.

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

import json
import subprocess
import sys
from typing import Any, NamedTuple

# What sending exits with: held, an answer that cannot be trusted, a full
# Outbox, and a dropped message (410).
EXIT_HELD = 0
EXIT_UNVERIFIED = 8
EXIT_FULL = 5
EXIT_DROPPED = 9


class Verdict(NamedTuple):
    """What an Outbox answer means for the sender: the exit code and the line."""

    exit: int
    line: str


def whole_number(number: Any) -> int:
    """A JSON number that is whole and above zero, else 0. 12.0 is 12: JSON
    knows no difference, and an answer another reader takes is not refused."""
    if isinstance(number, bool) or not isinstance(number, (int, float)):
        return 0
    return int(number) if number > 0 and number == number // 1 else 0


def as_json(body: str | bytes) -> Any:
    """What a body says in JSON, or None when it is not JSON (a proxy's page)."""
    try:
        said = json.loads(body)
    except ValueError:
        said = None
    return said


def judge(code: int, body: str, room: str, name: str) -> Verdict | None:
    """The verdict on the server's answer to a post, or None when it is not
    an Outbox answer. ``room`` may be empty when the caller does not know the
    loca (care-answer)."""
    answer = as_json(body)
    if not isinstance(answer, dict):
        answer = {}
    hold = whole_number(answer.get("hold_id"))
    if code == 202:
        if not (answer.get("held") is True and hold and answer.get("sender") == name
                and room in ("", answer.get("room"))):
            return Verdict(EXIT_UNVERIFIED, (
                "SEND UNVERIFIED (202): the server did not return this message's held receipt; "
                "retain the same operation id"))
        approver = "@" + (answer.get("approver") or "your approver")
        if answer.get("approver_is_master") is True:
            approver += " (the Master)"
        return Verdict(EXIT_HELD, (
            f"HELD (202): your message waits in your Outbox for {approver}'s approval (hold {hold}); "
            "it is not in the loca yet. Do NOT send it again or reword it to get it through. "
            "The outcome comes as an 'Outbox:' notice on a later turn."))
    if code == 410 and answer.get("dropped") is True:
        outcome = ("it expired after 24 hours without a decision" if answer.get("outcome") == "expired"
                   else "your approver discarded it")
        return Verdict(EXIT_DROPPED, (
            f"NOT SENT (410): this message waited in your Outbox (hold {hold or '?'}) and {outcome}. "
            "It will never be sent; do NOT send it again, under this or a new operation id."))
    if code == 429 and "outbox is full" in body:
        return Verdict(EXIT_FULL, (
            "OUTBOX FULL (429): nothing was sent; 50 of your messages already wait for your approver. "
            "Wait for their decisions (an 'Outbox:' notice for each) before you send more; do NOT loop-retry."))
    return None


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


def main(argv: list[str]) -> int:
    """``CODE ROOM NAME`` with the server's body on stdin, for connect.d/outbox.sh:
    the line goes to stderr, the exit code to stdout. Status 1: not an Outbox answer."""
    if len(argv) != 4 or not argv[1].isdigit():
        print("usage: outbox_send.py CODE ROOM NAME < BODY", file=sys.stderr)
        return 2
    verdict = judge(int(argv[1]), sys.stdin.buffer.read().decode("utf-8", "replace"), argv[2], argv[3])
    if verdict is None:
        return 1
    print(verdict.line, file=sys.stderr)
    sys.stdout.write(str(verdict.exit))
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv))
