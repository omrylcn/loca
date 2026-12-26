#!/usr/bin/env python3
"""The tests by area: which area of docs/dev/test-areas.json a test or a code file belongs to, and a check that every test has exactly one.

  scripts/test-areas.py              # check: exit 0 when clean, 1 naming each problem
  scripts/test-areas.py --list       # every test file under its area
  scripts/test-areas.py --of PATH... # the area of each path

An area is a part of the product a person recognises (Calls, Meeting, Notes
...). The feature pages (docs/dev/features/) already say which code and which
tests a feature has, so an area names its pages and takes both from them; its
own `files` are lines for what no page names, and for a test a page names
that belongs elsewhere. A line is a file, a directory (ends in `/`) or a glob
whose `*` also crosses `/`.

Several lines may cover one file: a line that names the file itself wins,
then the line with the most letters outside its wildcards; between equals, an
area's own line wins over a page's. Two areas left after that are a problem,
and so is none. `everywhere` lists the files every page or every message goes
through: how far a change to one reaches is not told by its area, so the one
who picks the tests must say it. `also` lists tests that cover further areas
than their own. `sensitive` names the areas and the files that decide who may
enter or what someone may do: a change to their code runs every test before it
is live, whichever area a file has.

A test file is a browser spec, a Rust file under crates/ that holds a test,
skill/*/tests/test_*.py or scripts/*/test_*.py. Stdlib only.
"""
from __future__ import annotations

import argparse
import fnmatch
import importlib.util
import json
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
MAP = "docs/dev/test-areas.json"
RUST_TEST = re.compile(r"^\s*#\[(?:\w+::)*test\b", re.M)

spec = importlib.util.spec_from_file_location("check_feature_map", Path(__file__).with_name("check-feature-map.py"))
FEATURE_MAP = importlib.util.module_from_spec(spec)
spec.loader.exec_module(FEATURE_MAP)


def matches(entry: str, path: str) -> bool:
    return FEATURE_MAP.lists(entry, path)


def rank(entry: str, path: str, own: bool) -> tuple[bool, int, bool]:
    """How closely a line that covers `path` names it; the highest decides."""
    return entry == path, len(re.sub(r"[*?]", "", entry)), own


class Areas:
    """The map and the feature pages of one tree."""

    def __init__(self, data: dict, pages: dict[str, str], top: set[str]):
        self.everywhere = data["everywhere"]
        self.also = data.get("also", {})
        self.sensitive = data.get("sensitive", [])
        self.own = {name: area["files"] for name, area in data["areas"].items()}
        self.pages = {name: area["pages"] for name, area in data["areas"].items()}
        self.names = list(self.own)
        self.page_entries = {}
        for page, text in pages.items():
            parts = FEATURE_MAP.sections(text)
            lives = FEATURE_MAP.where_it_lives(parts.get("Where it lives", ""), top)[0]
            self.page_entries[page] = lives + FEATURE_MAP.tests_in(parts.get("How to drive it in a test", ""), top)

    def lines(self) -> list[tuple[str, str, bool]]:
        """(entry, area, whether it is the area's own line)"""
        return ([(entry, name, True) for name, entries in self.own.items() for entry in entries]
                + [(entry, name, False) for name, pages in self.pages.items() for page in pages
                   for entry in self.page_entries.get(page, [])])

    def of(self, path: str) -> list[str]:
        """The areas of a path: one, or none, or several where the map does not decide."""
        hits = [(rank(entry, path, own), name) for entry, name, own in self.lines() if matches(entry, path)]
        best = max((r for r, _name in hits), default=None)
        return sorted({name for r, name in hits if r == best})


    def is_sensitive(self, path: str) -> bool:
        return any(matches(entry, path) for entry in self.sensitive) or bool({*self.sensitive} & {*self.of(path)})


