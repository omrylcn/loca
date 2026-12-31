#!/usr/bin/env python3
"""Fail when CHANGELOG.md lost a released version's heading or text that the base branch has.

A release's entries are history: a change adds under `## [Unreleased]` and
touches nothing below. The newest version alone may gain lines (one that runs
on the maintainers' server and is not published yet takes in what goes out
with it); it loses none, and the older ones stay as they are. Twice a merge or an edit took a released heading or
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


def from_version(text: str, heading: str) -> tuple[list[str], str]:
    """The lines of the version under `heading`, and everything older, without the link lines."""
    links = LINKS.search(text)
    text = text[text.index(heading) : links.start() if links else len(text)]
    older = RELEASED.search(text, len(heading))
    at = older.start() if older else len(text)
    return text[:at].splitlines(), text[at:]


def problems(base: str, head: str) -> list[str]:
    """What `head` lost of `base`: a released heading, a line of the newest version, or anything older."""
    headings = RELEASED.findall(base)
    found = [f"CHANGELOG.md: the heading '{h}' is gone" for h in headings if h not in head]
    if found or not headings:
        return found
    (newest, older), (newest_now, older_now) = from_version(base, headings[0]), from_version(head, headings[0])
    # Each line still there, in order: a line taken out or rewritten ends the search.
    rest = iter(newest_now)
    if older != older_now or not all(line in rest for line in newest):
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
