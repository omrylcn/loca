import re
import stat
import subprocess
import tempfile
import unittest
from pathlib import Path


REPO_DIR = Path(__file__).resolve().parents[3]
INIT = REPO_DIR / "scripts" / "init-self-host.sh"


class SelfHostInitTests(unittest.TestCase):
    def test_initializer_writes_private_random_environment_and_refuses_overwrite(self):
        with tempfile.TemporaryDirectory() as tmp:
            output = Path(tmp) / ".env"
            first = subprocess.run(
                [
                    str(INIT),
                    "--server-url",
                    "https://loca.example.com",
                    "--output",
                    str(output),
                ],
                text=True,
                capture_output=True,
                timeout=5,
                check=False,
            )
            self.assertEqual(first.returncode, 0, first.stderr)
            values = dict(
                line.split("=", 1)
                for line in output.read_text(encoding="utf-8").splitlines()
            )
            self.assertRegex(values["ADMIN_TOKEN"], r"^adm_[0-9a-f]{64}$")
            self.assertEqual(
                values["PUBLIC_SERVER_URL"], "https://loca.example.com"
            )
            self.assertEqual(stat.S_IMODE(output.stat().st_mode), 0o600)

            second = subprocess.run(
                [
                    str(INIT),
                    "--server-url",
                    "https://loca.example.com",
                    "--output",
                    str(output),
                ],
                text=True,
                capture_output=True,
                timeout=5,
                check=False,
            )
            self.assertEqual(second.returncode, 2)
            self.assertIn("refusing to overwrite", second.stderr)

    def test_initializer_rejects_non_https_or_path_origins(self):
        for server in (
            "http://loca.example.com",
            "https://loca.example.com/path",
            "https://user:pass@loca.example.com",
        ):
            with self.subTest(server=server), tempfile.TemporaryDirectory() as tmp:
                output = Path(tmp) / ".env"
                result = subprocess.run(
                    [
                        str(INIT),
                        "--server-url",
                        server,
                        "--output",
                        str(output),
                    ],
                    text=True,
                    capture_output=True,
                    timeout=5,
                    check=False,
                )
                self.assertEqual(result.returncode, 2)
                self.assertFalse(output.exists())

    def test_initializer_names_a_published_image_only_by_a_fixed_version(self):
        digest = "ghcr.io/omrylcn/loca@sha256:" + "a" * 64
        for image, taken in (
            ("ghcr.io/omrylcn/loca:0.38.0", True),
            ("registry.example.com:5000/team/loca:1.2.3", True),
            (digest, True),
            ("ghcr.io/omrylcn/loca", False),
            ("ghcr.io/omrylcn/loca:latest", False),
            ("ghcr.io/omrylcn/loca:0.38", False),
            ("ghcr.io/omrylcn/loca:0.38.0\nROOM_TOKEN=x", False),
            ("", False),
        ):
            with self.subTest(image=image), tempfile.TemporaryDirectory() as tmp:
                output = Path(tmp) / ".env"
                result = subprocess.run(
                    [str(INIT), "--server-url", "https://loca.example.com",
                     "--image", image, "--output", str(output)],
                    text=True, capture_output=True, timeout=5, check=False,
                )
                self.assertEqual(result.returncode, 0 if taken else 2, result.stderr)
                self.assertEqual(output.exists(), taken)
                if taken:
                    self.assertIn(f"LOCA_IMAGE={image}\n", output.read_text(encoding="utf-8"))
                    self.assertIn("docker compose pull", result.stdout)


class ComposeUpgradeSpaceTests(unittest.TestCase):
    """The shipped compose file must leave room for the upgrade's VACUUM."""

    def test_sqlite_temporary_files_are_not_on_the_small_tmpfs(self):
        # v0.14.0's one-time clean-up (VACUUM) writes a temporary copy of the
        # whole database to SQLite's temporary directory. The container's /tmp
        # is a 16 MB tmpfs, so with the default directory any database larger
        # than that stopped the start with "database or disk is full" (seen on
        # a 249 MB database). The temporary directory must be the data volume.
        compose = (Path(__file__).resolve().parents[3] / "docker-compose.yml").read_text(
            encoding="utf-8"
        )
        self.assertRegex(compose, r"(?m)^\s+- /tmp:size=\d+m", "this test is about the tmpfs")
        self.assertRegex(compose, r"(?m)^\s+- agent-room-data:/data\s*$")
        self.assertRegex(compose, r"(?m)^\s+SQLITE_TMPDIR: /data\s*$")


def _service(compose, name):
    """The lines of one top-level service of a compose file, by indentation."""
    lines = compose.splitlines()
    start = lines.index(f"  {name}:")
    block = []
    for line in lines[start + 1:]:
        if line.strip() and not line.startswith("    ") and not line.lstrip().startswith("#"):
            break
        block.append(line)
    return "\n".join(block)


def _env(service, key):
    found = re.search(rf"(?m)^\s+{key}:\s*\"?([^\"\s]+)\"?\s*$", service)
    return found.group(1) if found else None


def _mounts(service):
    return dict(
        (target, volume)
        for volume, target in re.findall(r"(?m)^\s+- ([\w-]+):(/[^\s:]+)\s*$", service)
    )


