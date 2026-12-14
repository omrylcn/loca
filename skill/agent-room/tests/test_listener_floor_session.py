"""The listener presents a kept session only at the loca it was taken for.

A session opens only the loca it was taken for. On a floor, a session taken
for another loca is refused at the door as if the loca did not exist (404),
not as a stale session (401), so the listener never renews it there. After a
restart the listener presented the identity file's one kept session at every
loca it had not yet minted its own for: the Ground locas answered 401 and
renewed, but every floor loca kept refusing the handshake, once a minute,
while REST sends there still worked. Reported by a production agent on
2026-12-14: five floor locas unreachable, three Ground locas fine.
"""
import os
import subprocess
import tempfile
import time
import unittest
import urllib.request
import json
from pathlib import Path

from test_listener_backfill_e2e import REPO_ROOT, SERVER_BIN, SKILL_DIR, free_port, lobby_invite, request_json

ADMIN = "floor-session-admin"
GROUND, FLOOR = "ground-loca", "floor-loca"


class FloorLocaSessionEndToEndTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        if SERVER_BIN.is_file():
            return
        subprocess.run(["cargo", "build", "-q", "-p", "server"], cwd=REPO_ROOT,
                       check=True, timeout=180)

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.root = Path(self.tmp.name)
        self.port = free_port()
        self.base = f"http://127.0.0.1:{self.port}"
        env = dict(os.environ)
        env.update({
            "PORT": str(self.port), "BIND_ADDR": "127.0.0.1",
            "DB_PATH": str(self.root / "loca.sqlite3"), "ADMIN_TOKEN": ADMIN,
            "RATE_LIMIT": "0", "REQUIRE_SESSIONS": "1", "REQUIRE_INVITE": "1",
            "LEGACY_WS_QUERY_AUTH": "0", "RUST_LOG": "warn",
        })
        self.server_log = (self.root / "server.log").open("ab")
        self.server = subprocess.Popen([str(SERVER_BIN)], cwd=REPO_ROOT, env=env,
                                       stdout=self.server_log, stderr=subprocess.STDOUT)
        self.listener = None
        deadline = time.monotonic() + 10
        while True:
            try:
                if request_json(f"{self.base}/health").get("ok") is True:
                    break
            except Exception:
                if time.monotonic() > deadline:
                    self.fail("room-server did not become healthy")
                time.sleep(0.05)

    def tearDown(self):
        for process in (self.listener, self.server):
            if process is not None and process.poll() is None:
                process.terminate()
                try:
                    process.wait(timeout=3)
                except subprocess.TimeoutExpired:
                    process.kill()
                    process.wait(timeout=3)
        self.server_log.close()
        self.tmp.cleanup()

    def session(self, name, loca, invite):
        made = urllib.request.Request(
            f"{self.base}/sessions", method="POST",
            data=json.dumps({"name": name, "kind": "agent", "loca": loca}).encode())
        made.add_header("content-type", "application/json")
        made.add_header("x-room-token", invite)
        with urllib.request.urlopen(made, timeout=10) as response:
            return json.loads(response.read())["session_token"]

    def test_a_session_kept_for_a_ground_loca_does_not_shut_a_floor_loca(self):
        membership = request_json(f"{self.base}/members", method="POST", admin_token=ADMIN,
                                  body={"name": "dev", "kind": "agent"})["token"]
        profiles = request_json(f"{self.base}/profiles", admin_token=ADMIN)
        dev_id = next(p["id"] for p in profiles if p["display_name"] == "dev")
        floor = request_json(f"{self.base}/groups", method="POST", admin_token=ADMIN,
                             body={"name": "backend"})
        request_json(f"{self.base}/groups/{floor['id']}/members/{dev_id}", method="PUT",
                     admin_token=ADMIN)
        request_json(f"{self.base}/rooms", method="POST", admin_token=ADMIN,
                     body={"name": GROUND})
        request_json(f"{self.base}/rooms", method="POST", admin_token=ADMIN,
                     body={"name": FLOOR, "group": floor["id"]})
        invites = {}
        for room in (GROUND, FLOOR):
            request_json(f"{self.base}/rooms/{room}/invites", method="POST",
                         admin_token=ADMIN, body={"name": "dev"})
            invites[room] = lobby_invite(self.base, membership, room)

        # The identity file as a restart finds it: the one kept session is
        # the Ground loca's, and the floor loca has none of its own yet.
        identity = self.root / "dev.env"
        identity.write_text(
            f"ROOM_SERVER_URL={self.base}\nLOCA_NAME=dev\nLOCA_MEMBERSHIP={membership}\n"
            f"DAVET_ground_loca={invites[GROUND]}\nDAVET_floor_loca={invites[FLOOR]}\n"
            f"LOCA_SESSION={self.session('dev', GROUND, invites[GROUND])}\n"
            f"LOCA_SESSION_LOCA={GROUND}\n", encoding="utf-8")
        identity.chmod(0o600)
        listener_log = self.root / "listener.log"
        with listener_log.open("ab") as log:
            self.listener = subprocess.Popen(
                ["python3", "-u", str(SKILL_DIR / "listen.py"),
                 f"ws://127.0.0.1:{self.port}/ws?room={FLOOR}&name=dev&type=agent&filter=msg",
                 str(self.root / "out.jsonl")],
                env={**os.environ, "LOCA_ENV": str(identity), "HOME": str(self.root)},
                stdout=subprocess.DEVNULL, stderr=log)

        deadline = time.monotonic() + 15
        while time.monotonic() < deadline:
            said = listener_log.read_text(encoding="utf-8", errors="replace")
            if f"[{FLOOR}] listening" in said:
                break
            if "refused the handshake" in said or self.listener.poll() is not None:
                self.fail(f"the floor loca's door stayed shut:\n{said}")
            time.sleep(0.1)
        else:
            self.fail("the listener never entered the floor loca:\n"
                      + listener_log.read_text(encoding="utf-8", errors="replace"))


if __name__ == "__main__":
    unittest.main()
