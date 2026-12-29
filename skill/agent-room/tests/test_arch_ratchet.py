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
from unittest import mock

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

    def test_the_ratchet_measures_itself_except_for_the_markers_it_names(self):
        self.write("scripts/check-arch-ratchet.py", "# TODO FIXME legacy compat\n" + filler(950))
        out = self.check(ROSE)
        self.assertIn("scripts/check-arch-ratchet.py: 951 lines, new over the limit", out)
        self.assertNotIn("todo_fixme_markers rose", out)
        self.assertNotIn("legacy_compat_markers rose", out)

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

    def test_a_check_the_target_never_recorded_is_no_raise(self):
        path = self.root / "scripts/arch-baseline.json"
        recorded = self.baseline()
        del recorded["duplicated_8_line_windows"]
        path.write_text(json.dumps(recorded), encoding="utf-8")
        self.commit("the target, before the check existed")
        self.target = self.head()
        self.record("add the check")
        self.assertIn("New checks, not recorded at", self.against(HOLDS))

    def test_a_check_the_target_recorded_and_the_branch_dropped_is_a_raise(self):
        # A renamed check is a dropped one and a new one, not a new one alone.
        path = self.root / "scripts/arch-baseline.json"
        recorded = self.baseline()
        recorded["retired_check"] = {"lib/big.js": 1}
        path.write_text(json.dumps(recorded), encoding="utf-8")
        self.commit("the target, with a check this branch no longer has")
        self.target = self.head()
        self.record("drop the check")
        self.assertIn("missing here: retired_check", self.against(ROSE))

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


class LocaKindPredicateTests(Fixture):
    """The kind of a loca decided outside hub/loca_kind: one change added
    `is_my_loca(` in nine files and the ratchet said it held."""

    files = {
        "crates/server/src/hub/dm.rs": (
            'pub const DM_PREFIX: &str = "bb-";\n'
            "impl Hub {\n"
            "    pub fn is_dm(&self, room: &str) -> bool { room.starts_with(Self::DM_PREFIX) }\n"
            "}\n"
        ),
        "crates/server/src/routes/rooms.rs": (
            "use crate::hub::{Hub, LOBBY_ROOM};\n"
            "// is_dm(room) in a comment decides nothing\n"
            "fn listed(hub: &Hub, room: &str) -> bool {\n"
            '    let label = "is_dm(";\n'
            "    !hub.is_dm(room) && room != hub.home_room()\n"
            "}\n"
        ),
        "crates/server/src/hub/loca_kind.rs": "fn kind(hub: &Hub, room: &str) { hub.is_dm(room); hub.is_lobby_room(room); }\n",
        "crates/server/tests/ws/rooms.rs": "fn t(hub: &Hub) { assert!(hub.is_dm(\"bb-x\")); }\n",
    }

    def test_uses_outside_the_layer_are_counted_per_file(self):
        self.assertEqual(self.baseline()["loca_kind_predicates"],
                         {"crates/server/src/hub/dm.rs": 3, "crates/server/src/routes/rooms.rs": 2})
        self.check(HOLDS)

    def test_a_new_kind_predicate_fails_and_names_the_file(self):
        self.write("crates/server/src/hub/invites.rs",
                   "fn invite(hub: &Hub, room: &str) -> bool {\n    if hub.is_my_loca(room) { return true; }\n    false\n}\n")
        out = self.check(ROSE)
        self.assertIn("loca_kind_predicates rose", out)
        self.assertIn("crates/server/src/hub/invites.rs: 0 -> 1 (+1)", out)

    def test_a_kind_test_added_to_a_line_that_had_one_still_counts(self):
        self.write("crates/server/src/routes/rooms.rs",
                   "fn listed(hub: &Hub, room: &str) -> bool {\n"
                   "    !hub.is_dm(room) && !hub.my_loca_owner(room).is_some() && room != hub.home_room()\n}\n")
        self.assertIn("crates/server/src/routes/rooms.rs: 2 -> 3 (+1)", self.check(ROSE))

    def test_only_the_layer_s_own_file_and_folder_are_exempt(self):
        self.write("crates/server/src/hub/loca_kind_my_loca.rs", "fn f(hub: &Hub, r: &str) -> bool { hub.is_my_loca(r) }\n")
        self.write("crates/server/src/hub/loca_kinds/own.rs", "fn g(hub: &Hub, r: &str) -> bool { hub.is_dm(r) }\n")
        out = self.check(ROSE)
        self.assertIn("crates/server/src/hub/loca_kind_my_loca.rs: 0 -> 1 (+1)", out)
        self.assertIn("crates/server/src/hub/loca_kinds/own.rs: 0 -> 1 (+1)", out)

    def test_moving_the_decision_into_the_layer_is_an_improvement(self):
        self.write("crates/server/src/routes/rooms.rs",
                   "fn listed(hub: &Hub, room: &str) -> bool {\n    hub.loca_kind(room).policy().listed\n}\n")
        self.write("crates/server/src/hub/loca_kind/policy.rs",
                   "fn listed(hub: &Hub, room: &str) -> bool { !hub.is_dm(room) && room != hub.home_room() }\n")
        self.assertIn("Lower than the baseline: loca_kind_predicates", self.check(RE_RECORD))


