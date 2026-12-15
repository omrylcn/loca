"""connect.sh move-server: an identity moves to its Building's new address only
when the old address, which it already trusts, names or redirects to the new
one; until then the key never reaches the new address, and a host that
mirrors the real Building's /health gets nothing."""
import http.server
import json
import os
import stat
import subprocess
import tempfile
import threading
import time
import unittest
from pathlib import Path

SKILL_DIR = Path(__file__).resolve().parents[1]
NAME = "move-agent"
MEMBERSHIP = "mb_" + "fixture" + "_move_" + "0123456789"


class FakeBuilding:
    """One address of a Building: /health and /whoami from a shared state."""

    def __init__(self, state, redirect=None):
        self.state = state
        self.redirect = redirect or {}
        self.seen_tokens = []
        owner = self

        class Handler(http.server.BaseHTTPRequestHandler):
            def log_message(self, *_args):
                pass

            def do_GET(self):
                token = self.headers.get("x-room-token")
                if token:
                    owner.seen_tokens.append(token)
                if self.path in owner.redirect:
                    self.send_response(301)
                    self.send_header("Location", owner.redirect[self.path])
                    self.end_headers()
                    return
                if self.path == "/health":
                    body = {"ok": True, "version": owner.state["version"],
                            "epoch": owner.state["epoch"]}
                    if owner.state.get("public_server"):
                        body["public_server"] = owner.state["public_server"]
                elif self.path == "/whoami" and token in owner.state["members"]:
                    body = dict(owner.state["members"][token], kind="member")
                else:
                    self.send_response(401)
                    self.end_headers()
                    return
                raw = json.dumps(body).encode()
                self.send_response(200)
                self.send_header("content-type", "application/json")
                self.send_header("content-length", str(len(raw)))
                self.end_headers()
                self.wfile.write(raw)

        self.server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        self.origin = f"http://127.0.0.1:{self.server.server_address[1]}"
        self.thread = threading.Thread(target=self.server.serve_forever, daemon=True)
        self.thread.start()

    def close(self):
        self.server.shutdown()
        self.server.server_close()


def building(epoch=1700000000, name=NAME, principal="pr_fixture_one", public_server=None):
    return {"version": "9.9.9", "epoch": epoch, "public_server": public_server,
            "members": {MEMBERSHIP: {"name": name, "member_kind": "agent",
                                     "principal_id": principal}}}


