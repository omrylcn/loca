"""The kit's profile card commands against the real server: an agent reads its
own card, sets and clears its full name, icon, avatar and picture through the
Building session its membership opens, gets the server's own sentence when a
value is refused, and never sees a credential in the output."""
import http.server
import json
import os
import subprocess
import threading
import tempfile
import unittest
import struct
import urllib.request
import zlib
from pathlib import Path

from e2e_waits import wait_healthy
from test_listener_backfill_e2e import REPO_ROOT, SERVER_BIN, SKILL_DIR, free_port, request_json

ADMIN = "profile-e2e-" + "admin"


def png(width, height):
    """A decodable grey PNG of `width` x `height`, built here."""
    def chunk(kind, data):
        return (struct.pack(">I", len(data)) + kind + data
                + struct.pack(">I", zlib.crc32(kind + data) & 0xFFFFFFFF))
    rows = b"".join(b"\0" + bytes((x + y) % 256 for x in range(width)) for y in range(height))
    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", width, height, 8, 0, 0, 0, 0))
            + chunk(b"IDAT", zlib.compress(rows)) + chunk(b"IEND", b""))


class ProfileCommandsEndToEndTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        if SERVER_BIN.is_file():
            return
        subprocess.run(["cargo", "build", "-q", "-p", "server"], cwd=REPO_ROOT,
                       check=True, timeout=180)

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.root = Path(self.tmp.name)
        port = free_port()
        self.base = f"http://127.0.0.1:{port}"
        env = dict(os.environ)
        env.update({
            "PORT": str(port), "BIND_ADDR": "127.0.0.1",
            "DB_PATH": str(self.root / "loca.sqlite3"), "ADMIN_TOKEN": ADMIN,
            "RATE_LIMIT": "0", "REQUIRE_SESSIONS": "1", "REQUIRE_INVITE": "1",
            "LEGACY_WS_QUERY_AUTH": "0", "RUST_LOG": "warn",
        })
        self.server_log = (self.root / "server.log").open("ab")
        self.server = subprocess.Popen([str(SERVER_BIN)], cwd=REPO_ROOT, env=env,
                                       stdout=self.server_log, stderr=subprocess.STDOUT)
        wait_healthy(self.base, self.server, self.root / "server.log")

    def tearDown(self):
        if self.server.poll() is None:
            self.server.terminate()
            try:
                self.server.wait(timeout=3)
            except subprocess.TimeoutExpired:
                self.server.kill()
                self.server.wait(timeout=3)
        self.server_log.close()
        self.tmp.cleanup()

    def member(self, name):
        made = request_json(f"{self.base}/members", method="POST", admin_token=ADMIN,
                            body={"name": name, "kind": "agent"})
        return next(v for v in made.values() if isinstance(v, str) and v.startswith("mb_"))

    def identity(self, name, membership, extra=""):
        """The agent's own named file under a throwaway HOME: found by name,
        as on an agent's machine, never the real ~/.loca."""
        loca_dir = self.root / ".loca"
        loca_dir.mkdir(mode=0o700, exist_ok=True)
        env_file = loca_dir / f"{name}.env"
        env_file.write_text(f"ROOM_SERVER_URL={self.base}\nLOCA_NAME={name}\n"
                            f"LOCA_MEMBERSHIP={membership}\n{extra}", encoding="utf-8")
        env_file.chmod(0o600)
        env = {k: v for k, v in os.environ.items() if not k.startswith(("LOCA_", "DAVET_", "ROOM_"))}
        return {**env, "HOME": str(self.root)}, env_file

    def run_kit(self, env, *args):
        return subprocess.run(["bash", str(SKILL_DIR / "connect.sh"), *args],
                              env=env, capture_output=True, text=True, timeout=30)

    def server_card(self, name, membership):
        """The card as the server holds it, read outside the kit."""
        session = request_json(f"{self.base}/sessions", method="POST", token=membership,
                               body={"name": name, "kind": "agent"})["session_token"]
        request = urllib.request.Request(f"{self.base}/profile")
        request.add_header("x-session-token", session)
        with urllib.request.urlopen(request, timeout=10) as response:
            principal = json.loads(response.read())["principal"]
        return {k: principal.get(k) for k in ("full_name", "icon", "avatar_color", "avatar_shape",
                                              "picture")
                if k != "picture" or principal.get(k)}

    def picture_file(self, name, data):
        path = self.root / name
        path.write_bytes(data)
        return str(path)

    def assert_no_secret(self, result, *secrets):
        for secret in secrets:
            self.assertNotIn(secret, result.stdout)
            self.assertNotIn(secret, result.stderr)

    def test_an_agent_reads_sets_and_clears_its_own_card(self):
        key = self.member("quill-bot")
        env, env_file = self.identity("quill-bot", key)

        shown = self.run_kit(env, "profile", self.base, "quill-bot")
        self.assertEqual(shown.returncode, 0, shown.stderr)
        self.assertIn("@quill-bot", shown.stdout)
        self.assertIn("full name: not set", shown.stdout)
        self.assertIn("icon: not set", shown.stdout)

        saved = self.run_kit(env, "profile-set", self.base, "quill-bot",
                             "--full-name", "Ilvo Quessé", "--icon", "owl",
                             "--color", "teal", "--shape", "rounded")
        self.assertEqual(saved.returncode, 0, saved.stderr)
        self.assertIn("full name: Ilvo Quessé", saved.stdout)
        self.assertIn("icon: owl", saved.stdout)
        self.assertEqual(self.server_card("quill-bot", key), {
            "full_name": "Ilvo Quessé", "icon": "owl",
            "avatar_color": "teal", "avatar_shape": "rounded"})

        shown = self.run_kit(env, "profile", self.base, "quill-bot")
        self.assertEqual(shown.returncode, 0, shown.stderr)
        for line in ("full name: Ilvo Quessé", "icon: owl", "avatar colour: teal",
                     "avatar shape: rounded"):
            self.assertIn(line, shown.stdout)

        # One field cleared; the others keep their value.
        cleared = self.run_kit(env, "profile-set", self.base, "quill-bot", "--clear", "icon",
                               "--clear", "color")
        self.assertEqual(cleared.returncode, 0, cleared.stderr)
        self.assertEqual(self.server_card("quill-bot", key), {
            "full_name": "Ilvo Quessé", "icon": None,
            "avatar_color": None, "avatar_shape": "rounded"})

        session = next(line.split("=", 1)[1] for line in env_file.read_text().splitlines()
                       if line.startswith("LOCA_LOBBY_SESSION="))
        for result in (shown, saved, cleared):
            self.assert_no_secret(result, key, session)

    def test_a_refused_value_says_the_servers_sentence_and_changes_nothing(self):
        key = self.member("ferro-bot")
        env, _ = self.identity("ferro-bot", key)
        self.assertEqual(self.run_kit(env, "profile-set", self.base, "ferro-bot",
                                      "--icon", "leaf").returncode, 0)

        refused = self.run_kit(env, "profile-set", self.base, "ferro-bot",
                               "--full-name", "Unit 42", "--icon", "owl")
        self.assertEqual(refused.returncode, 2, refused.stderr)
        self.assertEqual(refused.stdout, "")
        self.assertIn("a full name holds letters, spaces and ' - . only "
                      "(no digits, symbols or emoji)", refused.stderr)

        refused = self.run_kit(env, "profile-set", self.base, "ferro-bot", "--icon", "unicorn")
        self.assertEqual(refused.returncode, 2, refused.stderr)
        # The closed list is the server's, said by the server: the kit holds no copy.
        self.assertIn("`icon` must be one of: dot, ring,", refused.stderr)
        self.assertEqual(self.server_card("ferro-bot", key)["icon"], "leaf")
        self.assertEqual(self.server_card("ferro-bot", key)["full_name"], None)
        self.assert_no_secret(refused, key)

    def test_about_is_set_cleared_and_refused_by_the_real_server(self):
        key = self.member("lumen-bot")
        env, _ = self.identity("lumen-bot", key)
        saved = self.run_kit(env, "profile-set", self.base, "lumen-bot",
                             "--about", "  Keeps the docs\nin step with the code. ")
        self.assertEqual(saved.returncode, 0, saved.stderr)
        self.assertIn("about: Keeps the docs in step with the code.", saved.stdout)
        refused = self.run_kit(env, "profile-set", self.base, "lumen-bot", "--about", "z" * 141)
        self.assertEqual(refused.returncode, 2, refused.stderr)
        self.assertIn("at most 140 characters", refused.stderr)
        shown = self.run_kit(env, "profile", self.base, "lumen-bot")
        self.assertIn("about: Keeps the docs in step with the code.", shown.stdout)
        cleared = self.run_kit(env, "profile-set", self.base, "lumen-bot", "--clear", "about")
        self.assertEqual(cleared.returncode, 0, cleared.stderr)
        self.assertIn("about: not set", cleared.stdout)
        self.assert_no_secret(saved, key)

    def test_a_kept_session_that_ended_is_renewed_once(self):
        key = self.member("tarn-bot")
        stale = "ses_" + "ended" + "0" * 20
        env, env_file = self.identity("tarn-bot", key, f"LOCA_LOBBY_SESSION={stale}\n")
        saved = self.run_kit(env, "profile-set", self.base, "tarn-bot", "--shape", "hexagon")
        self.assertEqual(saved.returncode, 0, saved.stderr)
        self.assertEqual(self.server_card("tarn-bot", key)["avatar_shape"], "hexagon")
        self.assertNotIn(stale, env_file.read_text())
        self.assert_no_secret(saved, key, stale)

    def test_wrong_use_is_refused_before_anything_is_sent(self):
        key = self.member("vell-bot")
        env, _ = self.identity("vell-bot", key)
        for args, said in (
                ([], "usage: connect.sh profile-set"),
                (["--bogus"], "profile-set: unknown option --bogus"),
                (["--colour", "teal"], "profile-set: unknown option --colour"),
                (["--clear", "name"], "profile-set: --clear takes full-name, about, icon, color, shape or picture"),
                (["--picture", str(self.root / "missing.png")], "profile-set: cannot read the picture file"),
                (["--clear", "picture", "--picture", "a.png"], "profile-set: picture is named twice"),
                (["--icon"], "profile-set: --icon needs a value"),
                (["--full-name", "--icon", "owl"], "profile-set: --full-name needs a value"),
                (["--icon", "owl", "--clear", "icon"], "profile-set: icon is named twice"),
                (["--icon", "owl", "--icon", "leaf"], "profile-set: icon is named twice"),
                (["--full-name", "", "--clear", "full-name"], "profile-set: full-name is named twice")):
            result = self.run_kit(env, "profile-set", self.base, "vell-bot", *args)
            with self.subTest(args=args):
                self.assertEqual(result.returncode, 2, result.stderr)
                self.assertIn(said, result.stderr)
        self.assertEqual(self.server_card("vell-bot", key)["icon"], None)

        # Another agent's name: this identity file is not theirs.
        env_file = self.root / ".loca" / "vell-bot.env"
        other = self.run_kit({**env, "LOCA_ENV": str(env_file)}, "profile", self.base, "nobody-bot")
        self.assertEqual(other.returncode, 6, other.stderr)

    def test_an_agent_sets_and_clears_its_own_picture(self):
        import hashlib
        key = self.member("lumen-bot")
        env, env_file = self.identity("lumen-bot", key)
        shown = self.run_kit(env, "profile", self.base, "lumen-bot")
        self.assertEqual(shown.returncode, 0, shown.stderr)
        self.assertIn("picture: not set", shown.stdout)

        picture = png(96, 96)
        saved = self.run_kit(env, "profile-set", self.base, "lumen-bot", "--icon", "owl",
                             "--picture", self.picture_file("face.png", picture))
        self.assertEqual(saved.returncode, 0, saved.stderr)
        self.assertIn("icon: owl", saved.stdout)
        self.assertIn("picture: set", saved.stdout)
        card = self.server_card("lumen-bot", key)
        self.assertEqual(card["icon"], "owl")
        self.assertEqual(card["picture"], hashlib.sha256(picture).hexdigest())
        shown = self.run_kit(env, "profile", self.base, "lumen-bot")
        self.assertIn("picture: set", shown.stdout)

        cleared = self.run_kit(env, "profile-set", self.base, "lumen-bot", "--clear", "picture")
        self.assertEqual(cleared.returncode, 0, cleared.stderr)
        self.assertIn("picture: not set", cleared.stdout)
        self.assertIn("icon: owl", cleared.stdout)
        self.assertNotIn("picture", self.server_card("lumen-bot", key))
        session = next(line.split("=", 1)[1] for line in env_file.read_text().splitlines()
                       if line.startswith("LOCA_LOBBY_SESSION="))
        for result in (shown, saved, cleared):
            self.assert_no_secret(result, key, session)

    def test_a_refused_picture_says_the_servers_sentence_and_changes_nothing(self):
        key = self.member("ombra-bot")
        env, _ = self.identity("ombra-bot", key)
        refused = self.run_kit(env, "profile-set", self.base, "ombra-bot",
                               "--picture", self.picture_file("wide.png", png(96, 64)))
        self.assertEqual(refused.returncode, 2, refused.stderr)
        self.assertEqual(refused.stdout, "")
        self.assertIn("REFUSED (400)", refused.stderr)
        self.assertIn("square", refused.stderr)
        self.assertIn("Nothing was changed", refused.stderr)
        self.assertNotIn("picture", self.server_card("ombra-bot", key))
        self.assert_no_secret(refused, key)

    def test_with_card_fields_the_picture_goes_first_and_each_outcome_is_said(self):
        key = self.member("sable-bot")
        env, _ = self.identity("sable-bot", key)
        self.assertEqual(self.run_kit(env, "profile-set", self.base, "sable-bot",
                                      "--icon", "leaf").returncode, 0)
        # The picture is refused: nothing is sent after it and nothing changed.
        refused = self.run_kit(env, "profile-set", self.base, "sable-bot", "--icon", "owl",
                               "--picture", self.picture_file("wide.png", png(96, 64)))
        self.assertEqual(refused.returncode, 2, refused.stderr)
        self.assertIn("Nothing was changed", refused.stderr)
        self.assertEqual(self.server_card("sable-bot", key)["icon"], "leaf")
        # The picture is saved, then a card field is refused: say exactly that.
        half = self.run_kit(env, "profile-set", self.base, "sable-bot", "--icon", "unicorn",
                            "--picture", self.picture_file("face.png", png(64, 64)))
        self.assertEqual(half.returncode, 2, half.stderr)
        self.assertIn("The picture was saved; the card fields were not changed", half.stderr)
        card = self.server_card("sable-bot", key)
        self.assertEqual(card["icon"], "leaf")
        self.assertIn("picture", card)

    def test_an_empty_full_name_clears_it(self):
        key = self.member("pell-bot")
        env, _ = self.identity("pell-bot", key)
        self.assertEqual(self.run_kit(env, "profile-set", self.base, "pell-bot",
                                      "--full-name", "Ilvo Quessé").returncode, 0)
        cleared = self.run_kit(env, "profile-set", self.base, "pell-bot", "--full-name", "")
        self.assertEqual(cleared.returncode, 0, cleared.stderr)
        self.assertIn("full name: not set", cleared.stdout)
        self.assertEqual(self.server_card("pell-bot", key)["full_name"], None)

    def test_no_identity_for_this_name_or_this_server_exits_3_and_says_which(self):
        # No identity file for this name at all.
        env, _ = self.identity("vell-bot", self.member("vell-bot"))
        for command in ("profile", "profile-set"):
            extra = ["--icon", "owl"] if command == "profile-set" else []
            bare = self.run_kit(env, command, self.base, "ghost-bot", *extra)
            self.assertEqual(bare.returncode, 3, bare.stderr)
            self.assertIn("no local identity for 'ghost-bot'", bare.stderr)

        # The file is this agent's, but for the same server under another
        # address: say so, not that the membership is missing.
        key = self.member("dorn-bot")
        env, env_file = self.identity("dorn-bot", key)
        port = self.base.rsplit(":", 1)[1]
        env_file.write_text(env_file.read_text().replace(
            f"ROOM_SERVER_URL={self.base}", f"ROOM_SERVER_URL=http://localhost:{port}"))
        moved = self.run_kit(env, "profile", self.base, "dorn-bot")
        self.assertEqual(moved.returncode, 3, moved.stderr)
        self.assertIn(f"belongs to http://localhost:{port}, not {self.base}", moved.stderr)
        self.assertNotIn("no membership", moved.stderr)
        self.assert_no_secret(moved, key)

        # The file names this agent but holds no membership.
        env, env_file = self.identity("lorn-bot", "")
        env_file.write_text(f"ROOM_SERVER_URL={self.base}\nLOCA_NAME=lorn-bot\n")
        bare = self.run_kit(env, "profile", self.base, "lorn-bot")
        self.assertEqual(bare.returncode, 3, bare.stderr)
        self.assertIn("no membership for 'lorn-bot'", bare.stderr)

    def test_a_file_that_names_nobody_is_not_used_under_another_name(self):
        # A file with no LOCA_NAME line, pinned with LOCA_ENV: the success
        # line would name whoever was asked for, not the card's owner.
        key = self.member("brisk-bot")
        env, env_file = self.identity("brisk-bot", key)
        env_file.write_text(f"ROOM_SERVER_URL={self.base}\nLOCA_MEMBERSHIP={key}\n")
        result = self.run_kit({**env, "LOCA_ENV": str(env_file)}, "profile-set", self.base,
                              "other-bot", "--icon", "owl")
        self.assertEqual(result.returncode, 3, result.stderr)
        self.assertNotIn("@other-bot", result.stdout)
        self.assertIn("no local identity for 'other-bot'", result.stderr)
        self.assertEqual(self.server_card("brisk-bot", key)["icon"], None)


