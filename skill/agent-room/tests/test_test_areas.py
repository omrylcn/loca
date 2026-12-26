"""scripts/test-areas.py: every test file is in exactly one area, on a fixture tree; and which line decides."""
import importlib.util
import json
from pathlib import Path
import tempfile
import unittest

REPO = Path(__file__).resolve().parents[3]
spec = importlib.util.spec_from_file_location("test_areas_script", REPO / "scripts" / "test-areas.py")
test_areas = importlib.util.module_from_spec(spec)
spec.loader.exec_module(test_areas)

NOTES = """# Notes
## Where it lives
- `web/assets/notes.js`, `crates/server/src/hub/notes/`: the notes.
- also uses: `web/assets/shared.js` (no page)
## How to drive it in a test
- `notes.spec.js`, `menu.spec.js`
"""
FILES = {
    "docs/dev/features/README.md": "# Feature pages\n",
    "docs/dev/features/notes.md": NOTES,
    "web/assets/notes.js": "", "web/assets/shared.js": "", "web/assets/chat.js": "",
    "tests/browser/notes.spec.js": "", "tests/browser/menu.spec.js": "", "tests/browser/chat.spec.js": "",
    "crates/server/src/hub/notes/book.rs": "#[cfg(test)]\nmod tests {\n    #[tokio::test]\n    async fn a() {}\n}\n",
    "crates/server/src/hub/plain.rs": "fn not_a_test() {}\n",
    "skill/kit/tests/test_chat.py": "",
}


class Areas(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        for path, text in FILES.items():
            self.write(path, text)
        self.map = {"everywhere": ["web/assets/shared.js"], "areas": {
            "Notes": {"what": "", "pages": ["notes"], "files": []},
            "Chat": {"what": "", "pages": [], "files": ["tests/browser/chat.spec.js", "web/assets/chat.js", "skill/"]}}}

    def write(self, path, text):
        (self.root / path).parent.mkdir(parents=True, exist_ok=True)
        (self.root / path).write_text(text, encoding="utf-8")

    def problems(self):
        self.write(test_areas.MAP, json.dumps(self.map))
        return test_areas.check(self.root)

    def of(self, path):
        self.write(test_areas.MAP, json.dumps(self.map))
        return test_areas.read_areas(self.root).of(path)

    def test_a_clean_map_has_no_problem_and_takes_the_pages_files(self):
        self.assertEqual(self.problems(), [])
        self.assertEqual(self.of("tests/browser/notes.spec.js"), ["Notes"])
        self.assertEqual(self.of("crates/server/src/hub/notes/book.rs"), ["Notes"])
        self.assertEqual(self.of("web/assets/shared.js"), [], "a file a page only uses is not its area's")

    def test_a_test_in_no_area_is_named_wherever_it_is(self):
        self.write("tests/browser/new.spec.js", "")
        self.write("crates/media/src/lane.rs", "#[test]\nfn a() {}\n")
        self.write("scripts/tools/test_new.py", "")
        found = self.problems()
        self.assertEqual(len(found), 3, found)
        self.assertIn("crates/media/src/lane.rs: in no area", found[0])
        self.assertIn("scripts/tools/test_new.py: in no area", found[1])
        self.assertIn("tests/browser/new.spec.js: in no area", found[2])

    def test_a_further_area_is_an_area_and_its_test_a_file(self):
        self.map["also"] = {"tests/browser/chat.spec.js": ["Notes"]}
        self.assertEqual(self.problems(), [])
        self.map["also"] = {"tests/browser/chat.spec.js": ["Lobby"], "tests/browser/gone.spec.js": ["Notes"]}
        self.assertEqual(self.problems(), ["also: tests/browser/gone.spec.js names no file; correct it or drop it",
                                           "also: tests/browser/chat.spec.js: Lobby is no area"])

    def test_a_test_in_two_areas_is_named(self):
        self.map["areas"]["Notes"]["files"] = ["tests/browser/chat.spec.js"]
        self.assertIn("tests/browser/chat.spec.js: in Chat and Notes", "\n".join(self.problems()))

    def test_an_areas_own_line_moves_a_test_from_the_page_that_names_it(self):
        self.assertEqual(self.of("tests/browser/menu.spec.js"), ["Notes"])
        self.map["areas"]["Chat"]["files"].append("tests/browser/menu.spec.js")
        self.assertEqual(self.problems(), [])
        self.assertEqual(self.of("tests/browser/menu.spec.js"), ["Chat"])

    def test_the_closer_line_wins(self):
        self.map["areas"]["Chat"]["files"].append("tests/browser/*.spec.js")
        self.assertEqual(self.of("tests/browser/notes.spec.js"), ["Notes"], "a file's own name before a glob")
        self.map["areas"]["Notes"]["files"].append("tests/browser/draft-*.spec.js")
        self.assertEqual(self.of("tests/browser/draft-kept.spec.js"), ["Notes"], "the longer glob")

    def test_a_sensitive_entry_is_an_area_or_names_a_file(self):
        self.map["sensitive"] = ["Notes", "web/assets/chat.js"]
        self.assertEqual(self.problems(), [])
        self.map["sensitive"].append("Lobby")
        self.assertEqual(self.problems(), ["sensitive: Lobby names no file; correct it or drop it"])

    def test_a_page_is_in_exactly_one_area(self):
        self.map["areas"]["Chat"]["pages"] = ["notes"]
        self.assertIn("docs/dev/features/notes.md: in Notes and Chat", self.problems()[0])
        self.map["areas"]["Chat"]["pages"] = self.map["areas"]["Notes"]["pages"] = []
        self.assertIn("docs/dev/features/notes.md: in no area", self.problems()[0])

    def test_a_line_that_names_nothing_or_repeats_a_page_is_named(self):
        self.map["areas"]["Notes"]["files"] = ["web/assets/gone.js", "web/assets/notes.js"]
        self.map["everywhere"].append("web/assets/lost.js")
        found = "\n".join(self.problems())
        self.assertIn("Notes: web/assets/gone.js names no file", found)
        self.assertIn("everywhere: web/assets/lost.js names no file", found)
        self.assertIn("Notes: web/assets/notes.js is already named by a page", found)

    def test_a_test_attribute_in_a_comment_or_cfg_is_no_test(self):
        self.assertFalse(test_areas.is_test_file("crates/a/src/x.rs", "// #[test]\n#[cfg(test)]\nmod tests;\n"))
        self.assertTrue(test_areas.is_test_file("crates/a/src/x.rs", '    #[tokio::test(flavor = "x")]\n'))


if __name__ == "__main__":
    unittest.main()
