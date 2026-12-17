"""process_end.py ends a process with the code a plain `raise SystemExit(main())` gives."""

import os
import signal
import subprocess
import sys
import unittest
from pathlib import Path

SKILL_DIR = Path(__file__).resolve().parents[1]
ENDINGS = ("return 3", "return None", "return 'why'", "raise SystemExit(4)", "raise SystemExit('why')",
           "raise ValueError('no')", "sys.stdout = None; return 5", "sys.stdout.close(); return 0",
           "print('said'); return 0")


def run(body, ending):
    code = (f"import sys; sys.path.insert(0, {str(SKILL_DIR)!r}); from process_end import exit_after\n"
            f"def main():\n    {body}\n{ending}\n")
    return subprocess.run([sys.executable, "-c", code], capture_output=True, text=True, timeout=30)


class ProcessEndTests(unittest.TestCase):
    def test_every_ending_has_the_code_and_output_of_a_plain_exit(self):
        for body in ENDINGS:
            with self.subTest(body):
                plain, ended = run(body, "raise SystemExit(main())"), run(body, "exit_after(main)")
                self.assertEqual((ended.returncode, ended.stdout), (plain.returncode, plain.stdout), ended.stderr)

    @unittest.skipUnless(os.name == "posix", "signals")
    def test_ctrl_c_ends_it_by_the_signal(self):
        ended = run("print('said', flush=False); raise KeyboardInterrupt", "exit_after(main)")
        self.assertEqual((ended.returncode, ended.stdout), (-signal.SIGINT, "said\n"))


if __name__ == "__main__":
    unittest.main()
