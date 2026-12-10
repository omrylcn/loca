#!/usr/bin/env python3
"""Check the project brief and the feature pages: their sections, line limits and every repository path they name.

  scripts/check-feature-map.py          # exit 0 when clean, 1 naming each problem

docs/dev/brief.md and docs/dev/features/*.md (docs/dev/features/README.md
gives the page format) say where things live and how to test them; this
check keeps them from going stale silently. A repository path is a word in
`code` or a fenced block whose first segment is a top-level entry of the
repository (`web/assets/notes.js`, `crates/server/tests/ws/`, a glob such as
`tests/browser/call-*.spec.js`), or any other word with a slash that ends
in a file extension (`assets/notes.js` is a mistyped path, not a route);
`path:12`, `path::name` and `path#anchor` are read as the path. A bare
`name.spec.js` is read under tests/browser/. Routes (`/rooms/{id}`,
`/audio/ws`) and words with no slash are not paths. When the
private list exists (packaging/private-source-paths.txt), a page that names a
private file fails too: the pages are public. A file is the own file of one
page; another page lists it on an `- also uses:` line. Stdlib only.
"""
from __future__ import annotations

import importlib.util
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
BRIEF = "docs/dev/brief.md"
FEATURES = "docs/dev/features"
PRIVATE_LIST = "packaging/private-source-paths.txt"
LIMITS = {BRIEF: 150, f"{FEATURES}/README.md": 20}
PAGE_LIMIT = 70
SECTIONS = ("What it is", "Sub-features", "Where it lives", "Wire", "How a user reaches it",
            "How to drive it in a test", "Invariants", "Traps")
SPEC_DIR = "tests/browser"

CODE = re.compile(r"`([^`\n]+)`")
FENCE = re.compile(r"^```[^\n]*\n(.*?)^```", re.M | re.S)
FILE_EXT = re.compile(r"\.[A-Za-z][A-Za-z0-9]{0,4}$")
TRAILING = re.compile(r"(?:::[\w:]*|:\d+(?:-\d+)?|#[\w-]*)$")


def sections(text: str) -> dict[str, str]:
    """{heading: body} for the `## ` sections of a page, in order."""
    found: dict[str, str] = {}
    current = None
    for line in text.split("\n"):
        if line.startswith("## "):
            current = line[3:].strip()
            found[current] = ""
        elif current is not None:
            found[current] += line + "\n"
    return found


def words(text: str) -> list[str]:
    """The words in `code` spans and fenced blocks."""
    spans = CODE.findall(FENCE.sub("", text)) + FENCE.findall(text)
    return [w for span in spans for w in span.split()]


def paths_in(text: str, top: set[str]) -> list[str]:
    """The repository paths a text names, in order, once each."""
    found: list[str] = []
    for word in words(text):
        word = TRAILING.sub("", word.strip("\"'(),;.").rstrip(":"))
        if "/" not in word:
            if word.endswith(".spec.js"):
                word = f"{SPEC_DIR}/{word}"
            else:
                continue
        named = word.split("/", 1)[0] in top or (not word.startswith("/") and "://" not in word
                                                 and FILE_EXT.search(word) is not None)
        if named and not re.search(r"[{}<>$]", word) and word not in found:
            found.append(word)
    return found


def where_it_lives(text: str, top: set[str]) -> tuple[list[str], list[str]]:
    """A page's own files under "Where it lives", and the files on its `- also uses:` lines
    (another feature's files; the page that owns them is not one of them)."""
    items = re.split(r"\n(?=- )", "\n" + text)
    also = [item for item in items if item.startswith("- also uses:")]
    own = paths_in("\n".join(item for item in items if item not in also), top)
    used = [p for p in paths_in("\n".join(also), top) if not p.startswith(FEATURES + "/")]
    return own, used


def exists(root: Path, path: str) -> bool:
    if any(c in path for c in "*?["):
        return any(root.glob(path.rstrip("/")))
    return (root / path).exists()


def specs_in(text: str, top: set[str]) -> list[str]:
    return [p for p in paths_in(text, top) if p.endswith(".spec.js")]


def check_page(name: str, text: str, root: Path, top: set[str], is_feature: bool, private=None) -> list[str]:
    """The problems of one page, each a line naming the page."""
    problems = []
    lines = text.count("\n") + (0 if text.endswith("\n") or not text else 1)
    limit = LIMITS.get(name, PAGE_LIMIT if is_feature else None)
    if limit and lines > limit:
        problems.append(f"{name}: {lines} lines, over its limit of {limit}; shorten it or point to a document")
    if is_feature:
        got = [h for h in sections(text) if h in SECTIONS]
        missing = [h for h in SECTIONS if h not in got]
        if missing:
            problems.append(f"{name}: missing section(s) " + ", ".join(f"'## {h}'" for h in missing))
        elif got != list(SECTIONS):
            problems.append(f"{name}: sections out of order; the order is " + ", ".join(SECTIONS))
        drive = sections(text).get("How to drive it in a test", "")
        if "How to drive it in a test" in got and not specs_in(drive, top):
            problems.append(f"{name}: 'How to drive it in a test' names no spec file ({SPEC_DIR}/*.spec.js)")
    for path in paths_in(text, top):
        if not exists(root, path):
            problems.append(f"{name}: names {path}, which does not exist; fix the path or drop it")
        elif private and private(path):
            problems.append(f"{name}: names {path}, a private file; the pages are public")
    return problems


def private_matcher(root: Path):
    text = (root / PRIVATE_LIST).read_text(encoding="utf-8") if (root / PRIVATE_LIST).is_file() else ""
    if not text:
        return None
    spec = importlib.util.spec_from_file_location("export_public_tree", Path(__file__).with_name("export-public-tree.py"))
    export = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(export)
    deny = export.parse_list(text, export.DENY)
    return lambda path: any(match(path.rstrip("/")) for _entry, match in deny)


def pages(root: Path) -> list[str]:
    feature_dir = root / FEATURES
    found = [BRIEF] if (root / BRIEF).is_file() else []
    if feature_dir.is_dir():
        found += sorted(f"{FEATURES}/{p.name}" for p in feature_dir.glob("*.md"))
    return found


def check(root: Path) -> list[str]:
    top = {p.name for p in root.iterdir() if p.name != ".git"}
    private = private_matcher(root)
    problems = [] if (root / BRIEF).is_file() else [f"{BRIEF} is missing"]
    owner: dict[str, str] = {}
    for name in pages(root):
        text = (root / name).read_text(encoding="utf-8")
        is_feature = name.startswith(FEATURES + "/") and not name.endswith("/README.md")
        problems += check_page(name, text, root, top, is_feature, private)
        if is_feature:
            for path in where_it_lives(sections(text).get("Where it lives", ""), top)[0]:
                if path in owner:
                    problems.append(f"{name}: lists {path}, already the own file of {owner[path]}; "
                                    f"write it as '- also uses: `{path}` (see `{owner[path]}`)'")
                owner.setdefault(path, name)
    return problems


def main() -> int:
    problems = check(ROOT)
    for problem in problems:
        print(problem)
    if problems:
        print(f"check-feature-map: {len(problems)} problem(s); the format is in {FEATURES}/README.md")
        return 1
    print(f"check-feature-map: {len(pages(ROOT))} page(s) clean")
    return 0


if __name__ == "__main__":
    sys.exit(main())
