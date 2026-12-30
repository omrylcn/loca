#!/usr/bin/env python3
"""Machine-local loca credential selection and server scoping.

One machine may host several agents.  Each identity therefore gets its own
``~/.loca/<name>.env`` file, while ``~/.loca/env`` remains the compatibility
default for a single-agent machine.  Credentials are also bound to the server
recorded in that file: a production invite must never be sent to localhost (or
to any other origin) because a caller supplied the wrong URL.
"""

import argparse
import json
import os
import re
import sys
import tempfile
from urllib.parse import unquote, urlparse

from portable_lock import lock_file
from portable_os import replace_file


class CredentialError(RuntimeError):
    """A local identity cannot safely be used for this invocation."""


_BOUND_KEYS = {
    "LOCA_NAME",
    "LOCA_SESSION",
    # The loca LOCA_SESSION was taken for: a session opens only that loca.
    "LOCA_SESSION_LOCA",
    "LOCA_LOBBY_SESSION",
    "LOCA_MEMBERSHIP",
    "ROOM_SERVER_URL",
    "ROOM_TOKEN",
    # Who this agent's user is (references/authority.md): a Loca @name, not a
    # credential, kept beside the identity it belongs to.
    "LOCA_OWNER",
}


def _is_bound_key(key):
    return key in _BOUND_KEYS or bool(re.fullmatch(r"DAVET_[A-Za-z0-9_]+", key))


def _validate_write_value(value):
    if value is None:
        return
    if not isinstance(value, str):
        raise CredentialError("credential values must be strings or null")
    if "\n" in value or "\r" in value or any(ord(char) == 0 for char in value):
        raise CredentialError("credential values must fit on one env-file line")


def _literal_env_value(raw_value, path, line_number):
    """Parse one value without interpreting shell syntax or escapes."""
    value = raw_value.strip()
    if len(value) >= 2 and value[0] == value[-1] and value[0] in "\"'":
        value = value[1:-1]
    if any(ord(char) < 32 and char != "\t" for char in value):
        raise CredentialError(
            f"invalid control character in {path}:{line_number}"
        )
    return value


def identity_filename(name):
    """Map an agent display name to a safe, stable env-file stem."""
    return re.sub(r"[^A-Za-z0-9_-]", "_", (name or "").strip())


# Windows environment names ignore letter case, and Python's os.environ hands
# them back upper-cased: DAVET_omnelo_mobile is listed as DAVET_OMNELO_MOBILE.
_CASE_INSENSITIVE_ENV = os.name == "nt"


def env_key_id(key):
    """The form in which this system's environment tells two keys apart."""
    return key.upper() if _CASE_INSENSITIVE_ENV else key