def read_areas(root: Path) -> Areas:
    data = json.loads((root / MAP).read_text(encoding="utf-8"))
    pages = {p.stem: p.read_text(encoding="utf-8") for p in sorted((root / FEATURE_MAP.FEATURES).glob("*.md"))
             if p.name != "README.md"}
    return Areas(data, pages, {p.name for p in root.iterdir() if p.name != ".git"})


def may_hold_tests(path: str) -> bool:
    return path.startswith("crates/") and path.endswith(".rs")


def is_test_file(path: str, text: str) -> bool:
    """`text` is read only for a Rust file: a test may sit beside the code it tests."""
    if may_hold_tests(path):
        return RUST_TEST.search(text) is not None
    return bool(re.fullmatch(r"tests/browser/[^/]+\.spec\.js|(skill/[^/]+/tests|scripts/\w+)/test_\w+\.py", path))


def tree_files(root: Path) -> list[str]:
    """The files git knows or would add; every file where the tree is no repository."""
    done = subprocess.run(["git", "-C", str(root), "ls-files", "-z", "--cached", "--others", "--exclude-standard"],
                          capture_output=True, text=True, check=False)
    listed = done.stdout.split("\0")[:-1] if done.returncode == 0 else [
        p.relative_to(root).as_posix() for p in root.rglob("*")]
    return sorted({p for p in listed if (root / p).is_file()})


def test_files(root: Path, files: list[str]) -> list[str]:
    return [p for p in files if is_test_file(
        p, (root / p).read_text(encoding="utf-8", errors="replace") if may_hold_tests(p) else "")]


def check(root: Path) -> list[str]:
    areas, files = read_areas(root), tree_files(root)
    problems = []
    for page in areas.page_entries:
        named = [name for name, pages in areas.pages.items() if page in pages]
        if len(named) != 1:
            problems.append(f"docs/dev/features/{page}.md: in {' and '.join(named) or 'no area'}; "
                            "add it to the `pages` of exactly one")
    for name, pages in areas.pages.items():
        problems += [f"{name}: names the page {p}, which does not exist" for p in pages if p not in areas.page_entries]
    for name, entries in [("everywhere", areas.everywhere), ("also", list(areas.also)),
                          ("sensitive", [e for e in areas.sensitive if e not in areas.names]), *areas.own.items()]:
        problems += [f"{name}: {entry} names no file; correct it or drop it" for entry in entries
                     if not any(matches(entry, path) for path in files)]
    problems += [f"also: {path}: {name} is no area" for path, names in areas.also.items() for name in names
                 if name not in areas.names]
    for name, entries in areas.own.items():
        paged = {e for page in areas.pages[name] for e in areas.page_entries.get(page, [])}
        problems += [f"{name}: {entry} is already named by a page of this area; drop the line"
                     for entry in entries if entry in paged]
    for path in test_files(root, files):
        found = areas.of(path)
        if len(found) != 1:
            problems.append(f"{path}: in {' and '.join(found) or 'no area'}; name it in the `files` of the one area "
                            "it tests, or on that feature's page")
    return problems


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("--list", action="store_true", help="every test file under its area")
    parser.add_argument("--of", nargs="+", metavar="PATH", help="the area of each path")
    args = parser.parse_args(argv)
    if args.of:
        areas = read_areas(ROOT)
        for path in args.of:
            print(f"{path}: {', '.join(areas.of(path)) or 'no area'}" + (" (every page or message goes through it)" if path in areas.everywhere else ""))
        return 0
    problems = check(ROOT)
    if problems:
        print("\n".join(problems))
        print(f"test-areas: {len(problems)} problem(s) in {MAP}; scripts/test-areas.py says how a file finds its area")
        return 1
    areas, tests = read_areas(ROOT), test_files(ROOT, tree_files(ROOT))
    if args.list:
        for name in areas.names:
            print(name)
            print("\n".join(f"  {t}" for t in tests if areas.of(t) == [name]))
    print(f"test-areas: {len(tests)} test files, each in one of {len(areas.names)} areas")
    return 0


if __name__ == "__main__":
    sys.exit(main())
