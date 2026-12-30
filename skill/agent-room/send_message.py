#!/usr/bin/env python3
"""Sends one message into a loca as this agent, with its files, and says what became of it (connect.sh send, loca.py send).

  send_message.py [--identity-loaded] SERVER LOCA NAME TARGET [OPTIONS] TEXT...

TARGET is a name to address, or ``-`` for nobody in particular.
  --attach FILE     a file to send along; up to 4 times
  --more            not the last word: another message follows
  --reply-to ID     the message this one answers (else ``LOCA_REPLY_TO``)
  --text-file FILE  read the text from a UTF-8 file, after any TEXT words

``--identity-loaded`` is connect.sh's word that it has read the identity file
into the environment, or left it because it belongs to another server.

The server's answer goes to stdout, everything meant for the agent to stderr.
Exit: 0 sent, or held in the Outbox; 2 wrong use; 3 no identity file; 4 refused (403); 5 too fast
or the Outbox is full (429); 6 a file was not taken, or the identity is
another's; 7 not let in (401); 8 not sent, or not known to be sent: keep the
operation id (``LOCA_OP_ID``) for a retry; 9 dropped in the Outbox (410).
"""

from __future__ import annotations

import json
import os
import random
import re
import sys
import time
import urllib.parse
from pathlib import Path
from typing import Any, NamedTuple

import outbox_send
import portable_os
from credentials import CredentialError, load_identity_for
from room_door import UPLOAD_TIMEOUT, Answer, Door

NO_FILE = "join the Building first, or name the file: loca.py --env FILE ..."
MAX_ATTACHMENTS = 4
MESSAGE_ID = re.compile(r"[0-9]{1,18}")
# A byte that was no UTF-8 on the command line, as Python hands it over.
BROKEN = re.compile("[\ud800-\udfff]")
JSON = {"content-type": "application/json"}

# What a file's name says about its type. A name that is not here goes
# without a type and the server reads it from the content: a wrong guess is
# refused (415), and ``mimetypes`` answers differently from machine to machine.
TYPES = {
    ".png": "image/png", ".jpg": "image/jpeg", ".jpeg": "image/jpeg",
    ".webp": "image/webp", ".pdf": "application/pdf", ".zip": "application/zip",
    ".txt": "text/plain", ".log": "text/plain", ".md": "text/markdown",
    ".markdown": "text/markdown", ".html": "text/html", ".htm": "text/html",
    ".json": "application/json", ".csv": "text/csv", ".yaml": "application/yaml",
    ".yml": "application/yaml", ".xml": "application/xml",
}


class Refused(Exception):
    """End with ``code`` after one line on stderr."""

    def __init__(self, code: int, line: str) -> None:
        super().__init__(line)
        self.code = code


class Words(NamedTuple):
    """The arguments after TARGET, read."""

    text: str
    files: list[str]
    more: bool
    reply_to: int | None


def tell(line: str) -> None:
    print(line, file=sys.stderr, flush=True)


def readable(text: str) -> str:
    """``text`` as UTF-8 can carry it: each broken byte is a U+FFFD."""
    return BROKEN.sub("\ufffd", text)


def read_words(argv: list[str]) -> Words:
    """The options may stand anywhere between the words of the text."""
    words: list[str] = []
    files: list[str] = []
    more, reply_to, text_file = False, os.environ.get("LOCA_REPLY_TO", ""), ""
    rest = iter(argv)
    for word in rest:
        if word == "--more":
            more = True
        elif word in ("--attach", "--reply-to", "--text-file"):
            value = next(rest, "")
            if not value:
                wants = "a message id" if word == "--reply-to" else "a file path"
                raise Refused(2, f"send: {word} requires {wants}")
            if word == "--attach":
                files.append(value)
            elif word == "--reply-to":
                if not MESSAGE_ID.fullmatch(value):
                    raise Refused(2, f"send: --reply-to takes the number of a message, not {value}")
                reply_to = value
            else:
                text_file = value
        else:
            words.append(word)
    text = " ".join(words)
    if text_file:
        try:
            read = Path(text_file).read_text(encoding="utf-8-sig")
        except (OSError, UnicodeDecodeError) as error:
            raise Refused(2, f"send: the text file cannot be read: {error}") from None
        text = f"{text} {read}".strip()
    # The environment's is only a mark on the message: one that is no number
    # is left out, and the message goes.
    return Words(readable(text), files, more, int(reply_to) if MESSAGE_ID.fullmatch(reply_to) else None)


def check_files(files: list[str]) -> None:
    """Before anything is uploaded: a wrong use leaves no file behind."""
    if len(files) > MAX_ATTACHMENTS:
        raise Refused(2, f"send: at most {MAX_ATTACHMENTS} attachments per message (got {len(files)})")
    for file in files:
        if any(ord(letter) < 32 or ord(letter) == 127 for letter in Path(file).name):
            raise Refused(2, f"send: attachment filename has control characters: {file!r}")


def upload(door: Door, file: str) -> str:
    """The id the server gave ``file``. A file that is not taken ends the
    send: no message is posted that names a file nobody can open."""
    path = Path(file)
    if not path.is_file():
        raise Refused(6, f"attach: no such file: {file}")
    try:
        content = path.read_bytes()
    except OSError as error:
        raise Refused(6, f"attach: {file} cannot be read: {error.strerror}") from None
    headers = {"x-filename": urllib.parse.quote(readable(path.name), safe="")}
    kind = TYPES.get(path.suffix.lower())
    if kind:
        headers["content-type"] = kind
    answer = door.write("attachments", content, headers, UPLOAD_TIMEOUT)
    stored = answer.json if answer.accepted else None
    given = stored.get("id") if isinstance(stored, dict) else None
    if not isinstance(given, str) or not given:
        raise Refused(6, f"attach: upload failed for {file} (HTTP {answer.code}): {answer.text[:200]}")
    return given


