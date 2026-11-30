"""scripts/check-arch-ratchet.py on a fixture repository."""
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
SCRIPT = REPO / "scripts" / "check-arch-ratchet.py"

spec = importlib.util.spec_from_file_location("check_arch_ratchet", SCRIPT)
ratchet = importlib.util.module_from_spec(spec)
spec.loader.exec_module(ratchet)

GIT_ENV = {
    **os.environ, "GIT_CONFIG_GLOBAL": os.devnull, "GIT_CONFIG_NOSYSTEM": "1",
    "GIT_AUTHOR_NAME": "Fixture", "GIT_AUTHOR_EMAIL": "fixture@example.invalid",
    "GIT_COMMITTER_NAME": "Fixture", "GIT_COMMITTER_EMAIL": "fixture@example.invalid",
}
HOLDS, ROSE, RE_RECORD = 0, 1, 3


def function(name, lines, params=0, body="step();"):
    args = ", ".join(f"p{i}" for i in range(params))
    return f"function {name}({args}) {{\n" + f"  {body}\n" * (lines - 2) + "}\n"


def filler(lines, line="x();"):
    return f"{line}\n" * lines


class Fixture(unittest.TestCase):
    """A git repository whose baseline is recorded and committed."""

    files: dict = {}

    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        subprocess.run(["git", "init", "-q", str(self.root)], check=True, env=GIT_ENV)
        (self.root / "scripts").mkdir()
        for path, text in self.files.items():
            self.write(path, text)
        self.record()

    def write(self, path, text):
        target = self.root / path
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_text(text, encoding="utf-8")
        subprocess.run(["git", "-C", str(self.root), "add", "-A"], check=True, env=GIT_ENV)

    def remove(self, path):
        subprocess.run(["git", "-C", str(self.root), "rm", "-qf", path], check=True, env=GIT_ENV)

    def record(self, message="baseline"):
        """--write and commit, as a change that improves the code must."""
        self.run_script("--write")
        self.commit(message)

    def commit(self, message):
        subprocess.run(["git", "-C", str(self.root), "add", "-A"], check=True, env=GIT_ENV)
        subprocess.run(["git", "-C", str(self.root), "commit", "-qm", message], check=True, env=GIT_ENV)

    def head(self):
        return subprocess.run(["git", "-C", str(self.root), "rev-parse", "HEAD"], check=True, env=GIT_ENV,
                              capture_output=True, text=True).stdout.strip()

    def run_script(self, *args, root=None):
        out, err = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            code = ratchet.main(["--root", str(root or self.root), *args])
        return code, out.getvalue() + err.getvalue()

    def check(self, expected):
        code, out = self.run_script("--check")
        self.assertEqual(code, expected, out)
        return out

    def baseline(self):
        return json.loads((self.root / "scripts/arch-baseline.json").read_text(encoding="utf-8"))


