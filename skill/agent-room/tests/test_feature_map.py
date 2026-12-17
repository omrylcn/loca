"""scripts/check-feature-map.py: the paths a page names, its sections and limits, on a fixture tree."""
import importlib.util
from pathlib import Path
import tempfile
import unittest

REPO = Path(__file__).resolve().parents[3]
SCRIPT = REPO / "scripts" / "check-feature-map.py"

spec = importlib.util.spec_from_file_location("check_feature_map", SCRIPT)
feature_map = importlib.util.module_from_spec(spec)
spec.loader.exec_module(feature_map)


def page(verified=False, **overrides):
    parts = {
        "What it is": "Notes a loca keeps.\n",
        "Sub-features": "- the tab\n",
        "Where it lives": "- `web/assets/notes.js`: the tab.\n- `crates/server/src/hub/`: the book.\n",
        "Wire": "- `GET /rooms/{id}/notes` (`docs/protocol.md`)\n",
        "How a user reaches it": "- the Notes tab\n",
        "How to drive it in a test": "- `notes.spec.js`\n- Run: `npx playwright test tests/browser/notes.spec.js`\n",
        "Invariants": "- DATA-1\n",
        "Traps": "- none yet\n",
    }
    parts.update(overrides)
    stamp = "Verified: 0.32.5\n" if verified else ""
    return f"# Notes\n{stamp}\n" + "".join(f"## {h}\n{b}\n" for h, b in parts.items() if b is not None)


class Paths(unittest.TestCase):
    TOP = {"web", "crates", "docs", "tests", "Makefile"}

    def test_words_in_code_and_fences_that_start_at_the_top(self):
        text = ("See `web/assets/notes.js:12` and `crates/server/src/hub.rs::Hub`, `docs/x.md#part`.\n"
                "Routes are not paths: `GET/POST /rooms/{id}/notes`, `/audio/ws`, `loca.session.<t>`.\n"
                "Nor plain words: web/assets/plain.js, `notes.js`, `other/dir/file`.\n"
                "```bash\nnpx playwright test tests/browser/a.spec.js tests/browser/b.spec.js\n```\n"
                "A bare spec: `c.spec.js`; a glob `tests/browser/call-*.spec.js`; once: `web/assets/notes.js`.\n")
        self.assertEqual(feature_map.paths_in(text, self.TOP), [
            "web/assets/notes.js", "crates/server/src/hub.rs", "docs/x.md", "tests/browser/c.spec.js",
            "tests/browser/call-*.spec.js", "tests/browser/a.spec.js", "tests/browser/b.spec.js"])

    def test_a_slash_word_with_a_file_extension_is_a_path_whatever_its_start(self):
        text = "`crate/server/src/hub/nots.rs`, `assets/notes.js`, `/audio/ws`, `/assets/app.js`, `https://a.test/x.js`"
        self.assertEqual(feature_map.paths_in(text, self.TOP), ["crate/server/src/hub/nots.rs", "assets/notes.js"])

    def test_where_it_lives_keeps_also_uses_apart(self):
        text = ("- `web/assets/talk.js`: the talk.\n- also uses: `web/assets/audiocall.js`,\n"
                "  `web/assets/callpanel.js` (see `docs/dev/features/calls.md`)\n- `web/assets/talk.css`: looks.\n")
        self.assertEqual(feature_map.where_it_lives(text, self.TOP), (
            ["web/assets/talk.js", "web/assets/talk.css"], ["web/assets/audiocall.js", "web/assets/callpanel.js"]))

    def test_sections_in_order(self):
        self.assertEqual(list(feature_map.sections(page())), list(feature_map.SECTIONS))