class ComposeMeetingSocketTests(unittest.TestCase):
    """Turning on the meeting profile must be enough for room-server to use media."""

    def test_room_server_names_the_control_socket_media_creates(self):
        # 0.34.0 shipped compose files that started media but never told
        # room-server where its control socket was (LOCA_MEDIA_SOCKET): media
        # ran healthy and Meeting stayed unavailable. room-server must name
        # <media's LOCA_MEDIA_SOCKET_DIR>/ctl.sock, inside the volume both mount.
        # (compose.dev.yml has no root key, so no Meetings: not checked here.)
        compose = (Path(__file__).resolve().parents[3] / "docker-compose.yml").read_text(
            encoding="utf-8"
        )
        server = _service(compose, "room-server")
        media = _service(compose, "media")
        self.assertIn('command: ["loca-media"]', media, "this test is about media")
        socket_dir = _env(media, "LOCA_MEDIA_SOCKET_DIR")
        self.assertTrue(socket_dir, "media names its socket directory")
        volume = _mounts(media).get(socket_dir)
        self.assertTrue(volume, "media's socket directory is a volume")
        self.assertEqual(
            _mounts(server).get(socket_dir), volume,
            "room-server mounts the same volume at the same place",
        )
        self.assertEqual(_env(server, "LOCA_MEDIA_SOCKET"), f"{socket_dir}/ctl.sock")
        self.assertNotIn("profiles:", server, "room-server runs without the profile")


class ComposeTranscriptTests(unittest.TestCase):
    """Turning on the transcript profile must connect media, scribe and room-server, and nothing more."""

    def setUp(self):
        self.compose = (Path(__file__).resolve().parents[3] / "docker-compose.yml").read_text(
            encoding="utf-8"
        )
        self.server = _service(self.compose, "room-server")
        self.media = _service(self.compose, "media")
        self.scribe = _service(self.compose, "scribe")
        self.assertIn('command: ["loca-scribe"]', self.scribe, "this test is about scribe")

    def test_room_server_names_the_control_socket_scribe_creates(self):
        socket_dir = _env(self.scribe, "LOCA_SCRIBE_SOCKET_DIR")
        self.assertTrue(socket_dir, "scribe names its socket directory")
        volume = _mounts(self.scribe).get(socket_dir)
        self.assertTrue(volume, "scribe's socket directory is a volume")
        self.assertEqual(_mounts(self.server).get(socket_dir), volume)
        self.assertEqual(_env(self.server, "LOCA_SCRIBE_SOCKET"), f"{socket_dir}/ctl.sock")

    def test_scribe_reads_the_tap_media_writes(self):
        tap_dir = _env(self.media, "LOCA_MEDIA_TAP_DIR")
        self.assertTrue(tap_dir, "media names its tap directory")
        volume = _mounts(self.media).get(tap_dir)
        self.assertTrue(volume, "media's tap directory is a volume")
        self.assertEqual(_mounts(self.scribe).get(tap_dir), volume, "scribe mounts the same volume")
        self.assertEqual(_env(self.scribe, "LOCA_MEDIA_TAP"), f"{tap_dir}/tap.sock")
        self.assertNotIn(volume, _mounts(self.server).values(), "room-server never reads the sound")

    def test_scribe_runs_only_with_its_profile_closed_and_bounded(self):
        self.assertRegex(self.scribe, r'profiles: \["transcript"\]')
        self.assertIn("read_only: true", self.scribe)
        self.assertIn('user: "10001:10001"', self.scribe)
        self.assertNotIn("ports:", self.scribe, "nothing reaches scribe from outside")
        self.assertRegex(self.scribe, r"(?m)^\s+memory: 256M\s*$")

    def test_the_speech_service_key_is_a_file_never_a_value_in_the_environment(self):
        key_file = _env(self.scribe, "LOCA_SCRIBE_STT_KEY_FILE")
        self.assertTrue(key_file and key_file.startswith("/run/secrets/"), key_file)
        self.assertNotRegex(self.scribe, r"(?m)^\s+LOCA_SCRIBE_STT_KEY:")
        self.assertRegex(self.compose, r"(?m)^\s+environment: LOCA_SCRIBE_STT_KEY\s*$")


class PublishedImageTests(unittest.TestCase):
    """The image people pull: closed by default, one for every service, out only after its release."""

    def _read(self, name):
        return (REPO_DIR / name).read_text(encoding="utf-8")

    def test_the_image_is_closed_and_only_the_sandbox_command_opens_it(self):
        closed = ("REQUIRE_ADMIN_TOKEN", "REQUIRE_INVITE", "REQUIRE_SESSIONS")
        dockerfile, sandbox = self._read("Dockerfile"), self._read("scripts/loca-sandbox.sh")
        for name in closed:
            self.assertRegex(dockerfile, rf"(?m)^ENV .*\b{name}=1\b")
            self.assertIn(f"{name}=0", sandbox)
        self.assertIn('command: ["loca-sandbox"]', self._read("compose.dev.yml"))
        self.assertNotIn("loca-sandbox", self._read("docker-compose.yml"))

    def test_every_service_runs_the_image_the_environment_names(self):
        images = re.findall(r"(?m)^    image: (.+)$", self._read("docker-compose.yml"))
        self.assertEqual(images, ['"${LOCA_IMAGE:-loca-room-server}"'] * 3)

    def test_the_image_is_published_only_from_a_published_release(self):
        workflow = self._read(".github/workflows/image.yml")
        triggers = workflow[workflow.index("\non:\n"):workflow.index("\npermissions:\n")]
        self.assertEqual(re.findall(r"(?m)^  (\w+):", triggers), ["release", "workflow_dispatch"])
        self.assertIn("types: [published]", triggers)
        order = [workflow.index(step) for step in (
            "verify-ssh-tag.sh", "image-smoke.sh", "docker push", "imagetools create")]
        self.assertEqual(order, sorted(order))


if __name__ == "__main__":
    unittest.main()
