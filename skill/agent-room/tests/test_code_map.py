"""scripts/gen-code-map.py on a fixture checkout: the header rule, the map and the glossary."""
import importlib.util
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

REPO = Path(__file__).resolve().parents[3]
SCRIPT = REPO / "scripts" / "gen-code-map.py"

spec = importlib.util.spec_from_file_location("gen_code_map", SCRIPT)
code_map = importlib.util.module_from_spec(spec)
spec.loader.exec_module(code_map)

GIT_ENV = {"GIT_CONFIG_GLOBAL": os.devnull, "GIT_CONFIG_NOSYSTEM": "1"}
TERMS = {
    "terms": [{
        "word": "loca",
        "meaning": "a private conversation space",
        "identifiers": ["Room", "room"],
        "homes": [{"path": "crates/server/src/hub.rs", "symbol": "pub struct Room"}],
    }],
    "web_features": [{"feature": "Start-up", "stems": ["app"]}],
}


class CodeMapTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.repo = self.root / "checkout"
        self.repo.mkdir()
        subprocess.run(["git", "-C", str(self.repo), "init", "-q"], check=True,
                       env=dict(os.environ, **GIT_ENV))
        self.write("crates/server/src/hub.rs",
                   "//! The Hub: every loca's live state in memory.\n//!\n//! More detail.\n"
                   "pub struct Room;\n")
        self.write("crates/server/src/hub/post.rs", "//! Posting a message and reacting to one.\nfn post() {}\n")
        self.write("crates/server/src/hub/tests.rs", "fn untested_header_is_fine() {}\n")
        self.write("web/assets/app.js", "\"use strict\";\n// UI event wiring and application bootstrap.\nlet room;\n")
        self.write("scripts/tool.sh", "#!/usr/bin/env bash\n# Print the version.\nset -eu\n")
        self.write("scripts/private-tool.sh", "#!/usr/bin/env bash\necho no header here\n")
        self.write("packaging/private-source-paths.txt", "packaging/private-source-paths.txt\nscripts/private-tool.sh\n")
        self.write("tests/browser/a.spec.js", "test();\n")
        self.write("tests/browser/b.spec.js", "test();\n")
        self.write("docs/code-terms.json", json.dumps(TERMS))

    def write(self, path, text):
        target = self.repo / path
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_text(text, encoding="utf-8")

    def run_map(self, *args, cwd=None, env=None):
        return subprocess.run([sys.executable, "-I", "-B", str(SCRIPT), "--repo", str(self.repo), *args],
                              capture_output=True, text=True, timeout=60, check=False,
                              cwd=cwd or self.root, env=env)

    def generate(self):
        result = self.run_map()
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        return (self.repo / "docs/code-map.md").read_text(encoding="utf-8")

    def assert_check_fails_with(self, *needles):
        result = self.run_map("--check")
        self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
        for needle in needles:
            self.assertIn(needle, result.stderr)
        return result

    def test_a_generated_map_passes_and_lists_each_file_with_its_sentence(self):
        text = self.generate()
        check = self.run_map("--check")
        self.assertEqual(check.returncode, 0, check.stderr)
        self.assertIn("code map ok", check.stdout)
        self.assertIn("- `crates/server/src/hub.rs` — The Hub: every loca's live state in memory. — under 100 lines",
                      text)
        self.assertIn("- `web/assets/app.js` — UI event wiring and application bootstrap.", text)
        self.assertIn("- `scripts/tool.sh` — Print the version.", text)
        self.assertIn("- `tests/browser/` — 2 files", text)
        self.assertIn("- `crates/server/src/hub/tests/` — 1 file", text)
        self.assertEqual(code_map.files_label(74), "about 70 files")
        self.assertEqual(code_map.files_label(75), "about 80 files")
        self.assertEqual(code_map.lines_label(1449), "~1,400 lines")
        self.assertEqual(code_map.lines_label(99), "under 100 lines")
        self.assertIn("`crates/server/src/hub.rs`: `pub struct Room`", text)

    def test_a_missing_header_fails_and_names_the_file(self):
        self.generate()
        self.write("crates/server/src/hub/door.rs", "fn door() {}\n")
        self.assert_check_fails_with("crates/server/src/hub/door.rs: has no header sentence")

    def test_a_history_word_fails(self):
        self.generate()
        self.write("crates/server/src/hub/post.rs", "//! Posting a message, now with reactions.\n")
        self.assert_check_fails_with("crates/server/src/hub/post.rs: header sentence tells history ('now')")

    def test_a_long_sentence_and_this_file_fail(self):
        self.write("crates/server/src/hub/post.rs", "//! " + "word " * 40 + "end.\n")
        self.write("web/assets/app.js", "// This file wires the UI.\n")
        self.generate_ignoring_problems()
        self.assert_check_fails_with("crates/server/src/hub/post.rs: header sentence is 204 characters (at most 140)",
                                     "web/assets/app.js: header sentence starts with \"This file")

    def generate_ignoring_problems(self):
        self.run_map()

    def test_a_stale_map_fails_and_prints_the_regenerate_command(self):
        self.generate()
        self.write("crates/server/src/hub/post.rs", "//! Posting a message and every reaction to it.\n")
        result = self.assert_check_fails_with("docs/code-map.md is stale", "make code-map",
                                              "+- `crates/server/src/hub/post.rs` — Posting a message and every "
                                              "reaction to it.")
        self.assertIn("-- `crates/server/src/hub/post.rs` — Posting a message and reacting to one.", result.stderr)

    def test_a_new_file_with_a_good_header_passes_after_regeneration(self):
        self.generate()
        self.write("crates/server/src/hub/door.rs", "//! The door: who may enter which loca.\n")
        self.assert_check_fails_with("docs/code-map.md is stale")
        text = self.generate()
        self.assertIn("`crates/server/src/hub/door.rs` — The door: who may enter which loca.", text)
        self.assertEqual(self.run_map("--check").returncode, 0)

    def test_private_files_are_neither_required_nor_listed(self):
        text = self.generate()
        self.assertNotIn("private-tool.sh", text)
        self.assertEqual(self.run_map("--check").returncode, 0)
        # Without the private list (the exported public tree), every present file is public.
        (self.repo / "packaging/private-source-paths.txt").unlink()
        self.assert_check_fails_with("scripts/private-tool.sh: has no header sentence")

    def test_a_glossary_identifier_or_symbol_that_is_gone_fails(self):
        self.generate()
        self.write("crates/server/src/hub.rs", "//! The Hub: every loca's live state in memory.\npub struct Hall;\n")
        self.write("web/assets/app.js", "\"use strict\";\n// UI event wiring and application bootstrap.\n")
        self.assert_check_fails_with("term 'loca' names identifier 'Room', which no covered source file contains",
                                     "term 'loca' says 'pub struct Room' is in crates/server/src/hub.rs, and it is not")

    def test_a_glossary_path_that_is_gone_fails(self):
        terms = dict(TERMS, terms=[dict(TERMS["terms"][0], homes=[{"path": "crates/server/src/gone.rs",
                                                                     "symbol": "x"}])])
        self.write("docs/code-terms.json", json.dumps(terms))
        self.generate_ignoring_problems()
        self.assert_check_fails_with("term 'loca' names crates/server/src/gone.rs, which is not a covered source file")

    def test_a_web_asset_in_no_feature_fails(self):
        self.write("web/assets/door.js", "// The door page.\n")
        self.generate_ignoring_problems()
        self.assert_check_fails_with("web/assets/door.*: not in any web feature: add 'door'")

    def test_invariant_ids_appear_only_when_architecture_md_exists(self):
        text = self.generate()
        self.assertNotIn("[POST-1]", text)
        self.write("ARCHITECTURE.md",
                   "# Architecture\n\n**POST-1. A post is stored once.**\n- Rule: one row.\n"
                   "- Where: `hub/post.rs`,\n  `crates/server/src/hub.rs`.\n- Enforced by: `web/assets/app.js`.\n\n"
                   "**POST-2. Another.**\n- Where: `hub/post.rs`.\n")
        self.assert_check_fails_with("docs/code-map.md is stale")
        text = self.generate()
        self.assertIn("- `crates/server/src/hub/post.rs` [POST-1, POST-2] — ", text)
        self.assertIn("- `crates/server/src/hub.rs` [POST-1] — ", text)
        self.assertIn("- `web/assets/app.js` — ", text)

    def test_output_is_byte_identical_across_runs_cwd_and_locale(self):
        first = self.generate()
        elsewhere = self.root / "elsewhere"
        elsewhere.mkdir()
        env = dict(os.environ, LC_ALL="C", LANG="C")
        result = self.run_map(cwd=elsewhere, env=env)
        self.assertEqual(result.returncode, 0, result.stderr)
        second = (self.repo / "docs/code-map.md").read_text(encoding="utf-8")
        self.assertEqual(first, second)
        self.assertNotIn(str(self.root), second)

    def test_outside_a_git_checkout_it_says_so_and_exits_2(self):
        bare = self.root / "export"
        bare.mkdir()
        result = subprocess.run([sys.executable, "-I", "-B", str(SCRIPT), "--repo", str(bare), "--check"],
                                capture_output=True, text=True, timeout=60, check=False, cwd=self.root)
        self.assertEqual(result.returncode, 2, result.stderr)
        self.assertEqual(len(result.stderr.strip().splitlines()), 1, result.stderr)
        self.assertIn("is not the top of a git checkout", result.stderr)


