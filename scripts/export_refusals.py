"""What no exported file may hold: a NUL or invalid UTF-8 in a text file, a fake or annotated image, a leftover private marker.

Loaded by path by scripts/export-public-tree.py (it refuses the export) and
the release's leak check (it blocks), for every exported file.

The public tree is an allowlist of whole files; nothing inside a file is
ever cut out. An earlier design hid maintainer text between marker comments
and stripped it at export, and three reviews found spellings that published
the text (smart dashes, a NUL byte, UTF-16). So a marker now does nothing,
and a leftover or habitual one stops the release instead of being trusted.

Encoding, fail closed. A file is binary only when packaging/export-file-types.txt
(TYPES_FILE, read at the exported commit and passed in as `types`) lists its
extension and its first bytes are that type's magic; an image that carries
text metadata chunks is refused, and one whose bytes are not its type is
read as text. Every other file is text: a NUL byte or a byte sequence that
is not UTF-8 refuses it (a listed text-exception may be not UTF-8). The rest
of the file is still read, undecodable bytes replaced, so one bad byte never
switches the other rules off.

Leftover markers. Nothing is stripped any more, so this rule only has to
catch the habit: the short forms a person types to mean the old marker. The
text is read as a person reads it (NFKC; format characters, combining marks
and filler letters removed; every dash and minus a "-", angle-bracket
look-alikes and HTML entities a "<" or ">"; a comment may run over lines and
blank lines). Refused: an HTML comment `<!-- … -->` (or a bogus `<! … >`, or
one never closed, read to the end of its line) whose whole content is at
most three words, one of them, or two or three joined by one or two other
characters, within two edits of the word; a line that is only that word and
a closing `-->`; and a line that starts with a bare `!--` or `<--` followed
by such content. Ordinary comments, Mermaid and prose arrows, a decrement,
a regex's `(?<!`, CDATA and conditional comments pass.

Where the line is drawn: longer comments that mention the word ("this
section is private and internal"), the word spelt out in single letters,
three or more edits, look-alikes outside the maps, and the idea in other
words pass. They are not the habitual marker, and since markers do nothing,
such text is simply published as text, like any other.
"""
import html
from pathlib import Path
import re
import unicodedata

WORD = "private"
CAP = 4000
TYPES_FILE = "packaging/export-file-types.txt"
TEXT_METADATA = (b"tEXt", b"iTXt", b"zTXt", b"eXIf")
DASHES = {0x2212: "-", 0x2043: "-", 0x2E3A: "-", 0x2E3B: "-", 0x30FC: "-", 0xFF70: "-"}
ANGLES = {0x2039: "<", 0x203A: ">", 0x3008: "<", 0x3009: ">", 0x27E8: "<", 0x27E9: ">", 0x2329: "<",
          0x232A: ">", 0x276E: "<", 0x276F: ">", 0x00AB: "<", 0x00BB: ">", 0x02C2: "<", 0x02C3: ">",
          0x1438: "<", 0x1433: ">", 0x01C3: "!", 0x00A1: "!"}
FILLERS = {0x115F, 0x1160, 0x3164, 0xFFA0, 0x2800}
OPEN = re.compile(r"<\s*!")
CLOSE = re.compile(r"-\s*-\s*>")
BARE = re.compile(r"(?m)^[ \t]*(?:!\s*-\s*-|<\s*-\s*-)")
# Real words a short comment may hold that are within two edits of the word.
ALLOWED = {"privacy", "primate", "pirate", "prate", "privet", "privates"}
MAX_WORDS = 3


def load_types(text):
    """{"binary": {".ext": magic bytes}, "exceptions": {path: reason}} from TYPES_FILE's text."""
    types = {"binary": {}, "exceptions": {}}
    for line in (text or "").splitlines():
        parts = line.split(None, 2)
        if not parts or parts[0].startswith("#"):
            continue
        if len(parts) < 3:
            raise ValueError(f"{TYPES_FILE}: every entry needs a reason: {line.strip()}")
        if parts[0] == "text-exception":
            types["exceptions"][parts[1]] = parts[2]
        else:
            types["binary"][parts[0].lower()] = bytes.fromhex(parts[1])
    return types


def _extension(path):
    name = path.rsplit("/", 1)[-1].lower()
    return name[name.rfind("."):] if "." in name else ""


def is_binary(path, data, types):
    """A listed binary type whose first bytes are its magic."""
    magic = types["binary"].get(_extension(path))
    return magic is not None and data.startswith(magic)


_ASCII_SPACES = re.compile(r"[\t\v\f\r]")
_CHANGEABLE = re.compile(r"[^\x00-\x7f]|[\t\v\f\r]")
_REPLACED = {}


def _replacement(match):
    c = match.group(0)
    if c not in _REPLACED:
        mapped = _mapped(c)
        _REPLACED[c] = "" if mapped is None else mapped
    return _REPLACED[c]


