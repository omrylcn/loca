#!/usr/bin/env python3
"""Code-health ratchet: measured numbers that may fall but never rise.

Size ceilings written down in 2026 regrew because nothing checked them; the
one limit that was checked (the panic surface) held. This check turns the
measured code-health numbers into the same kind of limit. Every number is
"lower is better" and is recorded in scripts/arch-baseline.json.

Three kinds of check:

- a ceiling table (big files, long functions, many parameters): every item
  over the limit today is named with its size and may not grow, and no other
  item may cross the limit, except as a rename, move or split of one
  baselined item, recognised from its lines (`compare_ceiling`);
- a listed table (branches in the central functions): every function named
  in CENTRAL_FUNCTIONS keeps its own number, which may not grow;
- a total (swallowed errors, legacy markers, duplicated blocks, ...): the sum
  may not rise. The baseline keeps the count per file (or file pair) only to
  say which one moved it.

Usage:
  python3 scripts/check-arch-ratchet.py            print today's numbers
  python3 scripts/check-arch-ratchet.py --check    exit 0 if the baseline is exact,
                                                   1 if a number rose, 3 if one fell
                                                   or moved (re-record it), 2 if the
                                                   tree cannot be read
  python3 scripts/check-arch-ratchet.py --write    re-record the baseline
  python3 scripts/check-arch-ratchet.py --explain  what each check counts and why

Only files tracked by git are read, in sorted order; the result does not
depend on the locale, the current directory or the machine. Files listed in
packaging/private-source-paths.txt are not measured: the public repository
runs the same check on its tree, and the baseline names no private file.
The ratchet's own files are measured too (this one is not counted for the
markers it names); the lexer is scripts/arch_ratchet_parse.py. Stdlib only.
"""

from __future__ import annotations

import argparse
import importlib.util
import json
import re
import subprocess
import sys
from collections import Counter
from pathlib import Path
from typing import NamedTuple


ROOT = Path(__file__).resolve().parents[1]
BASELINE = Path("scripts/arch-baseline.json")
# This file names the markers it counts, so it is not measured for markers;
# every other check measures it and its lexer like any other file.
SELF = "scripts/check-arch-ratchet.py"
SOURCE_EXT = (".rs", ".js", ".py", ".sh", ".css", ".html")
FILE_LIMIT = 900  # lines
FUNCTION_LIMIT = 120  # lines, a function of this length or more is listed
PARAM_LIMIT = 8  # parameters, `self` not counted
REQUEST_LAYER = ("api.js", "session.js", "state.js")
HUB = "crates/server/src/hub.rs"
INDEX_HTML = "web/index.html"
STATIC_ASSETS = "crates/server/src/routes/static_assets.rs"
PRIVATE_LIST = "packaging/private-source-paths.txt"
SERVER_SRC = "crates/server/src/"
# The one layer that is to decide what kind a loca is: this file and this folder.
KIND_HOME = ("crates/server/src/hub/loca_kind.rs", "crates/server/src/hub/loca_kind/")
DUP_WINDOW = 8  # normalized lines
DUP_EXT = (".rs", ".js", ".py", ".sh", ".css")
BROWSER_SPECS = "tests/browser/"
# The agent skill every session reads whole; each extension explains itself
# in its own card (skill/agent-room/cards/), never here.
SKILL_MD = "skill/agent-room/SKILL.md"
EXTENSION_CATALOG = "crates/protocol/src/extensions.rs"


# ---------------------------------------------------------------- the tree


def tracked(root: Path) -> list[str]:
    out = subprocess.run(
        ["git", "-C", str(root), "ls-files", "-z"], capture_output=True, check=True
    ).stdout
    return sorted(p for p in out.decode("utf-8", "surrogateescape").split("\0") if p)


def private(root: Path, paths: list[str]) -> set[str]:
    """Tracked files the public repository never receives, matched the way
    scripts/export-public-tree.py matches its lists."""
    text = read(root, PRIVATE_LIST)
    if not text:
        return set()
    export = load("export_public_tree", Path(__file__).with_name("export-public-tree.py"))
    entries = export.parse_list(text, PRIVATE_LIST)
    return {p for p in paths if any(match(p) for _entry, match in entries)}


def is_test(path: str) -> bool:
    """Path-based: an inline Rust `mod tests` counts as source."""
    name = path.rsplit("/", 1)[-1]
    return (
        "/tests/" in path or path.startswith("tests/") or path.endswith("/tests.rs")
        or "/test_" in path or name.startswith("test_")
        or path.endswith(".spec.js") or "/smoke/" in path
    )


def read(root: Path, path: str) -> str:
    try:
        return (root / path).read_text(encoding="utf-8", errors="replace")
    except (FileNotFoundError, IsADirectoryError):
        return ""


# ----------------------------------------------------------- the lexer
# Comments and strings blanked, function spans: scripts/arch_ratchet_parse.py,
# loaded by path (`python3 -I` puts no script directory on sys.path).


