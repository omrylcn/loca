#!/usr/bin/env python3
"""Code-health ratchet: measured numbers that may fall but never rise.

Size ceilings written down in 2026 regrew because nothing checked them; the
one limit that was checked (the panic surface) held. This check turns the
measured code-health numbers into the same kind of limit. Every number is
"lower is better" and is recorded in scripts/arch-baseline.json.

Two kinds of check:

- a ceiling table (big files, long functions, many parameters): every item
  over the limit today is named with its size and may not grow, and no other
  item may cross the limit, except as a rename, move or split of one
  baselined item, recognised from its lines (`compare_ceiling`);
- a total (swallowed errors, legacy markers, ...): the sum may not rise. The
  baseline keeps the count per file only to say which file moved it.

Usage:
  python3 scripts/check-arch-ratchet.py            print today's numbers
  python3 scripts/check-arch-ratchet.py --check    exit 0 if the baseline is exact,
                                                   1 if a number rose, 3 if one fell
                                                   or moved (re-record it), 2 if the
                                                   tree cannot be read
  python3 scripts/check-arch-ratchet.py --write    re-record the baseline

Only files tracked by git are read, in sorted order; the result does not
depend on the locale, the current directory or the machine. Files listed in
packaging/private-source-paths.txt are not measured: the public repository
runs the same check on its tree, and the baseline names no private file.
Stdlib only.
"""

from __future__ import annotations

import argparse
import ast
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
# This file names the markers it counts, so it does not measure itself.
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
    spec = importlib.util.spec_from_file_location("export_public_tree", Path(__file__).with_name("export-public-tree.py"))
    export = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(export)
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


# ------------------------------------------------------------- functions
# Rust and JS: braces are matched after comments, strings and JS regex
# literals are blanked out (newlines kept). Python: the `ast` module, exact.
# Function length is lines from the declaration to the closing line.

# A `/` starts a JS regex literal, not a division, after one of these
# characters or keywords (or at the start of the text).
REGEX_AFTER_CHAR = set("(,=:[!&|?{};+-*%<>~^")
REGEX_AFTER_WORD = re.compile(r"(?:^|[^\w$])(?:return|typeof|case|do|else|in|of|new|delete|void|throw|yield|await)$")


def regex_literal_end(text: str, i: int) -> int | None:
    """Index just past the closing `/` of a regex literal opening at `i`, or
    None when no literal closes on this line."""
    j, in_class = i + 1, False
    while j < len(text) and text[j] != "\n":
        ch = text[j]
        if ch == "\\":
            j += 1
        elif ch == "[":
            in_class = True
        elif ch == "]":
            in_class = False
        elif ch == "/" and not in_class:
            return j + 1
        j += 1
    return None


def template_end(text: str, i: int) -> int:
    """Index just past the backtick closing the JS template literal that opens
    at `i`; `${...}` may hold strings and templates of its own."""
    j, n = i + 1, len(text)
    while j < n:
        if text[j] == "\\":
            j += 2
        elif text[j] == "`":
            return j + 1
        elif text.startswith("${", j):
            j, depth = j + 2, 1
            while j < n and depth:
                ch = text[j]
                if ch == "`":
                    j = template_end(text, j)
                    continue
                if ch in "\"'":
                    k = j + 1
                    while k < n and text[k] not in (ch, "\n"):
                        k += 2 if text[k] == "\\" else 1
                    j = k + 1
                    continue
                depth += (ch == "{") - (ch == "}")
                j += 1
        else:
            j += 1
    return n