DOOR = (
    "impl Hub {\n"
    "    fn door(&self, room: &str) -> Decision {\n"
    "        // if a comment said so, it would not branch\n"
    "        if self.is_banned(room) {\n"
    "            return Decision::Banned;\n"
    "        } else if room.is_empty() {\n"
    '            log("if not => here");\n'
    "            return Decision::Denied;\n"
    "        }\n"
    "        let Some(seat) = self.seat(room) else {\n"
    "            return Decision::Denied;\n"
    "        };\n"
    "        match seat {\n"
    "            Seat::Open => Decision::Allowed,\n"
    "            Seat::Closed => Decision::Denied,\n"
    "        }\n"
    "    }\n"
    "    fn other(&self) -> bool {\n"
    "        if self.open { true } else { false }\n"
    "    }\n"
    "}\n"
)


SPLIT_DOOR = (
    "impl Hub {\n"
    "    fn door(&self, room: &str) -> Decision {\n"
    "        if self.is_banned(room) {\n"
    "            return Decision::Banned;\n"
    "        } else if room.is_empty() {\n"
    "            return Decision::Denied;\n"
    "        }\n"
    "        let Some(seat) = self.seat(room) else {\n"
    "            return Decision::Denied;\n"
    "        };\n"
    "        self.door_seat(seat)\n"
    "    }\n"
    "    fn door_seat(&self, seat: Seat) -> Decision {\n"
    "        match seat {\n"
    "            Seat::Open => Decision::Allowed,\n"
    "            Seat::Closed => Decision::Denied,\n"
    "        }\n"
    "    }\n"
    "}\n"
)


