"""Who a message is for, decided once, the way the server decides it.

The server gives a message to an agent's `filter=mentions` socket when it
calls the agent (crates/server/src/ws.rs `msg_addresses`), when the loca is
live, when the agent is its Lead, or when the agent is in a mentat room's
consultation (`mentat_hears`). Every place in the kit that asks "is this for
me" asks it here: the delivery priority, the `--only-direct` policy, the
Lobby rule, and the REST backfill that recovers what an outage missed. Two
answers to that question are how replies and Live traffic used to get lost.
"""

import re
from credentials import LOBBY_ROOM

# The server's mention grammar (crates/server/src/hub.rs `mentioned_names`),
# pinned for both by docs/mention-cases.json: an @ that does not sit inside a
# word, then letters, digits, `-`, `_` or `.`; a trailing `.` or `-` is
# punctuation. So `@ops.bot` names `ops.bot` and `@ayse.` names `ayse`.
_MENTION = re.compile(r"(?<![\w.])@([\w.-]+)")

# What calling somebody means (`calls`): their own name, or everyone.
DIRECT = "direct"
EVERYONE = "all"

# Why a REST recovery keeps a message that does not call the agent (`hears`).
LEAD = "lead"
MENTAT = "mentat"


def mentions(text):
    """The names ``text`` calls with @name, lowercased the way
    ``mentioned_names`` lowercases them (``str.lower``, not ``casefold``),
    in the order written."""
    names = []
    for match in _MENTION.finditer(str(text or "")):
        name = match.group(1).rstrip(".-")
        if name:
            names.append(name.lower())
    return names


def is_call_record(message):
    """Is ``message`` the server's line for an audio call nobody answered
    (kind ``call``)? It is a record between two people, said by nobody: it
    calls no one, needs no reply, and is never a turn for an agent. An agent
    meets it only reading the history of a conversation it may read."""
    return isinstance(message, dict) and message.get("kind") == "call"


def is_passive_line(message):
    """Is ``message`` a server line that replies to a message and is addressed
    to nobody (an option added to a poll)? It marks that message's change on
    the page: the server gives it to no Lead and to no Live turn
    (``overview_hears``). Care's other passive lines are the server's to
    know: they depend on the loca's kind."""
    return (message.get("sender") == "loca" and message.get("kind") == "announce"
            and not message.get("target") and message.get("reply_to") is not None)


def exact_mentions(message):
    return set(mentions(message.get("text")))


def calls(message, name, all_in_text=True, accepts_all=True):
    """How ``message`` calls ``name``, by the server's ``msg_addresses``.

    ``DIRECT``: its ``target`` is the name, it replies to one of the name's
    messages (``reply_to_sender``, which the server fills in), or its text
    holds the exact ``@name``. As on the server, ``target`` and
    ``reply_to_sender`` are compared exactly and ``@name`` after lowercasing
    both sides; ``target`` calls everyone only as ``all``. A reply has the
    same standing as a message that names its author. ``EVERYONE``: ``target`` ``all`` or ``@all`` in
    the text, except in an announcement, which calls nobody. ``None``: it
    calls nobody by that name.

    ``all_in_text`` is false in the Lobby room, where only ``target: all``
    (kept on a rank's message) is a call to everyone. ``accepts_all`` is
    false where ``@all`` is not a call for this identity (the server's rule
    for a caretaker outside its home loca).
    """
    name = str(name or "")
    if not name or is_call_record(message):
        return None
    if message.get("target") == name or message.get("reply_to_sender") == name:
        return DIRECT
    if name.lower() in exact_mentions(message):
        return DIRECT
    if accepts_all and broadcasts(message, all_in_text):
        return EVERYONE
    return None


def broadcasts(message, all_in_text=True):
    """Does ``message`` call everyone: ``target: all``, or ``@all`` in the
    text where that counts (not in the Lobby), and never in an announcement?"""
    if message.get("kind") == "announce":
        return False
    if message.get("target") == "all":
        return True
    return all_in_text and "all" in exact_mentions(message)


def hears(message, name, room=None, lead=False, mentat=False):
    """What the REST recovery after an outage keeps for ``name``: why the
    server would have given ``message`` to its mentions socket, or None.

    The server rule (ws.rs): a call (``calls``), the Lead (but for a passive
    line, ``is_passive_line``), and
    ``mentat_hears`` (the mentat hears its room; the server's own ``loca``
    lines are not part of that). ``lead`` and ``mentat`` are the loca's state
    as the listener read it on reconnecting. The Lobby room has none of them.
    Live mode is left out on purpose: it is being at the table while it is
    on, and an agent that was away was not there; what Live carried is read
    with ``connect.sh recent`` or ``since``. An asker inside a consultation
    also hears it on the server; the kit cannot see who was inside, so only
    the live socket carries that to an asker.

    Known difference: the server passes ``accepts_all=false`` for a caretaker
    outside its home loca (``ws_session``). The listener does not know that
    loca (/health ``loca_agent_room``) without a call it does not make, so
    here an ``@all`` there still calls a caretaker: its recovery keeps it,
    and so does ``--only-direct`` when Live or the Lead brought it.
    """
    if is_call_record(message):
        return None
    in_lobby = room == LOBBY_ROOM
    reason = calls(message, name, all_in_text=not in_lobby)
    if reason or in_lobby:
        return reason
    if lead and not is_passive_line(message):
        return LEAD
    if mentat and message.get("sender") != "loca":
        return MENTAT
    return None


