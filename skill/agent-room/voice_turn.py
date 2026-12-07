"""The voice-turn paragraph: what an agent is told when a person spoke the message it answers.

A person calling their agent in a Birebir speaks, and Loca marks that
message ``"voice": true`` (docs/protocol.md "Spoken"). Their answer is read
aloud to them, so a turn holding such a message asks for a short spoken
answer. Turns without one get nothing, and spend no tokens on it.
"""

from __future__ import annotations

from typing import Any

PARAGRAPH = (
    "Voice turn: the person is listening, not reading. Answer in one or two "
    "short spoken sentences, in the language they spoke: no code, tables, "
    "lists, links or markdown. If you must run tools first, say in one "
    "sentence what you are about to do, then do it. Offer details instead of "
    "writing them. If they ask for something in writing, write it in the chat "
    "and say in one sentence that it is there."
)


def spoken(event: Any) -> bool:
    """Does this delivered event (one message, or a turn of several) hold a
    message the person spoke?"""
    if not isinstance(event, dict):
        return False
    messages = event.get("messages") if event.get("t") == "turn" else [event]
    return any(isinstance(m, dict) and m.get("voice") is True for m in messages or [])


def voice_text(event: Any) -> str:
    """The paragraph, set apart, for a spoken turn; nothing otherwise."""
    return f"\n\n{PARAGRAPH}" if spoken(event) else ""