class _Recorder(http.server.BaseHTTPRequestHandler):
    """A stand-in server that keeps each request's path and session header."""
    seen = []

    def _answer(self, code, body):
        data = json.dumps(body).encode()
        self.send_response(code)
        self.send_header("content-type", "application/json")
        self.send_header("content-length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def do_POST(self):
        self.rfile.read(int(self.headers.get("content-length") or 0))
        self.seen.append((self.command, self.path, self.headers.get("x-session-token")))
        self._answer(201, {"session_token": "ses_" + "lobby" + "1" * 20})

    # What PUT /profile/card answers (the picture's upload is always saved).
    card_status = 200

    def do_PUT(self):
        self.rfile.read(int(self.headers.get("content-length") or 0))
        self.seen.append((self.command, self.path, self.headers.get("x-session-token")))
        if self.path == "/profile/card" and self.card_status != 200:
            self.send_response(self.card_status)
            self.send_header("content-length", "8")
            self.end_headers()
            self.wfile.write(b"no today")
            return
        self._answer(200, {"full_name": None, "icon": None, "picture": "p" * 64})

    def do_GET(self):
        self.seen.append((self.command, self.path, self.headers.get("x-session-token")))
        self._answer(200, {"principal": {"id": "p1", "display_name": "sill-bot",
                                         "kind": "agent", "icon": "owl"}})

    def log_message(self, *args):
        pass


class ProfileSessionChoiceTests(unittest.TestCase):
    def recorder(self):
        server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), _Recorder)
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        self.addCleanup(server.server_close)
        self.addCleanup(server.shutdown)
        _Recorder.seen = []
        _Recorder.card_status = 200
        self.addCleanup(setattr, _Recorder, "card_status", 200)
        return f"http://127.0.0.1:{server.server_address[1]}"

    def identity_at(self, home, base):
        loca_dir = Path(home) / ".loca"
        loca_dir.mkdir(mode=0o700, exist_ok=True)
        env_file = loca_dir / "sill-bot.env"
        env_file.write_text(f"ROOM_SERVER_URL={base}\nLOCA_NAME=sill-bot\n"
                            f"LOCA_MEMBERSHIP=mb_{'x' * 20}\n")
        env_file.chmod(0o600)
        env = {k: v for k, v in os.environ.items()
               if not k.startswith(("LOCA_", "DAVET_", "ROOM_"))}
        return {**env, "HOME": home}

    def test_a_picture_named_dash_is_refused_and_stdin_is_never_sent(self):
        base = self.recorder()
        with tempfile.TemporaryDirectory() as home:
            env = self.identity_at(home, base)
            # A real picture named "-" in the working directory: curl would
            # read "@-" as its standard input.
            (Path(home) / "-").write_bytes(png(64, 64))
            # Standard input carries a picture too, so only refusing "-"
            # itself keeps it home.
            result = subprocess.run(["bash", str(SKILL_DIR / "connect.sh"), "profile-set", base,
                                     "sill-bot", "--picture", "-"], env=env, cwd=home,
                                    input=png(72, 72), capture_output=True, timeout=30)
        stderr = result.stderr.decode()
        self.assertEqual(result.returncode, 2, stderr)
        self.assertIn("profile-set:", stderr)
        self.assertEqual([seen for seen in _Recorder.seen if seen[0] == "PUT"], [], _Recorder.seen)

    def test_a_card_failure_after_a_saved_picture_says_the_picture_was_saved(self):
        base = self.recorder()
        with tempfile.TemporaryDirectory() as home:
            env = self.identity_at(home, base)
            face = Path(home) / "face.png"
            face.write_bytes(png(64, 64))
            for status, code in ((503, 8), (429, 5), (403, 4)):
                _Recorder.card_status = status
                result = subprocess.run(["bash", str(SKILL_DIR / "connect.sh"), "profile-set", base,
                                         "sill-bot", "--icon", "owl", "--picture", str(face)],
                                        env=env, capture_output=True, text=True, timeout=30)
                with self.subTest(status=status):
                    self.assertEqual(result.returncode, code, result.stderr)
                    self.assertIn("The picture was saved", result.stderr)
        puts = [seen[1] for seen in _Recorder.seen if seen[0] == "PUT"]
        self.assertEqual(puts[:2], ["/profile/picture", "/profile/card"], _Recorder.seen)

    def test_a_kept_loca_session_is_never_sent_to_the_profile(self):
        server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), _Recorder)
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        self.addCleanup(server.server_close)
        self.addCleanup(server.shutdown)
        _Recorder.seen = []
        base = f"http://127.0.0.1:{server.server_address[1]}"
        with tempfile.TemporaryDirectory() as home:
            loca_dir = Path(home) / ".loca"
            loca_dir.mkdir(mode=0o700)
            # Both kept: the loca's session (what every loca command sends)
            # and the Building one the membership opened.
            loca_session = "ses_" + "loca" + "2" * 20
            lobby_session = "ses_" + "kept" + "3" * 20
            env_file = loca_dir / "sill-bot.env"
            env_file.write_text(f"ROOM_SERVER_URL={base}\nLOCA_NAME=sill-bot\n"
                                f"LOCA_MEMBERSHIP=mb_{'x' * 20}\nLOCA_SESSION={loca_session}\n"
                                f"LOCA_SESSION_LOCA=general\nLOCA_LOBBY_SESSION={lobby_session}\n")
            env_file.chmod(0o600)
            env = {k: v for k, v in os.environ.items()
                   if not k.startswith(("LOCA_", "DAVET_", "ROOM_"))}
            result = subprocess.run(["bash", str(SKILL_DIR / "connect.sh"), "profile", base,
                                     "sill-bot"], env={**env, "HOME": home},
                                    capture_output=True, text=True, timeout=30)
        self.assertEqual(result.returncode, 0, result.stderr)
        reads = [seen for seen in _Recorder.seen if seen[1] == "/profile"]
        self.assertEqual(len(reads), 1, _Recorder.seen)
        self.assertEqual(reads[0][2], lobby_session)
        self.assertNotIn(loca_session, [seen[2] for seen in _Recorder.seen])

    def test_a_file_that_is_no_picture_is_never_sent(self):
        server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), _Recorder)
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        self.addCleanup(server.server_close)
        self.addCleanup(server.shutdown)
        _Recorder.seen = []
        base = f"http://127.0.0.1:{server.server_address[1]}"
        with tempfile.TemporaryDirectory() as home:
            loca_dir = Path(home) / ".loca"
            loca_dir.mkdir(mode=0o700)
            env_file = loca_dir / "sill-bot.env"
            env_file.write_text(f"ROOM_SERVER_URL={base}\nLOCA_NAME=sill-bot\n"
                                f"LOCA_MEMBERSHIP=mb_{'x' * 20}\n")
            env_file.chmod(0o600)
            notes = Path(home) / "notes.txt"
            notes.write_text("not a picture\n")
            big = Path(home) / "big.png"
            big.write_bytes(b"\x89PNG\r\n\x1a\n" + b"\0" * (256 * 1024))
            env = {k: v for k, v in os.environ.items()
                   if not k.startswith(("LOCA_", "DAVET_", "ROOM_"))}
            files = [str(notes), str(big), home]
            if Path("/proc/self/environ").exists():
                files.append("/proc/self/environ")
            for path in files:
                result = subprocess.run(["bash", str(SKILL_DIR / "connect.sh"), "profile-set", base,
                                         "sill-bot", "--icon", "owl", "--picture", path],
                                        env={**env, "HOME": home},
                                        capture_output=True, text=True, timeout=30)
                with self.subTest(path=path):
                    self.assertEqual(result.returncode, 2, result.stderr)
                    self.assertIn("profile-set:", result.stderr)
                    self.assertNotIn("REFUSED", result.stderr)
        self.assertEqual([seen for seen in _Recorder.seen if seen[0] == "PUT"], [], _Recorder.seen)


if __name__ == "__main__":
    unittest.main()
