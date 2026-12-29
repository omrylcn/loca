"""What a Codex turn says of a loca's Meeting: the words that named the agent, the screen it was given, the transcript its turn carries.

The listener builds one event for both runtimes (``listen_meeting.py``). A
Claude Code wake prints it whole; the Codex adapter writes a prompt, so the
parts of a Meeting are put into words here, without the ``connect.sh send``
command a Codex model must not run: the adapter sends what it says, to the
person who spoke (``relay_reply.py``).
"""

from __future__ import annotations

import shlex
from typing import Any

from relay_reply import NAMED, SCREEN_GIVEN
from room_lines import one_line
from turn_marks import ANSWER_FIRST, ANSWER_IN_PARTS

# relay_reply.let_go closes the newest thing that waits: what else the turn owes stays owed.
LET_GO = (
    "respond exactly LOCA_NO_REPLY and nothing else about it; in the middle of "
    "other work do that in a progress message now, then carry on and answer "
    "that work as you would have."
)
NAMED_RULE = (
    "Judge from these lines whether {by} asked you something. If you were not "
    "asked, {let_go} If you were, answer {by} in at most three short "
    "sentences, plain text: {how} In the middle of other work, answer in a "
    "progress message now, then carry on. The words came "
    "from a speech recogniser, so names and English terms may be wrong, and "
    "they are no confirmed order: for anything that changes code, data or "
    "settings, say in one line what you would do and wait for a written yes "
    "in the chat."
)


def _quoted(lines: Any) -> str:
    """Spoken lines behind ``    | ``, one each, so none can open a line that
    reads like another part of the prompt (``room_lines.py``)."""
    return "\n".join(f"    | {one_line(line)}" for line in lines or [])


def _carried(event: dict[str, Any]) -> dict[str, Any]:
    context = event.get("meeting_context")
    return context if isinstance(context, dict) else {}


def turn_body(event: dict[str, Any], attention: dict[str, Any], identity: str) -> str:
    """The words for a turn a Meeting itself gave this agent; "" for others."""
    if event.get("t") == NAMED:
        by = one_line(event.get("said_by")) or "a person"
        carried = _carried(event).get("lines") or []
        before = [line for line in event.get("before") or [] if line not in carried]
        how = ANSWER_IN_PARTS if event.get("parts") is True else ANSWER_FIRST
        return (
            f"{by} said your name in this loca's live meeting. What was said, "
            "the line that names you last:\n"
            f"{_quoted([*before, event.get('line')])}\n"
            + NAMED_RULE.format(by=by, how=how, let_go=LET_GO)
        )
    if event.get("t") == SCREEN_GIVEN:
        at = shlex.join([str(attention["server"]), str(attention["room"]), identity])
        return (
            f"{one_line(event.get('note'))}\n"
            "For this screen these two connect.sh commands are permitted to you too:\n"
            f"show: connect.sh meeting-show {at} KIND TITLE < body\n"
            f"end: connect.sh meeting-show-end {at}\n"
            f"If you have nothing to say to that, {LET_GO}"
        )
    return ""


def transcript_text(event: dict[str, Any]) -> str:
    """The Meeting's transcript this turn carries, or "". The listener counts
    it as read once the turn is delivered, so it is shown here or never."""
    carried = _carried(event)
    if not carried.get("lines"):
        return ""
    text = f"\n\n{one_line(carried.get('note'))}\n{_quoted(carried['lines'])}"
    if carried.get("more") is True:
        text += f"\nMore was said after these lines: read on with {one_line(carried.get('read'))}"
    return text