class ArchRatchetTests(Fixture):
    files = {
        "web/assets/a.js": "try { go(); } catch (e) {}\n",
        "web/assets/big.js": filler(950),
        "skill/kit/run.py": "def main():\n" + "    step()\n" * 130,
    }

    def test_the_baseline_names_what_is_over_each_limit(self):
        base = self.baseline()
        self.assertEqual(base["files_over_900_lines"], {"web/assets/big.js": 950})
        self.assertEqual(base["functions_over_120_lines"], {"skill/kit/run.py::main": 131})
        self.assertEqual(base["swallowed_errors"], {"web/assets/a.js": 1})
        self.assertIn("The arch ratchet holds.", self.check(HOLDS))

    def test_a_rise_fails_and_names_the_file(self):
        self.write("web/assets/b.js", "load().catch(() => {});\n")
        out = self.check(ROSE)
        self.assertIn("swallowed_errors rose", out)
        self.assertIn("web/assets/b.js: 0 -> 1 (+1)", out)
        self.assertIn("Why the limit:", out)
        self.assertNotIn("web/assets/a.js:", out)

    def test_a_file_over_the_limit_may_not_grow(self):
        self.write("web/assets/big.js", filler(951))
        self.assertIn("web/assets/big.js: 950 -> 951 lines, may not grow", self.check(ROSE))

    def test_an_unknown_new_big_file_fails(self):
        self.write("web/assets/other.js", filler(901, "y();"))
        self.assertIn("web/assets/other.js: 901 lines, new over the limit", self.check(ROSE))

    def test_a_new_long_function_fails_by_name(self):
        self.write("web/assets/a.js", "try { go(); } catch (e) {}\n" + function("render", 125))
        self.assertIn("web/assets/a.js::render: 125 lines, new over the limit", self.check(ROSE))

    def test_a_fall_fails_until_the_baseline_is_re_recorded(self):
        self.write("web/assets/a.js", "try { go(); } catch (e) { report(e); }\n")
        self.write("web/assets/big.js", filler(800))
        out = self.check(RE_RECORD)
        self.assertIn("Lower than the baseline: files_over_900_lines, swallowed_errors", out)
        self.assertIn("The code got better: run `--write` and commit the baseline", out)
        self.record()
        self.assertEqual(self.baseline()["files_over_900_lines"], {})
        self.check(HOLDS)

    def test_an_untracked_file_is_not_measured(self):
        (self.root / "web/assets/scratch.js").write_text(filler(2000), encoding="utf-8")
        self.check(HOLDS)

    def test_a_private_file_is_not_measured(self):
        self.write("packaging/private-source-paths.txt", "# private\nscripts/private.py\n")
        self.write("scripts/private.py", "y = 1\n" * 1000)
        self.check(HOLDS)

    def test_outside_a_git_checkout_it_says_so(self):
        with tempfile.TemporaryDirectory() as bare:
            out, err = io.StringIO(), io.StringIO()
            with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
                code = ratchet.main(["--root", bare, "--check"])
        self.assertEqual(code, 2)
        self.assertIn("needs a git checkout", err.getvalue())

    def test_a_python_syntax_error_names_the_file(self):
        self.write("skill/kit/broken.py", "def broken(:\n    pass\n")
        err = io.StringIO()
        with contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(err):
            code = ratchet.main(["--root", str(self.root), "--check"])
        self.assertEqual(code, 2)
        self.assertIn("cannot parse skill/kit/broken.py", err.getvalue())
        self.assertNotIn("Traceback", err.getvalue())


