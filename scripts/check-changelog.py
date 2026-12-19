#!/usr/bin/env python3
"""Fail when CHANGELOG.md lost a released version's heading or text that the base branch has.

A release's entries are history: a change adds under `## [Unreleased]` and
touches nothing below. Twice a merge or an edit took a released heading or
thousands of lines away and nothing noticed until a person read the file.
Compares the working tree's file with `--against` (default origin/master);
a base that cannot be read (a fresh public clone) is skipped with a line.
"""
from __future__ import annotations

import argparse
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
RELEASED = re.compile(r"^## \[\d+\.\d+\.\d+\].*$", re.M)
# The link lines at the file's end change with every release.
LINKS = re.compile(r"^\[Unreleased\]: ", re.M)


def problems(base: str, head: str) -> list[str]:
    """What `head` lost of `base`: a released heading, or anything from the first one on."""
    found = [f"CHANGELOG.md: the heading '{h}' is gone" for h in RELEASED.findall(base) if h not in head]
    first, links = RELEASED.search(base), LINKS.search(base)
    if not found and first and base[first.start() : links.start() if links else len(base)] not in head:
        found.append("CHANGELOG.md: text of a released version changed; add under '## [Unreleased]' only")
    return found


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    parser.add_argument("--against", default="origin/master")
    parser.add_argument("--root", type=Path, default=ROOT)
    args = parser.parse_args()
    shown = subprocess.run(["git", "-C", str(args.root), "show", f"{args.against}:CHANGELOG.md"],
                           capture_output=True, text=True)
    if shown.returncode:
        print(f"check-changelog: {args.against} has no CHANGELOG.md to compare with; skipped")
        return 0
    found = problems(shown.stdout, (args.root / "CHANGELOG.md").read_text(encoding="utf-8"))
    for line in found:
        print(line)
    return 1 if found else 0


if __name__ == "__main__":
    sys.exit(main())
