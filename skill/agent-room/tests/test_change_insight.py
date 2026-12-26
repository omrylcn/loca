"""scripts/change-insight.py: its pure functions, and one run on a fixture repository."""
import contextlib
import importlib.util
import io
import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

REPO = Path(__file__).resolve().parents[3]
SCRIPT = REPO / "scripts" / "change-insight.py"

spec = importlib.util.spec_from_file_location("change_insight", SCRIPT)
insight = importlib.util.module_from_spec(spec)
spec.loader.exec_module(insight)

GIT_ENV = {
    **os.environ, "GIT_CONFIG_GLOBAL": os.devnull, "GIT_CONFIG_NOSYSTEM": "1",
    "GIT_AUTHOR_NAME": "Fixture", "GIT_AUTHOR_EMAIL": "fixture@example.invalid",
    "GIT_COMMITTER_NAME": "Fixture", "GIT_COMMITTER_EMAIL": "fixture@example.invalid",
}


class Groups(unittest.TestCase):
    def test_each_path_lands_in_its_group(self):
        cases = {
            "crates/protocol/src/lib.rs": "protocol crate",
            "docs/protocol-frames.json": "protocol crate",
            "crates/server/src/hub/notes.rs": "server Rust",
            "Cargo.lock": "server Rust",
            "web/assets/notes.js": "web assets",
            "skill/agent-room/listen.py": "kit (skill/)",
            "desktop/src-tauri/src/main.rs": "desktop",
            "packaging/public-source-paths.txt": "packaging",
            "scripts/smoke.sh": "scripts and CI",
            ".github/workflows/ci.yml": "scripts and CI",
            "docs/self-host.md": "docs",
            "README.md": "docs",
            "LICENSE": "other",
        }
        for path, group in cases.items():
            self.assertEqual(insight.group_of(path), group, path)

    def test_a_test_anywhere_is_a_test(self):
        for path in ("tests/browser/dm.spec.js", "crates/server/tests/ws/dm.rs",
                     "crates/server/src/hub/tests/key_ids.rs", "crates/server/src/turn/tests.rs",
                     "crates/server/src/hub/work/board_tests.rs", "skill/agent-room/tests/test_brief.py"):
            self.assertEqual(insight.group_of(path), "tests", path)
        self.assertFalse(insight.is_test("crates/server/src/hub/notes.rs"))