class HeaderSentenceTests(unittest.TestCase):
    def header(self, name, text, language):
        with tempfile.TemporaryDirectory() as folder:
            path = Path(folder) / name
            path.write_text(text, encoding="utf-8")
            return code_map.first_sentence(code_map.header_text(path, language))

    def test_each_language_has_its_header_form(self):
        self.assertEqual(self.header("a.rs", "\n//! Rust owns this. More.\n", "rust"), "Rust owns this.")
        self.assertEqual(self.header("a.js", "\"use strict\";\n// JS owns\n// this. More.\n", "js"), "JS owns this.")
        self.assertEqual(self.header("a.js", "/* Block owns\n   this. */\n", "js"), "Block owns this.")
        self.assertEqual(self.header("a.css", "/* ── A framed title ────\n   Body. */\n", "css"), "A framed title")
        self.assertEqual(self.header("a.css", "/* ── Open title runs on. Body. */\n", "css"), "Open title runs on.")
        self.assertEqual(self.header("a.py", "#!/usr/bin/env python3\n\"\"\"Python owns this.\n\nMore.\n\"\"\"\n",
                                     "python"), "Python owns this.")
        self.assertEqual(self.header("a.sh", "#!/bin/sh\n# shellcheck shell=bash\n# Shell owns this.\nset -e\n",
                                     "shell"), "Shell owns this.")
        self.assertEqual(self.header("a.js", "let x = 1;\n// Too late to be a header.\n", "js"), "")

    def test_abbreviations_and_file_names_do_not_end_a_sentence(self):
        self.assertEqual(code_map.first_sentence("Paints what audiocall.js says, e.g. the ring. Then more."),
                         "Paints what audiocall.js says, e.g. the ring.")

    def test_the_rule(self):
        self.assertEqual(code_map.sentence_problems("a/hub.rs", "The Hub: every loca's live state."), [])
        self.assertTrue(code_map.sentence_problems("a/hub.rs", "hub.rs"))
        self.assertTrue(code_map.sentence_problems("a/hub.rs", "Fixed in PR #123: the hub."))
        self.assertTrue(code_map.sentence_problems("a/hub.rs", "The hub, split from main.rs in round 3."))
        self.assertEqual(code_map.sentence_problems("a/x.rs", "A fixed-size buffer."), [])


if __name__ == "__main__":
    unittest.main()