class CentralBranchTests(Fixture):
    """A feature that adds its own branch to a central path (the door,
    posting, the ws session, Hub::build) instead of a type or a table."""

    files = {"crates/server/src/hub/door.rs": DOOR}

    def setUp(self):
        patcher = mock.patch.object(ratchet, "CENTRAL_FUNCTIONS", (("crates/server/src/hub/door.rs", "Hub::door"),))
        patcher.start()
        self.addCleanup(patcher.stop)
        super().setUp()
        self.target = self.head()

    def test_if_else_if_let_else_and_match_arms_count(self):
        # if, else if, let-else, two arms; the comment and the string do not.
        self.assertEqual(self.baseline()["central_function_branches"], {"crates/server/src/hub/door.rs::Hub::door": 5})
        self.check(HOLDS)

    def test_a_feature_branch_in_a_central_function_fails_by_name(self):
        self.write("crates/server/src/hub/door.rs", DOOR.replace(
            "        let Some(seat)", "        if self.owns(room) {\n            return Decision::Allowed;\n        }\n"
            "        let Some(seat)"))
        out = self.check(ROSE)
        self.assertIn("crates/server/src/hub/door.rs::Hub::door: 5 -> 6 branches, may not grow", out)

    def test_a_new_match_arm_counts(self):
        self.write("crates/server/src/hub/door.rs", DOOR.replace(
            "            Seat::Closed", "            Seat::Own => Decision::Allowed,\n            Seat::Closed"))
        self.assertIn("door.rs::Hub::door: 5 -> 6 branches", self.check(ROSE))

    def test_a_branch_in_a_function_not_listed_does_not_count(self):
        self.write("crates/server/src/hub/door.rs", DOOR.replace("if self.open", "if self.open && !self.closed"))
        self.check(HOLDS)

    def test_a_renamed_central_function_stops_the_check(self):
        self.write("crates/server/src/hub/door.rs", DOOR.replace("fn door(", "fn decide_door("))
        code, out = self.run_script("--check")
        self.assertEqual(code, 2, out)
        self.assertIn("the central function crates/server/src/hub/door.rs::Hub::door is not in the tree", out)

    def listing(self, *names):
        return mock.patch.object(ratchet, "CENTRAL_FUNCTIONS",
                                 tuple(("crates/server/src/hub/door.rs", name) for name in names))

    def against_the_baseline_commit(self, expected):
        code, out = self.run_script("--against", self.target)
        self.assertEqual(code, expected, out)
        return out

    def test_a_function_added_to_the_list_is_a_raise(self):
        with self.listing("Hub::door", "Hub::other"):
            out = self.check(ROSE)
        self.assertIn("door.rs::Hub::other: 1 branches, newly listed, and no listed function lost its lines", out)

    def test_an_honest_rename_is_recorded(self):
        self.write("crates/server/src/hub/door.rs", DOOR.replace("fn door(", "fn admit("))
        with self.listing("Hub::admit"):
            self.assertIn("door.rs::Hub::admit: 5 branches, renamed, moved or split out of crates/server/src/hub/door.rs::Hub::door",
                          self.check(RE_RECORD))
            self.against_the_baseline_commit(HOLDS)

    def test_a_rename_that_grew_is_a_raise(self):
        # Rename private_door, add branches, edit the list: not a free pass.
        self.write("crates/server/src/hub/door.rs", DOOR.replace("fn door(", "fn admit(").replace(
            "        let Some(seat)", "        if self.owns(room) {\n            return Decision::Allowed;\n        }\n"
            "        if self.away(room) {\n            return Decision::Denied;\n        }\n        let Some(seat)"))
        self.commit("rename and grow")
        with self.listing("Hub::admit"):
            out = self.check(ROSE)
            self.assertIn("door.rs::Hub::admit: 7 branches, newly listed", out)
            self.assertIn("door.rs::Hub::door: 5 branches, no longer listed", out)
            self.against_the_baseline_commit(ROSE)

    def test_an_honest_split_is_recorded(self):
        self.write("crates/server/src/hub/door.rs", SPLIT_DOOR)
        with self.listing("Hub::door", "Hub::door_seat"):
            self.assertIn("door.rs::Hub::door_seat: 2 branches, renamed, moved or split out of crates/server/src/hub/door.rs::Hub::door",
                          self.check(RE_RECORD))

    def test_a_split_that_grew_is_a_raise(self):
        self.write("crates/server/src/hub/door.rs", SPLIT_DOOR.replace(
            "        match seat", "        if seat.is_own() {\n            return Decision::Allowed;\n        }\n"
            "        match seat"))
        with self.listing("Hub::door", "Hub::door_seat"):
            self.assertIn("door.rs::Hub::door_seat: 3 branches, newly listed", self.check(ROSE))

    def test_a_function_taken_off_the_list_while_its_code_stays_is_a_raise(self):
        with self.listing("Hub::door", "Hub::other"):
            self.record("watch other too")
        self.target = self.head()
        with self.listing("Hub::door"):
            out = self.check(ROSE)
            self.assertIn("door.rs::Hub::other: 1 branches, no longer listed: nothing watches it now", out)
            self.against_the_baseline_commit(ROSE)

    def test_a_listed_function_that_left_the_code_needs_the_maintainers_word(self):
        with self.listing("Hub::door", "Hub::other"):
            self.record("watch other too")
        self.write("crates/server/src/hub/door.rs", DOOR.split("    fn other(")[0] + "}\n")
        with self.listing("Hub::door"):
            self.assertIn("door.rs::Hub::other: 1 branches, no longer listed", self.check(ROSE))

    def test_a_rename_taken_off_the_list_that_grew_is_a_raise(self):
        # private_door -> admit_private, two more branches, its line deleted:
        # the old name resolves to nothing, and that is no fall.
        with self.listing("Hub::door", "Hub::other"):
            self.record("watch other too")
        self.target = self.head()
        self.write("crates/server/src/hub/door.rs", DOOR.replace("fn door(", "fn admit(").replace(
            "        let Some(seat)", "        if self.owns(room) {\n            return Decision::Allowed;\n        }\n"
            "        if self.away(room) {\n            return Decision::Denied;\n        }\n        let Some(seat)"))
        with self.listing("Hub::other"):
            self.assertIn("door.rs::Hub::door: 5 branches, no longer listed", self.check(ROSE))
            self.against_the_baseline_commit(ROSE)

    def test_a_module_move_is_a_move_only_while_it_stays_listed(self):
        door = "crates/server/src/hub/door.rs::Hub::door"
        self.remove("crates/server/src/hub/door.rs")
        self.write("crates/server/src/hub/door/mod.rs", DOOR)
        moved = (("crates/server/src/hub/door/mod.rs", "Hub::door"),)
        with mock.patch.object(ratchet, "CENTRAL_FUNCTIONS", moved):
            self.assertIn(f"door/mod.rs::Hub::door: 5 branches, renamed, moved or split out of {door}",
                          self.check(RE_RECORD))
            self.against_the_baseline_commit(HOLDS)
        with mock.patch.object(ratchet, "CENTRAL_FUNCTIONS", ()):
            self.assertIn(f"{door}: 5 branches, no longer listed", self.check(ROSE))
            self.against_the_baseline_commit(ROSE)

    def test_a_method_of_another_impl_does_not_hide_the_listed_one(self):
        other = "impl Seats {\n    fn door(&self) -> bool {\n        if self.open { true } else { false }\n    }\n}\n"
        self.write("crates/server/src/hub/door.rs", other + DOOR)
        self.check(HOLDS)
        with self.listing("door"):
            code, out = self.run_script("--check")
        self.assertEqual(code, 2, out)
        self.assertIn("door.rs::door names 2 functions; qualify it", out)