class Central(unittest.TestCase):
    def test_central_paths_are_named_with_their_area(self):
        hits = insight.central_hits([
            "crates/server/src/ws.rs", "crates/server/src/store/migrations.rs",
            "crates/protocol/src/audio.rs", "crates/admin/Cargo.toml", "crates/server/src/hub/notes.rs",
        ])
        self.assertEqual([(h["path"], h["area"]) for h in hits], [
            ("crates/server/src/ws.rs", "websocket"),
            ("crates/server/src/store/migrations.rs", "schema"),
            ("crates/protocol/src/audio.rs", "protocol"),
            ("crates/admin/Cargo.toml", "dependencies"),
        ])
        self.assertTrue(all(h["why"] for h in hits))

    def test_a_renamed_central_file_is_matched_by_its_old_name(self):
        hits = insight.central_hits(["crates/server/src/routes/keys2.rs"],
                                    renamed={"crates/server/src/routes/keys2.rs": "crates/server/src/routes/keys.rs"})
        self.assertEqual([(h["path"], h.get("old"), h["area"]) for h in hits],
                         [("crates/server/src/routes/keys2.rs", "crates/server/src/routes/keys.rs", "auth")])

    def test_an_auth_data_or_sec_invariant_home_is_central(self):
        homes = {"crates/server/src/hub/door.rs": ["AUTH-1", "DATA-2", "SEC-3"],
                 "crates/server/src/hub/post.rs": ["CALL-3", "PROTO-10"],
                 "crates/server/src/old_door.rs": ["AUTH-7"]}
        hits = insight.central_hits(
            ["crates/server/src/hub/door.rs", "crates/server/src/hub/post.rs", "crates/server/src/new_door.rs"],
            renamed={"crates/server/src/new_door.rs": "crates/server/src/old_door.rs"}, homes=homes)
        self.assertEqual([(h["path"], h["invariants"]) for h in hits], [
            ("crates/server/src/hub/door.rs", ["AUTH-1", "DATA-2", "SEC-3"]),
            ("crates/server/src/new_door.rs", ["AUTH-7"]),
        ])
        self.assertIn("home of AUTH-1, DATA-2, SEC-3", hits[0]["why"])
        # A table row keeps its own reason and gains the ids.
        hit = insight.central_hits(["crates/server/src/ws.rs"], homes={"crates/server/src/ws.rs": ["SEC-1"]})[0]
        self.assertEqual(hit["area"], "websocket")
        self.assertIn("the room WebSocket", hit["why"])
        self.assertIn("home of SEC-1", hit["why"])

    def test_every_auth_data_sec_home_in_the_code_map_is_central(self):
        import re
        code_map = (REPO / "docs" / "code-map.md").read_text(encoding="utf-8")
        homes = {path: re.findall(r"[A-Z]+-\d+", tags)
                 for path, tags in re.findall(r"^- `([^`]+)` \[([^\]]+)\]", code_map, re.M)}
        wanted = [p for p, ids in homes.items() if any(i.split("-")[0] in insight.CENTRAL_FAMILIES for i in ids)]
        self.assertTrue(wanted)
        hits = {h["path"] for h in insight.central_hits(wanted, homes=homes)}
        self.assertEqual(sorted(set(wanted) - hits), [])

    def test_every_literal_central_path_exists(self):
        # A central path that is gone would silently stop matching.
        for glob, _area, _why in insight.CENTRAL:
            if not any(c in glob for c in "*?["):
                self.assertTrue((REPO / glob).exists(), f"{glob} is in CENTRAL but not in the repository")

    def test_central_names_no_private_path(self):
        # The script is exported; it may not name a file the public tree lacks.
        private = REPO / "packaging" / "private-source-paths.txt"
        if not private.is_file():
            self.skipTest("no private list in this tree (the public export)")
        deny = insight.EXPORT.parse_list(private.read_text(encoding="utf-8"), insight.EXPORT.DENY)
        for glob, _area, _why in insight.CENTRAL:
            self.assertFalse(any(match(glob) for _entry, match in deny), f"{glob} is private")