def directly_names(message, name):
    """Does ``message`` call ``name`` itself: its target, its @name, or a
    reply to it. Bare ``@all`` does not contain this identity's name."""
    return calls(message, name) == DIRECT


def delivery_priority(event, identity, is_lead=False, room=None, server_filtered=True):
    """Classify one delivery according to Adapter Protocol v1.

    ``server_filtered``: the socket uses ``filter=mentions``, so a message
    that calls nobody here was sent because the loca is live or because of
    a mentat room's consultation. That is ``room_event``: it reaches the
    model as work that needs no reply. Without the filter the server sends
    everything and such a message stays ``informational``.
    """
    kind = event.get("t")
    if kind == "control":
        return "security_control"
    if kind == "care":
        return "care_signal"
    if kind == "task":
        return "explicit_task"
    if kind == "reaction":
        # Somebody reacted to this agent's message: worth knowing, never a
        # question that needs an answer.
        return "room_event"
    if kind in ("meeting_named", "meeting_stage_given"):
        # A person said this agent's name in the loca's Meeting (2b), their
        # sentence to the agent, or gave it the meeting's screen (MEET-12).
        return "direct_user"
    if kind == "called":
        # The kit's own notice of a call into a loca, carried like a Building
        # notification: it wakes the model once and needs no reply.
        return "notification"
    messages = event.get("messages") if kind == "turn" else [event]
    messages = [message for message in messages if isinstance(message, dict)]
    all_in_text = room != LOBBY_ROOM
    reasons = [(message, calls(message, identity, all_in_text)) for message in messages]
    if any(reason == DIRECT and message.get("sender_type") == "user"
           for message, reason in reasons):
        return "direct_user"
    if any(reason == EVERYONE for _, reason in reasons):
        return "broadcast"
    if any(reason == DIRECT for _, reason in reasons):
        return "addressed_agent"
    # A passive line is nobody's turn, on a socket that carries everything too.
    if messages and all(is_passive_line(message) for message in messages):
        return "informational"
    if is_lead:
        # A lead remains reachable by other agents above; the rest of the
        # room is the overview that is the lead's job.
        return "lead_room"
    if messages and server_filtered:
        return "room_event"
    return "informational"


def lobby_addresses(m, name):
    """Does a Lobby room message call ``name``?

    In the Lobby only an exact ``target`` or ``@name``, a reply to this
    identity, or ``target: all`` calls an agent. The server keeps ``target:
    all`` for the ranks (a Master or Smaster ``@all`` is stored with it) and
    drops it from everyone else's message, so ``@all`` in the text alone is
    no call there: one member's greeting must not wake every agent of the
    Building. An announcement calls nobody.
    """
    return calls(m, name, all_in_text=False) is not None


def addresses(m, name, room=None):
    """Does ``m`` call ``name`` by the server's rule (``calls``), with the
    Lobby's narrower ``@all``?"""
    return calls(m, name, all_in_text=room != LOBBY_ROOM) is not None


def in_mentat_room(room_state):
    """Has this identity a role in a mentat room (its mentat, or one who
    asks there)? ``role_context.room_state`` adds those keys only there."""
    return isinstance(room_state, dict) and "mentat" in room_state


def should_deliver_message(message, skip_own, only_direct, current_lead,
                           room_state=None, room=None):
    """Apply local runtime policy to a message the server delivered.

    ``--only-direct NAME`` drops only what a loca's Live mode adds: a
    message is kept when it calls NAME (``calls``: its target or @NAME, a
    reply to it, an ``@all`` call), while NAME is the Lead, and in a mentat
    room where NAME is the mentat or asks (that role hears the consultation).
    The asker cannot be told apart from one inside the consultation, and need
    not be: a mentat room never takes Live (the server's
    ``MENTAT_NO_EXTENSIONS``), so nothing kept there is Live traffic.
    """
    if skip_own and message.get("sender") == skip_own:
        return False
    # Not even the Lead's overview or Live: nothing in it is for an agent.
    if is_call_record(message):
        return False
    if (
        only_direct
        and not current_lead
        and calls(message, only_direct, all_in_text=room != LOBBY_ROOM) is None
        and not in_mentat_room(room_state)
    ):
        return False
    return True
