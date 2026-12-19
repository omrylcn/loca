"""make quick: ShellCheck runs on the shell scripts when it is installed, and a missing one is said as skipped."""
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

REPO = Path(__file__).resolve().parents[3]


def quick(shellcheck, home):
    env = {**os.environ, "HOME": home, "LOCA_ENV": str(Path(home) / "loca.env")}
    run = subprocess.run(["make", "--no-print-directory", "quick", f"SHELLCHECK={shellcheck}"],
                         cwd=REPO, env=env, capture_output=True, text=True, timeout=600)
    return run.stdout + run.stderr


class QuickShellCheckTests(unittest.TestCase):
    def test_runs_shellcheck_on_the_scripts_and_shows_what_it_found(self):
        with tempfile.TemporaryDirectory() as tmp:
            seen = Path(tmp) / "args"
            fake = Path(tmp) / "shellcheck"
            fake.write_text(f'#!/bin/sh\nprintf "%s\\n" "$@" > "{seen}"\necho "SC2086 fixture finding"\nexit 1\n')
            fake.chmod(0o755)
            out = quick(str(fake), tmp)
            self.assertIn("FAIL  shellcheck", out)
            self.assertIn("SC2086 fixture finding", out)
            self.assertIn("skill/agent-room/connect.sh", seen.read_text().splitlines())

    def test_says_plainly_that_it_was_skipped_when_not_installed(self):
        with tempfile.TemporaryDirectory() as tmp:
            out = quick(str(Path(tmp) / "no-such-shellcheck"), tmp)
            self.assertIn("skip  shellcheck (not installed", out)
            self.assertNotIn("FAIL  shellcheck", out)


if __name__ == "__main__":
    unittest.main()