class Names(unittest.TestCase):
    def test_stem_words(self):
        self.assertEqual(insight.stem_words("web/assets/notes.js"), ["notes"])
        self.assertEqual(insight.stem_words("crates/server/src/hub/work/mod.rs"), ["work"])
        self.assertEqual(insight.stem_words("crates/server/src/hub/board_off.rs"), ["board", "off"])
        self.assertEqual(insight.stem_words("scripts/check-arch-ratchet.py"), ["check", "arch", "ratchet"])

    def test_parse_diff_keeps_changed_lines_per_file(self):
        diff = "\n".join([
            "diff --git a/web/assets/a.js b/web/assets/a.js",
            "--- a/web/assets/a.js", "+++ b/web/assets/a.js", "@@ -1 +1 @@",
            "-old line", "+new line",
            "diff --git a/web/assets/b.css b/web/assets/b.css",
            "new file mode 100644", "--- /dev/null", "+++ b/web/assets/b.css", "@@ -0,0 +1 @@",
            "+.card { color: red; }",
            "diff --git a/gone.js b/gone.js", "--- a/gone.js", "+++ /dev/null", "@@ -1 +0,0 @@", "-bye",
            "diff --git a/s.sql b/s.sql", "--- a/s.sql", "+++ b/s.sql", "@@ -1 +1 @@",
            "--- an SQL comment", "+++ counter", "\\ No newline at end of file",
        ])
        self.assertEqual(insight.parse_diff(diff), {
            "web/assets/a.js": ["old line", "new line"],
            "web/assets/b.css": [".card { color: red; }"],
            "gone.js": ["bye"],
            "s.sql": ["-- an SQL comment", "++ counter"],
        })

    def test_parse_numstat_keys_a_rename_by_its_new_path(self):
        text = "\0".join(["3\t1\tweb/assets/app.js", "5\t2\t", "web/assets/notes.js", "web/assets/notes2.js",
                          "-\t-\tdocs/loca-ui.png", ""])
        self.assertEqual(insight.parse_numstat(text), {
            "web/assets/app.js": (3, 1), "web/assets/notes2.js": (5, 2), "docs/loca-ui.png": (0, 0)})

    def test_parse_name_status_keeps_the_old_name(self):
        text = "\0".join(["M", "a.js", "R087", "old.rs", "new.rs", "C100", "x.py", "y.py", "D", "gone.md", ""])
        self.assertEqual(insight.parse_name_status(text), (
            {"a.js": "M", "new.rs": "R", "y.py": "C", "gone.md": "D"}, {"new.rs": "old.rs", "y.py": "x.py"}))

    def test_dom_tokens_from_js_and_css(self):
        js = [
            'const reader = $("noteReader");',
            'box.innerHTML = `<button class="nmore hidden" data-read="${k}">`;',
            'more.classList.toggle("folded", x);',
            'list.querySelector("#noteList .nbody");',
            "function openNoteReader(key) {",
            "x.id = 'ab';",
        ]
        self.assertEqual(insight.dom_tokens("web/assets/notes.js", js),
                         ["data-read", "folded", "hidden", "nbody", "nmore", "noteList", "noteReader",
                          "openNoteReader"])
        css = ["#notesPanel .note:not(.editing) .nbody { max-height: 15em; }", "  color: #fff;"]
        self.assertEqual(insight.dom_tokens("web/assets/page-content.css", css),
                         ["editing", "nbody", "note", "notesPanel"])

    def test_tests_naming_says_why_and_drops_common_tokens(self):
        corpus = {
            "tests/browser/notes-reader.spec.js": "await page.click('[data-read]');",
            "tests/browser/other.spec.js": "page.locator('#noteReader')",
            "crates/server/tests/ws/server.rs": 'get("/assets/notes.js")',
            "tests/browser/unrelated.spec.js": "nothing here; notesy noteReaderX",
        }
        corpus.update({f"tests/browser/c{i}.spec.js": ".hidden" for i in range(insight.TOO_COMMON + 1)})
        named, common = insight.tests_naming("web/assets/notes.js", ["noteReader", "hidden"], corpus)
        self.assertEqual(named, {
            "crates/server/tests/ws/server.rs": ["mentions notes.js"],
            "tests/browser/notes-reader.spec.js": ["test name"],
            "tests/browser/other.spec.js": ["mentions noteReader"],
        })
        self.assertEqual(common, ["hidden"])

    def test_tests_naming_rust_and_python_modules(self):
        corpus = {
            "crates/server/src/hub/tests/key_ids.rs": "use crate::hub::notes::Note;",
            "skill/agent-room/tests/test_x.py": "from listen_frames import FRAMES",
        }
        named, _ = insight.tests_naming("crates/server/src/hub/notes.rs", [], corpus)
        self.assertEqual(list(named), ["crates/server/src/hub/tests/key_ids.rs"])
        named, _ = insight.tests_naming("skill/agent-room/listen_frames.py", [], corpus)
        self.assertEqual(list(named), ["skill/agent-room/tests/test_x.py"])


    def test_a_file_the_server_compiles_in_is_found_from_the_source_that_does(self):
        sources = {
            "crates/server/src/routes/assets.rs": 'include_str!("../../../../NEWS.md"); include_bytes!(\n  "../a.png")',
            "crates/server/src/plain.rs": "fn plain() {}",
        }
        self.assertEqual(insight.compiled_in(sources), {"NEWS.md", "crates/server/src/a.png"})


class Packaging(unittest.TestCase):
    def test_classify_new_files(self):
        allow = "# comment\nscripts\ndocs/self-host.md\n"
        deny = "docs/plan.md\nscripts/private.py\n"
        self.assertEqual(insight.classify_new(["scripts/a.py", "scripts/private.py", "docs/plan.md", "docs/new.md"],
                                              allow, deny),
                         {"scripts/a.py": "public", "scripts/private.py": "private", "docs/plan.md": "private",
                          "docs/new.md": "unclassified"})

    def test_web_features_and_server_modules(self):
        terms = {"web_features": [{"feature": "Chat", "stems": ["chat", "composer"]}]}
        self.assertEqual(insight.web_features(["web/assets/chat.js", "web/assets/composer.css", "web/assets/new.js"],
                                              terms), ["(no feature group: new)", "Chat"])
        self.assertEqual(insight.server_modules(["crates/server/src/hub/work/mod.rs", "crates/server/src/ws.rs",
                                                 "crates/server/tests/ws/dm.rs"]), ["work", "ws"])


