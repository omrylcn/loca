#!/usr/bin/env python3
"""Build docs/code-map.md from each source file's first header sentence, and refuse drift.

  scripts/gen-code-map.py            # write docs/code-map.md (make code-map)
  scripts/gen-code-map.py --check    # fail on drift, write nothing (make code-map-check)

The truth lives next to the code: every covered source file (SOURCES below,
minus TEST files) starts with a comment whose first sentence says what the
file is the home of. This script reads those sentences, the glossary in
docs/code-terms.json and, when it exists, the invariant ids that
ARCHITECTURE.md places in each file, and writes the map. `--check` fails,
naming the file and what to do, when a header sentence is missing or breaks
the rule, when the committed map differs from what this script writes, or
when the glossary names an identifier, a path or a web asset that is gone.

The header sentence rule: one sentence, at most MAX_SENTENCE characters,
present tense, naming what the file owns; no history (HISTORY), no "This
file ...", no restating the file name. Rust `//!`; JavaScript `//` or
`/* */` after an optional "use strict"; CSS `/* */`; Python the module
docstring; shell a `#` line after the shebang (shellcheck directives are
skipped). The first sentence ends at the first `.`, `!` or `?` followed by
a space, or at the end of the first paragraph.

Private files (packaging/private-source-paths.txt) are neither required to
have a header nor listed, so the committed map is the public one and the
check passes unchanged on the exported public tree, which has no private
list. The output depends only on the files: sorted paths, no timestamps, no
absolute paths, the same bytes from any working directory and locale. Line
counts are rounded to the nearest hundred, and test-file counts above ten to
the nearest ten, so an ordinary edit or a new test does not make the map
stale. Stdlib only; needs a git checkout (git ls-files) and exits 2
without one.
"""
from __future__ import annotations

import argparse
import ast
import difflib
import importlib.util
import json
import re
import subprocess
import sys
from pathlib import Path

MAP = "docs/code-map.md"
TERMS = "docs/code-terms.json"
DENY = "packaging/private-source-paths.txt"
ARCHITECTURE = "ARCHITECTURE.md"
REGENERATE = "make code-map  (or: python3 scripts/gen-code-map.py)"
MAX_SENTENCE = 140

# The covered source files: (glob, comment language). Globs use the syntax of
# packaging/public-source-paths.txt (`*` within a segment, `**/` any depth).
SOURCES = (
    ("crates/*/src/**/*.rs", "rust"),
    ("crates/*/build.rs", "rust"),
    ("desktop/src-tauri/src/**/*.rs", "rust"),
    ("desktop/src-tauri/build.rs", "rust"),
    ("desktop/src-tauri/src/**/*.js", "js"),
    ("desktop/smoke/*.sh", "shell"),
    ("web/assets/*.js", "js"),
    ("web/assets/*.css", "css"),
    ("skill/**/*.py", "python"),
    ("skill/**/*.sh", "shell"),
    ("adapters/**/*.py", "python"),
    ("packaging/**/*.sh", "shell"),
    ("scripts/*.py", "python"),
    ("scripts/*.sh", "shell"),
    ("scripts/*.cjs", "js"),
)

# Areas of the map, in order: (path prefix, heading). A covered file under no
# prefix lands in "Other", so a new top-level directory never breaks the map.
AREAS = (
    ("crates/protocol/", "Wire protocol (crates/protocol)"),
    ("crates/server/", "Server (crates/server)"),
    ("web/", "Web client (web/assets), by feature"),
    ("skill/agent-room/", "Agent kit (skill/agent-room, installed as `loca`)"),
    ("skill/loca-care/", "Caretaker kit (skill/loca-care)"),
    ("adapters/", "Runtime adapters (adapters)"),
    ("crates/media/", "Meeting media process (crates/media)"),
    ("crates/admin/", "Terminal admin client (crates/admin)"),
    ("crates/skill-bundles/", "Embedded skill bundles (crates/skill-bundles)"),
    ("desktop/", "Desktop app (desktop)"),
    ("packaging/", "Remote-agent kit (packaging)"),
    ("scripts/", "Scripts (scripts)"),
)

