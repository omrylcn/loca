"""scripts/area-status.py: which feature pages the code has moved past."""

import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

SCRIPT = Path(__file__).resolve().parents[3] / "scripts" / "area-status.py"
PAGE = "docs/dev/features/notes.md"


class AreaStatusTests(unittest.TestCase):
    def setUp(self):
        held = tempfile.TemporaryDirectory()
        self.addCleanup(held.cleanup)
        self.root = Path(held.name)
        self.git("init", "-q")
        self.write("Cargo.toml", 'version = "1.0.0"\n')
        self.write("web/notes.js", "one\n")
        self.write("web/shared.js", "one\n")
        self.page("Verified: 1.0.0\n")
        self.commit("Release 1.0.0")

    def git(self, *args):
        subprocess.run(["git", "-C", str(self.root), "-c", "user.name=t", "-c", "user.email=t@example.test", *args],
                       check=True, capture_output=True)

    def write(self, name, text):
        path = self.root / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text, encoding="utf-8")

    def page(self, stamp):
        self.write(PAGE, f"# Notes\n{stamp}\n## Where it lives\n- `web/notes.js`: it\n"
                         "- also uses: `web/other.js` (paints it),\n  `web/shared.js` (see other.md)\n\n## Wire\n")

    def commit(self, message):
        self.git("add", "-A")
        self.git("commit", "-qm", message)

    def run_script(self, *args):
        return subprocess.run([sys.executable, str(SCRIPT), "--root", str(self.root), *args],
                              capture_output=True, text=True)

    def test_a_page_is_current_while_its_own_files_are_unchanged(self):
        self.write("web/shared.js", "two\n")
        self.write("Cargo.toml", 'version = "1.1.0"\n')
        self.commit("Another area, and a release")
        done = self.run_script("--check")
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertIn("notes: current: verified 1.0.0", done.stdout)

    def test_a_change_in_its_files_makes_it_old_until_it_is_verified_again(self):
        self.write("web/notes.js", "two\n")
        self.commit("Change how notes save")
        done = self.run_script("--check", "notes")
        self.assertEqual(done.returncode, 1)
        self.assertIn("OLD, read the code first: verified 1.0.0, 1 commits since", done.stdout)
        self.assertIn("Change how notes save", done.stdout)
        self.write("Cargo.toml", 'version = "1.1.0"\n')
        self.page("Verified: 1.1.0\n")
        self.commit("Release 1.1.0")
        self.assertEqual(self.run_script("--check").returncode, 0)

    def test_a_file_another_page_names_is_not_counted_under_a_glob(self):
        self.write("docs/dev/features/kit.md", "# Kit\nVerified: 1.0.0\n\n## Where it lives\n- `web/`: all of it\n\n## Wire\n")
        self.write("web/kit.js", "one\n")
        self.commit("A page that covers a directory")
        self.write("web/notes.js", "two\n")
        self.commit("Change how notes save")
        self.assertIn("kit: current", self.run_script().stdout)
        self.write("web/kit.js", "two\n")
        self.commit("Change the kit")
        done = self.run_script("kit").stdout
        self.assertIn("1 commits since", done)
        self.assertNotIn("Change how notes save", done)

    def test_a_page_without_a_version_is_old_and_does_not_fail_the_check(self):
        self.page("")
        self.commit("Drop the version")
        done = self.run_script("--check")
        self.assertIn("never verified", done.stdout)
        self.assertEqual(done.returncode, 0)

    def test_a_change_after_the_stamp_shows_even_when_its_version_comes_later(self):
        self.page("Verified: 1.1.0\n")
        self.commit("Check the page for 1.1.0")
        self.write("web/notes.js", "two\n")
        self.commit("One more change")
        self.write("Cargo.toml", 'version = "1.1.0"\n')
        self.commit("Release 1.1.0")
        done = self.run_script("--check")
        self.assertEqual(done.returncode, 1)
        self.assertIn("One more change", done.stdout)

    def test_the_version_set_before_the_code_it_shipped_does_not_make_a_checked_page_old(self):
        self.write("Cargo.toml", 'version = "1.1.0"\n')
        self.commit("Prepare 1.1.0")
        self.write("web/notes.js", "two\n")
        self.commit("The change 1.1.0 ships")
        self.page("Verified: 1.1.0\n")
        self.commit("Check the page")
        self.assertEqual(self.run_script("--check").returncode, 0)

    def test_a_shallow_clone_is_refused(self):
        with tempfile.TemporaryDirectory() as into:
            subprocess.run(["git", "clone", "-q", "--depth", "1", f"file://{self.root}", f"{into}/c"], check=True)
            done = subprocess.run([sys.executable, str(SCRIPT), "--root", f"{into}/c"], capture_output=True, text=True)
        self.assertNotEqual(done.returncode, 0)
        self.assertIn("shallow", done.stderr)

    def test_an_unknown_area_is_refused_with_the_known_ones(self):
        done = self.run_script("nots")
        self.assertNotEqual(done.returncode, 0)
        self.assertIn("pages: notes", done.stderr)


if __name__ == "__main__":
    unittest.main()