class FeaturePages(unittest.TestCase):
    PAGE = ("# Notes\n## What it is\nx\n## Where it lives\n- `web/assets/notes.js`: the tab.\n"
            "- `crates/server/src/hub/notes/`: the book.\n- `web/assets/note-*.css`: looks.\n"
            "## Wire\n- `GET /rooms/{id}/notes`, `crates/server/src/router.rs`\n"
            "## How to drive it in a test\n- `tests/browser/notes.spec.js`; `crates/server/tests/ws/content.rs`\n")

    def test_where_it_lives_and_the_test_files(self):
        pages = insight.feature_pages({"docs/dev/features/notes.md": self.PAGE}, {"web", "crates", "tests"})
        self.assertEqual(pages, {"docs/dev/features/notes.md": {
            "lives": ["web/assets/notes.js", "crates/server/src/hub/notes/", "web/assets/note-*.css"],
            "also": [], "tests": ["tests/browser/notes.spec.js", "crates/server/tests/ws/content.rs"]}})

    def test_a_file_a_directory_or_a_glob_lists_a_path(self):
        pages = insight.feature_pages({"docs/dev/features/notes.md": self.PAGE}, {"web", "crates", "tests"})
        found = insight.features_of(["web/assets/notes.js", "crates/server/src/hub/notes/store.rs",
                                     "web/assets/note-card.css", "crates/server/src/router.rs",
                                     "web/assets/notes.jsx"], pages)
        self.assertEqual(sorted(found), ["crates/server/src/hub/notes/store.rs", "web/assets/note-card.css",
                                         "web/assets/notes.js"])
        self.assertEqual(found["web/assets/notes.js"], [
            {"page": "docs/dev/features/notes.md", "also": False,
             "tests": ["tests/browser/notes.spec.js", "crates/server/tests/ws/content.rs"]}])

    def test_a_shared_file_names_its_owner_then_the_page_that_also_uses_it(self):
        talk = ("## Where it lives\n- `web/assets/talk.js`: the talk.\n"
                "- also uses: `web/assets/audiocall.js` (the panel's host),\n  `web/assets/callpanel.js` "
                "(see `docs/dev/features/calls.md`)\n## How to drive it in a test\n- `tests/browser/agent-talk.spec.js`\n")
        calls = ("## Where it lives\n- `web/assets/audiocall.js`: the call.\n- `web/assets/callpanel.js`: paints.\n"
                 "## How to drive it in a test\n- `tests/browser/audio-calls.spec.js`\n")
        pages = insight.feature_pages({"docs/dev/features/talk.md": talk, "docs/dev/features/calls.md": calls},
                                      {"web", "tests", "docs"})
        self.assertEqual(pages["docs/dev/features/talk.md"]["lives"], ["web/assets/talk.js"])
        self.assertEqual(pages["docs/dev/features/talk.md"]["also"], ["web/assets/audiocall.js", "web/assets/callpanel.js"])
        found = insight.features_of(["web/assets/callpanel.js", "docs/dev/features/calls.md"], pages)
        self.assertEqual(found, {"web/assets/callpanel.js": [
            {"page": "docs/dev/features/calls.md", "tests": ["tests/browser/audio-calls.spec.js"], "also": False},
            {"page": "docs/dev/features/talk.md", "tests": ["tests/browser/agent-talk.spec.js"], "also": True}]})
        report = {"features": found, "no_feature_page": []}
        text = "\n".join(insight.render_features(report))
        self.assertIn("web/assets/callpanel.js: docs/dev/features/talk.md (also uses it)", text)

    def test_the_repository_names_every_page_of_the_call_panel(self):
        texts = {str(p.relative_to(REPO)): p.read_text(encoding="utf-8")
                 for p in (REPO / "docs/dev/features").glob("*.md") if p.name != "README.md"}
        pages = insight.feature_pages(texts, {p.name for p in REPO.iterdir()})
        # A call into a Meeting rings in the call's panel; the Meeting rides the call's channel: their pages
        # name the scripts they use.
        call, ring, meeting, talk = [(f"docs/dev/features/{name}.md", name != "calls")
                                     for name in ("calls", "meeting-call", "meeting", "talk")]
        for path, expected in (("web/assets/audiocall.js", [call, ring, meeting, talk]),
                               ("web/assets/callpanel.js", [call, ring, talk])):
            hits = insight.features_of([path], pages)[path]
            self.assertEqual([(h["page"], h["also"]) for h in hits], expected)

    def test_the_repository_pages_list_real_files(self):
        texts = {str(p.relative_to(REPO)): p.read_text(encoding="utf-8")
                 for p in (REPO / "docs/dev/features").glob("*.md") if p.name != "README.md"}
        pages = insight.feature_pages(texts, {p.name for p in REPO.iterdir()})
        self.assertTrue(pages)
        for page, info in pages.items():
            self.assertTrue(info["lives"], page)
            self.assertTrue(info["tests"], page)


