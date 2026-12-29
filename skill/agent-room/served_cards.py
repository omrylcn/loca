"""The cards the server serves for a loca (`GET /rooms/<id>/cards`), added to the role state the listener compares.

The server embeds the kit's cards and serves those that apply to this
identity where it sits. With them in the state, ``role_context.packet``
gives the server's text (it wins over the kit's own) and a card for an
extension this kit does not know. A server that never served any (an older
one) leaves the kit's own cards; a read that fails later takes nothing away
that still holds (``after_a_failed_read``), and is made once more before a
turn is given (``read_again``). Stdlib only.
"""
from __future__ import annotations

import http.client
import json
import sys
import time
import urllib.error
import urllib.request
from urllib.parse import parse_qs, quote, urlparse

import role_context

# Per loca: the role state of the last read that worked, and its cards.
LAST: dict = {}

# Per loca: the time, name and socket URL of a read that failed for a reason
# that may pass. A refusal is no such reason: an older server, or a loca
# whose fence keeps the route out (a direct message).
UNREAD: dict = {}
REFUSALS = (403, 404)
AGAIN_AFTER_SECS = 10

# The most of an answer that is read; a longer one is refused whole.
MAX_ANSWER_BYTES = 256 * 1024


def room_headers(room: str) -> dict:
    """The loca's own credentials, as the listener's other reads send them."""
    from credentials import token_for_room
    from listen_state import session_for_room

    headers = {}
    token = token_for_room(room)
    if token:
        headers["x-room-token"] = token
    session = session_for_room(room)
    if session:
        headers["x-session-token"] = session
    return headers


def _place(wurl: str) -> tuple[str, str]:
    """The REST origin and the loca of a listener's socket URL."""
    u = urlparse(wurl)
    room = parse_qs(u.query).get("room", ["general"])[0]
    scheme = "https" if u.scheme == "wss" else "http"
    return f"{scheme}://{u.hostname}:{u.port or (443 if u.scheme == 'wss' else 80)}", room


def fetch(wurl: str, name: str) -> dict | None:
    """``{id: {title, body, version, lost}}`` in the server's order, or None
    when the server serves no cards (an older one) or cannot be read."""
    origin, room = _place(wurl)
    request = urllib.request.Request(
        f"{origin}/rooms/{quote(room, safe='')}/cards?name={quote(str(name or ''), safe='')}",
        headers=room_headers(room),
    )
    try:
        with urllib.request.urlopen(request, timeout=5) as response:
            answer = response.read(MAX_ANSWER_BYTES + 1)
        if len(answer) > MAX_ANSWER_BYTES:
            raise ValueError(f"longer than {MAX_ANSWER_BYTES} bytes")
        cards = role_context.served_from_list(json.loads(answer.decode()))
        if cards is None:
            raise ValueError("not a list of cards")
        UNREAD.pop(room, None)
        return cards
    except (OSError, ValueError, RecursionError, http.client.HTTPException) as error:
        sys.stderr.write(f"[{room}] the server's cards could not be read ({error})\n")
        if isinstance(error, urllib.error.HTTPError) and error.code in REFUSALS:
            UNREAD.pop(room, None)
        else:
            UNREAD[room] = (time.monotonic(), name, wurl)
        return None


def after_a_failed_read(state: dict, last_state: dict, last_cards: dict) -> dict:
    """What applies in ``state`` when only the cards served in ``last_state``
    are at hand: those that still hold, and the kit's own for what came on
    since. Whether one holds is the manifest's rule; where that rule says
    nothing (a card this kit does not know, or one the server served against
    it), the card holds while the extension of its id is on, and is kept
    when it names none."""
    known = {card["id"] for card in role_context.load_manifest()}
    had = role_context.kit_cards(last_state)
    cards = {}
    for card_id, own in role_context.kit_cards(state).items():
        if card_id in last_cards:
            cards[card_id] = last_cards[card_id]
        elif card_id not in had:
            cards[card_id] = own
    for card_id, card in last_cards.items():
        ruled = card_id in known and card_id in had
        went_off = card_id in last_state["extensions"] and card_id not in state["extensions"]
        if not ruled and not went_off:
            cards.setdefault(card_id, card)
    return cards


def room_state(settings, name, wurl):
    """``role_context.room_state`` with the cards that apply (``served``)
    when ``wurl`` names a loca socket and the server serves, or served, any."""
    state = role_context.room_state(settings, name)
    return _with_cards(state, name, wurl) if wurl else state


def read_again(room, state):
    """``state`` of ``room`` as it is to be told on a turn: with the cards of
    one more read when the last one failed a while ago."""
    at, name, wurl = UNREAD.get(room, (None, None, None))
    if at is None or time.monotonic() - at < AGAIN_AFTER_SECS:
        return state
    return _with_cards({key: value for key, value in state.items() if key != "served"}, name, wurl)


def _with_cards(state, name, wurl):
    room = _place(wurl)[1]
    cards = fetch(wurl, name)
    if cards is not None:
        LAST[room] = (state, cards)
    elif room in LAST:
        last_state, cards = LAST[room]
        if last_state != state:
            try:
                cards = after_a_failed_read(state, last_state, cards)
            except (OSError, ValueError, KeyError) as error:
                # The kit's own files are being replaced under a running listener.
                # The last served cards stand until a read works.
                sys.stderr.write(f"[{room}] the kit's cards could not be read ({error})\n")
    else:
        return state
    return {**state, "served": cards}
