"""Speaks HTTP to one loca as this agent: its invite, a session taken with it and renewed once, and no other credential.

Python's half of what connect.sh does with ``use_loca`` and
``_renew_session``. An invite opens a read. A write also carries a session,
taken with that same invite and kept in the identity file, because the server
keeps sessions in memory: a restart, twelve hours or a newer session ends one,
and a call into a loca brings an invite and no session. The Lobby room is
opened by the membership key instead, and its session is a Building session.
"""

from __future__ import annotations

import http.client
import json
import os
import sys
import urllib.error
import urllib.parse
import urllib.request
from collections.abc import Callable
from typing import Any, NamedTuple

import credentials
from outbox_send import as_json

TIMEOUT = 10.0
# A server may be set to take files of hundreds of MB (ATTACHMENT_MAX_BYTES).
UPLOAD_TIMEOUT = 600.0


class Answer(NamedTuple):
    """What the server said; ``code`` 0 means that it said nothing."""

    code: int
    body: bytes

    @property
    def accepted(self) -> bool:
        return 200 <= self.code < 300

    @property
    def text(self) -> str:
        return self.body.decode("utf-8", "replace")

    @property
    def json(self) -> Any:
        """The body as JSON, or None when it is not JSON."""
        return as_json(self.body)


class _StayHere(urllib.request.HTTPRedirectHandler):
    """A redirect is an answer like any other: following it would hand this
    agent's credentials to the address it names."""

    def redirect_request(self, *_args: Any) -> None:
        return None


class _NoGuess(urllib.request.BaseHandler):
    """Drops the type urllib gives a body that came without one (a form's):
    the server reads the type from the content, and refuses a wrong one."""

    handler_order = 900  # after the handler that adds it

    def http_request(self, request: urllib.request.Request) -> urllib.request.Request:
        request.unredirected_hdrs.pop("Content-type", None)
        return request

    https_request = http_request


_opener = urllib.request.build_opener(_StayHere, _NoGuess)


def ask(method: str, url: str, headers: dict[str, str] | None = None,
        body: bytes | None = None, timeout: float = TIMEOUT) -> Answer:
    """One request, sent to this address only and answered as it is."""
    request = urllib.request.Request(url, data=body, headers=headers or {}, method=method)
    try:
        try:
            answer = _opener.open(request, timeout=timeout)
        except urllib.error.HTTPError as refusal:
            answer = refusal  # a refusal is an answer, read like any other
        with answer:
            return Answer(answer.code, answer.read())
    except (OSError, http.client.HTTPException) as error:
        # URLError, a timeout, a dropped connection, an answer cut in the middle
        reason = getattr(error, "reason", error)
        return Answer(0, str(reason).encode("utf-8", "replace"))
    except ValueError:
        # Its own words may hold the header, and so the key.
        return Answer(0, b"the server's address (http:// or https:// first) or a credential is not one "
                         b"that HTTP can carry")


def room_path(room: str) -> str:
    """A loca's name as one URL path part: it may hold spaces and any letter."""
    return urllib.parse.quote(room, safe="", errors="replace")


class Door:
    """One loca's door on ``server``, as agent ``name``. The identity file
    must be loaded already (``credentials.load_local_env``)."""

    def __init__(self, server: str, room: str, name: str) -> None:
        credentials.validate_server_scope(server)
        self.server = server.rstrip("/")
        self.room = room
        self.name = name
        self.lobby = room == credentials.LOBBY_ROOM
        self.key = credentials.token_for_room(room).strip()
        self.session = self._kept_session()

    def _kept_session(self) -> str:
        """The session in the identity file, if it is one for this loca.

        A file from before ``LOCA_SESSION_LOCA`` was kept does not say whose
        session it holds; it is trusted only while there is one loca invite.
        """
        if self.lobby:
            return os.environ.get("LOCA_LOBBY_SESSION", "")
        session = os.environ.get("LOCA_SESSION", "")
        owner = os.environ.get("LOCA_SESSION_LOCA", "")
        if owner:
            return session if owner == self.room else ""
        invites = [key for key, value in os.environ.items()
                   if key.startswith("DAVET_") and value]
        return session if len(invites) <= 1 else ""

    def _headers(self) -> dict[str, str]:
        headers = {}
        if self.key:
            headers["x-room-token"] = self.key
        if self.session:
            headers["x-session-token"] = self.session
        return headers

    def take_session(self) -> Answer:
        """Take a new session with this loca's invite and keep it. Only 201
        means that there is one."""
        body: dict[str, str] = {"name": self.name, "kind": "agent"}
        if not self.lobby:
            body["loca"] = self.room
        answer = ask("POST", f"{self.server}/sessions",
                     {"x-room-token": self.key, "content-type": "application/json"},
                     json.dumps(body).encode())
        taken = answer.json if answer.code == 201 else None
        token = taken.get("session_token") if isinstance(taken, dict) else None
        if isinstance(token, str) and token:
            self.session = token
            self._keep(token)
        elif answer.code == 201:
            return Answer(0, b"the answer holds no session")
        return answer

    def _keep(self, token: str) -> None:
        updates: dict[str, str | None] = (
            {"LOCA_LOBBY_SESSION": token} if self.lobby
            else {"LOCA_SESSION": token, "LOCA_SESSION_LOCA": self.room})
        os.environ.update({key: value for key, value in updates.items() if value})
        path = os.environ.get("LOCA_ENV", "")
        if not path or not os.path.isfile(path):
            return
        try:
            credentials.update_env_values(path, updates)
        except (OSError, credentials.CredentialError) as error:
            # It opens this message all the same; the next one takes another.
            print(f"the new session could not be kept in {path}: {error}", file=sys.stderr)

    def write(self, part: str, body: bytes, headers: dict[str, str],
              timeout: float = TIMEOUT,
              renewed: Callable[[Answer], None] = lambda _answer: None) -> Answer:
        """POST to ``/rooms/<loca>/<part>``; after a 401, once more with a new
        session. ``renewed`` hears how taking that session went."""
        if not self.session and self.key and not self.lobby:
            self.take_session()
        url = f"{self.server}/rooms/{room_path(self.room)}/{part}"
        answer = ask("POST", url, {**self._headers(), **headers}, body, timeout)
        if answer.code != 401 or not self.key:
            return answer
        before = self.session
        self.session = ""
        taken = self.take_session()
        renewed(taken)
        if not self.session:
            self.session = before
            return answer
        return ask("POST", url, {**self._headers(), **headers}, body, timeout)

    def read(self, part: str) -> Answer:
        """GET ``/rooms/<loca>/<part>``: the invite opens a read by itself."""
        headers = {"x-room-token": self.key} if self.key else {}
        return ask("GET", f"{self.server}/rooms/{room_path(self.room)}/{part}", headers)
