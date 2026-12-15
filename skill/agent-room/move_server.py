#!/usr/bin/env python3
"""Move one agent identity to its Building's new address once the old address vouches for the new one.

Run as ``connect.sh move-server NEW_SERVER NAME``. An identity file
(``~/.loca/<name>.env``) is bound to the server origin it records, and the
kit refuses to send its credentials anywhere else (credentials.py). When a
Building's public address changes, this command moves the binding.

Only the old address may vouch for the new one: the identity already trusts
it, because its key lives there. Anything asked of the new address can be
relayed or copied from the real Building by a host that is not it, so the new
address is never the proof. The move is proven when

- the old address's ``/health`` names the new origin as the Building's
  ``public_server`` (the server's ``PUBLIC_SERVER_URL``), or
- the old address redirects ``/health`` to the new origin (an ``https`` old
  address, or a loopback one).

Before that proof no credential is sent anywhere but the old address. After
it, two checks remain: the new address's ``/health`` must be a Loca Building
(the same version and boot epoch when the old address answered itself), and
its ``/whoami`` must accept the identity's own membership as the same agent
(name, principal and kind) the old address knows.

The new address must be ``https``, or plain ``http`` on a literal loopback
host (``localhost``, ``127.0.0.0/8``, ``::1``). Requests ignore proxy
settings and never follow a redirect, so a key is never forwarded to a third
origin. A copy of the identity file is kept beside it (mode 600), taken under
the identity file's lock, and only ``ROOM_SERVER_URL`` is rewritten. The
running runtime still talks to the old address, so the command ends by saying
how to restart it. No credential is on the command line or in the output.

Exit codes:
  0  moved, or the identity already uses this address
  2  usage error, or the new address is refused (not https, has a path, ...)
  3  no identity file for this name, or it holds no membership key
  4  the old address does not vouch for the new one, or a check failed:
     nothing moved
"""

from __future__ import annotations

import argparse
import ipaddress
import json
import os
import sys
import time
import urllib.error
import urllib.request
from urllib.parse import urlparse

from credentials import CredentialError, identity_filename, load_local_env, update_env_values


class Stop(Exception):
    def __init__(self, code: int, message: str):
        super().__init__(message)
        self.code = code


class _NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, req, fp, code, msg, headers, newurl):
        return None  # A credential header must never follow a redirect.


# No proxy from the environment: the key goes straight to the origin named.
_OPENER = urllib.request.build_opener(urllib.request.ProxyHandler({}), _NoRedirect())


def _is_loopback(host: str) -> bool:
    if host == "localhost":
        return True
    try:
        return ipaddress.ip_address(host).is_loopback
    except ValueError:
        return False


def parse_origin(value: str) -> tuple[str, str, int]:
    """(scheme, host, port) of an http(s) origin; CredentialError otherwise."""
    parsed = urlparse((value or "").strip())
    if parsed.scheme not in ("http", "https") or not parsed.hostname:
        raise CredentialError(f"not an http(s) address: {value!r}")
    if "@" in parsed.netloc or parsed.path not in ("", "/") or parsed.query \
            or parsed.fragment or parsed.params:
        raise CredentialError(
            f"give the Building's origin only (scheme, host, port): {value!r}")
    try:
        port = parsed.port or (443 if parsed.scheme == "https" else 80)
    except ValueError:
        raise CredentialError(f"invalid port in {value!r}") from None
    return parsed.scheme, parsed.hostname.lower().rstrip("."), port


def _same_origin(a: object, b: str) -> bool:
    if not isinstance(a, str):
        return False
    try:
        return parse_origin(a) == parse_origin(b)
    except CredentialError:
        return False


def new_origin(value: str) -> str:
    """The new address as it is stored, or Stop(2) when it may not hold a key."""
    try:
        scheme, host, _port = parse_origin(value)
    except CredentialError as error:
        raise Stop(2, f"move-server: {error}") from None
    if scheme != "https" and not _is_loopback(host):
        raise Stop(2, f"move-server: refusing plain http to {host}: a membership key "
                      "travels only over https (http is for loopback only)")
    return f"{scheme}://{urlparse(value.strip()).netloc.lower()}"


def fetch(origin: str, path: str, token: str = "") -> tuple[int, object, str]:
    """(status, parsed JSON or None, redirect target) for one GET, no redirects."""
    request = urllib.request.Request(origin + path, method="GET")
    if token:
        request.add_header("x-room-token", token)
    try:
        with _OPENER.open(request, timeout=10) as response:
            status, raw, location = response.status, response.read(65536), ""
    except urllib.error.HTTPError as error:
        status, raw, location = error.code, b"", error.headers.get("Location", "")
    except (urllib.error.URLError, OSError, ValueError) as error:
        reason = getattr(error, "reason", error)
        raise Stop(4, f"move-server: {origin} did not answer {path} ({reason}); "
                      "nothing moved") from None
    try:
        body = json.loads(raw) if raw else None
    except ValueError:
        body = None
    return status, body, location