def report(**overrides):
    base = {"size": {"files": 0, "added": 0, "removed": 0, "code_lines": 0}, "groups": {}, "central": [],
            "web_features": [], "server_modules": [], "invariants": [], "route_lines": 0, "table_lines": 0,
            "new_files": {}, "unmapped": []}
    base.update(overrides)
    return base


class Facts(unittest.TestCase):
    def test_facts_never_name_a_lane_or_advise(self):
        lines = insight.facts(report(
            size={"files": 3, "added": 40, "removed": 2, "code_lines": 30},
            groups={"server Rust": ["crates/server/src/ws.rs"], "tests": ["tests/browser/x.spec.js"]},
            central=[{"path": "crates/server/src/ws.rs", "area": "websocket", "why": "w"}],
            unmapped=["crates/server/src/ws.rs"], new_files={"a.md": "unclassified"}, route_lines=1))
        text = "\n".join(lines).lower()
        for word in ("t0", "t1", "t2", "lane", "release", "recommend", "should", "suggest"):
            self.assertNotIn(word, text)
        self.assertIn("central paths touched: websocket (1 file(s))", text)
        self.assertIn("changed code or compiled-in files no test names: 1 (crates/server/src/ws.rs)", text)
        self.assertIn("not classified in packaging/*-source-paths.txt: 1", text)
        self.assertIn("changed code files on no feature page (docs/dev/features/): 0", text)

    def test_facts_on_an_empty_change(self):
        self.assertIn("central paths touched: none", insight.facts(report()))


