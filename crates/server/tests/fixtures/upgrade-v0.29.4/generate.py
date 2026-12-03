#!/usr/bin/env python3
"""Regenerate the v0.29.4 upgrade fixture from the v0.29.4 server.

usage: generate.py ROOM_SERVER [OUT_DIR]

ROOM_SERVER is a `room-server` built from the v0.29.4 release commit
(d6c1cf76). The server runs in a new temporary directory, on a free loopback
port, with the synthetic ADMIN_TOKEN below and a new database, and is driven
only through its HTTP API. Nothing is written into the database by hand.
OUT_DIR defaults to this script's directory.

Outputs (see README.md):
  v0.29.4.sql   the database as `sqlite3.Connection.iterdump()` writes it
  keys.json     the keys and session tokens the generator was handed, which
                the database keeps only hashed

Every name and key is synthetic. Python standard library only.
"""

import json
import os
import socket
import sqlite3
import subprocess
import sys
import tempfile
import time
import urllib.error
import urllib.request

# The synthetic ADMIN_TOKEN. The test starts the current server with the
# same value, because the Master's principal id is derived from it.
ROOT = "fixture-v0294-root"


class Api:
    def __init__(self, port):
        self.base = "http://127.0.0.1:%d" % port

    def call(self, method, path, headers=None, body=None, expect=None):
        data = None if body is None else json.dumps(body).encode()
        request = urllib.request.Request(self.base + path, data=data, method=method)
        request.add_header("content-type", "application/json")
        for name, value in (headers or {}).items():
            request.add_header(name, value)
        try:
            with urllib.request.urlopen(request, timeout=10) as response:
                status, text = response.status, response.read().decode()
        except urllib.error.HTTPError as error:
            status, text = error.code, error.read().decode()
        if expect is not None and status != expect:
            raise SystemExit("%s %s: %d %s" % (method, path, status, text))
        try:
            return status, json.loads(text)
        except ValueError:
            return status, text


def free_port():
    with socket.socket() as probe:
        probe.bind(("127.0.0.1", 0))
        return probe.getsockname()[1]


def start(binary, directory, port):
    env = {
        "PATH": os.environ.get("PATH", ""),
        "PORT": str(port),
        "ADMIN_TOKEN": ROOT,
        "DB_PATH": os.path.join(directory, "loca.db"),
        "RUST_LOG": "warn",
    }
    server = subprocess.Popen([binary], cwd=directory, env=env,
                              stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    api = Api(port)
    for _ in range(200):
        try:
            if api.call("GET", "/health")[0] == 200:
                return server, api
        except OSError:
            pass
        time.sleep(0.05)
    server.kill()
    raise SystemExit("the server did not start")


def stop(server):
    server.terminate()
    server.wait(timeout=10)


def main():
    binary = os.path.abspath(sys.argv[1])
    out = sys.argv[2] if len(sys.argv) > 2 else os.path.dirname(os.path.abspath(__file__))
    root = {"x-admin-token": ROOT}
    keys = {}
    with tempfile.TemporaryDirectory() as directory:
        server, api = start(binary, directory, free_port())
        try:
            # The Master, signed in from a pairing code (a browser session).
            _, pairing = api.call("POST", "/pairings?ttl_hours=1", root, expect=201)
            _, master = api.call("POST", "/sessions", {"x-pairing-code": pairing["pairing_code"]},
                                 {"name": "fx-master", "kind": "user"}, expect=201)
            keys["master_session"] = master["session_token"]
            # A Smaster with a name, signed in once.
            _, deputy = api.call("POST", "/keys", root, {"kind": "smaster", "name": "fx-deputy"}, expect=201)
            keys["smaster:fx-deputy"] = deputy["code"]
            _, session = api.call("POST", "/sessions", {"x-room-token": deputy["code"]},
                                  {"name": "fx-deputy", "kind": "user"}, expect=201)
            keys["session:fx-deputy"] = session["session_token"]
            # A member person, signed in once, and an agent, never signed in.
            _, ada = api.call("POST", "/members", root, {"name": "fx-ada", "kind": "user"}, expect=201)
            keys["member:fx-ada"] = ada["token"]
            _, session = api.call("POST", "/sessions", {"x-room-token": ada["token"]},
                                  {"name": "fx-ada", "kind": "user"}, expect=201)
            keys["session:fx-ada"] = session["session_token"]
            _, bot = api.call("POST", "/members", root, {"name": "fx-bot", "kind": "agent"}, expect=201)
            keys["member:fx-bot"] = bot["token"]
            # A Smaster key generated with no name and never used: v0.29.4
            # made a placeholder Smaster (yeni-xxxx) for it.
            _, spare = api.call("POST", "/keys", root, {"kind": "smaster"}, expect=201)
            keys["smaster:unnamed"] = spare["code"]
        finally:
            stop(server)
        db = sqlite3.connect(os.path.join(directory, "loca.db"))
        placeholder = db.execute(
            "SELECT display_name FROM principals WHERE display_name LIKE 'yeni-%'").fetchone()
        if not placeholder:
            raise SystemExit("v0.29.4 made no placeholder for the nameless key")
        keys["placeholder"] = placeholder[0]
        dump = "PRAGMA foreign_keys=OFF;\n" + "\n".join(db.iterdump()) + "\n"
        db.close()
    with open(os.path.join(out, "v0.29.4.sql"), "w") as handle:
        handle.write(dump)
    with open(os.path.join(out, "keys.json"), "w") as handle:
        json.dump(keys, handle, indent=2, sort_keys=True)
        handle.write("\n")


if __name__ == "__main__":
    main()