def blank_comments_and_strings(text: str, lang: str) -> str:
    """Comments, string contents and (JS) regex literals become spaces;
    newlines stay, so line numbers do not move."""
    out, i, n = [], 0, len(text)

    def blank(chunk: str) -> str:
        return re.sub(r"[^\n]", " ", chunk)

    def regex_may_start() -> bool:
        before = "".join(out[-40:]).rstrip()
        return not before or before[-1] in REGEX_AFTER_CHAR or bool(REGEX_AFTER_WORD.search(before))

    while i < n:
        c, nxt = text[i], text[i + 1 : i + 2]
        if c == "/" and nxt == "/":
            j = text.find("\n", i)
            j = n if j < 0 else j
            out.append(" " * (j - i))
            i = j
        elif c == "/" and nxt == "*":
            j = text.find("*/", i + 2)
            j = n if j < 0 else j + 2
            out.append(blank(text[i:j]))
            i = j
        elif lang == "js" and c == "/" and regex_may_start() and (j := regex_literal_end(text, i)):
            out.append("/" + " " * (j - i - 2) + "/")
            i = j
        elif (lang == "rs" and c == "r" and re.match(r'r#*"', text[i : i + 10])
              and (i == 0 or not (text[i - 1].isalnum() or text[i - 1] == "_"))):
            m = re.match(r'r(#*)"', text[i:])
            end = '"' + m.group(1)
            j = text.find(end, i + len(m.group(0)))
            j = n if j < 0 else j + len(end)
            out.append(blank(text[i:j]))
            i = j
        elif lang == "js" and c == "`":
            j = template_end(text, i)
            out.append("`" + blank(text[i + 1 : j - 1]) + "`" if j - i >= 2 and text[j - 1] == "`" else blank(text[i:j]))
            i = j
        elif c == '"' or (lang == "js" and c == "'"):
            # Rust strings span lines; a JS quote string ends at the line's
            # end if it is not closed before.
            j = i + 1
            while j < n and text[j] != c and not (lang == "js" and text[j] == "\n"):
                j += 2 if text[j] == "\\" else 1
            closed = j < n and text[j] == c
            out.append(c + blank(text[i + 1 : j]) + (c if closed else ""))
            i = j + 1 if closed else j
        elif lang == "rs" and c == "'" and (m := re.match(r"'(\\.|\\u\{[0-9a-fA-F]+\}|[^\\'])'", text[i:])):
            out.append(" " * len(m.group(0)))
            i += len(m.group(0))
        else:
            out.append(c)
            i += 1
    return "".join(out)


RS_FN = re.compile(r"\bfn\s+([A-Za-z_][A-Za-z0-9_]*)\s*(<[^{;]*?>)?\s*\(")
JS_FN = re.compile(
    r"(?:\bfunction\s*\*?\s*([A-Za-z_$][\w$]*)\s*\("
    r"|\b(?:const|let|var)\s+([A-Za-z_$][\w$]*)\s*=\s*(?:async\s*)?"
    r"(?:function\b[^(]*\(|\(([^()]*)\)\s*=>\s*\{|([A-Za-z_$][\w$]*)\s*=>\s*\{))"
)
SELF_PARAM = re.compile(r"&?\s*(mut\s+)?(&'?\w*\s*)?(mut\s+)?self(\s*:.*)?")


def split_params(inner: str, angle: bool) -> list[str]:
    """Top-level comma split. With `angle` (Rust generics) `<>` nest too,
    except the `>` of `->` and `=>`."""
    parts, depth, cur, prev = [], 0, "", ""
    for ch in inner:
        if ch in "([{" or (angle and ch == "<"):
            depth += 1
        elif ch in ")]}" or (angle and ch == ">" and prev not in "-="):
            depth -= 1
        if ch == "," and depth == 0:
            parts.append(cur)
            cur = ""
        else:
            cur += ch
        prev = ch
    return [p.strip() for p in parts + [cur] if p.strip()]


def parameters(src: str, open_paren: int, lang: str) -> tuple[int, int]:
    """Parameter count (Rust `self` excluded) and the closing paren's index."""
    depth, j = 0, open_paren
    while j < len(src):
        depth += (src[j] in "([{") - (src[j] in ")]}")
        if src[j] in ")]}" and depth == 0:
            break
        j += 1
    params = [p for p in split_params(src[open_paren + 1 : j], angle=lang == "rs") if not SELF_PARAM.fullmatch(p)]
    return len(params), j