class MoveServerTests(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.home = Path(self.tmp.name)
        self.servers = []

    def tearDown(self):
        for server in self.servers:
            server.close()
        self.tmp.cleanup()

    def address(self, state, redirect=None):
        server = FakeBuilding(state, redirect)
        self.servers.append(server)
        return server

    def identity(self, server_url, membership=MEMBERSHIP, runtime=None):
        loca = self.home / ".loca"
        loca.mkdir(mode=0o700, exist_ok=True)
        path = loca / f"{NAME}.env"
        lines = [f"ROOM_SERVER_URL={server_url}", f"LOCA_NAME={NAME}",
                 "DAVET_general=dv_" + "fixture_invite"]
        if membership:
            lines.append(f"LOCA_MEMBERSHIP={membership}")
        path.write_text("\n".join(lines) + "\n", encoding="utf-8")
        path.chmod(0o600)
        if runtime:
            (loca / "run").mkdir(mode=0o700, exist_ok=True)
            (loca / "run" / f"{NAME}.runtime").write_text(runtime + "\n", encoding="utf-8")
        return path

    def move(self, new_server):
        env = {k: v for k, v in os.environ.items()
               if not k.startswith(("LOCA_", "DAVET_", "ROOM_"))}
        env["HOME"] = str(self.home)
        # A proxy from the environment is never used: this one does not exist.
        for proxy in ("no_proxy", "NO_PROXY"):
            env.pop(proxy, None)
        env["http_proxy"] = env["HTTP_PROXY"] = "http://127.0.0.1:9"
        result = subprocess.run(["bash", str(SKILL_DIR / "connect.sh"), "move-server",
                                 new_server, NAME],
                                env=env, capture_output=True, text=True, timeout=30)
        self.assertNotIn(MEMBERSHIP, result.stdout + result.stderr)
        self.assertNotIn("fixture_invite", result.stdout + result.stderr)
        return result

    def backups(self):
        return sorted((self.home / ".loca").glob(f"{NAME}.env.before-move-*"))

    def assert_unmoved(self, path, before):
        self.assertEqual(path.read_text(encoding="utf-8"), before)
        self.assertEqual(self.backups(), [])

    def test_moves_when_the_old_address_names_the_new_one(self):
        state = building()
        old, new = self.address(state), self.address(state)
        state["public_server"] = new.origin + "/"
        path = self.identity(old.origin, runtime="claude")
        before = path.read_text(encoding="utf-8")

        result = self.move(new.origin + "/")

        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("names it as the Building's address", result.stdout)
        after = path.read_text(encoding="utf-8")
        self.assertIn(f"ROOM_SERVER_URL={new.origin}\n", after)
        self.assertNotIn(old.origin, after)

        def others(text):
            return sorted(line for line in text.splitlines()
                          if not line.startswith("ROOM_SERVER_URL="))
        self.assertEqual(others(after), others(before))
        self.assertEqual(stat.S_IMODE(path.stat().st_mode), 0o600)
        [backup] = self.backups()
        self.assertEqual(backup.read_text(encoding="utf-8"), before)
        self.assertEqual(stat.S_IMODE(backup.stat().st_mode), 0o600)
        self.assertEqual(new.seen_tokens, [MEMBERSHIP])
        self.assertIn(f"runtime.sh stop {NAME}", result.stdout)
        self.assertIn(f"runtime.sh start {NAME} --runtime claude", result.stdout)
        self.assertIn(f"connect.sh await-call {new.origin} {NAME}", result.stdout)

        again = self.move(new.origin)
        self.assertEqual(again.returncode, 0, again.stderr)
        self.assertIn("nothing to move", again.stdout)
        self.assertEqual(len(self.backups()), 1)

    def test_a_mirror_of_the_real_health_never_receives_the_key(self):
        state = building()
        old, new = self.address(state), self.address(state)
        state["public_server"] = new.origin
        mirror = self.address(state)  # answers /health and /whoami as the Building does
        path = self.identity(old.origin)
        before = path.read_text(encoding="utf-8")

        result = self.move(mirror.origin)

        self.assertEqual(result.returncode, 4)
        self.assertIn(f"does not name {mirror.origin}", result.stderr)
        self.assertEqual(mirror.seen_tokens, [])
        self.assertEqual(new.seen_tokens, [])
        self.assert_unmoved(path, before)

    def test_an_old_address_that_names_no_public_address_vouches_for_nothing(self):
        state = building()
        old, new = self.address(state), self.address(state)
        path = self.identity(old.origin)
        before = path.read_text(encoding="utf-8")

        result = self.move(new.origin)

        self.assertEqual(result.returncode, 4)
        self.assertIn("names no public address", result.stderr)
        self.assertEqual(new.seen_tokens, [])
        self.assert_unmoved(path, before)

    def test_another_building_never_receives_the_key(self):
        elsewhere = self.address(building())
        old = self.address(building(public_server=elsewhere.origin))
        other = self.address(building(epoch=1700000999))
        path = self.identity(old.origin)
        before = path.read_text(encoding="utf-8")

        result = self.move(other.origin)

        self.assertEqual(result.returncode, 4)
        self.assertIn(f"names {elsewhere.origin}", result.stderr)
        self.assertEqual(other.seen_tokens, [])
        self.assertEqual(elsewhere.seen_tokens, [])
        self.assert_unmoved(path, before)

    def test_another_agent_at_the_new_address_is_refused(self):
        old = self.address(building())
        lookalike = self.address(building(principal="pr_fixture_two"))
        path = self.identity(old.origin)
        before = path.read_text(encoding="utf-8")

        result = self.move(lookalike.origin)

        self.assertEqual(result.returncode, 4)
        self.assertEqual(lookalike.seen_tokens, [])
        self.assert_unmoved(path, before)

    def test_a_vouched_address_must_still_answer_as_the_same_server_and_agent(self):
        new = self.address(building(epoch=1700000999))
        old = self.address(building(public_server=new.origin))
        path = self.identity(old.origin)
        before = path.read_text(encoding="utf-8")

        result = self.move(new.origin)

        self.assertEqual(result.returncode, 4)
        self.assertIn("epoch differs", result.stderr)
        self.assertEqual(new.seen_tokens, [])
        self.assert_unmoved(path, before)

        new = self.address(building(principal="pr_fixture_two"))
        old.state["public_server"] = new.origin
        result = self.move(new.origin)
        self.assertEqual(result.returncode, 4)
        self.assertIn("different identities", result.stderr)
        self.assert_unmoved(path, before)

    def test_an_old_address_that_redirects_to_the_new_one_vouches_for_it(self):
        new = self.address(building())
        old = self.address(building(), redirect={"/health": new.origin + "/health",
                                                 "/whoami": new.origin + "/whoami"})
        path = self.identity(old.origin)

        result = self.move(new.origin)

        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("redirects to it", result.stdout)
        self.assertIn(f"ROOM_SERVER_URL={new.origin}\n", path.read_text(encoding="utf-8"))
        self.assertEqual(old.seen_tokens, [])

    def test_redirects_elsewhere_are_not_followed(self):
        third = self.address(building())
        new = self.address(building(), redirect={"/whoami": third.origin + "/whoami"})
        old = self.address(building(), redirect={"/health": third.origin + "/health"})
        path = self.identity(old.origin)
        before = path.read_text(encoding="utf-8")

        self.assertEqual(self.move(new.origin).returncode, 4)
        self.assert_unmoved(path, before)

        same = self.address(building(public_server=new.origin))
        path = self.identity(same.origin)
        before = path.read_text(encoding="utf-8")
        result = self.move(new.origin)
        self.assertEqual(result.returncode, 4)
        self.assertEqual(third.seen_tokens, [])
        self.assert_unmoved(path, before)

    def test_refuses_plain_http_and_non_origins_before_any_request(self):
        old = self.address(building())
        path = self.identity(old.origin)
        before = path.read_text(encoding="utf-8")
        for refused in ("http://hq.example.test", "http://hq.localhost",
                        "https://hq.example.test/building",
                        "https://someone@hq.example.test", "ftp://hq.example.test"):
            with self.subTest(refused=refused):
                result = self.move(refused)
                self.assertEqual(result.returncode, 2)
                self.assert_unmoved(path, before)
        self.assertEqual(old.seen_tokens, [])

    def test_an_identity_without_a_membership_cannot_move(self):
        state = building()
        old, new = self.address(state), self.address(state)
        path = self.identity(old.origin, membership="")
        before = path.read_text(encoding="utf-8")

        result = self.move(new.origin)

        self.assertEqual(result.returncode, 3)
        self.assertIn("request-join", result.stderr)
        self.assert_unmoved(path, before)

    def test_no_identity_file(self):
        result = self.move("https://hq.example.test")
        self.assertEqual(result.returncode, 3)


class MoveServerEndToEndTests(unittest.TestCase):
    """The real server: a Building reached at 127.0.0.1 that names
    localhost as its public address moves there; a second Building, which it
    does not name, is refused."""

    @classmethod
    def setUpClass(cls):
        from test_listener_backfill_e2e import REPO_ROOT, SERVER_BIN
        cls.server_bin = SERVER_BIN
        if not SERVER_BIN.is_file():
            subprocess.run(["cargo", "build", "-q", "-p", "server"], cwd=REPO_ROOT,
                           check=True, timeout=600)

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.home = Path(self.tmp.name)
        self.processes = []

    def tearDown(self):
        for process, log in self.processes:
            process.terminate()
            try:
                process.wait(timeout=5)
            except subprocess.TimeoutExpired:
                process.kill()
                process.wait(timeout=5)
            log.close()
        self.tmp.cleanup()

    def start(self, label, public_host=None):
        from test_listener_backfill_e2e import REPO_ROOT, free_port, request_json
        port = free_port()
        env = dict(os.environ, PORT=str(port), BIND_ADDR="127.0.0.1", RUST_LOG="warn",
                   DB_PATH=str(self.home / f"{label}.sqlite3"),
                   ADMIN_TOKEN="move-e2e-" + "admin", RATE_LIMIT="0")
        env.pop("PUBLIC_SERVER_URL", None)
        if public_host:
            env["PUBLIC_SERVER_URL"] = f"http://{public_host}:{port}"
        log = (self.home / f"{label}.log").open("ab")
        process = subprocess.Popen([str(self.server_bin)], cwd=REPO_ROOT, env=env,
                                   stdout=log, stderr=subprocess.STDOUT)
        self.processes.append((process, log))
        base = f"http://127.0.0.1:{port}"
        for _ in range(200):
            try:
                if request_json(base + "/health").get("ok") is True:
                    return port
            except OSError:
                time.sleep(0.05)
        self.fail(f"room-server {label} did not become healthy")

    def test_the_same_building_at_another_address(self):
        from test_listener_backfill_e2e import request_json
        port = self.start("one", public_host="localhost")
        other = self.start("two")
        made = request_json(f"http://127.0.0.1:{port}/members", method="POST",
                            admin_token="move-e2e-" + "admin",
                            body={"name": NAME, "kind": "agent"})
        membership = next(v for v in made.values()
                          if isinstance(v, str) and v.startswith("mb_"))
        loca = self.home / ".loca"
        loca.mkdir(mode=0o700)
        path = loca / f"{NAME}.env"
        path.write_text(f"ROOM_SERVER_URL=http://127.0.0.1:{port}\nLOCA_NAME={NAME}\n"
                        f"LOCA_MEMBERSHIP={membership}\n", encoding="utf-8")
        path.chmod(0o600)
        env = {k: v for k, v in os.environ.items()
               if not k.startswith(("LOCA_", "DAVET_", "ROOM_"))}
        env["HOME"] = str(self.home)

        def move(target):
            result = subprocess.run(["bash", str(SKILL_DIR / "connect.sh"), "move-server",
                                     target, NAME], env=env, capture_output=True,
                                    text=True, timeout=30)
            self.assertNotIn(membership, result.stdout + result.stderr)
            return result

        refused = move(f"http://127.0.0.1:{other}")
        self.assertEqual(refused.returncode, 4, refused.stderr)
        self.assertIn("does not name", refused.stderr)
        self.assertIn(f"ROOM_SERVER_URL=http://127.0.0.1:{port}\n",
                      path.read_text(encoding="utf-8"))

        moved = move(f"http://localhost:{port}")
        self.assertEqual(moved.returncode, 0, moved.stderr)
        self.assertIn(f"ROOM_SERVER_URL=http://localhost:{port}\n",
                      path.read_text(encoding="utf-8"))


if __name__ == "__main__":
    unittest.main()