def block(name, lines=10):
    return "".join(f"{name}_{i} = compute({i}, '{name}')\n" for i in range(lines))


class DuplicateWindowTests(Fixture):
    """Copy-paste: a block of eight or more code lines found in two places."""

    files = {"lib/a.py": block("alpha"), "lib/b.py": block("beta")}

    def test_a_copied_block_fails_and_names_the_pair(self):
        self.assertEqual(self.baseline()["duplicated_8_line_windows"], {})
        self.write("lib/c.py", "def run():\n    pass\n" + block("alpha"))
        out = self.check(ROSE)
        self.assertIn("duplicated_8_line_windows rose", out)
        # Ten lines hold three windows of eight, each found in two places.
        self.assertIn("lib/a.py == lib/c.py: 0 -> 6 (+6)", out)

    def test_a_copy_respaced_or_reindented_is_still_a_copy(self):
        self.write("lib/c.py", "if True:\n" + "".join("    " + line.replace(" = ", "  =  ") + "\n"
                                                  for line in block("alpha").splitlines()))
        self.assertIn("lib/a.py == lib/c.py: 0 -> 6 (+6)", self.check(ROSE))

    def test_seven_lines_are_not_a_window(self):
        self.write("lib/c.py", block("alpha", 7))
        self.check(HOLDS)

    def test_blank_comment_and_bracket_lines_make_no_copy(self):
        filler_js = "".join(f"// note {i}\n\n}}\n" for i in range(12))
        self.write("lib/x.js", filler_js)
        self.write("lib/y.js", filler_js)
        self.check(HOLDS)

    def test_a_copy_in_a_test_file_is_not_counted(self):
        self.write("lib/tests/test_alpha.py", block("alpha"))
        self.check(HOLDS)


class ExplainTests(Fixture):
    def test_every_check_is_explained_on_one_line(self):
        code, out = self.run_script("--explain")
        self.assertEqual(code, 0, out)
        lines = out.strip().splitlines()
        self.assertEqual(len(lines), 1 + len(ratchet.CHECKS))
        for check, line in zip(ratchet.CHECKS, lines[1:]):
            self.assertTrue(line.startswith(f"{check.key} ("), line)
            self.assertIn(f"Why: {check.why}.", line)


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