class RenameMoveSplitTests(Fixture):
    """The review's cheat scenarios (round 2), each as a test: growth may not
    pass under a new name or path, and an honest rename, move or split is
    accepted only by re-recording the baseline in the same change."""

    files = {
        "lib/big.js": filler(2000),
        "lib/mid.js": filler(1369, "mid();"),
        "lib/ws.js": filler(1007, "ws();"),
        "lib/fa.js": function("postRanked", 525) + function("helper", 30, body="help();"),
        "lib/fb.js": function("wsHandler", 213, body="handle();"),
        "lib/fc.js": function("bigMain", 800, body="main();"),
        "lib/p.js": function("createNotification", 10, 8, body="notify();") + function("other", 5, 2),
    }

    def test_1_a_renamed_function_may_not_grow(self):
        self.write("lib/fa.js", function("postMessage", 535) + function("helper", 30, body="help();"))
        self.assertIn("lib/fa.js::postMessage: 535 lines, new over the limit", self.check(ROSE))

    def test_2_a_split_whose_parts_stay_over_the_limit_is_a_split(self):
        self.write("lib/big.js", filler(950))
        self.write("lib/big2.js", filler(1050))
        self.assertIn("lib/big2.js: 1050 lines, renamed, moved or split out of lib/big.js", self.check(RE_RECORD))

    def test_3_a_moved_function_may_not_grow(self):
        self.write("lib/fa.js", function("helper", 30, body="help();"))
        self.write("lib/post.js", function("postRanked", 575))
        self.assertIn("lib/post.js::postRanked: 575 lines, new over the limit", self.check(ROSE))

    def test_4_a_shrink_elsewhere_does_not_pay_for_a_new_file(self):
        self.write("lib/big.js", filler(1950))
        self.write("lib/new.js", filler(950))
        self.assertIn("lib/new.js: 950 lines, new over the limit", self.check(ROSE))

    def test_5_a_deleted_file_does_not_pay_for_an_unrelated_one_of_its_name(self):
        self.remove("lib/ws.js")
        self.write("scripts/ws.js", filler(1000, "socket();"))
        self.assertIn("scripts/ws.js: 1000 lines, new over the limit", self.check(ROSE))

    def test_5b_a_deleted_file_does_not_pay_for_an_unrelated_one_of_its_size(self):
        self.remove("lib/ws.js")
        self.write("scripts/other.js", filler(1007, "socket();"))
        self.assertIn("scripts/other.js: 1007 lines, new over the limit", self.check(ROSE))

    def test_6_a_renamed_file_may_not_grow_on_another_file_s_shrink(self):
        self.remove("lib/mid.js")
        self.write("lib/mid2.js", filler(1469, "mid();"))
        self.write("lib/big.js", filler(1890))
        self.assertIn("lib/mid2.js: 1469 lines, new over the limit", self.check(ROSE))

    def test_7_a_renamed_function_may_not_grow_on_another_function_s_shrink(self):
        self.write("lib/fa.js", function("postRanked", 465) + function("helper", 30, body="help();"))
        self.write("lib/fb.js", function("wsRoute", 263, body="handle();"))
        self.assertIn("lib/fb.js::wsRoute: 263 lines, new over the limit", self.check(ROSE))

    def test_8_fixing_parameters_does_not_pay_for_an_unrelated_function(self):
        self.write("lib/p.js", function("createNotification", 10, 1, body="notify();") + function("other", 5, 2))
        self.write("lib/q.js", function("brandNew", 5, 8))
        self.assertIn("lib/q.js::brandNew: 8 parameters, new over the limit", self.check(ROSE))

    def test_9_growth_in_place_fails(self):
        self.write("lib/fb.js", function("wsHandler", 214, body="handle();"))
        self.assertIn("lib/fb.js::wsHandler: 213 -> 214 lines, may not grow", self.check(ROSE))

    def test_10_a_shrunk_function_does_not_pay_for_an_unrelated_one_of_its_name(self):
        self.write("lib/fc.js", function("bigMain", 100, body="main();"))
        self.write("lib/z.js", function("bigMain", 700, body="other();"))
        self.assertIn("lib/z.js::bigMain: 700 lines, new over the limit", self.check(ROSE))

    def test_11_a_fall_is_no_budget_for_a_later_change(self):
        self.write("lib/big.js", filler(1000))
        self.check(RE_RECORD)
        self.record()
        self.write("lib/later.js", filler(950))
        self.assertIn("lib/later.js: 950 lines, new over the limit", self.check(ROSE))

    def test_12_an_honest_rename_is_accepted_by_re_recording(self):
        self.remove("lib/mid.js")
        self.write("lib/renamed.js", filler(1369, "mid();"))
        self.assertIn("lib/renamed.js: 1369 lines, renamed, moved or split out of lib/mid.js", self.check(RE_RECORD))
        self.record()
        self.check(HOLDS)

    def test_13_an_honest_split_is_accepted_by_re_recording(self):
        self.write("lib/big.js", filler(1000))
        self.write("lib/big_b.js", filler(1000))
        self.assertIn("lib/big_b.js: 1000 lines, renamed, moved or split out of lib/big.js", self.check(RE_RECORD))
        self.record()
        self.check(HOLDS)

    def test_an_honest_function_move_keeps_its_parameters(self):
        self.write("lib/p.js", function("other", 5, 2))
        self.write("lib/notify.js", function("createNotification", 10, 8, body="notify();"))
        self.assertIn("lib/notify.js::createNotification: 8 parameters, renamed, moved or split out of "
                      "lib/p.js::createNotification", self.check(RE_RECORD))

    def test_a_function_with_many_parameters_keeps_its_name(self):
        self.write("lib/p.js", function("createNotification", 40, 8, body="notify();") + function("other", 5, 2))
        self.record()
        self.write("lib/p.js", function("other", 5, 2))
        self.write("lib/notify.js", function("makeNotification", 40, 8, body="notify();"))
        self.assertIn("lib/notify.js::makeNotification: 8 parameters, new over the limit", self.check(ROSE))

    def test_lines_taken_from_a_source_are_taken_once(self):
        # Half of a deleted file copied into two new files: the sizes fit in
        # what it lost, but the second copy finds no lines left to take.
        source = "".join(f"step{i}();\n" for i in range(2000))
        self.write("lib/big.js", source)
        self.record()
        half = "".join(f"step{i}();\n" for i in range(1000))
        self.remove("lib/big.js")
        self.write("lib/half_a.js", half)
        self.write("lib/half_b.js", half)
        out = self.check(ROSE)
        self.assertIn("lib/half_a.js: 1000 lines, renamed, moved or split out of lib/big.js", out)
        self.assertIn("lib/half_b.js: 1000 lines, new over the limit", out)

    def test_copied_lines_count_once(self):
        # Two copies of what left one file: the parts together exceed its loss.
        self.remove("lib/mid.js")
        self.write("lib/mid_a.js", filler(1369, "mid();"))
        self.write("lib/mid_b.js", filler(1369, "mid();"))
        self.assertIn("new over the limit", self.check(ROSE))


