"""A renewed session is kept with the loca it opens.

A session opens only the loca it was taken for, and the kit decides which
loca a kept session fits by LOCA_SESSION_LOCA. After a server restart the
listener renews one session per loca and wrote each into LOCA_SESSION
without its loca. In several locas the file then held the last renewed
loca's session under another loca's name; the kit presented it at that
other loca's door with the invite, the server answered 401 "davet
required", and every read there failed until someone looked.
"""
import io
import json
import os
import tempfile
import unittest
from unittest import mock

from test_credentials import credentials, isolated_environment, listen, write_env


class RenewedSessionKeepsItsLocaTest(unittest.TestCase):
    def test_a_renewal_writes_the_session_with_its_loca(self):
        with tempfile.TemporaryDirectory() as tmp, isolated_environment(tmp):
            identity = write_env(
                tmp,
                "worker.env",
                ROOM_SERVER_URL="https://loca.example",
                LOCA_NAME="worker",
                DAVET_alpha="dv_alpha",
                DAVET_beta="dv_beta",
                LOCA_SESSION="sess_alpha_old",
                LOCA_SESSION_LOCA="alpha",
            )
            credentials.load_local_env("worker")
            self.addCleanup(listen.ROOM_SESSIONS.clear)
            listen.ROOM_SESSIONS.clear()

            def mint(request, timeout=None):
                loca = json.loads(request.data.decode())["loca"]
                return io.BytesIO(json.dumps({"session_token": f"sess_{loca}_new"}).encode())

            with mock.patch.object(listen.urllib.request, "urlopen", side_effect=mint), \
                    mock.patch.object(listen.sys, "stderr", io.StringIO()):
                self.assertIsNotNone(
                    listen.renew_session("wss://loca.example/ws?room=beta&name=worker"))

            kept = dict(line.split("=", 1)
                        for line in identity.read_text(encoding="utf-8").splitlines() if "=" in line)
            self.assertEqual((kept.get("LOCA_SESSION"), kept.get("LOCA_SESSION_LOCA")),
                             ("sess_beta_new", "beta"))
            self.assertEqual((os.environ.get("LOCA_SESSION"), os.environ.get("LOCA_SESSION_LOCA")),
                             ("sess_beta_new", "beta"))


if __name__ == "__main__":
    unittest.main()