class BrowserUnwaitedReadsTests(Fixture):
    """Reads of the page a browser spec takes once: each shape failed a full
    gate (floors-sidebar's `.find(...)[1]` in a poll, messages-section's list
    read once)."""

    files = {
        "tests/browser/floors.spec.js": (
            'const alphaOf = async () => (await floors(page)).find(([n]) => n === "a")[1];\n'
            "const settled = async () => (await floors(page)).find(([n]) => n === \"a\")?.[1];\n"
            "// a comment: .find(x)[1] and expect(await rows.allTextContents()).toEqual([])\n"
            'const label = ".find(x)[1]";\n'
        ),
        "tests/browser/lists.spec.js": (
            "expect(await page.locator(\"#list li\").allTextContents()).toEqual([\"a\", \"b\"]);\n"
            "expect(await page.locator(\"#list li\").allTextContents()).not.toContain(\"c\");\n"
            "await expect.poll(() => page.locator(\"#list li\").allTextContents()).toEqual([\"a\"]);\n"
            "const names = await page.locator(\"#list li\").evaluateAll(rows => rows.map(r => r.id));\n"
            "expect(names.filter(n => n)).toEqual([\"a\"]);\n"
            "const id = (await response.json()).find(p => p.name === \"a\").id;\n"
            "await expect.poll(() => page.evaluate(() => state.msgs.at(-1).text)).toBe(\"hi\");\n"
        ),
        "web/assets/app.js": "const x = list.find(y => y)[0];\n",
    }

    def test_each_shape_is_counted_per_spec_and_comments_strings_and_waits_are_not(self):
        self.assertEqual(self.baseline()["browser_unwaited_reads"],
                         {"tests/browser/floors.spec.js": 1, "tests/browser/lists.spec.js": 3})
        self.check(HOLDS)

    def test_the_plain_variants_count_and_a_retried_callback_does_not(self):
        read = 'await page.locator("li").allTextContents()'
        once = (f"expect(({read}).map(s => s.trim())).toEqual([]);\n", f"expect({read}).not.toEqual([]);\n",
                f"const names = ({read}).map(s => s.trim());\nexpect(names).toEqual([]);\n",
                "await expect\n  .poll(async () => (await all(page)).at(0).name).toBe(1);\n")
        for text in once:
            self.assertEqual(ratchet.unwaited_reads(text), 1, text)
        waits = (f"await expect(async () => {{ expect({read}).toEqual([]); }}).toPass();\n",
                 "await expect(async () => { expect(rows.find(r => r)[1]).toBe(1); }).toPass();\n",
                 f"test(a, async () => {{\n  const names = {read};\n  expect(names).toContain(1);\n}});\n"
                 "test(b, async () => {\n  const names = [1];\n  expect(names).toEqual([1]);\n});\n")
        for text in waits:
            self.assertEqual(ratchet.unwaited_reads(text), 0, text)

    def test_a_list_read_once_more_fails_and_names_the_spec(self):
        self.write("tests/browser/new.spec.js",
                   "const tabs = await page.locator(\".tabs [role=tab]\").allTextContents();\n"
                   "expect(tabs).toEqual([\"Chat\", \"Files\"]);\n")
        out = self.check(ROSE)
        self.assertIn("browser_unwaited_reads rose", out)
        self.assertIn("tests/browser/new.spec.js: 0 -> 1 (+1)", out)

    def test_a_find_that_throws_inside_a_poll_counts_and_waiting_for_it_is_an_improvement(self):
        self.write("tests/browser/floors.spec.js",
                   "await expect.poll(async () => (await floors(page)).find(([n]) => n === \"a\").rooms).toEqual([]);\n")
        self.check(HOLDS)
        self.write("tests/browser/floors.spec.js",
                   "await expect.poll(async () => (await floors(page)).find(([n]) => n === \"a\")?.rooms).toEqual([]);\n")
        self.assertIn("Lower than the baseline: browser_unwaited_reads", self.check(RE_RECORD))


class ShadowedNameTests(Fixture):
    """keys.js and locamenu.js both had a placeRowMenu: the later one won, and a menu never opened upward."""

    files = {"web/assets/keys.js": "function placeRowMenu(trigger) {}\nconst KEY = 1;\n",
             "web/assets/menu.js": "function fillMenu() { function placeRowMenu() {} }\n// function placeRowMenu() {}\n"}

    def test_one_home_holds_and_a_second_names_both_files(self):
        self.check(HOLDS)
        self.write("web/assets/menu.js", "async function placeRowMenu(menu) {}\n")
        self.assertIn("placeRowMenu (keys.js, menu.js): 0 -> 1 (+1)", self.check(ROSE))


class SkillManualTests(Fixture):
    """SKILL.md, read whole every session, may not grow, and no extension
    gets a section in it: each one's card says how to use it."""

    files = {
        "skill/agent-room/SKILL.md": "# loca\n\n## Every session\n\nRules.\n\n## Good to know\n",
        "crates/protocol/src/extensions.rs": (
            'pub const EXTENSIONS: &[ExtensionSpec] = &[\n'
            '    ExtensionSpec { id: "board", name: "Loca Board" },\n'
            '    ExtensionSpec { id: "live", name: "Live" },\n];\n'),
    }

    def test_the_skill_may_not_grow(self):
        self.assertEqual(self.baseline()["skill_md_lines"], {"skill/agent-room/SKILL.md": 7})
        self.write("skill/agent-room/SKILL.md", "# loca\n\n## Every session\n\nRules.\nMore.\n\n## Good to know\n")
        self.assertIn("skill/agent-room/SKILL.md: 7 -> 8 (+1)", self.check(ROSE))

    def test_an_extension_section_fails_and_a_word_inside_another_does_not(self):
        self.assertEqual(self.baseline()["skill_md_extension_sections"], {})
        self.write("skill/agent-room/SKILL.md", "## Start here: delivery\n### The Loca Board\n")
        out = self.check(ROSE)
        self.assertIn("The Loca Board: 0 -> 1", out)
        self.assertNotIn("delivery: 0", out)
        self.write("skill/agent-room/SKILL.md", "## Live mode\n")
        self.assertIn("Live mode: 0 -> 1", self.check(ROSE))


if __name__ == "__main__":
    unittest.main()