class AgainstTargetTests(Fixture):
    """`--against REF`: the branch measured against the baseline at its merge
    base, so a raise recorded with --write is still a raise."""

    files = {
        "lib/big.js": filler(1000),
        "lib/mid.js": "".join(f"mid{i}();\n" for i in range(1369)),
    }

    def setUp(self):
        super().setUp()
        self.target = self.head()

    def against(self, expected):
        code, out = self.run_script("--against", self.target)
        self.assertEqual(code, expected, out)
        return out

    def test_a_raise_re_recorded_with_write_still_fails(self):
        self.write("lib/big.js", filler(1100))
        self.record("grow big.js")
        self.check(HOLDS)
        out = self.against(ROSE)
        self.assertIn("lib/big.js: 1000 -> 1100 lines, may not grow", out)
        self.assertIn("Arch-baseline-raised:", out)

    def test_a_raise_with_the_maintainers_word_passes(self):
        self.write("lib/big.js", filler(1100))
        self.record("Grow big.js\n\nArch-baseline-raised: the parser needs it until the split lands")
        out = self.against(HOLDS)
        self.assertIn("the parser needs it until the split lands", out)

    def test_an_honest_move_passes(self):
        self.remove("lib/mid.js")
        self.write("lib/moved/mid.js", "".join(f"mid{i}();\n" for i in range(1369)))
        self.record("Move mid.js")
        self.against(HOLDS)

    def test_a_branch_that_only_improved_passes(self):
        self.write("lib/big.js", filler(950))
        self.record("Shrink big.js")
        self.against(HOLDS)

    def test_no_baseline_at_the_target_is_nothing_to_compare(self):
        subprocess.run(["git", "-C", str(self.root), "rm", "-q", "scripts/arch-baseline.json"], check=True, env=GIT_ENV)
        self.commit("no baseline")
        self.target = self.head()
        (self.root / "scripts").mkdir(exist_ok=True)
        self.record("baseline again")
        self.assertIn("no baseline at", self.against(HOLDS))


class HistoryEdgeTests(Fixture):
    files = {"lib/mid.js": "".join(f"mid{i}();\n" for i in range(1369))}

    def test_a_shallow_clone_says_to_re_record_a_move(self):
        self.remove("lib/mid.js")
        self.write("lib/moved.js", "".join(f"mid{i}();\n" for i in range(1369)))
        self.commit("Move mid.js, baseline not re-recorded")
        with tempfile.TemporaryDirectory() as shallow:
            subprocess.run(["git", "clone", "-q", "--depth", "1", f"file://{self.root}", shallow],
                           check=True, env=GIT_ENV)
            code, out = self.run_script("--check", root=Path(shallow))
        self.assertEqual(code, ROSE, out)
        self.assertIn("shallow clone", out)
        self.assertIn("run `--write` and commit the baseline", out)

    def test_a_baseline_with_conflict_markers_says_how_to_resolve(self):
        path = self.root / "scripts/arch-baseline.json"
        path.write_text("<<<<<<< HEAD\n{}\n=======\n{}\n>>>>>>> other\n", encoding="utf-8")
        code, out = self.run_script("--check")
        self.assertEqual(code, 2, out)
        self.assertIn("resolve it by running --write", out)
        self.assertNotIn("Traceback", out)

    def test_a_move_that_reformats_spacing_is_still_a_move(self):
        self.remove("lib/mid.js")
        lines = [f"const m{i} = make({i});\n" if i % 5 == 0 else f"mid{i}();\n" for i in range(1369)]
        self.write("lib/mid.js", "".join(lines))
        self.record("Lines with spaces")
        self.remove("lib/mid.js")
        self.write("lib/moved.js", "".join(line.replace(" = ", "=") for line in lines))
        self.assertIn("lib/moved.js: 1369 lines, renamed, moved or split out of lib/mid.js", self.check(RE_RECORD))


