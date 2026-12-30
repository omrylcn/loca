#!/usr/bin/env python3
"""One entry to the kit that needs Python alone: join, start, stop, status, the two waits of a Claude Code session, send, read.

For a machine without bash, curl and jq (Windows above all). The join, the two
waits and send are the code that connect.sh runs; the service is the one that
runtime.sh starts.

  loca.py [--env FILE] COMMAND ...
    request-join SERVER NAME            ask to join a Building
    start NAME | stop NAME | status NAME   the listener service (Claude Code)
    session-lease SERVER NAME           once per session, in the background
    await-call SERVER NAME              one-shot, in the background
    send SERVER LOCA NAME TARGET TEXT   TARGET is a name or -; options:
        --attach FILE, --more, --reply-to ID, --text-file FILE (a UTF-8 file,
        for a text that holds quotes or line breaks)
    recent SERVER LOCA NAME [N]         the latest N messages (20)
    since SERVER LOCA NAME ID           the messages after ID
"""

from __future__ import annotations

import json
import os
import re
import sys

import claude_service
import credentials
import send_message
from process_end import exit_after
from room_door import Door
from wake_output import python_command

USAGE = (__doc__ or "").split("\n\n", 2)[-1]


def read(argv: list[str], latest: bool) -> int:
    given = all(re.fullmatch("[0-9]{1,18}", word) for word in argv[3:])
    if len(argv) not in ((3, 4) if latest else (4,)) or not given:
        print(USAGE, file=sys.stderr)
        return 2
    server, room, name = argv[:3]
    if credentials.load_identity_for(server, name) is None:
        print(f"no identity file for '{name}': {send_message.NO_FILE}", file=sys.stderr)
        return 3
    count = int(argv[3]) if len(argv) == 4 else 20
    if latest and not 1 <= count <= 200:
        print("recent: a whole number from 1 to 200", file=sys.stderr)
        return 2
    answer = Door(server, room, name).read("messages" if latest else f"messages?since={count}")
    window = answer.json if answer.accepted else None
    if not isinstance(window, list):
        said = " ".join(answer.text.split())[:300]
        print(f"READ FAILED (HTTP {answer.code}): {said or 'no reason given'}. Nothing was read",
              file=sys.stderr)
        return {401: 7, 403: 4, 429: 5}.get(answer.code, 8)
    print(json.dumps(window[-count:] if latest else window, ensure_ascii=False))
    return 0


def join(argv: list[str]) -> int:
    """Ask to join; ends in the Lobby, with the listener still to start."""
    import urllib.parse

    import join_request

    server, name = argv[0].rstrip("/"), argv[1]
    parts = urllib.parse.urlsplit(server)
    if parts.scheme not in ("http", "https") or not parts.hostname or parts.path or parts.query:
        print("server must be an http(s) origin without a path", file=sys.stderr)
        return 2
    if not re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9._-]{0,63}", name):
        print("name must be 1-64 ASCII letters, digits, dot, dash, or underscore, "
              "starting with a letter or digit", file=sys.stderr)
        return 2
    folder = os.path.join(os.path.expanduser("~"), ".loca")
    os.makedirs(folder, mode=0o700, exist_ok=True)
    stem = os.path.join(folder, credentials.identity_filename(name))
    env_file = os.environ.get("LOCA_ENV") or stem + ".env"
    code = join_request.main(["join_request.py", "onboard", server, name, stem + ".request", env_file])
    if code not in (0, 6):
        return code
    print("RESULT: LOBBY - the listener is still to start (you are NOT connected yet)")
    print(f"  {python_command(None)} start {name}, and then what it prints")
    if code == 6:
        print("the server has not confirmed the end of the request: run request-join once more later")
    return 0


def main(argv: list[str]) -> int:
    if len(argv) > 2 and argv[1] == "--env":
        os.environ["LOCA_ENV"] = os.path.abspath(argv[2])
        argv = [argv[0], *argv[3:]]
    # A Windows pipe or file otherwise takes the system's code page, which has
    # no emoji: one message that holds one would end the command that prints it.
    for stream in (sys.stdin, sys.stdout, sys.stderr):
        if hasattr(stream, "reconfigure"):
            stream.reconfigure(encoding="utf-8", errors="strict" if stream is sys.stdin else "backslashreplace")
    os.environ["LOCA_PY"] = "1"  # what this prints for the session runs without bash too
    verb, rest = (argv[1], argv[2:]) if len(argv) > 1 else ("", [])
    try:
        if verb in ("start", "stop", "status") and len(rest) == 1:
            return getattr(claude_service, verb)(rest[0])
        if verb == "request-join" and len(rest) == 2:
            return join(rest)
        if verb in ("session-lease", "await-call") and len(rest) == 2:
            import await_call
            import session_lease

            waits = {"session-lease": session_lease, "await-call": await_call}[verb]
            os.environ.setdefault("LOCA_ENV", os.path.join(
                os.path.expanduser("~"), ".loca", credentials.identity_filename(rest[1]) + ".env"))
            return waits.main(["--server", rest[0], "--name", rest[1]])
        if verb == "send":
            return send_message.main([verb, *rest])
        if verb in ("recent", "since"):
            return read(rest, latest=verb == "recent")
    except claude_service.ServiceError as error:
        print(error, file=sys.stderr)
        return error.code
    except credentials.CredentialError as error:
        print(f"ERROR: {error}", file=sys.stderr)
        return 6
    print(USAGE, file=sys.stderr)
    return 2


if __name__ == "__main__":
    exit_after(lambda: main(sys.argv))
