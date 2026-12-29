"""Which message an agent's reply answers: the last server-verified person's message of its turn, else the last with a sender.

One rule for both runtimes. The Codex adapter addresses its relay to that
message's sender and sends ``LOCA_REPLY_TO`` with its id; a Claude Code wake
prints, per turn, the ``connect.sh send`` command that does the same. The
Codex relay stores both (``RelayAddress``) when the relay is created. A
message whose writer the server did not verify (no ``sender_principal``) is
never preferred as a person's, whatever its ``sender_type`` says
(references/authority.md). ``reply_to`` is display only: it exempts nothing
from the Outbox or any other rule.

A person's message to the agent is owed a reply. A name said in a Meeting may
be no question at all and a screen given asks for none, so neither is owed
one, and neither takes the answer a Codex turn has for a message that called
the agent, whoever wrote it.
"""

from __future__ import annotations

import json
from typing import Any, Iterable, NamedTuple

NAMED = "meeting_named"
SCREEN_GIVEN = "meeting_stage_given"
# What the listener calls a message that calls the agent (listen_addressing.py).
CALLS = ("direct_user", "addressed_agent", "broadcast", "explicit_task")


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
    if event.get("t") == NAMED:
        return [{"t": NAMED, "sender": event.get("said_by"),
                 "sender_type": "user", "sender_principal": event.get("said_by_principal")}]
    if event.get("t") == SCREEN_GIVEN:
        return [{"t": SCREEN_GIVEN, "sender": event.get("given_by"),
                 "sender_type": "user", "sender_principal": event.get("given_by_principal")}]
    if event.get("t") == "turn":
        return [m for m in event.get("messages") or [] if isinstance(m, dict)]
    return [event] if event.get("t", "msg") == "msg" else []


def reply_owed(record: dict[str, Any], priority: str) -> bool:
    """Whether this delivery must be answered: what the record says itself,
    else a person's direct call that is a message."""
    explicit = record.get("reply_required")
    if isinstance(explicit, bool):
        return explicit
    return priority == "direct_user" and not of_meeting(record["event"])


def of_meeting(event: dict[str, Any]) -> bool:
    """A name said or a screen given in a Meeting: no message."""
    return event.get("t") in (NAMED, SCREEN_GIVEN)


def _event(attention: dict[str, Any]) -> dict[str, Any]:
    return json.loads(str(attention["event_json"]))


def relay_address(attentions: Iterable[dict[str, Any]]) -> RelayAddress:
    """Whom a relay for these Codex attentions addresses, and what it answers."""
    return address_of(answered(m for each in attentions for m in event_messages(_event(each))))


def answer_address(attentions: list[dict[str, Any]], unanswered: set[str]) -> RelayAddress:
    """The address of a turn's final answer. While a message among them that
    called the agent has no answer yet, it goes to a message's writer and not
    to a person who said the agent's name meanwhile."""
    messages = [a for a in attentions if not of_meeting(_event(a))]
    waits = any(a["priority"] in CALLS and a["attention_id"] in unanswered for a in messages)
    return relay_address(messages if waits else attentions)


def let_go(attentions: list[dict[str, Any]], unanswered: set[str], ended: bool) -> list[str]:
    """What the model lets go of with LOCA_NO_REPLY. Where a name said or a
    screen given waits and the turn goes on (not ``ended``), it is about the
    newest thing that waits: the rest of the turn keeps its answer."""
    waiting = [a for a in attentions if a["attention_id"] in unanswered]
    newest_alone = not ended and any(of_meeting(_event(a)) for a in waiting)
    return [str(a["attention_id"]) for a in (waiting[-1:] if newest_alone else waiting)]