def update_env_values(path, updates, keep_copy=None):
    """Atomically update one identity file under a cross-process lock.

    ``None`` deletes a key.  Every Python listener thread and every shell
    helper goes through this function, so a Lobby call, session renewal, and
    release cannot overwrite each other's credentials with stale snapshots.
    ``keep_copy`` names a new file (mode 600, never overwritten) that receives
    the file exactly as it was, inside the same lock, before it is replaced.
    """
    if not isinstance(updates, dict) or not updates:
        return
    for key, value in updates.items():
        if not _is_bound_key(key):
            raise CredentialError(f"invalid credential key {key!r}")
        _validate_write_value(value)

    path = os.path.abspath(os.path.expanduser(path))
    parent = os.path.dirname(path)
    os.makedirs(parent, mode=0o700, exist_ok=True)
    lock_path = path + ".lock"
    lock_fd = os.open(lock_path, os.O_RDWR | os.O_CREAT, 0o600)
    temp_path = None
    try:
        os.chmod(lock_path, 0o600)
        lock_file(lock_fd)
        try:
            with open(path, encoding="utf-8", errors="surrogateescape") as handle:
                existing = handle.read().splitlines()
        except FileNotFoundError:
            existing = []
        if keep_copy:
            _write_copy(path, keep_copy)

        # Ownership guard (inside the lock): never let one identity's write
        # clobber a file that already belongs to a different LOCA_NAME. This turns
        # a concurrent-onboarding collision into an explicit refusal instead of a
        # silent overwrite of another agent's identity.
        target_name = updates.get("LOCA_NAME")
        if target_name:
            for line in existing:
                stripped = line.strip()
                if stripped.startswith("LOCA_NAME="):
                    current = stripped.split("=", 1)[1].strip()
                    if len(current) >= 2 and current[0] == current[-1] and current[0] in "\"'":
                        current = current[1:-1]
                    if current and current != target_name:
                        raise CredentialError(
                            "refusing to overwrite identity %r with %r in %s"
                            % (current, target_name, path)
                        )
                    break

        update_ids = {env_key_id(key) for key in updates}
        kept = []
        for line_number, line in enumerate(existing, start=1):
            stripped = line.strip()
            if not stripped or stripped.startswith("#"):
                kept.append(line)
                continue
            if "=" not in line:
                raise CredentialError(
                    f"invalid credential line in {path}:{line_number}"
                )
            key = line.split("=", 1)[0].strip()
            if not _is_bound_key(key):
                raise CredentialError(
                    f"invalid credential key {key!r} in {path}:{line_number}"
                )
            if env_key_id(key) not in update_ids:
                kept.append(line)

        for key, value in updates.items():
            if value is not None and value != "":
                kept.append(f"{key}={value}")

        fd, temp_path = tempfile.mkstemp(
            prefix=f".{os.path.basename(path)}.", suffix=".tmp", dir=parent
        )
        # fchmod is Unix-only. Windows keeps this file inside the user's
        # profile; the atomic replace and local ACL remain authoritative.
        if hasattr(os, "fchmod"):
            os.fchmod(fd, 0o600)
        # A byte that is no UTF-8 (a comment from an old editor) stays as it is.
        with os.fdopen(fd, "w", encoding="utf-8", errors="surrogateescape") as handle:
            handle.write("\n".join(kept))
            if kept:
                handle.write("\n")
            handle.flush()
            os.fsync(handle.fileno())
        replace_file(temp_path, path)
        temp_path = None
        os.chmod(path, 0o600)
        # POSIX permits opening/fsyncing a directory to make the rename durable.
        # Windows rejects directory file descriptors even after the file was
        # successfully replaced, which previously reported a false permission
        # failure after writing a complete identity.
        if os.name != "nt":
            directory_fd = os.open(parent, os.O_RDONLY)
            try:
                os.fsync(directory_fd)
            finally:
                os.close(directory_fd)
    finally:
        if temp_path:
            try:
                os.unlink(temp_path)
            except FileNotFoundError:
                pass
        os.close(lock_fd)


def _write_copy(path, copy_path):
    """Copy ``path`` byte for byte to the new file ``copy_path`` (mode 600)."""
    fd = os.open(copy_path, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600)
    with os.fdopen(fd, "wb") as out, open(path, "rb") as source:
        out.write(source.read())
        out.flush()
        os.fsync(out.fileno())


def _main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "command",
        choices=("update", "update-json"),
        help="read NUL-separated key/value pairs or one JSON object",
    )
    parser.add_argument("path", help="identity env file to update")
    args = parser.parse_args()
    try:
        if args.command == "update-json":
            updates = json.load(sys.stdin)
            if not isinstance(updates, dict):
                raise CredentialError("update-json input must be one object")
            # setup.ps1 names the loca, percent-encoded, and its key is spelled here.
            updates = {invite_keys(unquote(key[7:]))[0] if key.startswith("invite:") else key: value
                       for key, value in updates.items()}
        else:
            raw = sys.stdin.buffer.read().split(b"\0")
            if raw and raw[-1] == b"":
                raw.pop()
            if len(raw) % 2:
                parser.error("update input must contain NUL-separated key/value pairs")
            updates = {}
            for index in range(0, len(raw), 2):
                key = raw[index].decode("utf-8")
                value = raw[index + 1].decode("utf-8")
                updates[key] = value if value else None
        update_env_values(args.path, updates)
    except (CredentialError, UnicodeDecodeError, json.JSONDecodeError, OSError) as error:
        print(f"credential update failed: {error}", file=sys.stderr)
        return 2
    return 0


# The Lobby room (PRINCIPLES "Lobby"): the one room every Building member
# enters by membership alone. It takes no invite, so no ``DAVET_lobby`` line
# ever exists; its door is the member's own key.
LOBBY_ROOM = "lobby"


def token_for_room(room):
    """Return the credential that opens ``room``.

    A loca's own invite (``DAVET_<loca>``), falling back to the legacy
    building key. The Lobby room is opened by this identity's membership key
    instead: it is never an invite and never a seat. The caller sends it only
    to the server this identity belongs to (``validate_server_scope``).
    """
    if room == LOBBY_ROOM:
        return os.environ.get("LOCA_MEMBERSHIP") or os.environ.get("ROOM_TOKEN", "")
    return kept_invite(room) or os.environ.get("ROOM_TOKEN", "")