def old_vouches(old: str, new: str) -> dict | None:
    """Stop(4) unless the old address names or redirects to the new one.

    Returns the old address's /health, or None when it redirected. Sends no
    credential.
    """
    status, health, location = fetch(old, "/health")
    if status in (301, 302, 307, 308):
        target = urlparse(location)
        old_scheme, old_host, _ = parse_origin(old)
        trusted = old_scheme == "https" or _is_loopback(old_host)
        if trusted and target.scheme and _same_origin(f"{target.scheme}://{target.netloc}", new):
            return None
        raise Stop(4, f"move-server: {old} redirects /health elsewhere, not to {new}; "
                      "nothing moved")
    if status != 200 or not isinstance(health, dict) or health.get("ok") is not True:
        raise Stop(4, f"move-server: the identity's own Building at {old} did not answer "
                      f"/health ({status}); nothing moved")
    named = health.get("public_server")
    if not _same_origin(named, new):
        says = f"names {named}" if isinstance(named, str) and named else "names no public address"
        raise Stop(4, f"move-server: the Building at {old} does not name {new} as its "
                      f"address (its /health {says}); ask its operator, nothing moved")
    return health


def new_is_the_building(new: str, old_health: dict | None) -> None:
    """Sanity check after the proof: the new address answers as a Loca Building."""
    status, health, _ = fetch(new, "/health")
    if status != 200 or not isinstance(health, dict) or health.get("ok") is not True:
        raise Stop(4, f"move-server: {new} is not a Loca Building (/health answered "
                      f"{status}); nothing moved")
    if old_health is None:
        return
    for field in ("version", "epoch"):
        if old_health.get(field) != health.get(field):
            raise Stop(4, f"move-server: {new} does not answer as the same server "
                          f"(its {field} differs); nothing moved")


def whoami(origin: str, membership: str) -> dict:
    status, body, _ = fetch(origin, "/whoami", membership)
    if status != 200 or not isinstance(body, dict) or body.get("kind") != "member":
        raise Stop(4, f"move-server: {origin} did not accept this identity's membership "
                      f"(/whoami answered {status}); nothing moved")
    return body


def copy_path(path: str) -> str:
    """A name for the copy of the identity file that is not taken yet."""
    stamp = time.strftime("%Y%m%dT%H%M%SZ", time.gmtime())
    base, suffix = f"{path}.before-move-{stamp}", 0
    while os.path.exists(base if not suffix else f"{base}-{suffix}"):
        suffix += 1
    return base if not suffix else f"{base}-{suffix}"


def restart_lines(name: str, new: str) -> list[str]:
    skill_dir = os.path.dirname(os.path.abspath(__file__))
    runtime_file = os.path.join(os.path.expanduser("~"), ".loca", "run",
                                identity_filename(name) + ".runtime")
    try:
        with open(runtime_file, encoding="utf-8") as handle:
            runtime = handle.readline().strip()
    except OSError:
        runtime = ""
    if not runtime:
        return [f"no runtime is recorded for '{name}'; the next command you run "
                f"for it uses {new}"]
    lines = [f"restart its {runtime} runtime now: it still talks to the old address",
             f"  {skill_dir}/runtime.sh stop {name}",
             f"  {skill_dir}/runtime.sh start {name} --runtime {runtime}"]
    if runtime == "claude":
        lines.append("then, in the Claude Code session, stop the old session-lease and "
                     "await-call and start them again with the new address:")
        lines.append(f"  {skill_dir}/connect.sh session-lease {new} {name}")
        lines.append(f"  {skill_dir}/connect.sh await-call {new} {name}")
    return lines


def move(server: str, name: str) -> list[str]:
    new = new_origin(server)
    try:
        path = load_local_env(name)
    except CredentialError as error:
        raise Stop(2, f"move-server: {error}") from None
    if not path or os.environ.get("LOCA_NAME", "") != name:
        raise Stop(3, f"move-server: no identity file for '{name}' "
                      f"(~/.loca/{identity_filename(name)}.env)")
    old = os.environ.get("ROOM_SERVER_URL", "").strip().rstrip("/")
    membership = os.environ.get("LOCA_MEMBERSHIP", "")
    if old and _same_origin(old, new):
        return [f"'{name}' already uses {old}; nothing to move"]
    if not old:
        raise Stop(3, f"move-server: {path} records no server; nothing to move")
    try:
        parse_origin(old)
    except CredentialError as error:
        raise Stop(2, f"move-server: {path}: {error}") from None
    if not membership:
        raise Stop(3, f"move-server: {path} holds no membership key, so it cannot be "
                      f"proven at {new}; ask to join there: connect.sh request-join {new} {name}")
    old_health = old_vouches(old, new)
    # Proven: from here on the new address may see this identity's key.
    new_is_the_building(new, old_health)
    before = whoami(old, membership) if old_health is not None else None
    after = whoami(new, membership)
    if after.get("name") != name:
        raise Stop(4, f"move-server: {new} knows this membership as another agent; "
                      "nothing moved")
    if before is not None:
        for field in ("name", "principal_id", "member_kind"):
            if before.get(field) != after.get(field):
                raise Stop(4, f"move-server: {old} and {new} answer with different "
                              f"identities ({field}); nothing moved")
    backup = copy_path(path)
    try:
        update_env_values(path, {"ROOM_SERVER_URL": new}, keep_copy=backup)
    except (CredentialError, OSError) as error:
        raise Stop(2, f"move-server: could not rewrite {path}: {error}") from None
    proof = (f"{old} names it as the Building's address" if old_health is not None
             else f"{old} redirects to it")
    return [f"moved '{name}' from {old} to {new} ({proof}; same agent)",
            f"previous identity file kept at {backup}",
            *restart_lines(name, new)]


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("--server", required=True, help="the Building's new origin")
    parser.add_argument("--name", required=True, help="the agent identity to move")
    args = parser.parse_args(argv)
    try:
        lines = move(args.server, args.name)
    except Stop as stop:
        print(str(stop), file=sys.stderr)
        return stop.code
    print("\n".join(lines))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
