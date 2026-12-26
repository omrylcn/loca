"""Which message an agent's reply answers: the last server-verified person's message of its turn, else the last with a sender.

One rule for both runtimes. The Codex adapter addresses its relay to that
message's sender and sends ``LOCA_REPLY_TO`` with its id; a Claude Code wake
prints, per turn, the ``connect.sh send`` command that does the same. The
Codex relay stores both (``RelayAddress``) when the relay is created. A
message whose writer the server did not verify (no ``sender_principal``) is
never preferred as a person's, whatever its ``sender_type`` says
(references/authority.md). ``reply_to`` is display only: it exempts nothing
from the Outbox or any other rule.
"""

from __future__ import annotations

from typing import Any, Iterable, NamedTuple


class RelayAddress(NamedTuple):
    """Whom a reply addresses and which message it answers, worked out
    together from one answered message and stored with a Codex relay."""

    target: str
    reply_to: int | None


def answered(messages: Iterable[dict[str, Any]]) -> dict[str, Any] | None:
    """The message a reply answers, from the turn's messages in order."""
    fallback = None
    for message in reversed(list(messages)):
        if not isinstance(message, dict) or not str(message.get("sender") or "").strip():
            continue
        if message.get("sender_type") == "user" and message.get("sender_principal"):
            return message
        fallback = fallback or message
    return fallback


def target_of(message: dict[str, Any] | None) -> str:
    """Whom the reply addresses: the answered message's sender, or "-"."""
    return str(message.get("sender")).strip() if message else "-"


def reply_to_of(message: dict[str, Any] | None) -> int | None:
    """The answered message's id, when it is a room message with one."""
    if not message or message.get("t", "msg") != "msg":
        return None
    message_id = message.get("id")
    return message_id if type(message_id) is int and message_id > 0 else None


def address_of(message: dict[str, Any] | None) -> RelayAddress:
    """The address of a reply to ``message`` (from ``answered``)."""
    return RelayAddress(target_of(message), reply_to_of(message))


def event_messages(event: Any) -> list[dict[str, Any]]:
    """The room messages one delivered event holds (a turn's, or itself).
    A name said in a Meeting (``meeting_named``) holds its speaker's line, and
    a Meeting's screen given (``meeting_stage_given``) the person who gave it:
    a reply addresses that person and answers no message id."""
    if not isinstance(event, dict):
        return []
    if event.get("t") == "meeting_named":
        return [{"t": "meeting_named", "sender": event.get("said_by"),
                 "sender_type": "user", "sender_principal": event.get("said_by_principal")}]
    if event.get("t") == "meeting_stage_given":
        return [{"t": "meeting_stage_given", "sender": event.get("given_by"),
                 "sender_type": "user", "sender_principal": event.get("given_by_principal")}]
    if event.get("t") == "turn":
        return [m for m in event.get("messages") or [] if isinstance(m, dict)]
    return [event] if event.get("t", "msg") == "msg" else []

