"""The code-health ratchet's lexer: code with comments and strings blanked, and each function's span.

scripts/check-arch-ratchet.py counts; this file only reads code. Rust and JS:
braces are matched after comments, strings and JS regex literals are
blanked out (newlines kept). Python: the `ast` module, exact. Function
length is lines from the declaration to the closing line. Stdlib only.
"""

from __future__ import annotations

import ast
import functools
import re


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


@functools.lru_cache(maxsize=None)
def blank_comments_and_strings(text: str, lang: str) -> str:
    """Comments, string contents and (JS) regex literals become spaces;
    newlines stay, so line numbers do not move. Kept per text: the function
    table and the kind and branch counts read the same files."""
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