class Pages(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        for path in ("web/assets/notes.js", "crates/server/src/hub/notes.rs", "docs/protocol.md",
                     "tests/browser/notes.spec.js", "packaging/private-source-paths.txt"):
            self.write(path, "")
        self.write("docs/dev/brief.md", "Start with `docs/protocol.md`.\n")
        self.write("docs/dev/features/README.md", "The format.\n")

    def write(self, path, text):
        target = self.root / path
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_text(text, encoding="utf-8")

    def problems(self, text):
        self.write("docs/dev/features/notes.md", text)
        return feature_map.check(self.root)

    def test_a_good_page_passes(self):
        self.assertEqual(self.problems(page()), [])

    def test_a_missing_path_or_spec_fails(self):
        found = self.problems(page(**{
            "Where it lives": "- `web/assets/gone.js`\n",
            "How to drive it in a test": "- `tests/browser/gone.spec.js`, `tests/browser/notes.spec.js`\n"}))
        self.assertEqual(len(found), 2, found)
        self.assertIn("web/assets/gone.js, which does not exist", found[0])
        self.assertIn("tests/browser/gone.spec.js, which does not exist", found[1])

    def test_a_mistyped_path_outside_the_top_level_fails(self):
        found = self.problems(page(**{"Where it lives": "- `crate/server/src/hub/nots.rs`, `assets/notes.js`\n"}))
        self.assertEqual(len(found), 2, found)
        self.assertIn("crate/server/src/hub/nots.rs, which does not exist", found[0])
        self.assertIn("assets/notes.js, which does not exist", found[1])

    def test_a_file_is_the_own_file_of_one_page(self):
        self.write("docs/dev/features/talk.md", page(**{"Where it lives": "- `web/assets/notes.js`: shared.\n"}))
        found = self.problems(page())
        self.assertEqual(len(found), 1, found)
        self.assertIn("lists web/assets/notes.js, already the own file of docs/dev/features/notes.md", found[0])
        self.write("docs/dev/features/talk.md", page(**{
            "Where it lives": "- also uses: `web/assets/notes.js` (see `docs/dev/features/notes.md`)\n"}))
        self.assertEqual(self.problems(page()), [])

    def test_two_globs_over_one_file_fail_and_a_page_that_names_it_owns_it(self):
        self.write("docs/dev/features/kit.md", page(**{"Where it lives": "- `crates/server/`: all.\n"}))
        self.assertEqual(self.problems(page(**{"Where it lives": "- `crates/server/src/hub/notes.rs`\n"})), [])
        found = self.problems(page(**{"Where it lives": "- `crates/server/src/hub/n*.rs`\n"}))
        self.assertEqual(len(found), 1, found)
        self.assertIn("lists crates/server/src/hub/notes.rs, already the own file of docs/dev/features/kit.md", found[0])

    def test_a_missing_or_misplaced_section_fails(self):
        self.assertIn("missing section(s) '## Traps'", self.problems(page(Traps=None))[0])
        text = page().replace("## Wire", "## WireX").replace("## Sub-features", "## Wire")
        self.assertTrue(any("missing section(s) '## Sub-features'" in p for p in self.problems(text)))

    def test_a_drive_section_without_a_test_file_fails(self):
        found = self.problems(page(**{"How to drive it in a test": "- by hand\n"}))
        self.assertEqual(len(found), 1)
        self.assertIn("names no test file", found[0])

    def test_a_kit_or_server_test_drives_a_page_as_a_spec_does(self):
        self.write("skill/agent-room/tests/test_notes.py", "")
        self.write("crates/server/tests/ws/notes.rs", "")
        for drive in ("- `skill/agent-room/tests/test_notes.py`\n", "- `crates/server/tests/ws/notes.rs`\n"):
            self.assertEqual(self.problems(page(**{"How to drive it in a test": drive})), [], drive)
        found = self.problems(page(**{"How to drive it in a test": "- `docs/protocol.md`\n"}))
        self.assertIn("names no test file", found[0])

    def test_a_verified_page_keeps_its_decisions_last(self):
        found = self.problems(page(verified=True))
        self.assertEqual(len(found), 1, found)
        self.assertIn("missing section(s) '## Decisions' (a verified page keeps its decisions)", found[0])
        self.assertEqual(self.problems(page(verified=True, Decisions="- one, its evidence\n")), [])
        moved = page(verified=True).replace("## Invariants", "## Decisions\n- one\n\n## Invariants")
        self.assertIn("sections out of order", self.problems(moved)[0])

    def test_a_page_not_yet_verified_may_leave_decisions_out(self):
        self.assertEqual(self.problems(page()), [])
        self.assertEqual(self.problems(page(Decisions="- one\n")), [])

    def test_line_limits(self):
        found = self.problems(page(Traps="- a trap\n" * 70))
        self.assertIn("over its limit of 70", found[0])
        self.write("docs/dev/brief.md", "line\n" * 151)
        self.assertTrue(any("docs/dev/brief.md: 151 lines" in p for p in self.problems(page())))

    def test_a_private_path_fails(self):
        self.write("packaging/private-source-paths.txt", "docs/protocol.md\n")
        found = self.problems(page())
        self.assertTrue(any("docs/protocol.md, a private file" in p for p in found), found)

    def test_a_missing_brief_fails(self):
        (self.root / "docs/dev/brief.md").unlink()
        self.assertIn("docs/dev/brief.md is missing", self.problems(page()))

    def test_the_repository_passes(self):
        self.assertEqual(feature_map.check(REPO), [])


if __name__ == "__main__":
    unittest.main()