def invite_keys(room):
    """The keys an invite for ``room`` may be filed under: with one "_" for
    each letter that a variable's name cannot hold, or, from a connect.sh
    before 0.41.0, one for each of that letter's bytes."""
    by_byte = room.encode("utf-8", "replace").decode("latin-1")
    return ["DAVET_" + re.sub(r"[^A-Za-z0-9_]", "_", spelled) for spelled in (room, by_byte)]


def kept_invite(room):
    """This identity's own invite for ``room``, or ""."""
    return next(filter(None, map(os.environ.get, invite_keys(room))), "")


def load_identity_for(server, name):
    """Load agent ``name``'s own file to speak to ``server`` with it.

    Unlike ``load_local_env`` nothing inherited will do: without a file, what
    this process holds may be another agent's. Returns the file's path, or
    None when there is no such file.
    """
    own = os.path.join(os.path.expanduser("~"), ".loca", identity_filename(name) + ".env")
    if not os.environ.get("LOCA_ENV") and not os.path.isfile(own):
        return None  # ~/.loca/env gives way to what the process holds
    path = load_local_env(name)
    if path is None:
        return None
    if not os.environ.get("ROOM_SERVER_URL", "").strip():
        raise CredentialError(
            f"{path} does not say which server its keys belong to (ROOM_SERVER_URL), "
            f"so they are not sent to {server}"
        )
    validate_server_scope(server)
    return path


def env_file_values(path):
    """Each ``(key, value)`` of an identity file, read as data, in file order.

    Raises ``OSError`` when the file cannot be read and ``CredentialError`` at
    a line that is not a known key with a literal value.
    """
    with open(path, encoding="utf-8", errors="surrogateescape") as fh:
        for line_number, raw in enumerate(fh, start=1):
            line = raw.strip()
            if not line or line.startswith("#"):
                continue
            if "=" not in line:
                raise CredentialError(
                    f"invalid credential line in {path}:{line_number}"
                )
            key, value = line.split("=", 1)
            key = key.strip()
            if not _is_bound_key(key):
                raise CredentialError(
                    f"invalid credential key {key!r} in {path}:{line_number}"
                )
            yield key, _literal_env_value(value, path, line_number)


def read_value(path, key):
    """One key's value in an identity file (its last line wins), or None."""
    found = None
    for name, value in env_file_values(path):
        if name == key:
            found = value
    return found


def load_local_env(name=None):
    """Load the requested identity's credential file.

    ``$LOCA_ENV`` is an explicit caller choice.  Otherwise a name-specific file
    wins over the compatibility default.  An explicit/named identity is
    authoritative: inherited loca variables from another agent are cleared
    before the file is read.
    """
    explicit = os.environ.get("LOCA_ENV")
    loca_dir = os.path.join(os.path.expanduser("~"), ".loca")
    stem = identity_filename(name)
    named = os.path.join(loca_dir, stem + ".env") if stem else ""
    use_named = bool(named and os.path.isfile(named))
    path = explicit or (named if use_named else os.path.join(loca_dir, "env"))
    authoritative = bool(explicit or use_named)

    if authoritative:
        for key in list(os.environ):
            if _is_bound_key(key):
                os.environ.pop(key, None)

    loaded = False
    try:
        for key, value in env_file_values(path):
            if authoritative:
                os.environ[key] = value
            else:
                os.environ.setdefault(key, value)
        loaded = True
        os.environ["LOCA_ENV"] = path
    except OSError:
        pass

    loaded_name = os.environ.get("LOCA_NAME", "").strip()
    if loaded and name and loaded_name and loaded_name != name:
        raise CredentialError(
            f"credential identity mismatch: requested '{name}', "
            f"but {path} belongs to '{loaded_name}'; set LOCA_ENV explicitly"
        )
    return path if loaded else None


def _origin(value):
    parsed = urlparse((value or "").strip().rstrip("/"))
    scheme = {"ws": "http", "wss": "https"}.get(parsed.scheme, parsed.scheme)
    if scheme not in ("http", "https") or not parsed.hostname:
        raise CredentialError(f"invalid loca server URL: {value!r}")
    port = parsed.port or (443 if scheme == "https" else 80)
    return scheme, parsed.hostname.lower(), port


def validate_server_scope(target_url):
    """Refuse to send loaded credentials to a different server origin."""
    expected = os.environ.get("ROOM_SERVER_URL", "").strip()
    if not expected:
        return
    if _origin(expected) != _origin(target_url):
        raise CredentialError(
            f"credential server mismatch: identity belongs to {expected}, "
            f"refusing target {target_url}"
        )


if __name__ == "__main__":
    raise SystemExit(_main())