# Words that make a header sentence a piece of history instead of a description.
HISTORY = re.compile(
    r"\b(?:now|no longer|anymore|previously|formerly|used to|fixed(?!-)|renamed|"
    r"was (?:moved|split|added)|moved (?:from|out of|here)|review rounds?|round \d+)\b"
    r"|\bPR ?#?\d+|#\d{2,}|\b\d{4}-\d{2}-\d{2}\b|\b(?:since|until|before|after) v?\d+\.\d+",
    re.IGNORECASE,
)
THIS_FILE = re.compile(r"^this (?:file|module|script)\b", re.IGNORECASE)
ABBREVIATIONS = ("e.g.", "i.e.", "etc.", "vs.", "cf.")
INVARIANT = re.compile(r"^\*\*([A-Z][A-Z0-9]*-\d+)\.")
SHELLCHECK = re.compile(r"^#\s*shellcheck\s")
BANNER = re.compile(r"^[─━]{2,}\s*")
BANNER_END = re.compile(r"\s*[─━]{2,}\s*$")


class MapError(Exception):
    """The repository cannot be mapped at all (exit 2)."""


def load_export_module():
    path = Path(__file__).resolve().with_name("export-public-tree.py")
    spec = importlib.util.spec_from_file_location("export_public_tree", path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


EXPORT = load_export_module()
SOURCE_MATCHERS = [(EXPORT.compile_entry(glob), language) for glob, language in SOURCES]


# --- which files ---------------------------------------------------------------------------

def git_files(root: Path) -> list[str]:
    """Tracked and new (not ignored) files of the checkout at `root`, sorted."""
    try:
        top = subprocess.run(["git", "-C", str(root), "rev-parse", "--show-toplevel"],
                             capture_output=True, text=True, check=False)
    except OSError as error:
        raise MapError(f"cannot run git ({error}); the code map needs a git checkout") from error
    if top.returncode != 0 or Path(top.stdout.strip()).resolve() != root.resolve():
        raise MapError(f"{root} is not the top of a git checkout; the code map reads `git ls-files` "
                       "(in an exported tree, run `git init && git add -A` first)")
    listed = subprocess.run(["git", "-C", str(root), "ls-files", "-z", "--cached", "--others",
                             "--exclude-standard"], capture_output=True, check=True).stdout
    paths = {item.decode("utf-8") for item in listed.split(b"\0") if item}
    return sorted(path for path in paths if (root / path).is_file())


def private_matchers(root: Path):
    deny = root / DENY
    if not deny.is_file():
        return []
    return [match for _entry, match in EXPORT.parse_list(deny.read_text(encoding="utf-8"), DENY)]


def is_test(path: str) -> bool:
    parts = path.split("/")
    name = parts[-1]
    return ("tests" in parts[:-1] or "fixtures" in parts[:-1] or name == "tests.rs"
            or name.endswith("_tests.rs") or (name.startswith("test_") and name.endswith(".py"))
            or ".spec." in name)


def language_of(path: str) -> str | None:
    for match, language in SOURCE_MATCHERS:
        if match(path):
            return language
    return None


# --- the header sentence -------------------------------------------------------------------

def _comment_lines(lines: list[str], prefix: str) -> list[str]:
    taken = []
    for line in lines:
        stripped = line.strip()
        if not stripped.startswith(prefix):
            break
        taken.append(stripped[len(prefix):].strip())
    return taken


def _block_comment(lines: list[str]) -> list[str]:
    text = "\n".join(lines)
    if not text.lstrip().startswith("/*"):
        return []
    body = text.lstrip()[2:]
    end = body.find("*/")
    body = body if end == -1 else body[:end]
    return [re.sub(r"^\s*\*(?!/)\s?", "", line).strip() for line in body.split("\n")]


def header_text(path: Path, language: str) -> str:
    """The first paragraph of the file's header comment, or ''."""
    text = path.read_text(encoding="utf-8", errors="replace")
    if language == "python":
        try:
            doc = ast.get_docstring(ast.parse(text), clean=True)
        except SyntaxError:
            doc = None
        paragraph = []
        for line in (doc or "").split("\n"):
            if not line.strip():
                if paragraph:
                    break
                continue
            paragraph.append(line.strip())
        return " ".join(paragraph)
    lines = text.split("\n")
    while lines and not lines[0].strip():
        lines.pop(0)
    if language == "shell":
        if lines and lines[0].startswith("#!"):
            lines.pop(0)
        while lines and (not lines[0].strip() or SHELLCHECK.match(lines[0].strip())):
            lines.pop(0)
        body = _comment_lines(lines, "#")
    elif language == "rust":
        body = _comment_lines(lines, "//!")
    else:
        if language == "js" and lines and lines[0].strip() in ('"use strict";', "'use strict';"):
            lines.pop(0)
            while lines and not lines[0].strip():
                lines.pop(0)
        if lines and lines[0].lstrip().startswith("/*"):
            body = _block_comment(lines)
        elif language == "js":
            body = _comment_lines(lines, "//")
        else:
            body = []
        if body and BANNER.match(body[0]):
            # `/* ── Title ──── */`: a framed first line is a title of its own;
            # an open one (`── Title`, text continuing) is only decoration.
            framed = BANNER_END.search(body[0])
            title = BANNER_END.sub("", BANNER.sub("", body[0])).strip()
            body = [title, ""] if framed else [title] + body[1:]
    paragraph = []
    for line in body:
        if not line:
            if paragraph:
                break
            continue
        paragraph.append(line)
    return " ".join(paragraph)


def first_sentence(paragraph: str) -> str:
    text = " ".join(paragraph.split())
    for match in re.finditer(r"[.!?](?=\s|$)", text):
        end = match.end()
        if any(text[:end].lower().endswith(abbreviation) for abbreviation in ABBREVIATIONS):
            continue
        return text[:end]
    return text


def sentence_problems(path: str, sentence: str) -> list[str]:
    name = path.rsplit("/", 1)[-1]
    stem = name.split(".", 1)[0]
    if not sentence:
        return ["has no header sentence: start the file with a comment whose first sentence "
                "says what it owns (see the rule in CONTRIBUTING.md, \"Finding code\")"]
    problems = []
    if len(sentence) > MAX_SENTENCE:
        problems.append(f"header sentence is {len(sentence)} characters (at most {MAX_SENTENCE}): "
                        "shorten its first sentence")
    history = HISTORY.search(sentence)
    if history:
        problems.append(f"header sentence tells history ({history.group(0)!r}): say what the file "
                        "owns today; history belongs in CHANGELOG.md and git")
    if THIS_FILE.match(sentence):
        problems.append("header sentence starts with \"This file/module/script\": name what it owns")
    plain = sentence.strip(" .:`").lower()
    if plain in (name.lower(), stem.lower()) or sentence.lower().startswith((f"{name.lower()} ", f"`{name.lower()}`")):
        problems.append("header sentence restates the file name: say what the file owns")
    return problems


# --- the invariants ARCHITECTURE.md places in files ----------------------------------------

def invariant_homes(root: Path, mapped: set[str]) -> dict[str, list[str]]:
    """Path -> invariant ids whose `- Where:` names that path, if ARCHITECTURE.md exists.

    An invariant starts with a bold `**ID. Title.**` line; its `Where:` item
    names the files that keep it. A path without a directory root is under
    crates/server/src/, as ARCHITECTURE.md says.
    """
    document = root / ARCHITECTURE
    if not document.is_file():
        return {}
    homes: dict[str, set[str]] = {}
    current, in_where = None, False
    for line in document.read_text(encoding="utf-8").split("\n"):
        heading = INVARIANT.match(line)
        if heading:
            current, in_where = heading.group(1), False
            continue
        if line.startswith("#"):
            current, in_where = None, False
            continue
        item = line.lstrip()
        if item.startswith("- "):
            in_where = item[2:].lower().startswith("where")
        elif not line.strip():
            in_where = False
        if not (current and in_where):
            continue
        for token in re.findall(r"`([^`\s]+)`", line):
            for candidate in (token, f"crates/server/src/{token}"):
                if candidate in mapped:
                    homes.setdefault(candidate, set()).add(current)
                    break
    return {path: sorted(ids, key=_invariant_key) for path, ids in homes.items()}


def _invariant_key(identifier: str):
    family, number = identifier.rsplit("-", 1)
    return (family, int(number))


# --- the glossary --------------------------------------------------------------------------

def load_terms(root: Path) -> dict:
    path = root / TERMS
    if not path.is_file():
        raise MapError(f"{TERMS} is missing; it holds the glossary and the web feature groups")
    return json.loads(path.read_text(encoding="utf-8"))


def glossary_problems(terms: dict, root: Path, sources: dict[str, str], web_stems: set[str]) -> list[str]:
    problems = []
    corpus = "\n".join(sources.values())
    for term in terms["terms"]:
        word = term["word"]
        for identifier in term["identifiers"]:
            pattern = re.escape(identifier)
            if re.match(r"\w", identifier):
                pattern = r"(?<![\w])" + pattern
            if re.search(r"\w$", identifier):
                pattern += r"(?![\w])"
            if identifier not in corpus or not re.search(pattern, corpus):
                problems.append(f"{TERMS}: term {word!r} names identifier {identifier!r}, which no "
                                "covered source file contains any more: replace it with the name the "
                                "code uses now, or remove it")
        for home in term["homes"]:
            target = root / home["path"]
            if home["path"] not in sources:
                problems.append(f"{TERMS}: term {word!r} names {home['path']}, which is not a covered "
                                "source file: point it at the file that holds the thing now")
            elif home["symbol"] not in target.read_text(encoding="utf-8", errors="replace"):
                problems.append(f"{TERMS}: term {word!r} says {home['symbol']!r} is in {home['path']}, "
                                "and it is not: point it at where it lives now")
    listed: dict[str, str] = {}
    for group in terms["web_features"]:
        for stem in group["stems"]:
            if stem in listed:
                problems.append(f"{TERMS}: web asset {stem!r} is in two features "
                                f"({listed[stem]!r} and {group['feature']!r}): keep it in one")
            listed[stem] = group["feature"]
            if stem not in web_stems:
                problems.append(f"{TERMS}: web feature {group['feature']!r} lists {stem!r}, and "
                                f"web/assets has no {stem}.js or {stem}.css: remove it from the list")
    for stem in sorted(web_stems - set(listed)):
        problems.append(f"web/assets/{stem}.*: not in any web feature: add {stem!r} to the right "
                        f"feature in {TERMS}, then run {REGENERATE}")
    return problems


# --- the map -------------------------------------------------------------------------------

def lines_label(count: int) -> str:
    if count < 100:
        return "under 100 lines"
    return f"~{(count + 50) // 100 * 100:,} lines"


def files_label(count: int) -> str:
    if count < 10:
        return f"{count} file{'s' if count != 1 else ''}"
    return f"about {(count + 5) // 10 * 10} files"


def group_of(path: str, directories: set[str]) -> str:
    """The directory a file is listed under: `x.rs` sits with its module directory `x/`."""
    parent = path.rsplit("/", 1)[0]
    if path.endswith(".rs"):
        module = path[:-3]
        if module in directories:
            return module
    return parent


def test_group(path: str) -> str:
    parts = path.split("/")
    for marker in ("fixtures",):
        if marker in parts[:-1]:
            return "/".join(parts[:parts.index(marker) + 1]) + "/"
    if parts[-1] == "tests.rs":
        return "/".join(parts[:-1] + ["tests"]) + "/"
    if parts[-1].endswith("_tests.rs"):
        return path
    return "/".join(parts[:-1]) + "/"


def build(root: Path):
    """Return (map text, problems)."""
    private = private_matchers(root)
    files = [path for path in git_files(root) if not any(match(path) for match in private)]
    covered = {path: language_of(path) for path in files if not is_test(path)}
    covered = {path: language for path, language in covered.items() if language}
    sources = {path: (root / path).read_text(encoding="utf-8", errors="replace") for path in covered}
    problems, entries = [], {}
    for path, language in covered.items():
        sentence = first_sentence(header_text(root / path, language))
        for problem in sentence_problems(path, sentence):
            problems.append(f"{path}: {problem}")
        entries[path] = (sentence or "(no header sentence)", sources[path].count("\n"))
    terms = load_terms(root)
    web_stems = {path.rsplit("/", 1)[1].split(".", 1)[0] for path in covered if path.startswith("web/assets/")}
    problems.extend(glossary_problems(terms, root, sources, web_stems))
    homes = invariant_homes(root, set(covered))
    tests: dict[str, int] = {}
    roots = ("crates/", "web/", "skill/", "adapters/", "desktop/", "packaging/", "scripts/", "tests/")
    for path in files:
        if is_test(path) and path.startswith(roots):
            group = test_group(path)
            tests[group] = tests.get(group, 0) + 1
    return render(terms, entries, homes, tests), problems


def entry_line(path: str, entries, homes) -> str:
    sentence, count = entries[path]
    ids = homes.get(path)
    keeps = f" [{', '.join(ids)}]" if ids else ""
    return f"- `{path}`{keeps} — {sentence} — {lines_label(count)}"


def render(terms: dict, entries: dict, homes: dict, tests: dict) -> str:
    out = [
        "# Code map",
        "",
        "<!-- GENERATED by scripts/gen-code-map.py from each file's header. Do not edit. -->",
        "",
        "Where each thing in Loca's code lives: every source file, one line each,",
        "as `path — what the file is the home of — size`. The sentence is the",
        "first sentence of the file's own header comment, so it changes with the",
        "code and `make check` (`code-map-check`) fails when this page is stale.",
        "",
        "To find code: search this page for the product word or the thing you",
        "want to change (`grep -i 'notification' docs/code-map.md`), use the",
        "glossary below to turn a product word into the names the code uses,",
        "then open the file. A line lets you rule a file out as much as in.",
        "",
        "When you add, move or remove a source file, or change the first sentence",
        "of its header, run `make code-map` and commit this page with the change.",
        "The rule for the sentence is in [CONTRIBUTING.md](../CONTRIBUTING.md#finding-code).",
        "Sizes are rounded to the nearest hundred lines. Ids in brackets are the",
        "invariants in ARCHITECTURE.md whose \"Where\" names the file.",
        "Tests are listed as directories with a file count at the end.",
        "",
        "## Glossary: product words and code names",
        "",
        f"From `{TERMS}`; `make code-map-check` fails when a name or a path here is gone.",
        "",
    ]
    for term in terms["terms"]:
        identifiers = ", ".join(f"`{identifier}`" for identifier in term["identifiers"])
        out.append(f"- **{term['word']}**: {term['meaning']}.")
        out.append(f"  - in code: {identifiers}")
        out += [f"  - `{home['path']}`: `{home['symbol']}`" for home in term["homes"]]
    out.append("")

    directories = set()
    for path in entries:
        parts = path.split("/")
        directories.update("/".join(parts[:index]) for index in range(1, len(parts)))
    by_area: dict[str, list[str]] = {}
    for path in entries:
        area = next((heading for prefix, heading in AREAS if path.startswith(prefix)), "Other")
        by_area.setdefault(area, []).append(path)
    feature_of = {stem: group["feature"] for group in terms["web_features"] for stem in group["stems"]}
    for heading in [heading for _prefix, heading in AREAS] + ["Other"]:
        paths = by_area.get(heading)
        if not paths:
            continue
        out += [f"## {heading}", ""]
        groups: dict[str, list[str]] = {}
        if heading.startswith("Web client"):
            order = [group["feature"] for group in terms["web_features"]] + ["Not in a feature"]
            for path in paths:
                stem = path.rsplit("/", 1)[1].split(".", 1)[0]
                groups.setdefault(feature_of.get(stem, "Not in a feature"), []).append(path)
            for feature in order:
                if feature in groups:
                    out += [f"### {feature}", ""]
                    for path in sorted(groups[feature], key=lambda p: (p.rsplit("/", 1)[1].split(".", 1)[0], p)):
                        out.append(entry_line(path, entries, homes))
                    out.append("")
            continue
        for path in paths:
            groups.setdefault(group_of(path, directories), []).append(path)
        for group in sorted(groups):
            out += [f"### `{group}/`", ""]
            out += [entry_line(path, entries, homes) for path in sorted(groups[group])]
            out.append("")
    out += ["## Tests", "", "Test directories and how many files each holds (fixtures included; above ten,",
            "rounded to the nearest ten so a new test does not make this page stale).", ""]
    for group in sorted(tests):
        out.append(f"- `{group}` — {files_label(tests[group])}")
    out.append("")
    return "\n".join(out)


# --- entry point ---------------------------------------------------------------------------

def main(argv=None) -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--repo", type=Path, default=Path(__file__).resolve().parents[1],
                        help="the checkout to map (default: the one holding this script)")
    parser.add_argument("--check", action="store_true",
                        help=f"fail on a bad header, a stale {MAP} or a stale glossary; write nothing")
    args = parser.parse_args(argv)
    root = args.repo.resolve()
    try:
        text, problems = build(root)
    except MapError as error:
        print(f"code map: {error}", file=sys.stderr)
        return 2
    target = root / MAP
    if not args.check:
        target.write_text(text, encoding="utf-8")
        print(f"wrote {MAP} ({text.count(chr(10) + '- `')} entries)")
    else:
        committed = target.read_text(encoding="utf-8") if target.is_file() else ""
        if committed != text:
            diff = list(difflib.unified_diff(committed.split("\n"), text.split("\n"),
                                             f"{MAP} (committed)", f"{MAP} (from the code)", n=0, lineterm=""))
            shown = [line for line in diff if not line.startswith("@@")][:14]
            problems.append(f"{MAP} is stale; the first differences:\n    " + "\n    ".join(shown)
                            + f"\n  regenerate it: {REGENERATE}, then commit {MAP}")
    if problems:
        print(f"code map: {len(problems)} problem(s):", file=sys.stderr)
        for problem in problems:
            print(f"  {problem}", file=sys.stderr)
        return 1
    if args.check:
        print(f"code map ok ({text.count(chr(10) + '- `')} entries, {MAP} current)")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