def body_end(src: str, start: int) -> int | None:
    """Index of the `}` closing the body that opens after `start`, or None
    for a declaration without a body (`;` first)."""
    k, semi = src.find("{", start), src.find(";", start)
    if k < 0 or 0 <= semi < k:
        return None
    depth = 0
    for j in range(k, len(src)):
        depth += (src[j] == "{") - (src[j] == "}")
        if depth == 0:
            return j
    return None


def c_like_functions(text: str, lang: str) -> list[tuple[str, int, int, int]]:
    """(name, first line, length in lines, parameters); nested functions are
    listed on their own and also count inside their parent."""
    src = blank_comments_and_strings(text, lang)
    found = []
    for m in (RS_FN if lang == "rs" else JS_FN).finditer(src):
        if lang == "js":
            name = next(g for g in m.groups() if g)
            if m.group(3) is not None:  # (a, b) => {   ({ a, b }) => {
                count, after = len(split_params(m.group(3), angle=False)), m.end() - 1
            elif m.group(4) is not None:  # a => {
                count, after = 1, m.end() - 1
            else:
                count, after = parameters(src, m.end() - 1, lang)
        else:
            name = m.group(1)
            count, after = parameters(src, m.end() - 1, lang)
        end = body_end(src, after)
        if end is None:
            continue
        first = src.count("\n", 0, m.start()) + 1
        found.append((name, first, src.count("\n", 0, end) + 1 - first + 1, count))
    return found


def python_functions(text: str) -> list[tuple[str, int, int, int]]:
    """(qualified name, first line, length, parameters) from the syntax tree;
    a method is `Class.name`, a nested function `outer.inner`."""
    found = []

    def visit(node: ast.AST, prefix: str) -> None:
        for child in ast.iter_child_nodes(node):
            if isinstance(child, (ast.FunctionDef, ast.AsyncFunctionDef)):
                a = child.args
                names = [x.arg for x in a.posonlyargs + a.args + a.kwonlyargs]
                names += [x.arg for x in (a.vararg, a.kwarg) if x]
                count = len([x for x in names if x not in ("self", "cls")])
                found.append((prefix + child.name, child.lineno, child.end_lineno - child.lineno + 1, count))
                visit(child, f"{prefix}{child.name}.")
            elif isinstance(child, ast.ClassDef):
                visit(child, f"{prefix}{child.name}.")
            else:
                visit(child, prefix)

    visit(ast.parse(text), "")
    return found


# Named IIFE modules, `(function wireX() { ... })()`, are a file's closure,
# not a function anyone calls; they are not measured as functions.
IIFE = re.compile(r"\(\s*(?:async\s+)?function\s+(\w+)\s*\(")


class ParseError(Exception):
    pass


def functions(path: str, text: str) -> list[tuple[str, int, int, int]]:
    """(key, first line, length, parameters). The key is the name (Python:
    qualified); a second function of the same key in the file is `key#2`."""
    if path.endswith(".rs"):
        found = c_like_functions(text, "rs")
    elif path.endswith(".py"):
        found = python_functions(text)
    elif path.endswith(".js"):
        modules = set(IIFE.findall(text))
        found = [f for f in c_like_functions(text, "js") if f[0] not in modules]
    else:
        return []
    seen: dict[str, int] = {}
    keyed = []
    for name, first, length, params in sorted(found, key=lambda f: f[1]):
        seen[name] = seen.get(name, 0) + 1
        keyed.append((name if seen[name] == 1 else f"{name}#{seen[name]}", first, length, params))
    return keyed


# ------------------------------------------------------------ the checks


class Check(NamedTuple):
    key: str
    title: str
    ceiling: bool  # True: per-item ceilings; False: the total may not rise
    why: str
    unit: str = ""
    limit: int = 0  # a ceiling over lines: what a split is measured against