class FunctionSpanTests(unittest.TestCase):
    """The lexer must find where each function ends; a check that blames the
    wrong function is ignored or raised by habit."""

    def spans(self, path, text):
        return {name: (length, params) for name, _first, length, params in ratchet.functions(path, text)}

    def test_js_regex_literals_with_quotes_do_not_shift_spans(self):
        text = (
            "function first(source) {\n"
            "  const pattern = /(`[^`\\n]+`|x)/g;\n"
            "  const quote = /\"/g;\n"
            "  return source.split(pattern).map(p => p.replace(url, \"\"));\n"
            "}\n"
            "function second() {\n" + "  step();\n" * 8 + "}\n"
        )
        self.assertEqual(self.spans("a.js", text), {"first": (5, 1), "second": (10, 0)})

    def test_nested_template_literals(self):
        text = (
            "function sample(items) {\n"
            "  return `<ul>${items.map(i => `<li>${i}</li>`).join(\"\")}</ul>` +\n"
            "    `<b>`;\n"
            "}\n"
            "function next() {\n  go();\n}\n"
        )
        self.assertEqual(self.spans("a.js", text), {"sample": (4, 1), "next": (3, 0)})

    def test_division_is_not_a_regex(self):
        text = "function ratio(a, b) {\n  const r = (a + 1) / b / 2;\n  return r;\n}\nfunction next() {\n  go();\n}\n"
        self.assertEqual(self.spans("a.js", text), {"ratio": (4, 2), "next": (3, 0)})

    def test_rust_strings_may_span_lines(self):
        text = (
            "fn query(conn: &Conn) -> Result<()> {\n"
            "    conn.execute(\n"
            "        \"SELECT 1\n"
            "         FROM t\n"
            "         WHERE a = '{'\",\n"
            "        [],\n"
            "    )\n"
            "}\n"
            "fn after() {}\n"
        )
        self.assertEqual(self.spans("a.rs", text), {"query": (8, 1), "after": (1, 0)})

    def test_a_python_column_zero_string_does_not_end_the_function(self):
        text = "def page(title):\n    html = f\"\"\"\n<html>\n<title>{title}</title>\n</html>\n\"\"\"\n    return html\n"
        self.assertEqual(self.spans("a.py", text), {"page": (7, 1)})

    def test_passing_one_object_counts_as_one_parameter(self):
        text = (
            "const render = ({ room, name, text, kind, target, reply, at, id }) => {\n  go();\n};\n"
            "function paint({ room, name, text, kind, target, reply, at, id }) {\n  go();\n}\n"
        )
        self.assertEqual(self.spans("a.js", text), {"render": (3, 1), "paint": (3, 1)})

    def test_rust_closure_types_do_not_hide_parameters(self):
        text = "fn apply(f: impl Fn(u8) -> u8, a: u8, b: Vec<u8>, c: HashMap<String, u8>) {\n}\n"
        self.assertEqual(self.spans("a.rs", text), {"apply": (2, 4)})

    def test_same_named_functions_keep_their_keys(self):
        python = "class A:\n    def __call__(self):\n        pass\n\nclass B:\n    def __call__(self):\n        pass\n"
        self.assertEqual([k for k, *_ in ratchet.functions("a.py", python)], ["A.__call__", "B.__call__"])
        rust = "impl A {\n    fn new() {}\n}\nimpl B {\n    fn new() {}\n}\n"
        self.assertEqual([k for k, *_ in ratchet.functions("a.rs", rust)], ["new", "new#2"])


class MarkerTests(unittest.TestCase):
    def test_legacy_markers_are_names_not_ordinary_words(self):
        text = (
            "// legacy path, kept for old kits\n"
            "const LEGACY_WS = 1; let legacy_cursor = 2; isLegacyKey(); compat_mode();\n"
            "// keeps the API compatible; backward compatibility; Legacy.\n"
        )
        self.assertEqual(len(ratchet.LEGACY.findall(text)), 6)


if __name__ == "__main__":
    unittest.main()