def _mapped(c):
    """What one character becomes when the text is read: itself, a replacement, or nothing (None)."""
    code, cat = ord(c), unicodedata.category(c)
    if c == "\n" or cat in ("Zl", "Zp"):
        return "\n"
    if c.isspace() or cat in ("Zs",):
        return " "
    if cat in ("Cf", "Mn", "Me") or code in FILLERS:
        return None
    if cat == "Pd" or code in DASHES:
        return "-"
    return ANGLES.get(code, c)


def readable(text):
    """The text as a person reads it: look-alikes folded, invisible characters gone, spaces kept."""
    if "&" in text:
        text = html.unescape(text)
    if text.isascii():
        return _ASCII_SPACES.sub(" ", text) if _ASCII_SPACES.search(text) else text
    text = unicodedata.normalize("NFKC", text)
    # Only the characters that may change are visited: everything but plain ASCII, and ASCII spaces.
    return _CHANGEABLE.sub(_replacement, text)


def fold(text):
    """Lower case a-z for letters, accents dropped; every other character kept as it is."""
    if text.isascii():
        return text.lower()
    out = []
    for c in unicodedata.normalize("NFKD", text.casefold()):
        if c.isascii():
            out.append(c)
        elif not unicodedata.combining(c):
            out.append("_")
    return "".join(out)


def _distance(a, b):
    row = list(range(len(b) + 1))
    for i, x in enumerate(a, 1):
        previous, row[0] = row[0], i
        for j, y in enumerate(b, 1):
            previous, row[j] = row[j], min(row[j] + 1, row[j - 1] + 1, previous + (x != y))
    return row[-1]


def is_marker_content(text, most=2):
    """At most MAX_WORDS words, one of them (or two or three joined by one or two characters) within `most`
    edits of the word, and not a real word like "privacy"."""
    runs = [(m.group(0), m.start(), m.end()) for m in re.finditer(r"[a-z]+", fold(text))]
    if not runs or len(runs) > MAX_WORDS:
        return False
    for i in range(len(runs)):
        joined = runs[i][0]
        for k in range(i, len(runs)):
            if k > i:
                if runs[k][1] - runs[k - 1][2] > 2:
                    break
                joined += runs[k][0]
            if joined not in ALLOWED and abs(len(joined) - len(WORD)) <= most and _distance(joined, WORD) <= most:
                return True
    return False


def marker_like(text):
    """Line numbers of the leftover private markers in the text."""
    t = readable(text)
    hits = set()

    def line_of(pos):
        return t.count("\n", 0, pos) + 1

    for m in OPEN.finditer(t):
        if t[max(0, m.start() - 2):m.start()] == "(?":  # a regex's lookbehind, `(?<!`
            continue
        rest = t[m.end():m.end() + CAP]
        if re.match(r"\s*\[", rest):  # CDATA or a conditional comment
            continue
        if re.match(r"\s*-", rest):
            close, after = CLOSE.search(rest), OPEN.search(rest)
            if close and not (after and after.start() < close.start()):
                body = rest[:close.start()]
            else:  # never closed before the next opening: its first line with words
                body = rest.lstrip(" \n-").split("\n", 1)[0]
        else:  # a bogus comment, `<!x … >`, to the next `>` on its line
            body = re.match(r"[^>\n]*", rest).group(0)
        if is_marker_content(body):
            hits.add(line_of(m.start()))
    for m in BARE.finditer(t):
        rest = t[m.end():m.end() + CAP]
        close = CLOSE.search(rest)
        body = rest[:close.start()] if close and "\n" not in rest[:close.start()] else rest.split("\n", 1)[0]
        if is_marker_content(body):
            hits.add(line_of(m.start()))
    offset = 0
    for number, line in enumerate(t.split("\n"), 1):
        closes = list(CLOSE.finditer(line))
        close = closes[-1] if closes else None
        if close:
            # A line that is only the word and a closing `-->`: what is left of a marker.
            word = re.sub(r"[\s/!<>\-_.`]", "", line[:close.start()])
            if word and word.isalpha() and is_marker_content(word):
                hits.add(number)
        offset += len(line) + 1
    return sorted(hits)


def _reads_word(segment):
    w = re.sub(r"[^a-z]", "", fold(unicodedata.normalize("NFKC", segment)))
    return w == WORD or (len(WORD) - 1 <= len(w) <= len(WORD) + 1 and _distance(w, WORD) <= 1)


def private_name(path):
    """True when a path follows the maintainers' private conventions: a file named `X.private.EXT` (the
    dot-separated segment before the extension, or the extension itself, reads "private": case, accents and
    look-alikes folded, one edit allowed), or anything under `scripts/maintainers/`.

    Ordinary names that contain the word pass (`private-rooms.md`, `hub/private.rs`): Loca has private
    rooms. A folder named `private` passes too: the convention was never a folder.
    """
    parts = path.split("/")
    if len(parts) > 2 and parts[0] == "scripts" and parts[1].casefold() == "maintainers":
        return True
    segments = parts[-1].split(".")
    return len(segments) >= 2 and (_reads_word(segments[-1]) or (len(segments) >= 3 and _reads_word(segments[-2])))