CHECKS = (
    Check("files_over_900_lines", f"Non-test source files over {FILE_LIMIT} lines", True,
          "a file this long holds several concerns; the 2026 size ceilings regrew because nothing checked them",
          "lines", FILE_LIMIT),
    Check("functions_over_120_lines", f"Non-test functions of {FUNCTION_LIMIT}+ lines", True,
          "central functions grow one feature branch at a time until nobody can review them whole",
          "lines", FUNCTION_LIMIT - 1),
    Check("functions_8plus_params", f"Non-test functions with {PARAM_LIMIT}+ parameters", True,
          "that many parameters is a missing type; callers pass them by position and swap them",
          "parameters"),
    Check("swallowed_errors", "Swallowed errors (empty catch, no-op .catch, except: pass)", False,
          "an error dropped where it happens is a failure that nobody, user or operator, ever sees"),
    Check("web_typeof_function_guards", 'web/assets `typeof X === "function"` guards', False,
          "all web scripts load together; a guard on a function that always exists hides load-order mistakes"),
    Check("web_raw_fetch_outside_api", "web/assets raw fetch( outside " + ", ".join(REQUEST_LAYER), False,
          "each hand-written request handles failure its own way; requests belong in the request layer"),
    Check("web_files_assigning_state", "Web files assigning to the shared `state`", False,
          "every file that writes `state` is one more place a key can change behind another file's back"),
    Check("legacy_compat_markers", "`legacy` / `compat` markers in source", False,
          "each marks an old path kept alive beside the new one; they should leave, not accumulate"),
    Check("todo_fixme_markers", "TODO / FIXME / XXX / HACK markers", False,
          "unfinished work belongs in an issue, where someone will see it, not in the source"),
    Check("rust_identity_prefix_literals", 'Server string literals with an identity prefix ("mb:", ...)', False,
          "credential kinds told apart by string prefix in many files; one type should own the prefixes"),
    Check("hub_struct_fields", "Fields of `Hub`", False,
          "Hub is already the god object every feature reaches into; new state belongs to a module"),
    Check("hub_mutex_fields", "Mutex / RwLock fields of `Hub`", False,
          "every lock on Hub needs a place in the documented lock order or it can deadlock"),
    Check("asset_registry_mismatch", "web/assets files missing from index.html or static_assets.rs", False,
          "an asset that is not registered in both places is not served, or served and never loaded"),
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


def measure(root: Path) -> dict[str, dict[str, int]]:
    """Every check as {item: number}; an item is a file, a function
    (`path::name`), a Hub field or an unregistered asset."""
    paths = tracked(root)
    hidden = private(root, paths)
    src = [p for p in paths if p.endswith(SOURCE_EXT) and not is_test(p) and p not in hidden and p != SELF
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
        count("legacy_compat_markers", p, len(LEGACY.findall(text[p])))
        count("todo_fixme_markers", p, len(TODO.findall(text[p])))
        if p.startswith("crates/server/src/"):
            count("rust_identity_prefix_literals", p, len(IDENTITY_PREFIX.findall(text[p])))
    for p in web:
        count("web_typeof_function_guards", p, len(TYPEOF_GUARD.findall(text[p])))
        if p.rsplit("/", 1)[-1] not in REQUEST_LAYER:
            count("web_raw_fetch_outside_api", p, len(re.findall(r"\bfetch\(", text[p])))
        if p.endswith(".js"):
            count("web_files_assigning_state", p, 1 if STATE_WRITE.search(text[p]) else 0)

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


def number(check: Check, items: dict[str, int]) -> int:
    """The ratchet number: how many items over the limit, or the total."""
    return len(items) if check.ceiling else sum(items.values())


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
        # Whitespace does not count: a move that respaces a line is a move.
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
    rose, moved, fell = compare(baseline, now, Tree(root, base))
    print(f"Against {ref} ({base[:12]}):")
    print(table(now, baseline, rose, moved, fell))
    report(rose, moved)
    if not rose:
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
            up, explained = compare_ceiling(check, base, cur, tree)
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


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--check", action="store_true",
                      help="exit 1 if a number rose, 3 if one fell or moved (re-record), 0 if exact")
    mode.add_argument("--write", action="store_true", help="re-record the baseline from this tree")
    mode.add_argument("--against", metavar="REF",
                      help="exit 1 if this branch raised the baseline of REF without the maintainer's word")
    parser.add_argument("--root", type=Path, default=ROOT, help=argparse.SUPPRESS)
    args = parser.parse_args(argv)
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
