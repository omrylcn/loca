"""scripts/export-public-tree.py on a fixture repository."""
import hashlib
import importlib.util
import json
import os
from pathlib import Path
import stat
import subprocess
import sys
import tempfile
import unittest

REPO = Path(__file__).resolve().parents[3]
SCRIPT = REPO / "scripts" / "export-public-tree.py"

spec = importlib.util.spec_from_file_location("export_public_tree", SCRIPT)
export_tree = importlib.util.module_from_spec(spec)
spec.loader.exec_module(export_tree)

GIT_ENV = {
    "GIT_AUTHOR_NAME": "Fixture Author", "GIT_AUTHOR_EMAIL": "fixture@example.invalid",
    "GIT_COMMITTER_NAME": "Fixture Author", "GIT_COMMITTER_EMAIL": "fixture@example.invalid",
    "GIT_CONFIG_GLOBAL": os.devnull, "GIT_CONFIG_NOSYSTEM": "1",
}


class ExportPublicTreeTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.repo = self.root / "private"
        self.repo.mkdir()
        self.git("init", "-q", "-b", "main")
        self.write("README.md", "public readme\n")
        self.write("scripts/tool.sh", "#!/bin/sh\necho tool\n", executable=True)
        self.write("docs/guide.md", "public guide\n")
        self.write("docs/review-2026-01-02.md", "a dated internal review\n")
        self.write("packaging/public-source-paths.txt", "README.md\nscripts\ndocs/*.md\npackaging/public-source-paths.txt\n")
        self.write("packaging/private-source-paths.txt", "docs/*-20??-??-??.md\npackaging/private-source-paths.txt\n")
        self.commit("fixture")

    def git(self, *args):
        env = dict(os.environ, **GIT_ENV)
        return subprocess.run(["git", "-C", str(self.repo), *args], env=env, check=True,
                              capture_output=True, text=True).stdout

    def write(self, path, text, executable=False):
        target = self.repo / path
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_text(text)
        if executable:
            target.chmod(0o755)

    def commit(self, message):
        self.git("add", "-A")
        self.git("commit", "-q", "-m", message)
        return self.git("rev-parse", "HEAD").strip()

    def run_export(self, *args):
        return subprocess.run([sys.executable, str(SCRIPT), "--repo", str(self.repo), *args],
                              capture_output=True, text=True, timeout=60, check=False)

    def test_unclassified_file_fails_and_is_named_without_writing(self):
        self.write("NOTES.md", "is this public?\n")
        self.commit("add an unclassified file")
        output = self.root / "out"

        result = self.run_export("--output", str(output))

        self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
        self.assertIn("1 tracked path(s) are in neither", result.stderr)
        self.assertIn("  NOTES.md", result.stderr)
        self.assertFalse(output.exists())
        check = self.run_export("--check")
        self.assertEqual(check.returncode, 1)
        self.assertIn("NOTES.md", check.stderr)

    def test_export_copies_only_allowed_committed_files_with_a_hash_manifest(self):
        commit = self.git("rev-parse", "HEAD").strip()
        # An uncommitted change is not what was approved: the commit is exported.
        self.write("README.md", "uncommitted edit\n")
        output = self.root / "out"

        result = self.run_export("--commit", commit, "--output", str(output))

        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        tree = output / "tree"
        exported = sorted(str(p.relative_to(tree)) for p in tree.rglob("*") if p.is_file())
        self.assertEqual(exported, ["README.md", "docs/guide.md", "packaging/public-source-paths.txt",
                                    "scripts/tool.sh"])
        self.assertEqual((tree / "README.md").read_text(), "public readme\n")
        self.assertTrue(stat.S_IMODE((tree / "scripts/tool.sh").stat().st_mode) & 0o100)
        self.assertFalse(stat.S_IMODE((tree / "README.md").stat().st_mode) & 0o111)
        manifest = json.loads((output / "export-manifest.json").read_text())
        self.assertEqual(manifest["source_commit"], commit)
        self.assertEqual(sorted(manifest["private"]), ["docs/review-2026-01-02.md",
                                                       "packaging/private-source-paths.txt"])
        for entry in manifest["files"]:
            content = (tree / entry["path"]).read_bytes()
            self.assertEqual(entry["sha256"], hashlib.sha256(content).hexdigest())
            self.assertEqual(entry["size"], len(content))
            blob = self.git("rev-parse", f"{commit}:{entry['path']}").strip()
            self.assertEqual(entry["git_blob"], blob)
        self.assertIn("left out 2 private path(s)", result.stdout)

    def test_head_moving_during_the_export_never_mixes_two_commits(self):
        # `--commit HEAD` (the default) names a moving thing. Between two of
        # the export's reads someone commits: `docs/guide.md` gains private
        # text and is moved to the private list. Lists of the first commit
        # with files of the second would publish that text.
        first = self.git("rev-parse", "HEAD").strip()
        real_git = export_tree.git
        moved = []

        def git_then_move_head(repo, *args, data=None):
            answer = real_git(repo, *args, data=data)
            if not moved and args[:1] == ("show",):
                moved.append(True)
                self.write("docs/guide.md", "public guide\nnow with a private paragraph\n")
                self.write("packaging/public-source-paths.txt",
                           "README.md\nscripts\npackaging/public-source-paths.txt\n")
                self.write("packaging/private-source-paths.txt",
                           "docs/*.md\npackaging/private-source-paths.txt\n")
                self.commit("the guide becomes private")
            return answer

        export_tree.git = git_then_move_head
        self.addCleanup(setattr, export_tree, "git", real_git)
        out = self.root / "out"
        code = export_tree.main(["--repo", str(self.repo), "--output", str(out)])

        self.assertTrue(moved, "the fixture did move HEAD during the export")
        self.assertEqual(code, 0)
        manifest = json.loads((out / "export-manifest.json").read_text())
        self.assertEqual(manifest["source_commit"], first)
        # Everything is the first commit's: its lists and its content.
        self.assertEqual((out / "tree" / "docs" / "guide.md").read_text(), "public guide\n")
        self.assertNotIn("private paragraph", "".join(
            path.read_text() for path in (out / "tree").rglob("*") if path.is_file()))

    def test_a_marker_or_a_broken_encoding_refuses_the_export_and_names_the_line(self):
        # Built from parts: written out, the marker would itself be refused in this public file.
        marker = "<" + "!-- " + "pri" + "vate --" + ">"
        cases = {
            "a leftover marker": ("docs/guide.md", f"a\n{marker}\nsecret plan\n".encode(),
                                  "docs/guide.md:2: a leftover private marker"),
            "a NUL byte": ("docs/guide.md", b"a\nb\0c\n", "docs/guide.md:2: a NUL byte"),
            "invalid UTF-8": ("scripts/tool.sh", b"#!/bin/sh\necho caf\xe9\n",
                              "scripts/tool.sh:2: a text file that is not valid UTF-8"),
            "UTF-16": ("README.md", "\ufeffpublic readme\n".encode("utf-16-le"), "README.md:1: a NUL byte"),
        }
        for words, (path, data, where) in cases.items():
            with self.subTest(words):
                (self.repo / path).write_bytes(data)
                self.commit(words)
                output = self.root / ("out-" + words.replace(" ", "-"))
                for args in (["--check"], ["--output", str(output)]):
                    result = self.run_export(*args)
                    self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
                    self.assertIn(where, result.stderr)
                self.assertFalse(output.exists())
                self.write("README.md", "public readme\n")
                self.write("docs/guide.md", "public guide\n")
                self.write("scripts/tool.sh", "#!/bin/sh\necho tool\n", executable=True)
                self.commit("repaired")

    def test_a_private_sibling_name_is_refused_and_product_names_pass(self):
        word = "pri" + "vate"
        for name in (f"docs/x.{word}.md", f"docs/x.{word.title()}.md", f"docs/x.{word.upper()}.md",
                     "docs/x.pr\u0456vate.md", f"docs/notes.{word}", "scripts/maintainers/check.py"):
            with self.subTest(name=name):
                self.write(name, "maintainers' notes\n")
                self.commit(name)
                result = self.run_export("--check")
                self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
                self.assertIn(name, result.stderr)
                (self.repo / name).unlink()
                self.commit("removed")
        for name in ("docs/x-privacy.md", f"docs/{word}-rooms.md", f"scripts/{word}_room.css",
                     f"scripts/hub/{word}.rs", "docs/primate.md", f"scripts/{word}/notes.md", f"docs/x-{word}.md"):
            self.write(name, "product text\n")
        self.commit("product names that contain the word")
        result = self.run_export("--check")
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)

    def test_a_binary_is_its_listed_type_with_its_magic_and_no_text_metadata(self):
        table = (REPO / "packaging" / "export-file-types.txt").read_text()
        self.write("packaging/export-file-types.txt", table + "text-exception docs/latin1.txt a fixture in Latin-1\n")
        self.write("packaging/public-source-paths.txt",
                   "README.md\nAGENTS.md\nscripts\ndocs\npackaging/public-source-paths.txt\n"
                   "packaging/export-file-types.txt\n")
        def chunk(kind, body=b""):
            return len(body).to_bytes(4, "big") + kind + body + bytes(4)
        png = b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", bytes(13)) + chunk(b"IDAT", b"tEXt in the pixels") + chunk(b"IEND")
        (self.repo / "docs").mkdir(exist_ok=True)
        (self.repo / "docs" / "shot.png").write_bytes(png)
        (self.repo / "docs" / "latin1.txt").write_bytes("caf\xe9\n".encode("latin-1"))
        self.commit("a real image and a listed Latin-1 fixture")
        self.assertEqual(self.run_export("--check").returncode, 0, self.run_export("--check").stderr)
        cases = {
            "text named .png": ("docs/notes.png", b"the release host is maintainer-only\n",
                                "docs/notes.png:1: a .png file whose bytes are not that type"),
            "an image with text metadata": ("docs/meta.png", png.replace(chunk(b"IEND"), chunk(b"tEXt", b"Author\0x")
                                                                         + chunk(b"IEND")),
                                            "docs/meta.png:1: an image carrying text metadata (tEXt)"),
            "an unregistered chunk": ("docs/prvt.png", png.replace(chunk(b"IEND"), chunk(b"prVt", b"notes")
                                                                    + chunk(b"IEND")),
                                      "docs/prvt.png:1: an image with an unregistered chunk"),
            "text after the end": ("docs/tail.png", png + b"the release host is maintainer-only",
                                   "docs/tail.png:1: an image with data after its end"),
            "a binary type not in the table": ("docs/ring.wav", b"RIFF\0\0\0\0WAVE",
                                               "docs/ring.wav:1: a NUL byte: a binary type not in"),
            "Latin-1 not listed": ("docs/other.txt", "caf\xe9\n".encode("latin-1"),
                                   "docs/other.txt:1: a text file that is not valid UTF-8"),
        }
        for words, (path, data, where) in cases.items():
            with self.subTest(words):
                (self.repo / path).write_bytes(data)
                self.commit(words)
                result = self.run_export("--check")
                self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
                self.assertIn(where, result.stderr)
                (self.repo / path).unlink()
                self.commit("removed")

    def test_every_binary_type_in_the_table_has_its_magic_and_a_reason(self):
        types = export_tree.export_refusals.load_types((REPO / "packaging" / "export-file-types.txt").read_text())
        self.assertTrue(types["binary"])
        for line in (REPO / "packaging" / "export-file-types.txt").read_text().splitlines():
            if line.strip() and not line.startswith("#"):
                ext_or_kind, magic_or_path, reason = line.split(None, 2)
                self.assertTrue(reason.strip(), line)
                if ext_or_kind != "text-exception":
                    self.assertTrue(ext_or_kind.startswith(".") and bytes.fromhex(magic_or_path), line)

    def test_a_private_files_content_under_a_public_name_is_refused(self):
        data = (self.repo / "docs" / "review-2026-01-02.md").read_bytes()
        (self.repo / "docs" / "screens").mkdir(parents=True, exist_ok=True)
        (self.repo / "docs" / "copy.md").write_bytes(data)
        self.commit("a private review copied under a public name")
        result = self.run_export("--check")
        self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
        self.assertIn("same content as a private one: docs/copy.md", result.stderr)

    def test_the_tree_check_sees_what_the_export_would_refuse_and_a_stray_script_test(self):
        check = REPO / "scripts" / "export_refusals.py"
        self.write("scripts/export_refusals.py", check.read_text())
        self.write("scripts/export-public-tree.py", SCRIPT.read_text())
        self.commit("the checks, in the fixture")
        run = lambda: subprocess.run([sys.executable, str(self.repo / "scripts" / "export_refusals.py"), "--check"],
                                     capture_output=True, text=True, check=False)
        self.assertEqual(run().returncode, 0, run().stdout)
        (self.repo / "docs" / "guide.md").write_bytes(b"a\0b\n")
        self.write("scripts/test_new.py", "import unittest\n")
        self.commit("a NUL and a stray test")
        result = run()
        self.assertEqual(result.returncode, 1, result.stdout)
        self.assertIn("docs/guide.md:1: a NUL byte", result.stdout)
        self.assertIn("scripts/test_new.py: a script test in scripts/ is run by nothing", result.stdout)
        # The maintainers' private files are theirs: the private list leaves them out.
        self.assertNotIn("review-2026-01-02", result.stdout)

    def test_output_that_is_not_empty_is_refused(self):
        output = self.root / "out"
        output.mkdir()
        (output / "left-over").write_text("x")
        result = self.run_export("--output", str(output))
        self.assertEqual(result.returncode, 1)
        self.assertIn("must not exist or be an empty directory", result.stderr)
        self.assertEqual([p.name for p in output.iterdir()], ["left-over"])

    def test_deny_wins_over_allow_and_globs_stay_within_a_segment(self):
        allow = export_tree.parse_list("docs/*.md\nsrc\nweb/**/*.js\n", "allow")
        deny = export_tree.parse_list("docs/*-20??-??-??.md\n", "deny")
        files = [(path, "100644", "blob", "0" * 40) for path in (
            "docs/guide.md", "docs/review-2026-01-02.md", "docs/sub/deep.md",
            "src/main.rs", "srcx/other.rs", "web/a.js", "web/x/y/b.js")]
        public, private, unclassified, unused = export_tree.classify(files, allow, deny)
        self.assertEqual([r[0] for r in public], ["docs/guide.md", "src/main.rs", "web/a.js", "web/x/y/b.js"])
        self.assertEqual(private, ["docs/review-2026-01-02.md"])
        self.assertEqual(unclassified, ["docs/sub/deep.md", "srcx/other.rs"])
        self.assertEqual(unused, [])
        with self.assertRaises(export_tree.ExportError):
            export_tree.parse_list("../outside\n", "allow")


if __name__ == "__main__":
    unittest.main()