class FixtureRun(unittest.TestCase):
    """The script, run against a fixture repository, reads the working tree and a commit range."""

    def git(self, *args):
        return subprocess.run(["git", "-C", str(self.root), *args], check=True, env=GIT_ENV,
                              capture_output=True, text=True).stdout.strip()

    def write(self, path, text):
        target = self.root / path
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_text(text, encoding="utf-8")

    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.git("init", "-q", "-b", "master")
        self.write("packaging/public-source-paths.txt", "web\ntests\npackaging\n")
        self.write("web/assets/notes.js", "function draw() {}\n")
        self.write("tests/browser/notes.spec.js", "test('notes', () => {});\n")
        self.git("add", "-A")
        self.git("commit", "-q", "-m", "base")
        self.base = self.git("rev-parse", "HEAD")
        old_root = insight.ROOT
        insight.ROOT = self.root
        self.addCleanup(setattr, insight, "ROOT", old_root)

    def run_json(self, *args):
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            self.assertEqual(insight.main(["--base", self.base, "--json", *args]), 0)
        return json.loads(out.getvalue())

    def test_working_tree_with_an_untracked_file(self):
        self.write("web/assets/notes.js", "function draw() { $(\"noteList\"); }\n")
        self.write("web/assets/fresh.js", "function fresh() {}\n")
        result = self.run_json()
        self.assertEqual(result["status"], {"web/assets/fresh.js": "A", "web/assets/notes.js": "M"})
        self.assertEqual(result["unmapped"], ["web/assets/fresh.js"])
        self.assertEqual(result["tests_naming"]["web/assets/notes.js"], {"tests/browser/notes.spec.js": ["test name"]})
        self.assertEqual(result["new_files"], {"web/assets/fresh.js": "public"})
        self.assertEqual(result["size"]["added"], 2)

    def test_a_feature_page_names_its_files_and_tests(self):
        self.write("docs/dev/features/notes.md", "## Where it lives\n- `web/assets/notes.js`\n"
                   "## How to drive it in a test\n- `tests/browser/notes.spec.js`\n")
        self.write("web/assets/notes.js", "function draw() { return 1; }\n")
        self.write("web/assets/fresh.js", "function fresh() {}\n")
        result = self.run_json()
        self.assertEqual(result["features"], {"web/assets/notes.js": [
            {"page": "docs/dev/features/notes.md", "tests": ["tests/browser/notes.spec.js"], "also": False}]})
        self.assertEqual(result["no_feature_page"], ["web/assets/fresh.js"])
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            insight.main(["--base", self.base])
        text = out.getvalue()
        self.assertIn("web/assets/notes.js: docs/dev/features/notes.md\n"
                      "    the feature's own tests: tests/browser/notes.spec.js", text)
        self.assertIn("web/assets/fresh.js: on no feature page", text)
        self.assertLess(text.index("Feature pages that list"), text.index("Tests that name each"))
        for word in ("lane:", "recommend", "should", "suggest"):
            self.assertNotIn(word, text.lower())

    def test_a_commit_from_before_the_pages_reads_them_from_the_working_tree(self):
        self.write("web/assets/notes.js", "function draw() { return 2; }\n")
        self.git("add", "-A")
        self.git("commit", "-q", "-m", "change")
        self.write("docs/dev/features/notes.md", "## Where it lives\n- `web/assets/notes.js`\n"
                   "## How to drive it in a test\n- `tests/browser/notes.spec.js`\n")
        result = self.run_json("--head", "HEAD")
        self.assertEqual(list(result["features"]), ["web/assets/notes.js"])

    def test_a_commit_range(self):
        self.write("docs/new.md", "x\n")
        self.git("add", "-A")
        self.git("commit", "-q", "-m", "doc")
        result = self.run_json("--head", "HEAD")
        self.assertEqual(result["groups"], {"docs": ["docs/new.md"]})
        self.assertEqual(result["new_files"], {"docs/new.md": "unclassified"})

    def test_a_served_document_is_mapped_to_the_test_that_names_it_and_a_plain_one_is_not(self):
        self.write("crates/server/src/assets.rs", 'const NOTES: &str = include_str!("../../../NEWS.md");\n')
        self.write("NEWS.md", "one\n")
        self.git("add", "-A")
        self.git("commit", "-q", "-m", "served")
        self.base = self.git("rev-parse", "HEAD")
        self.write("NEWS.md", "one\ntwo\n")
        self.write("docs/plain.md", "x\n")
        self.assertEqual(self.run_json()["unmapped"], ["NEWS.md"])
        self.write("tests/browser/release.spec.js", "readFileSync('NEWS.md');\n")
        result = self.run_json()
        self.assertEqual(result["unmapped"], [])
        self.assertEqual(list(result["tests_naming"]), ["NEWS.md"])
        self.assertEqual(list(result["tests_naming"]["NEWS.md"]), ["tests/browser/release.spec.js"])

    def test_a_renamed_file_keeps_its_size_and_old_name(self):
        self.write("web/assets/notes.js", "".join(f"line {i}\n" for i in range(20)))
        self.git("add", "-A")
        self.git("commit", "-q", "-m", "longer")
        self.base = self.git("rev-parse", "HEAD")
        self.git("mv", "web/assets/notes.js", "web/assets/notes2.js")
        self.write("web/assets/notes2.js", "".join(f"line {i}\n" for i in range(21)))
        result = self.run_json()
        self.assertEqual(result["status"], {"web/assets/notes2.js": "R"})
        self.assertEqual(result["renamed"], {"web/assets/notes2.js": "web/assets/notes.js"})
        self.assertEqual(result["size"]["code_lines"], 1)

    def test_a_missing_base_is_exit_2(self):
        err = io.StringIO()
        with contextlib.redirect_stderr(err):
            self.assertEqual(insight.main(["--base", "no-such-ref"]), 2)
        self.assertIn("change-insight:", err.getvalue())


if __name__ == "__main__":
    unittest.main()
