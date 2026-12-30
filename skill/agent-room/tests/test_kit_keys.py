"""The kit's DAVET_<loca> key, pinned by the table the server also reads.

The kit keeps a loca's invite under ``DAVET_`` plus the loca's name with every
character other than ``A-Za-z0-9_`` turned into ``_``. Two locas whose names
map to one key would share one invite line and overwrite each other, so the
server refuses a new loca whose key an existing loca already has
(``crates/server/src/hub/loca_name.rs``: ``kit_key`` and ``kit_key_shell``,
tested against ``fixtures/kit_keys.json``). This test holds every spelling of
the mapping in the kit to that same table: Python's (``listen.py``,
``credentials.py``) maps per character, and so does ``connect.sh``;
``setup.ps1`` leaves it to ``credentials.py``. A ``connect.sh`` before 0.41.0 mapped per
byte (the table's ``shell``): such a line is still read, by every part.
"""
import http.server
import json
import os
import pathlib
import subprocess
import sys
import tempfile
import threading
import unittest
import urllib.parse
from unittest import mock

KIT = pathlib.Path(__file__).resolve().parents[1]
sys.path.insert(0, str(KIT))

import credentials  # noqa: E402
import listen  # noqa: E402

CASES = json.loads((KIT / "tests" / "fixtures" / "kit_keys.json").read_text(encoding="utf-8"))


class KitKeyTests(unittest.TestCase):
    def test_the_table_holds_the_collisions_the_server_refuses(self):
        keys = {}
        for case in CASES:
            keys.setdefault(case["python"], []).append(case["name"])
        self.assertEqual(sorted(keys["my_loca"]), ["my loca", "my-loca", "my.loca", "my_loca"])

    def test_listener_key(self):
        for case in CASES:
            self.assertEqual(listen.room_env_key(case["name"]), "DAVET_" + case["python"], case)

    def test_credentials_key(self):
        """An invite is found as the listener filed it, and as connect.sh did."""
        for case in CASES:
            for spelled in (case["python"], case["shell"]):
                env = {"DAVET_" + spelled: "dv_synthetic", "ROOM_TOKEN": ""}
                with mock.patch.dict(os.environ, env, clear=True):
                    self.assertEqual(credentials.token_for_room(case["name"]), "dv_synthetic", case)

    def test_connect_sh_var(self):
        script = ('eval "$(sed -n "/^$2() {/p" "$1")"; var=$2; shift 2; '
                  'for n in "$@"; do "$var" "$n"; printf "\\n"; done')
        names = [case["name"] for case in CASES]
        for function, column in (("_var", "python"), ("_var_older", "shell")):
            for language in ("C", "C.UTF-8"):
                out = subprocess.run(
                    ["bash", "-c", script, "_", str(KIT / "connect.sh"), function, *names],
                    capture_output=True, check=True, env={**os.environ, "LC_ALL": language},
                ).stdout.decode("utf-8").split("\n")[:-1]
                self.assertEqual(out, [case[column] for case in CASES], (function, language))

    def test_setup_ps1_leaves_the_spelling_to_credentials_py(self):
        """.NET counts an emoji as two letters, and its -replace ignores case."""
        text = (KIT / "setup.ps1").read_text(encoding="utf-8")
        self.assertIn('$updates["invite:" + [uri]::EscapeDataString($inviteLoca)] = $token', text)
        self.assertNotIn("DAVET_", text)
        for case in CASES:
            given = json.dumps({"invite:" + urllib.parse.quote(case["name"], safe=""): "dv_synthetic"})
            with tempfile.TemporaryDirectory() as temp:
                path = pathlib.Path(temp) / "worker.env"
                subprocess.run([sys.executable, str(KIT / "credentials.py"), "update-json", str(path)],
                               input=given, text=True, check=True)
                self.assertEqual(path.read_text(encoding="utf-8"), f"DAVET_{case['python']}=dv_synthetic\n")