def load(name: str, path: Path):
    spec = importlib.util.spec_from_file_location(name, path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


parse = load("arch_ratchet_parse", Path(__file__).with_name("arch_ratchet_parse.py"))
blank_comments_and_strings, body_end, functions = parse.blank_comments_and_strings, parse.body_end, parse.functions


class ParseError(Exception):
    pass


# ------------------------------------------------------------ the checks


class Check(NamedTuple):
    key: str
    title: str
    ceiling: bool  # True: per-item ceilings; False: the total may not rise
    why: str
    unit: str = ""
    limit: int = 0  # a ceiling over lines: what a split is measured against
    counts: str = ""  # what exactly is counted, for --explain
    listed: bool = False  # per-item numbers for the items a list in this file names


# Every way server code tells one kind of loca from another (Birebir, Lobby,
# Care, group, reserved, own). KIND_HOME is to own these decisions; a use
# anywhere else is one more place every new kind has to be taught.
KIND_PREDICATES = (
    r"\bis_dm\(", r"\bis_group_loca\(", r"\bis_lobby_room\(", r"\bis_reserved_room\(",
    r"\bis_private_loca\(", r"\bis_my_loca\(", r"\bmy_loca_owner\(",
    r"\bDM_PREFIX\b", r"\bLOBBY_ROOM\b",
    # Care told apart by comparing a room with the home room.
    r"(?:==|!=)\s*[&*]*[\w.]*\bhome_room\b", r"\bhome_room\b(?:\(\)|\.as_str\(\))?\s*(?:==|!=)",
)
KIND_PREDICATE = re.compile("|".join(KIND_PREDICATES))
RUST_USE = re.compile(r"\buse\s+[\w:{},\s*]+;")

# The paths every feature passes: the door, posting, the WebSocket handshake
# and session, the Hub's construction. `Type::name` is a method of an `impl
# Type` block, a bare name any function of the file; each must name exactly
# one function, and a rename or split must update this list (exit 2 until then).
CENTRAL_FUNCTIONS = (
    ("crates/server/src/hub/door.rs", "Hub::ordinary_enter_decision"),
    ("crates/server/src/hub/door.rs", "Hub::ground_door"),
    ("crates/server/src/hub/door.rs", "Hub::private_door"),
    ("crates/server/src/hub/post.rs", "Hub::post_ranked"),
    ("crates/server/src/ws.rs", "ws_handler"),
    ("crates/server/src/ws.rs", "ws_session"),
    ("crates/server/src/hub/build.rs", "Hub::build"),
)
RUST_IMPL = re.compile(r"^[ \t]*(?:unsafe[ \t]+)?impl\b", re.M)
BRANCH = re.compile(r"\bif\b|=>")
ELSE = re.compile(r"(\S)\s*\belse\b")

CHECKS = (
    Check("files_over_900_lines", f"Non-test source files over {FILE_LIMIT} lines", True,
          "a file this long holds several concerns; the 2026 size ceilings regrew because nothing checked them",
          "lines", FILE_LIMIT,
          f"tracked non-test {' '.join(SOURCE_EXT)} files longer than {FILE_LIMIT} lines, each named with its length"),
    Check("functions_over_120_lines", f"Non-test functions of {FUNCTION_LIMIT}+ lines", True,
          "central functions grow one feature branch at a time until nobody can review them whole",
          "lines", FUNCTION_LIMIT - 1,
          f"Rust, JS and Python functions of {FUNCTION_LIMIT}+ lines (declaration to closing line), each named"),
    Check("functions_8plus_params", f"Non-test functions with {PARAM_LIMIT}+ parameters", True,
          "that many parameters is a missing type; callers pass them by position and swap them",
          "parameters", 0,
          f"functions with {PARAM_LIMIT} or more parameters (`self` not counted), each named with its count"),
    Check("swallowed_errors", "Swallowed errors (empty catch, no-op .catch, except: pass)", False,
          "an error dropped where it happens is a failure that nobody, user or operator, ever sees",
          counts="JS/HTML `catch` with an empty or comment-only body, `.catch(() => {})` (or null, undefined), "
                 "Python `except ...:` followed only by pass, continue or return"),
    Check("web_typeof_function_guards", 'web/assets `typeof X === "function"` guards', False,
          "all web scripts load together; a guard on a function that always exists hides load-order mistakes",
          counts='`typeof X === "function"` in web/assets files'),
    Check("web_raw_fetch_outside_api", "web/assets raw fetch( outside " + ", ".join(REQUEST_LAYER), False,
          "each hand-written request handles failure its own way; requests belong in the request layer",
          counts="`fetch(` in web/assets files other than " + ", ".join(REQUEST_LAYER)),
    Check("web_files_assigning_state", "Web files assigning to the shared `state`", False,
          "every file that writes `state` is one more place a key can change behind another file's back",
          counts="web/assets JS files with at least one assignment to `state.<key>` (=, +=, -=, ++, --)"),
    Check("legacy_compat_markers", "`legacy` / `compat` markers in source", False,
          "each marks an old path kept alive beside the new one; they should leave, not accumulate",
          counts="`legacy`/`compat` as a word or name part (legacy_cursor, LEGACY_WS, isLegacy), not compatible"),
    Check("todo_fixme_markers", "TODO / FIXME / XXX / HACK markers", False,
          "unfinished work belongs in an issue, where someone will see it, not in the source",
          counts="TODO, FIXME, XXX and HACK as whole words"),
    Check("rust_identity_prefix_literals", 'Server string literals with an identity prefix ("mb:", ...)', False,
          "credential kinds told apart by string prefix in many files; one type should own the prefixes",
          counts=f'string literals starting "mb:", "sm:", "st:", "name:", "member:", "admin:", "smaster:" in {SERVER_SRC}'),
    Check("hub_struct_fields", "Fields of `Hub`", False,
          "Hub is already the god object every feature reaches into; new state belongs to a module",
          counts=f"fields of `pub struct Hub` in {HUB}"),
    Check("hub_mutex_fields", "Mutex / RwLock fields of `Hub`", False,
          "every lock on Hub needs a place in the documented lock order or it can deadlock",
          counts="fields of `Hub` whose type holds a Mutex or an RwLock"),
    Check("web_shadowed_names", "Names two web scripts both declare at the top level", False,
          "all web scripts share one global scope: the script loaded later silently replaces the other's function",
          counts="functions, const, let, var and class at the start of a line in web/assets/*.js, per name in two or more files"),
    Check("asset_registry_mismatch", "web/assets files missing from index.html or static_assets.rs", False,
          "an asset that is not registered in both places is not served, or served and never loaded",
          counts=f"web/assets .js/.css files not both in {INDEX_HTML} and {STATIC_ASSETS}, or registered and missing"),
    Check("loca_kind_predicates", "Loca-kind predicates outside hub/loca_kind", False,
          "each kind of loca is told apart in many files, so every new kind adds a branch to each of them; "
          "one layer is to decide the kind and the rest ask it",
          counts="is_dm(, is_group_loca(, is_lobby_room(, is_reserved_room(, is_private_loca(, is_my_loca(, "
                 f"my_loca_owner(, DM_PREFIX, LOBBY_ROOM, `== home_room` in non-test Rust under {SERVER_SRC} outside "
                 f"{' and '.join(KIND_HOME)} (comments, strings and `use` left out), per file"),
    Check("central_function_branches", "Branches in the central functions (door, post, ws, Hub::build)", True,
          "every feature passes these paths; a feature that adds its own branch here instead of a type or a "
          "table it registers in makes every later feature read past it",
          "branches", 0,
          "`if` (and `else if`), match arms (`=>`) and `let ... else` in the body of each of " + ", ".join(
              f"{path.rsplit('/', 1)[-1]}::{name}" for path, name in CENTRAL_FUNCTIONS), listed=True),
    Check("duplicated_8_line_windows", f"Duplicated {DUP_WINDOW}-line windows in non-test source", False,
          "a copied block is a rule that will be changed in one place and not in the other",
          counts=f"runs of {DUP_WINDOW} code lines (whitespace collapsed; blank, comment and bracket lines skipped) "
                 f"in more than one place of the non-test {' '.join(DUP_EXT)} files, every place counted, per file pair"),
    Check("skill_md_lines", f"Lines of {SKILL_MD}", False,
          "an agent reads the whole skill every session; an extension's manual belongs in its card, which "
          "reaches the agent only where the extension is on",
          counts=f"newline characters in {SKILL_MD}"),
    Check("skill_md_extension_sections", f"{SKILL_MD} headings that name an extension", False,
          "a section per extension grows the skill with every extension; its card says it instead",
          counts=f"`##`/`###` headings of {SKILL_MD} that hold an extension id or name of {EXTENSION_CATALOG}"),
    Check("browser_unwaited_reads", "Browser specs that read the page once where they must wait for it", False,
          "a value read once races the page that is still drawing it; 3 of the 27 red full gates from "
          "2026-12-10 to 12-17 were browser tests failing so",
          counts=f"in {BROWSER_SPECS}*.js (comments and strings left out): a `.find(...)` result indexed without "
                 "`?.` (`.find(...)[1]` throws, and a throw ends an expect.poll), inside an expect.poll callback "
                 "also `.find(...).x` and `.at(...).x`, and a list read once (evaluateAll, allTextContents, "
                 "allInnerTexts) given to a plain expect with toEqual, toStrictEqual, toBe or toHaveLength, "
                 "inline or through the const it was put in; per file"),
)

JS_EMPTY_CATCH = re.compile(r"catch\s*(\(\s*\w*\s*\))?\s*\{\s*(/\*[^*]*\*/\s*|//[^\n]*\n\s*)*\}")
JS_NOOP_CATCH = re.compile(r"\.catch\(\s*\(\s*\w*\s*\)\s*=>\s*(\{\s*\}|null|undefined)\s*\)")
PY_EXCEPT_PASS = re.compile(r"except[^\n:]*:\s*\n\s*(pass|continue|return None|return)\s*\n")
TYPEOF_GUARD = re.compile(r'typeof [A-Za-z_$][\w$]* === "function"')
STATE_WRITE = re.compile(r"(?<![\w$.])state\.[\w$]+(?:\.[\w$]+)*\s*(?:=(?!=)|\+=|-=|\+\+|--)")
# `legacy`/`compat` as a word or a name part (`legacy_cursor`, `LEGACY_WS`,
# `isLegacy`), not inside an ordinary word (`compatible`, `compatibility`).
LEGACY = re.compile(
    r"(?<![A-Za-z])(?:[Ll]egacy|[Cc]ompat)(?![a-z])|(?<![A-Z])(?:LEGACY|COMPAT)(?![A-Z])|(?<=[a-z])(?:Legacy|Compat)(?![a-z])"
)
TODO = re.compile(r"\b(TODO|FIXME|XXX|HACK)\b")
IDENTITY_PREFIX = re.compile(r'"(mb|sm|st|name|member|admin|smaster):')
HUB_FIELD = re.compile(r"\s+(pub(\([^)]*\))?\s+)?([a-z_0-9]+)\s*:")
# A line no copy is made of: a comment, or only brackets and a keyword.
DUP_COMMENT = re.compile(r"^(//|#|\*|/\*|<!--|\"\"\"|''')")
DUP_TRIVIAL = re.compile(
    r"^[\s{}()\[\];,)]*$|^(else|try|finally|\} else \{|\}\);|\]\)?;?|end|fi|done|pass|return;?|break;?|continue;?)$"
)


def kind_predicates(text: str) -> int:
    """KIND_PREDICATE matches in Rust code, not in comments, strings or `use`."""
    code = blank_comments_and_strings(text, "rs")
    return len(KIND_PREDICATE.findall(RUST_USE.sub(" ", code)))


# A read of the page that a browser spec takes once: see unwaited_reads.
LIST_READ = re.compile(r"\.(?:evaluateAll|allTextContents|allInnerTexts)\(")
EQUALITY = re.compile(r"\s*(?:\.\s*not\s*)?\.\s*(?:toEqual|toStrictEqual|toBe|toHaveLength)\(")
PLAIN_EXPECT = re.compile(r"(?<![\w$.])expect\(")
AWAITED_CONST = re.compile(r"\b(?:const|let)\s+([A-Za-z_$][\w$]*)\s*=\s*\(*await\b")
POLL = re.compile(r"\bexpect\s*\.\s*poll\(")
# toPass runs its callback again after a throw or a failed expect: it waits.
RETRIED = re.compile(r"\bexpect\(")
TEST_END = re.compile(r"^\}\);", re.M)
MEMBER_OF_CALL = re.compile(r"\.(find|at)\(")


def closing(code: str, i: int) -> int:
    """Index of the `)` closing the `(` at `i` in blanked code; the end of the
    code when none does."""
    depth = 0
    for j in range(i, len(code)):
        depth += {"(": 1, ")": -1}.get(code[j], 0)
        if not depth:
            return j
    return len(code)


def unwaited_reads(text: str) -> int:
    """Reads of the page a browser spec takes once where it must wait for it."""
    code = blank_comments_and_strings(text, "js")
    for m in reversed(list(RETRIED.finditer(code))):
        end = closing(code, m.end() - 1)
        if re.match(r"\s*\.\s*toPass\(", code[end + 1 :]):
            code = code[: m.end()] + " " * (end - m.end()) + code[end:]
    polls = [(m.end() - 1, closing(code, m.end() - 1)) for m in POLL.finditer(code)]
    found = 0
    for m in MEMBER_OF_CALL.finditer(code):
        after = code[closing(code, m.end() - 1) + 1 :]
        indexed = re.match(r"\s*\[", after)
        in_poll = any(start < m.start() < end for start, end in polls)
        found += bool(m.group(1) == "find" and indexed or in_poll and re.match(r"\s*(\[|\.[A-Za-z_$])", after))
    for m in PLAIN_EXPECT.finditer(code):
        end = closing(code, m.end() - 1)
        read = code[m.end() : end]
        found += bool(re.match(r"[\s(]*await\b", read) and LIST_READ.search(read) and EQUALITY.match(code, end + 1))
    for m in AWAITED_CONST.finditer(code):
        if not LIST_READ.search(code[m.end() : code.find(";", m.end())]):
            continue
        stop = TEST_END.search(code, m.end())
        later = code[m.end() : min(m.end() + 800, stop.start() if stop else len(code))]
        uses = re.finditer(r"(?<![\w$.])expect(\()\s*" + re.escape(m.group(1)) + r"\b", later)
        found += any(EQUALITY.match(later, closing(later, use.start(1)) + 1) for use in uses)
    return found


WEB_TOP_NAME = re.compile(r"^(?:(?:async\s+)?function\*?|const|let|var|class)\s+([A-Za-z_$][\w$]*)", re.M)


def shadowed_names(text: dict[str, str]) -> dict[str, int]:
    """{"name (file, file)": 1} for each top-level name that two web scripts declare."""
    homes: dict[str, set[str]] = {}
    for path, body in text.items():
        if path.startswith("web/assets/") and path.endswith(".js"):
            for name in WEB_TOP_NAME.findall(blank_comments_and_strings(body, "js")):
                homes.setdefault(name, set()).add(path.rsplit("/", 1)[1])
    return {f"{name} ({', '.join(sorted(files))})": 1 for name, files in homes.items() if len(files) > 1}


def branches(code: str) -> int:
    """`if` (so `else if` once), match arms, and `let ... else`: an `else`
    that does not follow the `}` of an `if` block."""
    return len(BRANCH.findall(code)) + sum(1 for m in ELSE.finditer(code) if m.group(1) != "}")


def impl_blocks(src: str) -> list[tuple[int, int, str]]:
    """(first line, last line, self type) of every `impl` block of blanked
    Rust: `impl<T> Trait for Type<T> where ...` is Type's."""
    blocks = []
    for m in RUST_IMPL.finditer(src):
        end = body_end(src, m.end())
        if end is None:
            continue
        header = re.split(r"\bwhere\b", src[m.end() : src.find("{", m.end())])[0]
        while re.search(r"<[^<>]*>", header):
            header = re.sub(r"<[^<>]*>", " ", header)
        names = re.findall(r"[A-Za-z_]\w*", re.split(r"\bfor\b", header)[-1])
        blocks.append((src.count("\n", 0, m.start()) + 1, src.count("\n", 0, end) + 1, names[-1] if names else ""))
    return blocks


def central_spans(path: str, name: str, text: str) -> list[tuple[int, int]]:
    """(first line, length) of every function of `text` that `name` (a
    `Type::name` method or a bare name) fits."""
    blocks = impl_blocks(blank_comments_and_strings(text, "rs" if path.endswith(".rs") else "js"))
    owner, _, bare = name.rpartition("::")

    def impl_of(line: int) -> str:
        inside = [block for block in blocks if block[0] <= line <= block[1]]
        return max(inside)[2] if inside else ""  # the innermost block

    return [(first, length) for key, first, length, _ in functions(path, text)
            if key.split("#")[0] == bare and (not owner or impl_of(first) == owner)]


def central_branches(text: dict[str, str]) -> dict[str, int]:
    """{path::name: branches} for CENTRAL_FUNCTIONS; nothing in a tree without
    the server, and a listed name that finds no function, or several, stops
    the check."""
    if not any(path in text for path, _ in CENTRAL_FUNCTIONS):
        return {}
    found = {}
    for path, name in CENTRAL_FUNCTIONS:
        src = blank_comments_and_strings(text.get(path, ""), "rs" if path.endswith(".rs") else "js")
        spans = central_spans(path, name, text.get(path, ""))
        if not spans:
            raise ParseError(f"the central function {path}::{name} is not in the tree; if it was renamed, moved or"
                             f" split, name where its branches went in CENTRAL_FUNCTIONS ({SELF}).")
        if len(spans) > 1:
            raise ParseError(f"the central function {path}::{name} names {len(spans)} functions; qualify it as"
                             f" `Type::name` in CENTRAL_FUNCTIONS ({SELF}) so that it names one.")
        first, length = spans[0]
        found[f"{path}::{name}"] = branches("\n".join(src.split("\n")[first - 1 : first - 1 + length]))
    return found


def code_lines(text: str) -> list[str]:
    """The lines a copy is made of, spaces collapsed (the skill's dupblocks.py)."""
    rows = (" ".join(line.split()) for line in text.split("\n"))
    return [s for s in rows if len(s) >= 4 and not DUP_COMMENT.match(s) and not DUP_TRIVIAL.match(s)]


def duplicated_windows(text: dict[str, str]) -> dict[str, int]:
    """{"a == b": windows}. A window found in several places counts once per
    place, booked to the pair (its first place, that place), the first place to
    its first copy's pair: a new copy names the file it was copied from."""
    places: dict[tuple[str, ...], list[str]] = {}
    for path in sorted(text):
        if not path.endswith(DUP_EXT):
            continue
        lines = code_lines(text[path])
        for k in range(len(lines) - DUP_WINDOW + 1):
            places.setdefault(tuple(lines[k : k + DUP_WINDOW]), []).append(path)
    pairs: Counter = Counter()
    for where in places.values():
        if len(where) > 1:
            for i, path in enumerate(where):
                pairs[" == ".join(sorted((where[0], where[1] if i == 0 else path)))] += 1
    return dict(pairs)


def measure(root: Path) -> dict[str, dict[str, int]]:
    """Every check as {item: number}; an item is a file, a pair of files, a
    function (`path::name`), a Hub field or an unregistered asset."""
    paths = tracked(root)
    hidden = private(root, paths)
    src = [p for p in paths if p.endswith(SOURCE_EXT) and not is_test(p) and p not in hidden
           and not p.startswith(("node_modules/", "target/", "dist/"))]
    text = {p: read(root, p) for p in src}
    web = [p for p in src if p.startswith("web/assets/")]
    found: dict[str, dict[str, int]] = {c.key: {} for c in CHECKS}

    def count(key: str, path: str, n: int) -> None:
        if n:
            found[key][path] = n

    for p in src:
        lines = text[p].count("\n")
        if lines > FILE_LIMIT:
            found["files_over_900_lines"][p] = lines
        try:
            found_functions = functions(p, text[p])
        except SyntaxError as error:
            raise ParseError(f"cannot parse {p} (line {error.lineno}: {error.msg}); fix it and run again.") from None
        for name, _first, length, params in found_functions:
            if length >= FUNCTION_LIMIT:
                found["functions_over_120_lines"][f"{p}::{name}"] = length
            if params >= PARAM_LIMIT:
                found["functions_8plus_params"][f"{p}::{name}"] = params
        if p.endswith((".js", ".html")):
            count("swallowed_errors", p, len(JS_EMPTY_CATCH.findall(text[p])) + len(JS_NOOP_CATCH.findall(text[p])))
        elif p.endswith(".py"):
            count("swallowed_errors", p, len(PY_EXCEPT_PASS.findall(text[p])))
        if p != SELF:
            count("legacy_compat_markers", p, len(LEGACY.findall(text[p])))
            count("todo_fixme_markers", p, len(TODO.findall(text[p])))
        if p.startswith(SERVER_SRC):
            count("rust_identity_prefix_literals", p, len(IDENTITY_PREFIX.findall(text[p])))
            if p.endswith(".rs") and p != KIND_HOME[0] and not p.startswith(KIND_HOME[1]):
                count("loca_kind_predicates", p, kind_predicates(text[p]))
    for p in web:
        count("web_typeof_function_guards", p, len(TYPEOF_GUARD.findall(text[p])))
        if p.rsplit("/", 1)[-1] not in REQUEST_LAYER:
            count("web_raw_fetch_outside_api", p, len(re.findall(r"\bfetch\(", text[p])))
        if p.endswith(".js"):
            count("web_files_assigning_state", p, 1 if STATE_WRITE.search(text[p]) else 0)
    for p in paths:
        if p.startswith(BROWSER_SPECS) and p.endswith(".js") and p not in hidden:
            count("browser_unwaited_reads", p, unwaited_reads(read(root, p)))
    skill = read(root, SKILL_MD) if SKILL_MD in paths else ""
    count("skill_md_lines", SKILL_MD, skill.count("\n"))
    for heading in extension_headings(skill, read(root, EXTENSION_CATALOG)):
        found["skill_md_extension_sections"][heading] = 1
    found["central_function_branches"] = central_branches(text)
    found["duplicated_8_line_windows"] = duplicated_windows(text)
    found["web_shadowed_names"] = shadowed_names(text)

    hub = read(root, HUB)
    start = hub.find("pub struct Hub {")
    struct = hub[start : hub.find("\n}\n", start)] if start >= 0 else ""
    for line in struct.split("\n"):
        field = HUB_FIELD.match(line)
        if field:
            found["hub_struct_fields"][field.group(3)] = 1
            count("hub_mutex_fields", field.group(3), len(re.findall(r"Mutex<|RwLock<", line)))

    assets = {p.rsplit("/", 1)[-1] for p in paths if p.startswith("web/assets/") and p.endswith((".js", ".css"))}
    tagged = set(re.findall(r'(?:src|href)="/assets/([^"]+\.(?:js|css))"', read(root, INDEX_HTML)))
    embedded = set(re.findall(r'include_str!\("[^"]*web/assets/([^"]+\.(?:js|css))"\)', read(root, STATIC_ASSETS)))
    for name in sorted(assets ^ tagged):
        found["asset_registry_mismatch"][f"{name} (web/assets vs {INDEX_HTML})"] = 1
    for name in sorted(assets ^ embedded):
        found["asset_registry_mismatch"][f"{name} (web/assets vs {STATIC_ASSETS})"] = 1
    return {key: dict(sorted(items.items())) for key, items in found.items()}


def extension_headings(skill: str, catalog: str) -> list[str]:
    """The `##`/`###` headings of the skill that hold a word of an extension's
    id or its whole name, as the catalog lists them."""
    body = catalog.split("pub const EXTENSIONS", 1)[-1].split("\n];", 1)[0]
    words = {w.lower() for w in re.findall(r'\bid: "([^"]+)"', body)}
    names = [n.lower() for n in re.findall(r'\bname: "([^"]+)"', body)]
    found = []
    for heading in re.findall(r"^#{2,3} (.+)$", skill, re.M):
        text = heading.lower()
        if words & set(re.findall(r"[a-z]+", text)) or any(re.search(rf"\b{re.escape(name)}\b", text) for name in names):
            found.append(heading.strip())
    return found


def number(check: Check, items: dict[str, int]) -> int:
    """The ratchet number: how many items over the limit, or the total."""
    return len(items) if check.ceiling and not check.listed else sum(items.values())


# ----------------------------------------------------------- the ratchet


class Tree:
    """An item's lines now, and as committed: at the commit that last
    recorded the baseline and at HEAD (a rename, move or split must find
    its lines in one of them)."""

    def __init__(self, root: Path, base: str | None = None):
        self.root = root
        self.shallow = False
        if base is None:
            out = git(root, "log", "-1", "--format=%H", "--", str(BASELINE))
            base = out.stdout.strip() if out.returncode == 0 else ""
            # In a shallow clone the oldest commit present carries the whole
            # tree, so it is not where the baseline was recorded.
            boundary = git(root, "rev-parse", "--git-path", "shallow").stdout.strip()
            path = Path(boundary) if Path(boundary).is_absolute() else root / boundary
            if base and path.is_file() and base in path.read_text().split():
                base, self.shallow = "", True
        self.base = base

    def text(self, path: str, rev: str) -> str:
        if not rev:
            return read(self.root, path)
        out = subprocess.run(["git", "-C", str(self.root), "show", f"{rev}:{path}"], capture_output=True)
        return out.stdout.decode("utf-8", "replace") if out.returncode == 0 else ""

    def lines(self, item: str, old: bool = False) -> Counter:
        """The item's code lines (stripped; blank and bracket-only lines left
        out, whitespace removed) as a multiset; `old`: the most of each line in
        either commit."""
        if old:
            return self.lines_at(item, self.base) | self.lines_at(item, "HEAD")
        return self.lines_at(item, "")

    def lines_at(self, item: str, rev: str) -> Counter:
        path, _, name = item.partition("::")
        text = self.text(path, rev)
        rows = text.split("\n")
        if name:
            try:
                span = next(((first, length) for key, first, length, _ in functions(path, text) if key == name), None)
            except SyntaxError:
                span = None
            rows = rows[span[0] - 1 : span[0] - 1 + span[1]] if span else []
        return code_counter(rows)

    def central_lines(self, item: str, rev: str) -> Counter:
        """A central function's body lines at `rev`, its declaration left out
        (a rename or a split writes a new one)."""
        path, _, name = item.partition("::")
        text = self.text(path, rev)
        rows = text.split("\n")
        return sum((code_counter(rows[first : first - 1 + length]) for first, length in central_spans(path, name, text)),
                   Counter())


def code_counter(rows: list[str]) -> Counter:
    """Code lines as a multiset; whitespace does not count (a move that
    respaces a line is a move), blank and bracket-only lines are left out."""
    return Counter("".join(r.split()) for r in rows if not re.fullmatch(r"[\s{}()\[\];,]*", r))


def git(root: Path, *args: str) -> subprocess.CompletedProcess:
    return subprocess.run(["git", "-C", str(root), *args], capture_output=True, text=True)


def load_baseline(text: str) -> dict:
    """The recorded numbers; ValueError with one sentence if unreadable."""
    try:
        return json.loads(text)
    except json.JSONDecodeError:
        marker = "<<<<<<<" in text
        raise ValueError(f"{BASELINE} is not valid JSON" + (" (a merge conflict)" if marker else "")
                         + ": resolve it by running --write and committing the result.") from None


MARKER = "Arch-baseline-raised"


def against(root: Path, ref: str, now: dict) -> int:
    """Measure this tree against the baseline at the merge base with `ref`:
    the same rules, so renames, moves and splits are still credited, but a
    rise passes only if a commit since then carries the maintainer's word,
    a trailer `Arch-baseline-raised: <reason>`."""
    merge_base = git(root, "merge-base", "HEAD", ref)
    if merge_base.returncode != 0:
        print(f"check-arch-ratchet: no merge base of HEAD and {ref}; fetch enough history to reach it.",
              file=sys.stderr)
        return 2
    base = merge_base.stdout.strip()
    recorded = git(root, "show", f"{base}:{BASELINE}")
    if recorded.returncode != 0:
        print(f"arch ratchet: no baseline at {ref} ({base[:12]}); nothing to compare.")
        return 0
    baseline = load_baseline(recorded.stdout)
    # A check the target never recorded has nothing there to rise above; one
    # it recorded and this branch dropped (or renamed) is not new, it is gone.
    new = [check.key for check in CHECKS if check.key not in baseline]
    gone = sorted(set(baseline) - {check.key for check in CHECKS})
    baseline = {**baseline, **{key: now[key] for key in new}}
    rose, moved, fell = compare(baseline, now, Tree(root, base))
    print(f"Against {ref} ({base[:12]}):")
    print(table(now, baseline, rose, moved, fell))
    if new:
        print(f"\nNew checks, not recorded at {ref}: {', '.join(new)}; they start from this branch's numbers.")
    report(rose, moved)
    if gone:
        print(f"\nChecks recorded at {ref} and missing here: {', '.join(gone)}. A renamed check is a removed"
              " one and a new one; removing a check needs the maintainer's word.")
    if not rose and not gone:
        print(f"\nThe arch ratchet holds against {ref}.")
        return 0
    words = git(root, "log", f"--format=%(trailers:key={MARKER},valueonly)", f"{base}..HEAD").stdout
    reasons = [line.strip() for line in words.splitlines() if line.strip()]
    if reasons:
        print(f"\nRaised with a maintainer's word: {'; '.join(reasons)}")
        return 0
    print(f"\nThis branch raises the baseline of {ref}. Shrink or split what is named above, or, with a"
          f"\nmaintainer's word, give the commit that re-records it a trailer `{MARKER}: <reason>`.")
    return 1


def report(rose: dict, moved: dict) -> None:
    for check in CHECKS:
        if check.key in rose:
            print(f"\n{check.key} rose: {check.title}.")
            print(f"  Why the limit: {check.why}.")
            print("\n".join(rose[check.key]))
        if check.key in moved:
            print(f"\n{check.key}: renamed, moved or split, not grown:")
            print("\n".join(moved[check.key]))


def short(key: str) -> str:
    """A function's own name (no path, class or `#2` ordinal)."""
    return key.split("::", 1)[1].split("#", 1)[0].rsplit(".", 1)[-1]


def compare_ceiling(check: Check, base: dict[str, int], cur: dict[str, int], tree: Tree) -> tuple[list[str], list[str]]:
    """(lines naming what rose, lines naming renames, moves and splits).

    A new item is a rename, move or split of one source: a baselined item
    that left the table or shrank in this change. Nine in ten of the new
    item's lines must be lines removed from that source, lines are used once,
    and what is taken from a source may not exceed what it lost (for
    parameters: the source left the table and keeps its name)."""
    rose = [f"  {k}: {base[k]} -> {v} {check.unit}, may not grow" for k, v in cur.items() if k in base and v > base[k]]
    moved = []
    new = sorted(k for k in cur if k not in base)
    budget = {k: v - cur.get(k, 0) for k, v in base.items() if cur.get(k, 0) < v}
    if check.unit == "parameters":
        budget = {k: v for k, v in base.items() if k not in cur}
    removed = {k: tree.lines(k, old=True) - tree.lines(k) for k in budget} if new and tree.base else {}
    for k in new:
        lines = tree.lines(k)
        best = None
        for source in sorted(removed):
            taken = sum((lines & removed[source]).values())
            fits = budget[source] >= cur[k] and (check.unit != "parameters" or short(source) == short(k))
            if fits and taken >= 0.9 * max(1, sum(lines.values())) and (best is None or taken > best[1]):
                best = (source, taken)
        if best:
            source = best[0]
            removed[source] -= lines
            budget[source] -= cur[k]
            moved.append(f"  {k}: {cur[k]} {check.unit}, renamed, moved or split out of {source}")
        else:
            rose.append(f"  {k}: {cur[k]} {check.unit}, new over the limit")
    if new and not tree.base:
        where = "this is a shallow clone" if tree.shallow else "the commit that recorded the baseline is not here"
        rose.append(f"  ({where}, so a rename, move or split cannot be recognised: if this is one, run `--write`"
                    " and commit the baseline)")
    return sorted(rose), moved


def compare_listed(check: Check, base: dict[str, int], cur: dict[str, int], tree: Tree) -> tuple[list[str], list[str]]:
    """(lines naming what rose, lines naming renames, moves and splits) for
    CENTRAL_FUNCTIONS. Each listed function keeps its number. One that left
    the list is a raise, whether or not its code stays (nothing watches it
    now), unless a newly listed one is its rename, move or split: nine in ten
    of the new one's body lines were removed from it, and what the new ones
    hold is no more than it lost. A newly listed one with no such source is
    a raise too."""
    rose = [f"  {k}: {base[k]} -> {v} {check.unit}, may not grow" for k, v in cur.items() if v > base.get(k, v)]
    new = sorted(k for k in cur if k not in base)
    gone = sorted(k for k in base if k not in cur)
    budget = {k: n - cur.get(k, 0) for k, n in base.items() if cur.get(k, 0) < n}
    old = {k: (tree.central_lines(k, tree.base) if tree.base else Counter()) | tree.central_lines(k, "HEAD")
           for k in budget} if new else {}
    removed = {k: lines - tree.central_lines(k, "") for k, lines in old.items()}
    moved, sources = [], set()
    for k in new:
        lines = tree.central_lines(k, "")
        best = None
        for source in sorted(removed):
            taken = sum((lines & removed[source]).values())
            if budget[source] >= cur[k] and taken >= 0.9 * max(1, sum(lines.values())) and (best is None or taken > best[1]):
                best = (source, taken)
        if best:
            removed[best[0]] -= lines
            budget[best[0]] -= cur[k]
            sources.add(best[0])
            moved.append(f"  {k}: {cur[k]} {check.unit}, renamed, moved or split out of {best[0]}")
        else:
            rose.append(f"  {k}: {cur[k]} {check.unit}, newly listed, and no listed function lost its lines and branches")
    rose += [f"  {k}: {base[k]} {check.unit}, no longer listed: nothing watches it now" for k in gone if k not in sources]
    if (new or gone) and not tree.base:
        rose.append("  (the commit that recorded the baseline is not here, so a rename, move or split cannot be"
                    " recognised)")
    return sorted(rose), moved


def compare(baseline: dict, now: dict, tree: Tree) -> tuple[dict[str, list[str]], dict[str, list[str]], list[str]]:
    """({check: what rose}, {check: renames, moves and splits}, [checks that fell])."""
    rose: dict[str, list[str]] = {}
    moved: dict[str, list[str]] = {}
    fell: list[str] = []
    for check in CHECKS:
        if check.key not in baseline:
            rose[check.key] = ["  not in the baseline: a new check; record it with --write"]
            continue
        base, cur = baseline[check.key], now[check.key]
        if check.ceiling:
            up, explained = (compare_listed if check.listed else compare_ceiling)(check, base, cur, tree)
            if up:
                rose[check.key] = up
            if explained:
                moved[check.key] = explained
            if any(item not in cur or cur[item] < n for item, n in base.items()):
                fell.append(check.key)
        else:
            before, after = sum(base.values()), sum(cur.values())
            if after > before:
                grew = sorted(((n - base.get(item, 0), item) for item, n in cur.items() if n > base.get(item, 0)),
                              key=lambda d: (-d[0], d[1]))
                rose[check.key] = [f"  {item}: {base.get(item, 0)} -> {cur[item]} (+{d})" for d, item in grew]
            elif after < before:
                fell.append(check.key)
    return rose, moved, fell


def table(now: dict, baseline: dict | None, rose: dict, moved: dict, fell: list[str]) -> str:
    rows = []
    for check in CHECKS:
        cur = number(check, now[check.key])
        if baseline is None:
            rows.append(f"  {cur:>5}  {check.title}")
            continue
        base = number(check, baseline.get(check.key, {}))
        status = ("ROSE" if check.key in rose else "moved" if check.key in moved
                  else "fell" if check.key in fell else "ok")
        rows.append(f"  {base:>5} {cur:>5}  {status:<5}  {check.title}")
    head = "    now  check" if baseline is None else "   base   now  state  check"
    return "\n".join([head] + rows)


def explain() -> None:
    print(f"Each number may fall but never rise ({BASELINE}). Per item: every named item keeps its own"
          " number; total: the sum may not rise, the items only say who moved it.")
    for check in CHECKS:
        kind = "per item" if check.ceiling else "total"
        print(f"{check.key} ({kind}): {check.counts}. Why: {check.why}.")


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--check", action="store_true",
                      help="exit 1 if a number rose, 3 if one fell or moved (re-record), 0 if exact")
    mode.add_argument("--write", action="store_true", help="re-record the baseline from this tree")
    mode.add_argument("--against", metavar="REF",
                      help="exit 1 if this branch raised the baseline of REF without the maintainer's word")
    mode.add_argument("--explain", action="store_true", help="print what each check counts and why, one line each")
    parser.add_argument("--root", type=Path, default=ROOT, help=argparse.SUPPRESS)
    args = parser.parse_args(argv)
    if args.explain:
        explain()
        return 0
    root = args.root.resolve()
    baseline_path = root / BASELINE
    try:
        now = measure(root)
    except (subprocess.CalledProcessError, FileNotFoundError):
        print(f"check-arch-ratchet: needs a git checkout; `git ls-files` failed in {root}.", file=sys.stderr)
        return 2
    except ParseError as error:
        print(f"check-arch-ratchet: {error}", file=sys.stderr)
        return 2

    if args.write:
        baseline_path.write_text(json.dumps(now, indent=2, sort_keys=True) + "\n", encoding="utf-8")
        print(f"recorded {BASELINE}")
        print(table(now, None, {}, {}, []))
        return 0
    if not args.check and not args.against:
        print(table(now, None, {}, {}, []))
        return 0
    try:
        if args.against:
            return against(root, args.against, now)
        baseline = load_baseline(baseline_path.read_text(encoding="utf-8"))
    except ValueError as error:
        print(f"check-arch-ratchet: {error}", file=sys.stderr)
        return 2
    rose, moved, fell = compare(baseline, now, Tree(root))
    print(table(now, baseline, rose, moved, fell))
    report(rose, moved)
    if rose:
        print("\nThe arch ratchet failed. Shrink or split what is named above. The baseline is raised"
              "\nonly with a maintainer's word and a reason in the commit (CONTRIBUTING.md, Code-health ratchet).")
        return 1
    if moved or fell:
        if fell:
            print(f"\nLower than the baseline: {', '.join(fell)}.")
        if moved:
            print("\nName the rename, move or split in the commit.")
        # A baseline left higher than the code would be a budget for later
        # growth, so the check stays red until the change records itself.
        print("The code got better: run `--write` and commit the baseline"
              " (python3 scripts/check-arch-ratchet.py --write).")
        return 3
    print("\nThe arch ratchet holds.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
