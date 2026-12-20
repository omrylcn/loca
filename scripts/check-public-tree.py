#!/usr/bin/env python3
"""Run the public tree's own document checks on the export of HEAD, before a release can turn the public CI red.

  scripts/check-public-tree.py [--repo DIR]

The documentation links, the brief and feature pages and the code map are
checked by `make quick` on the tree they run in. In the private repository
that tree still holds the private files, so a public line that links a
private file passes there and fails only in the public CI, after the
release is deployed. This script exports HEAD with
scripts/export-public-tree.py (beside it) into a scratch folder, commits it
there as its own repository, and runs the exported copies of those checks on
it. Where DIR also holds the release's leak check
(scripts/maintainers/export-leak-check.py), its text rules and its private
text guard run on the same export (--text-only, --private-repo DIR), so a
hit, true or false, shows at push time and not after a deploy. It changes
nothing in DIR. Where DIR has no private list (the public tree itself)
there is nothing to export and it says so.
"""
import argparse
import os
from pathlib import Path
import subprocess
import sys
import tempfile

HERE = Path(__file__).resolve().parent
CHECKS = (
    ("documentation links", ["scripts/check-doc-links.py"]),
    ("brief and feature pages", ["scripts/check-feature-map.py"]),
    ("code map", ["scripts/gen-code-map.py", "--check"]),
)
QUIET_GIT = {"GIT_AUTHOR_NAME": "export", "GIT_AUTHOR_EMAIL": "export@example.invalid",
             "GIT_COMMITTER_NAME": "export", "GIT_COMMITTER_EMAIL": "export@example.invalid",
             "GIT_CONFIG_GLOBAL": os.devnull, "GIT_CONFIG_NOSYSTEM": "1"}


def run(*args, cwd=None):
    return subprocess.run(args, cwd=cwd, capture_output=True, text=True, check=False,
                          env=dict(os.environ, **QUIET_GIT))


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    parser.add_argument("--repo", type=Path, default=HERE.parent)
    parser.add_argument("--only", help="comma-separated words; run only the checks whose name holds one (a test)")
    args = parser.parse_args(argv)
    if run("git", "-C", str(args.repo), "cat-file", "-e", "HEAD:packaging/private-source-paths.txt").returncode:
        print("check-public-tree: no private list at HEAD (the public tree): nothing to export")
        return 0
    with tempfile.TemporaryDirectory() as scratch:
        out = Path(scratch) / "export"
        exported = run(sys.executable, str(HERE / "export-public-tree.py"), "--repo", str(args.repo),
                       "--output", str(out))
        if exported.returncode:
            print("FAIL  the export of HEAD\n" + exported.stdout + exported.stderr)
            return 1
        tree = out / "tree"
        for step in (("git", "init", "-q", "-b", "master"), ("git", "add", "-A", "-f", "."),
                     ("git", "commit", "-q", "-m", "export of HEAD")):
            done = run(*step, cwd=tree)
            if done.returncode:
                print(f"FAIL  {' '.join(step)} in the exported tree\n{done.stderr}")
                return 1
        failed = 0
        checks = list(CHECKS)
        leak_check = args.repo / "scripts" / "maintainers" / "export-leak-check.py"
        if leak_check.is_file():
            checks.append(("leak check text rules", [str(leak_check.resolve()), "--text-only", str(tree),
                                                     "--private-repo", str(args.repo.resolve())]))
        if args.only:
            checks = [check for check in checks if any(word in check[0] for word in args.only.split(","))]
        # The checks read the export and write nothing to it (-B: no __pycache__ either), so they run at once.
        env = dict(os.environ, **QUIET_GIT)
        started = [(name, subprocess.Popen([sys.executable, "-I", "-B", *command], cwd=tree, env=env, text=True,
                                           stdout=subprocess.PIPE, stderr=subprocess.PIPE))
                   for name, command in checks]
        for name, process in started:
            stdout, stderr = process.communicate()
            result = subprocess.CompletedProcess(process.args, process.returncode, stdout, stderr)
            if result.returncode:
                failed = 1
                lines = (result.stdout + result.stderr).rstrip().splitlines()
                shown = [line for line in lines if line.startswith(("BLOCKING", "FAIL", "export"))] or lines[-25:]
                print(f"FAIL  {name}, on the export of HEAD\n" + "\n".join(shown))
            else:
                print(f"ok    {name}, on the export of HEAD")
        return failed


if __name__ == "__main__":
    sys.exit(main())