# The registered PNG chunks an image may carry; text chunks are refused, and so is any other.
PNG_CHUNKS = {"IHDR", "PLTE", "IDAT", "IEND", "tRNS", "cHRM", "gAMA", "iCCP", "sBIT", "sRGB", "cICP", "mDCV",
              "cLLI", "bKGD", "hIST", "pHYs", "sPLT", "tIME", "acTL", "fcTL", "fdAT"}


def png_problems(data):
    """Walk a PNG's chunk list: text, unregistered or malformed chunks, and bytes after IEND."""
    pos, problems = 8, []
    while True:
        if pos + 12 > len(data):
            return problems + ["a PNG that ends without its IEND chunk"]
        length = int.from_bytes(data[pos:pos + 4], "big")
        kind = data[pos + 4:pos + 8].decode("latin-1")
        if kind.encode() in TEXT_METADATA:
            problems.append(f"an image carrying text metadata ({kind}): strip it before it is published")
        elif kind not in PNG_CHUNKS:
            problems.append(f"an image with an unregistered chunk ({kind!r}): strip it before it is published")
        pos += 12 + length
        if kind == "IEND":
            break
    if pos != len(data):
        problems.append("an image with data after its end (IEND): strip it before it is published")
    return problems


def refusals(path, data, types):
    """[(line, reason)] for one exported file; empty when it may be published."""
    if is_binary(path, data, types):
        if data.startswith(b"\x89PNG\r\n\x1a\n"):
            return [(1, problem) for problem in png_problems(data)]
        # Other image types hold PNGs inside (ICO, ICNS): their text chunks by name.
        carried = [tag.decode() for tag in TEXT_METADATA if tag in data]
        return [(1, f"an image carrying text metadata ({', '.join(carried)}): strip it before it is "
                    "published")] if carried else []
    found = []
    if _extension(path) in types["binary"]:
        found.append((1, f"a {_extension(path)} file whose bytes are not that type: it is read as text"))
    if b"\0" in data:
        found.append((data.count(b"\n", 0, data.index(b"\0")) + 1,
                      f"a NUL byte: a binary type not in {TYPES_FILE}, or a broken text file"))
    try:
        text = data.decode("utf-8")
    except UnicodeDecodeError as error:
        if path not in types["exceptions"]:
            found.append((data.count(b"\n", 0, error.start) + 1,
                          f"a text file that is not valid UTF-8 (not a text-exception in {TYPES_FILE})"))
        text = data.decode("utf-8", "replace")
    text = text.replace("\0", "")
    found += [(line, "a leftover private marker (a short comment around the word): markers no longer hide "
                     "anything; delete it, and put text with no public reader in a .private.md file beside "
                     "this one") for line in marker_like(text)]
    return sorted(set(found))


def check_tree(repo):
    """Problems of the tracked files of a working tree that would be published: every refusal above, plus
    a script test in scripts/ (where nothing runs it). In the maintainers' tree, their private files are
    left out (the private list); the export refuses the rest of what they could leak."""
    import importlib.util
    import subprocess
    from pathlib import Path as _Path
    repo = _Path(repo)
    spec = importlib.util.spec_from_file_location("export_public_tree", _Path(__file__).with_name("export-public-tree.py"))
    export_tree = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(export_tree)
    deny_file = repo / "packaging" / "private-source-paths.txt"
    deny = export_tree.parse_list(deny_file.read_text(), "deny") if deny_file.is_file() else []
    table = repo / TYPES_FILE
    types = load_types(table.read_text() if table.is_file() else "")
    tracked = subprocess.run(["git", "-C", str(repo), "ls-files", "-z"], capture_output=True, check=True).stdout
    problems = []
    for path in sorted(p for p in tracked.decode("utf-8").split("\0") if p):
        if any(match(path) for _entry, match in deny) or not (repo / path).is_file():
            continue
        if private_name(path):
            problems.append(f"{path}: a name the maintainers' conventions keep private (X.private.md, scripts/maintainers/)")
        if re.fullmatch(r"scripts/test_[^/]*\.py", path):
            problems.append(f"{path}: a script test in scripts/ is run by nothing; put it in skill/agent-room/tests/")
        problems += [f"{path}:{line}: {reason}" for line, reason in refusals(path, (repo / path).read_bytes(), types)]
    return problems


if __name__ == "__main__":
    import sys
    if sys.argv[1:] != ["--check"]:
        sys.exit("usage: export_refusals.py --check   # the tracked files of this tree, as the export would refuse them")
    found = check_tree(Path(__file__).resolve().parents[1])
    for item in found:
        print(item)
    print(f"export refusals: {len(found)} problem(s)")
    sys.exit(1 if found else 0)