class Seated(http.server.BaseHTTPRequestHandler):
    """A Building where the agent sits in ``işler``, by the invite dv_seat."""

    def log_message(self, *_):
        pass

    def do_GET(self):
        path, key = urllib.parse.unquote(self.path), self.headers.get("x-room-token")
        said = {
            ("/health", key): {"ok": True},
            ("/whoami", "mb_seat"): {"kind": "member", "name": "worker", "member_kind": "agent",
                                     "locas": ["işler"]},
            ("/whoami", "dv_seat"): {"kind": "davet", "loca": "işler"},
            ("/rooms/işler/messages", "dv_seat"): [{"id": 1, "text": "merhaba"}],
        }.get((path, key))
        body = json.dumps(said).encode() if said is not None else b"davet required"
        self.send_response(200 if said is not None else 401)
        self.send_header("content-length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)


class InviteForALocaInAnyLetterTests(unittest.TestCase):
    """Whichever part of the kit filed the invite, every part finds it."""

    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.home = pathlib.Path(temp.name)
        (self.home / ".loca").mkdir()
        self.env_file = self.home / ".loca" / "worker.env"
        server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Seated)
        threading.Thread(target=server.serve_forever, daemon=True).start()
        self.addCleanup(server.server_close)
        self.addCleanup(server.shutdown)
        self.origin = f"http://127.0.0.1:{server.server_port}"
        # doctor --fix ends one of two listeners alike; it is to see none here.
        blind = self.home / "bin"
        blind.mkdir()
        (blind / "pgrep").write_text("#!/bin/sh\nexit 1\n", encoding="utf-8")
        (blind / "pgrep").chmod(0o700)
        self.env = {"HOME": str(self.home), "PATH": f"{blind}:{os.environ['PATH']}",
                    "LOCA_ENV": str(self.env_file), "LANG": "C.UTF-8"}

    def connect(self, *args):
        return subprocess.run([str(KIT / "connect.sh"), *args], env=self.env, capture_output=True,
                              encoding="utf-8", timeout=60, check=False)

    def test_connect_sh_reads_it_and_never_calls_it_stale(self):
        for key in ("DAVET_i_ler", "DAVET_i__ler"):
            with self.subTest(key=key):
                self.env_file.write_text(
                    f"ROOM_SERVER_URL={self.origin}\nLOCA_NAME=worker\nLOCA_MEMBERSHIP=mb_seat\n"
                    f"{key}=dv_seat\nDAVET_gone=dv_gone\n", encoding="utf-8")
                read = self.connect("recent", self.origin, "işler")
                self.assertIn("merhaba", read.stdout, read.stderr)
                status = self.connect("status", self.origin, "worker")
                self.assertIn("INVITED (davet verified)", status.stdout, status.stderr)
                self.assertNotIn("i_", status.stdout)  # under no "stale" line
                fixed = self.connect("doctor", self.origin, "--fix")
                self.assertIn("removed local invite", fixed.stdout, fixed.stderr)
                kept = self.env_file.read_text(encoding="utf-8")
                self.assertIn(f"{key}=dv_seat\n", kept)
                self.assertNotIn("DAVET_gone", kept)

    def test_the_listener_keeps_a_seats_invite(self):
        for key in ("DAVET_i_ler", "DAVET_i__ler"):
            env = {"LOCA_ENV": str(self.env_file), key: "dv_seat", "DAVET_gone": "dv_gone"}
            self.env_file.write_text(f"{key}=dv_seat\nDAVET_gone=dv_gone\n", encoding="utf-8")
            with self.subTest(key=key), mock.patch.dict(os.environ, env, clear=True):
                self.assertTrue(listen.kept_invite_matches("işler", listen.invite_management_id("dv_seat")))
                self.assertEqual(listen.drop_unlisted_room_invites(["işler"]), ["gone"])
                self.assertEqual(self.env_file.read_text(encoding="utf-8"), "DAVET_i_ler=dv_seat\n")
                self.assertEqual(credentials.token_for_room("işler"), "dv_seat")

    def test_of_two_kept_invites_the_one_that_fits_the_seat_stays(self):
        both = {"DAVET_i_ler": "dv_revoked", "DAVET_i__ler": "dv_seat"}

        def file_holds():
            return self.env_file.read_text(encoding="utf-8").split()

        for act, kept in (
            (lambda: listen.kept_invite_matches("işler", listen.invite_management_id("dv_seat")),
             ["DAVET_i_ler=dv_seat"]),
            (lambda: listen.store_room_invite("işler", "dv_called"), ["DAVET_i_ler=dv_called"]),
            (lambda: listen.clear_room_invite("işler", "dv_revoked"), []),
            (lambda: listen.clear_room_invite("işler", "dv_raced"), [f"{k}={v}" for k, v in both.items()]),
        ):
            self.env_file.write_text("".join(f"{k}={v}\n" for k, v in both.items()), encoding="utf-8")
            with self.subTest(kept=kept), \
                    mock.patch.dict(os.environ, {"LOCA_ENV": str(self.env_file), **both}, clear=True):
                act()
                self.assertEqual(file_holds(), kept)
                self.assertEqual([f"{k}={v}" for k, v in os.environ.items() if k.startswith("DAVET_")], kept)


if __name__ == "__main__":
    unittest.main()