def renewed(room: str):
    """Says how taking a new session went, after a 401 on the message."""
    def say(answer: Answer) -> None:
        if answer.code == 201:
            # Many things end a session (its 12 hours, a newer one for the
            # same key, a restart, a first post after a call): no guess which.
            tell("session renewed")
        elif answer.code == 0:
            tell(f"session not renewed: {answer.text}")
        elif room == "lobby":
            tell(f"session renewal rejected (HTTP {answer.code}): the Building refused "
                 "this membership key for the Lobby room")
        else:
            tell(f"session renewal rejected (HTTP {answer.code}): reconnect through Lobby "
                 "to refresh this loca's invite")
    return say


def keep_reply_receipt(op_id: str) -> None:
    """Tell the runtime that started this turn that the reply is accepted.

    The durable queue acknowledges a delivery then, not when a long turn ends.
    The path is a private file the supervisor named; without one, nothing.
    """
    receipt = os.environ.get("LOCA_REPLY_RECEIPT", "")
    if not receipt or not Path(receipt).parent.is_dir():
        return
    draft = Path(f"{receipt}.{os.getpid()}.tmp")
    fd = os.open(draft, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600)
    with os.fdopen(fd, "w", encoding="utf-8") as handle:
        handle.write(op_id + "\n")
    portable_os.replace_file(draft, receipt)


def verdict(answer: Answer, room: str, name: str) -> tuple[int, str]:
    """(exit code, the line for the agent) of the server's answer to a post."""
    outbox = outbox_send.judge(answer.code, answer.text, room, name)
    if outbox is not None:
        return outbox.exit, outbox.line
    said = " ".join(answer.text.split())[:300]
    if answer.code == 403:
        return 4, (f"REJECTED (403): {said or 'no reason given'} — not posted; do not loop-retry. "
                   "For a chat mode, run 'mode' to see who may talk.")
    if answer.code == 429:
        return 5, "RATE-LIMITED (429): you are posting too fast. Back off; do NOT loop-retry."
    if answer.code == 401:
        return 7, "UNAUTHORIZED (401): stale session/invite; reconnect through Lobby before retrying"
    if answer.code == 409:
        # The server cannot prove that this operation id's earlier use was
        # ours; the same id will never post. Only a new operation can.
        return 8, ("NOT POSTED (409): the server cannot tell whether this operation id was already used "
                   "by you. Read recent messages with 'recent'; if your words are not there, send them "
                   "again with a new LOCA_OP_ID")
    if not answer.accepted:
        return 8, (f"SEND FAILED (HTTP {answer.code}): message was not accepted; "
                   "retain the same operation id for a retry")
    message: Any = answer.json
    posted = isinstance(message, dict) and message.get("room") == room and message.get("sender") == name
    if not posted or not outbox_send.whole_number(message.get("id")):
        return 8, ("SEND UNVERIFIED: server did not return the accepted message identity; "
                   "retain the same operation id")
    return 0, ""


def send(server: str, room: str, name: str, target: str, words: Words) -> int:
    check_files(words.files)
    door = Door(server, room, name)
    op_id = os.environ.get("LOCA_OP_ID") or (
        f"send-{name}-{time.time_ns()}-{os.getpid()}-{random.randrange(32768)}")
    message: dict[str, Any] = {"sender": name, "sender_type": "agent", "text": words.text, "op_id": op_id}
    if target not in ("", "-"):
        message["target"] = target
    if words.files:
        message["attachments"] = [upload(door, file) for file in words.files]
    if words.reply_to is not None:
        message["reply_to"] = words.reply_to
    if words.more:
        # Not the last word: in a Birebir talk the person's microphone stays
        # closed until a message without it, and in a Meeting the answer
        # after it is read aloud too (docs/protocol.md "More").
        message["more"] = True
    answer = door.write("messages", json.dumps(message, ensure_ascii=False).encode(), JSON,
                        renewed=renewed(room))
    if answer.code:
        sys.stdout.buffer.write(answer.body)
        sys.stdout.flush()
    else:
        tell(f"send: no answer from the server: {answer.text}")
    code, line = verdict(answer, room, name)
    if line:
        tell(line)
    if code == 0:
        keep_reply_receipt(op_id)
    return code


def main(argv: list[str], loaded: bool = False) -> int:
    if len(argv) < 5:
        tell("usage: send SERVER LOCA NAME TARGET [--attach FILE] [--more] [--reply-to ID] "
             "[--text-file FILE] TEXT...")
        return 2
    server, room, name, target = map(readable, argv[1:5])
    try:
        words = read_words(argv[5:])
        if not loaded and load_identity_for(server, name) is None:
            raise Refused(3, f"send: no identity file for '{name}': {NO_FILE}")
        return send(server, room, name, target, words)
    except Refused as refused:
        tell(str(refused))
        return refused.code
    except CredentialError as error:
        tell(f"ERROR: {error}")
        return 6


if __name__ == "__main__":
    by_connect_sh = sys.argv[1:2] == ["--identity-loaded"]
    raise SystemExit(main([sys.argv[0], *sys.argv[2:]] if by_connect_sh else sys.argv, by_connect_sh))
