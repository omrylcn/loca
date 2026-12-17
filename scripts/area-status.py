#!/usr/bin/env python3
"""Show, per feature page, what its area's code went through since the page was last checked against it.

A page says `Verified: X.Y.Z` on a line of its own: the version an agent
compared it with the code for. What changed is counted from the commit that
wrote that line, not from the version's own commit, which is often older than
the code it shipped. A page with no such line, or whose own files changed
since, is old: useful, but read the code first. Before a release `--check`
exits 1 while a verified page's area has changed; a page never verified is
listed and does not fail it.
"""

from __future__ import annotations

import argparse
import importlib.util
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]


def load_feature_map():
    path = Path(__file__).resolve().with_name("check-feature-map.py")
    spec = importlib.util.spec_from_file_location("check_feature_map", path)
    loaded = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(loaded)
    return loaded


FEATURE_MAP = load_feature_map()
FEATURES, STAMP = FEATURE_MAP.FEATURES, FEATURE_MAP.STAMP


def git(root: Path, *args: str) -> str:
    done = subprocess.run(["git", "-C", str(root), *args], capture_output=True, text=True)
    if done.returncode:
        raise SystemExit(f"area-status: git {args[0]} failed: {done.stderr.strip()}")
    return done.stdout


def page_status(root: Path, page: str, text: str, own: dict[str, list[str]], head: str) -> dict[str, object]:
    stamp = STAMP.search(text)
    since = ["-G^Verified: "] if stamp else []
    base = git(root, "log", "-1", "--format=%H", *since, head, "--", page).strip()
    files = own[page]
    # A file another page names is that page's, though a glob here covers it.
    files = files + [f":(exclude){entry}" for other in own.values() for entry in other
                     if entry not in files and any(FEATURE_MAP.lists(mine, entry) for mine in files)]
    log = git(root, "log", "--format=%h %s", f"{base}..{head}", "--", *files) if files and base else ""
    commits = [line for line in log.split("\n") if line]
    state = "unverified" if not stamp else "changed" if commits else "current"
    return {"verified": stamp.group(1) if stamp else "", "state": state, "commits": commits}


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    parser.add_argument("area", nargs="*", help="page names without .md; all when none is given")
    parser.add_argument("--head", default="HEAD")
    parser.add_argument("--check", action="store_true", help="exit 1 while a verified page's area has changed")
    parser.add_argument("--root", type=Path, default=ROOT)
    args = parser.parse_args()
    if git(args.root, "rev-parse", "--is-shallow-repository").strip() == "true":
        raise SystemExit("area-status: this clone is shallow, its history does not say; run: git fetch --unshallow")
    tracked = set(git(args.root, "ls-tree", "-r", "--name-only", args.head).split("\n"))
    top = {name.split("/", 1)[0] for name in tracked if name}
    pages = sorted(p for p in tracked if p.startswith(FEATURES + "/") and p.endswith(".md")
                   and not p.endswith("/README.md"))
    known = {Path(p).stem for p in pages}
    if unknown := [a for a in args.area if a not in known]:
        raise SystemExit(f"area-status: no page for {', '.join(unknown)}; pages: {', '.join(sorted(known))}")
    texts = {page: git(args.root, "show", f"{args.head}:{page}") for page in pages}
    own = {page: FEATURE_MAP.where_it_lives(FEATURE_MAP.sections(text).get("Where it lives", ""), top)[0]
           for page, text in texts.items()}
    behind = 0
    for page in pages:
        if args.area and Path(page).stem not in args.area:
            continue
        status = page_status(args.root, page, texts[page], own, args.head)
        commits = status["commits"]
        say = {
            "current": f"current: verified {status['verified']}, its files are unchanged since",
            "changed": f"OLD, read the code first: verified {status['verified']}, {len(commits)} commits since",
            "unverified": f"OLD, read the code first: never verified, {len(commits)} commits since its last edit",
        }[str(status["state"])]
        print(f"{Path(page).stem}: {say}")
        for line in commits[: 20 if args.area else 3]:
            print(f"    {line}")
        behind += status["state"] == "changed"
    if args.check and behind:
        print(f"area-status: compare {behind} page(s) with the code, then set their Verified line", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
