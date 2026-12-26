#!/usr/bin/env python3
"""Facts about a change against its base: what it touches, which tests name each file, and what no test names.

  scripts/change-insight.py                       # working tree against origin/master
  scripts/change-insight.py --base REF --head REF # two commits, e.g. a merged pull request
  scripts/change-insight.py --json                # the same facts as JSON

It prints facts and never a lane or a recommendation: the agent chooses the
lane and writes its reason. The diff is taken from the
merge base of --base and the head, so commits that landed on the base since
the branch was cut are not counted. Without --head the head is the working
tree: staged, unstaged and untracked (not ignored) files.

A changed file listed under "Where it lives" on a feature page
(docs/dev/features/, read from the head, or from the working tree when the
head predates the pages) is reported with that page and the test files the
page names: the feature's own tests, ahead of the text matches; a page that
only uses another feature's file (`- also uses:`) is named after its owner.
A changed code file on no feature page is said so plainly; that is not an
error.

"Tests that name a file" is a text match over the test files: the test's
own name, the changed file's name, its Rust module path, or a DOM id, class
or function name that the diff adds or removes. It is not coverage: a match
says a test mentions the thing, not that it exercises the changed lines, and
a file no test names is a reason to test more, not less. Stdlib only; exits
0 whatever it finds, 2 when git or the base cannot be read.
"""
from __future__ import annotations

import argparse
import importlib.util
import json
import posixpath
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]

# --- the central paths ---------------------------------------------------------------------
# Paths whose change reaches past one feature, read from the repository
# (docs/code-map.md, ARCHITECTURE.md, CONTRIBUTING.md "Change expectations").
# Globs use the syntax of packaging/public-source-paths.txt. One row each:
# (glob, area, why it matters). Keep the table here, in one place.
CENTRAL = (
    # The wire: frames and types every client reads.
    ("crates/protocol/**", "protocol", "wire types shared by the server, the web and the kit"),
    ("docs/protocol-frames.json", "protocol", "the server frame list; a new frame is listed in four places (CONTRIBUTING.md)"),
    ("skill/agent-room/listen_frames.py", "protocol", "the kit's side of the frame list"),
    # WebSockets: long-lived connections and their credentials.
    ("crates/server/src/ws.rs", "websocket", "the room WebSocket: GET /ws, its credentials and the per-connection loop"),
    ("crates/server/src/ws/**", "websocket", "the room WebSocket's session side"),
    ("crates/server/src/audio_ws.rs", "websocket", "the /audio/ws call socket"),
    ("crates/server/src/routes/lobby.rs", "websocket", "the Lobby WebSocket (/lobby/ws)"),
    ("web/assets/socket.js", "websocket", "the browser's loca WebSocket and its frame dispatch (WEB_FRAME_HANDLING)"),
    # Who someone is and what they may do.
    ("crates/server/src/routes/access.rs", "auth", "the fences every route shares: credentials, membership and ban checks"),
    ("crates/server/src/routes/access/**", "auth", "door work for hidden locas"),
    ("crates/server/src/hub/sessions.rs", "auth", "minting, resolving, revoking and sweeping sessions"),
    ("crates/server/src/routes/sessions.rs", "auth", "the session routes"),
    ("crates/server/src/hub/authority.rs", "auth", "who holds rank: the Master's key, sessions, the Smasters"),
    ("crates/server/src/hub/identity.rs", "auth", "identity: one person, one identity"),
    ("crates/server/src/store/identity.rs", "auth", "stored identities and invites"),
    ("crates/server/src/hub/credentials.rs", "auth", "keys (credentials) a person holds"),
    ("crates/server/src/store/credentials.rs", "auth", "stored credentials"),
    ("crates/server/src/hub/keys.rs", "auth", "keys"),
    ("crates/server/src/routes/keys.rs", "auth", "key routes"),
    ("crates/server/src/store/keys.rs", "auth", "stored keys"),
    ("crates/server/src/hub/free_keys.rs", "auth", "free keys"),
    ("crates/server/src/hub/free_keys/**", "auth", "free keys"),
    ("crates/server/src/store/free_keys.rs", "auth", "stored free keys"),
    ("crates/server/src/hub/admission.rs", "auth", "admission to the Building"),
    ("crates/server/src/hub/admission/**", "auth", "admission to the Building"),
    ("crates/server/src/store/admission.rs", "auth", "stored admissions"),
    ("crates/server/src/routes/join.rs", "auth", "join requests"),
    ("crates/server/src/routes/membership.rs", "auth", "membership routes"),
    ("crates/server/src/store/smasters.rs", "auth", "the Smaster registry: who holds the second rank (no invariant tag)"),
    ("web/assets/session.js", "auth", "the page's session with the server"),
    ("skill/agent-room/credentials.py", "auth", "the kit's credential handling"),
    # The database.
    ("crates/server/src/store/schema.rs", "schema", "the schema the store opens with"),
    ("crates/server/src/store/migrations.rs", "schema", "upgrading an older database; needs forward migration and rollback evidence"),
    ("crates/server/src/store.rs", "schema", "Store::open runs the schema and every migration"),
    ("crates/server/src/store/rooms.rs", "schema", "ROOM_KEYED_TABLES: a new table with a room column is listed here"),
    # Entry points: what is served and how the server starts.
    ("crates/server/src/router.rs", "entry point", "every public route and the fences layered over them"),
    ("crates/server/src/routes/mod.rs", "entry point", "the route modules"),
    ("crates/server/src/main.rs", "entry point", "the server binary's start-up"),
    ("crates/server/src/routes/static_assets.rs", "entry point", "what the server serves; every web asset is registered here"),
    ("web/index.html", "entry point", "the page; every web asset is registered here too"),
    # Dependencies and toolchain.
    ("Cargo.toml", "dependencies", "the Rust workspace and its dependencies"),
    ("Cargo.lock", "dependencies", "locked Rust dependencies"),
    ("crates/*/Cargo.toml", "dependencies", "a crate's dependencies"),
    ("rust-toolchain.toml", "dependencies", "the Rust toolchain"),
    ("package.json", "dependencies", "the browser test dependencies"),
    ("package-lock.json", "dependencies", "locked browser test dependencies"),
    ("desktop/src-tauri/Cargo.toml", "dependencies", "the desktop app's dependencies"),
    # CI, gates and release.
    (".github/**", "ci and release", "public CI and release workflows"),
    ("Makefile", "ci and release", "the gate targets"),
    ("Dockerfile", "ci and release", "the production image"),
    ("scripts/check-release.sh", "ci and release", "release consistency checks"),
    ("scripts/require-release-workflows.sh", "ci and release", "the release's wait for CI"),
    ("scripts/version.sh", "ci and release", "the workspace version"),
    ("scripts/export-public-tree.py", "ci and release", "what reaches the public repository"),
    ("packaging/*-source-paths.txt", "ci and release", "which files are public and which private"),
    ("scripts/build-remote-agent-kit.sh", "ci and release", "the shipped agent kit ZIP"),
    ("scripts/build_skill_bundles.py", "ci and release", "the shipped skill bundles"),
    ("scripts/skill_bundle_files.py", "ci and release", "which files each skill bundle ships"),
    ("scripts/credential_scan.py", "ci and release", "the credential policy for bundles"),
    ("scripts/check-arch-ratchet.py", "ci and release", "the code-health ratchet"),
    ("scripts/arch-baseline.json", "ci and release", "the ratchet's baseline; a raise needs the maintainer's word"),
    ("scripts/gen-code-map.py", "ci and release", "the code map check"),
    # The written rules.
    ("ARCHITECTURE.md", "rules", "the invariants the code keeps"),
    ("PRINCIPLES.md", "rules", "product principles; changed only on the owner's word"),
    ("PRINCIPLES.tr.md", "rules", "product principles (Turkish); changed only on the owner's word"),
)

# Besides the table, a file is central when ARCHITECTURE.md names it the home
# of an invariant of one of these families (the ids the code map shows).
CENTRAL_FAMILIES = ("AUTH", "DATA", "SEC")

# Changed-file groups, first match wins; a test anywhere is in "tests".
GROUPS = (
    ("crates/protocol/", "protocol crate"),
    ("docs/protocol-frames.json", "protocol crate"),
    ("crates/", "server Rust"),
    ("Cargo.", "server Rust"),
    ("rust-toolchain.toml", "server Rust"),
    ("web/", "web assets"),
    ("skill/", "kit (skill/)"),
    ("adapters/", "kit (skill/)"),
    ("desktop/", "desktop"),
    ("packaging/", "packaging"),
    ("Dockerfile", "packaging"),
    (".dockerignore", "packaging"),
    ("docker-compose.yml", "packaging"),
    ("compose.dev.yml", "packaging"),
    ("scripts/", "scripts and CI"),
    (".github/", "scripts and CI"),
    ("Makefile", "scripts and CI"),
    ("package", "scripts and CI"),
    ("playwright.config.js", "scripts and CI"),
    ("docs/", "docs"),
)
CODE_EXT = (".rs", ".js", ".css", ".py", ".sh", ".html", ".cjs")
TOO_COMMON = 10  # a DOM token named by more test files than this says little
ROUTE_LINE = re.compile(r"\.route\(\s*\"")
TABLE_LINE = re.compile(r"CREATE TABLE", re.IGNORECASE)
INCLUDED = re.compile(r'include_(?:str|bytes)!\(\s*"([^"]+)"')


def load_script(name: str, module: str):
    spec = importlib.util.spec_from_file_location(module, Path(__file__).resolve().with_name(name))
    loaded = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(loaded)
    return loaded


EXPORT = load_script("export-public-tree.py", "export_public_tree")
FEATURE_MAP = load_script("check-feature-map.py", "check_feature_map")
CENTRAL_MATCHERS = [(EXPORT.compile_entry(glob), area, why) for glob, area, why in CENTRAL]


class InsightError(Exception):
    """Git or the base cannot be read (exit 2)."""


# --- pure functions ------------------------------------------------------------------------

def is_test(path: str) -> bool:
    parts = path.split("/")
    name = parts[-1]
    return ("tests" in parts[:-1] or "fixtures" in parts[:-1] or name == "tests.rs"
            or name.endswith("_tests.rs") or (name.startswith("test_") and name.endswith(".py"))
            or ".spec." in name)


def group_of(path: str) -> str:
    if is_test(path):
        return "tests"
    for prefix, group in GROUPS:
        if path.startswith(prefix):
            return group
    return "docs" if path.endswith(".md") else "other"


def central_hits(paths: list[str], renamed: dict[str, str] | None = None,
                 homes: dict[str, list[str]] | None = None) -> list[dict]:
    """Central files: by the table, or as the home of an AUTH, DATA or SEC invariant.

    A renamed or moved file is matched by its old name too (`renamed` maps
    new -> old); `homes` maps a path to its invariant ids.
    """
    renamed, homes = renamed or {}, homes or {}
    hits = []
    for path in paths:
        names = [path] + ([renamed[path]] if path in renamed else [])
        ids = sorted({i for name in names for i in homes.get(name, []) if i.split("-")[0] in CENTRAL_FAMILIES})
        row = next(((area, why) for name in names for match, area, why in CENTRAL_MATCHERS if match(name)), None)
        if row is None and not ids:
            continue
        area, why = row or ("invariant home", "")
        if ids:
            why = "; ".join(filter(None, [why, "home of " + ", ".join(ids) + " (ARCHITECTURE.md)"]))
        hit = {"path": path, "area": area, "why": why, "invariants": ids}
        if path in renamed:
            hit["old"] = renamed[path]
        hits.append(hit)
    return hits


def words(text: str) -> list[str]:
    return [w for w in re.split(r"[-_.\s]+", text.lower()) if w]


def stem_words(path: str) -> list[str]:
    """The name a test would use for a file: notes.js -> notes; hub/work/mod.rs -> work."""
    parts = path.split("/")
    stem = parts[-1].rsplit(".", 1)[0]
    if stem in ("mod", "lib", "main", "index") and len(parts) > 1:
        stem = parts[-2]
    return words(stem)


def parse_diff(text: str) -> dict[str, list[str]]:
    """`git diff -U0` output -> {path: added and removed lines, without the +/-}."""
    lines: dict[str, list[str]] = {}
    current, in_hunk = None, False
    for line in text.split("\n"):
        if line.startswith("diff --git "):
            current, in_hunk = None, False
        elif line.startswith("@@"):
            in_hunk = True
        elif in_hunk:
            if current is not None and line[:1] in ("+", "-"):
                lines[current].append(line[1:])
        elif line.startswith(("--- a/", "+++ b/")):
            current = line[6:]  # the new name wins; a deleted file keeps its old one
            lines.setdefault(current, [])
    return lines


DOM_JS = (
    re.compile(r"""\$\(\s*["']([A-Za-z][\w-]*)["']\s*\)"""),           # $("noteReader")
    re.compile(r"""getElementById\(\s*["']([A-Za-z][\w-]*)["']"""),
    re.compile(r"""\bid\s*=\s*["']([A-Za-z][\w-]*)["']"""),           # id="x", .id = "x"
    re.compile(r"""classList\.\w+\(\s*["']([A-Za-z][\w-]*)["']"""),
    re.compile(r"""\b(data-[a-z][\w-]*)"""),
    re.compile(r"""\bfunction\s+([A-Za-z_]\w{3,})"""),
)
CLASS_ATTR = re.compile(r"""(?:class|className)\s*=\s*["'`]([^"'`$]+)["'`]""")
SELECTOR = re.compile(r"(?<![\w-])[#.]([A-Za-z][\w-]*)")


def dom_tokens(path: str, lines: list[str]) -> list[str]:
    """DOM ids, classes, data attributes and function names a web diff adds or removes."""
    found: set[str] = set()
    for line in lines:
        if path.endswith(".css"):
            # Only selector text: before a `{`, or a selector line that ends in `,`.
            if "{" in line or line.rstrip().endswith(","):
                found.update(SELECTOR.findall(line.split("{", 1)[0]))
            continue
        for pattern in DOM_JS:
            found.update(pattern.findall(line))
        for classes in CLASS_ATTR.findall(line):
            found.update(c for c in classes.split() if re.fullmatch(r"[A-Za-z][\w-]*", c))
        for selector in re.findall(r"""querySelector(?:All)?\(\s*["'`]([^"'`]+)""", line):
            found.update(SELECTOR.findall(selector))
    return sorted(t for t in found if len(t) >= 3)


def mentions(text: str, token: str) -> bool:
    return re.search(r"(?<![\w-])" + re.escape(token) + r"(?![\w-])", text) is not None


def module_use(path: str, module: str) -> str:
    """A regex for code that uses the module: `notes::` in Rust, `import notes` in Python."""
    name = re.escape(module)
    if path.endswith(".rs"):
        return rf"\b{name}::"
    if path.endswith(".py"):
        return rf"\b(?:import|from)\s+{name}\b"
    return r"(?!)"


def compiled_in(sources: dict[str, str]) -> set[str]:
    """The files Rust `sources` compile in (include_str!, include_bytes!), as repository paths.
    They are product whatever their extension: CHANGELOG.md is the page's release notes."""
    return {posixpath.normpath(posixpath.join(posixpath.dirname(path), target))
            for path, text in sources.items() for target in INCLUDED.findall(text)}


def tests_naming(path: str, tokens: list[str], corpus: dict[str, str]) -> tuple[dict[str, list[str]], list[str]]:
    """Test files that name `path`, each with why; and the tokens left out as too common."""
    found: dict[str, list[str]] = {}
    stem = stem_words(path)
    name = path.rsplit("/", 1)[-1]
    module = "_".join(stem)
    for test, text in corpus.items():
        reasons = []
        test_words = words(test.rsplit("/", 1)[-1])
        if stem and any(test_words[i:i + len(stem)] == stem for i in range(len(test_words))):
            reasons.append("test name")
        if mentions(text, name):
            reasons.append(f"mentions {name}")
        elif module and re.search(module_use(path, module), text):
            reasons.append(f"uses module {module}")
        if reasons:
            found[test] = reasons
    common = []
    for token in tokens:
        hits = [test for test, text in corpus.items() if mentions(text, token)]
        if len(hits) > TOO_COMMON:
            common.append(token)
            continue
        for test in hits:
            found.setdefault(test, []).append(f"mentions {token}")
    return dict(sorted(found.items())), common


def feature_pages(pages: dict[str, str], top: set[str]) -> dict[str, dict[str, list[str]]]:
    """{page: {"lives", "also", "tests"}}: the files under "Where it lives", those on its
    `- also uses:` lines (another feature's files), and the test files under "How to drive it"
    (check-feature-map.py `tests_in`: browser specs, kit and Rust tests)."""
    found = {}
    for page, text in sorted(pages.items()):
        parts = FEATURE_MAP.sections(text)
        lives, also = FEATURE_MAP.where_it_lives(parts.get("Where it lives", ""), top)
        found[page] = {
            "lives": lives, "also": also,
            "tests": FEATURE_MAP.tests_in(parts.get("How to drive it in a test", ""), top)}
    return found


def features_of(paths: list[str], pages: dict[str, dict[str, list[str]]]) -> dict[str, list[dict]]:
    """{changed path: [{"page", "tests", "also"}]} for the paths some page lists under "Where
    it lives"; `also` marks a page that only uses another feature's file."""
    found = {}
    own = {page: info.get("lives", []) for page, info in pages.items()}
    for path in paths:
        used = [page for page, info in pages.items()
                if any(FEATURE_MAP.lists(entry, path) for entry in info.get("also", []))]
        hits = [{"page": page, "tests": pages[page]["tests"], "also": also}
                for also, named in ((False, FEATURE_MAP.owners(path, own)), (True, used)) for page in named]
        if hits:
            found[path] = hits
    return found


def classify_new(paths: list[str], allow_text: str, deny_text: str) -> dict[str, str]:
    allow = EXPORT.parse_list(allow_text, EXPORT.ALLOW)
    deny = EXPORT.parse_list(deny_text, EXPORT.DENY)
    classes = {}
    for path in paths:
        if any(match(path) for _entry, match in deny):
            classes[path] = "private"
        elif any(match(path) for _entry, match in allow):
            classes[path] = "public"
        else:
            classes[path] = "unclassified"
    return classes


def web_features(paths: list[str], terms: dict) -> list[str]:
    feature_of = {stem: group["feature"] for group in terms.get("web_features", []) for stem in group["stems"]}
    found = set()
    for path in paths:
        if path.startswith("web/assets/") and not is_test(path):
            stem = path.rsplit("/", 1)[-1].rsplit(".", 1)[0]
            found.add(feature_of.get(stem, f"(no feature group: {stem})"))
    return sorted(found)


def server_modules(paths: list[str]) -> list[str]:
    found = set()
    for path in paths:
        if path.startswith("crates/server/src/") and path.endswith(".rs") and not is_test(path):
            found.add("_".join(stem_words(path)))
    return sorted(found)


def facts(report: dict) -> list[str]:
    """The neutral closing list. It names what is there; it never names a lane."""
    size = report["size"]
    groups = report["groups"]
    central = report["central"]
    unmapped = report["unmapped"]
    unclassified = [p for p, c in report["new_files"].items() if c == "unclassified"]
    lines = [
        f"{size['files']} file(s) changed, +{size['added']} -{size['removed']} lines "
        f"({size['code_lines']} of them in non-test code)",
        "groups touched: " + (", ".join(f"{g} ({len(p)})" for g, p in groups.items()) or "none"),
        "central paths touched: " + (", ".join(sorted({h['area'] for h in central})) or "none")
        + (f" ({len(central)} file(s))" if central else ""),
        "changed code files on no feature page (docs/dev/features/): " + str(len(report.get("no_feature_page", []))),
        "web features touched: " + ("; ".join(report["web_features"]) or "none"),
        "server modules touched: " + (", ".join(report["server_modules"]) or "none"),
        "invariants whose home changed (ARCHITECTURE.md): " + (", ".join(report["invariants"]) or "none"),
        f"route lines added or removed: {report['route_lines']}; CREATE TABLE lines added or removed: {report['table_lines']}",
        f"new files: {len(report['new_files'])}; not classified in packaging/*-source-paths.txt: {len(unclassified)}",
        f"test files changed or added: {len(groups.get('tests', []))}",
        f"changed code or compiled-in files no test names: {len(unmapped)}" + (f" ({', '.join(unmapped)})" if unmapped else ""),
    ]
    return lines


# --- reading the repository ----------------------------------------------------------------

def git(*args: str, data: bytes | None = None) -> str:
    try:
        done = subprocess.run(["git", "-C", str(ROOT), *args], input=data, capture_output=True, check=False)
    except OSError as error:
        raise InsightError(f"cannot run git: {error}") from error
    if done.returncode != 0:
        raise InsightError(f"git {' '.join(args)}: {done.stderr.decode(errors='replace').strip()}")
    return done.stdout.decode("utf-8", errors="replace")


class Tree:
    """The head side of the diff: a commit, or the working tree when `head` is None."""

    def __init__(self, base: str, head: str | None):
        self.head = head
        self.merge_base = git("merge-base", base, head or "HEAD").strip()
        self.range = [self.merge_base] + ([head] if head else [])

    def files(self) -> list[str]:
        if self.head:
            return git("ls-tree", "-r", "--name-only", "-z", self.head).split("\0")[:-1]
        listed = git("ls-files", "-z", "--cached", "--others", "--exclude-standard").split("\0")[:-1]
        return [p for p in listed if (ROOT / p).is_file()]

    def untracked(self) -> list[str]:
        return [] if self.head else git("ls-files", "-z", "--others", "--exclude-standard").split("\0")[:-1]

    def read(self, paths: list[str]) -> dict[str, str]:
        if not self.head:
            return {p: (ROOT / p).read_text(encoding="utf-8", errors="replace") for p in paths if (ROOT / p).is_file()}
        query = "".join(f"{self.head}:{p}\n" for p in paths).encode()
        raw = subprocess.run(["git", "-C", str(ROOT), "cat-file", "--batch"], input=query,
                             capture_output=True, check=True).stdout
        texts, at = {}, 0
        for path in paths:
            end = raw.index(b"\n", at)
            header = raw[at:end].split()
            if header[-1] == b"missing":
                at = end + 1
                continue
            size = int(header[2])
            texts[path] = raw[end + 1:end + 1 + size].decode("utf-8", errors="replace")
            at = end + 1 + size + 1
        return texts


def parse_name_status(text: str) -> tuple[dict[str, str], dict[str, str]]:
    """`git diff --name-status -z` -> {path: letter} and {new path: old path} for renames and copies."""
    fields = text.split("\0")[:-1]
    status: dict[str, str] = {}
    renamed: dict[str, str] = {}
    i = 0
    while i < len(fields):
        letter = fields[i][0]
        if letter in "RC":
            renamed[fields[i + 2]] = fields[i + 1]
            status[fields[i + 2]] = letter
            i += 3
        else:
            status[fields[i + 1]] = letter
            i += 2
    return status, renamed


def parse_numstat(text: str) -> dict[str, tuple[int, int]]:
    """`git diff --numstat -z` -> {path: (added, removed)}; a rename is keyed by its new path."""
    fields = text.split("\0")
    sizes: dict[str, tuple[int, int]] = {}
    i = 0
    while i < len(fields):
        if not fields[i]:
            i += 1
            continue
        added, removed, path = fields[i].split("\t", 2)
        if path:
            i += 1
        else:  # a rename or copy: the old and the new path follow as their own fields
            path = fields[i + 2]
            i += 3
        sizes[path] = (int(added) if added.isdigit() else 0, int(removed) if removed.isdigit() else 0)
    return sizes


def changes(tree: Tree) -> tuple[dict[str, str], dict[str, str], dict[str, tuple[int, int]], dict[str, list[str]]]:
    """{path: status letter}, {new: old} renames, {path: (added, removed)} and {path: changed lines}."""
    status, renamed = parse_name_status(git("diff", "--name-status", "-z", "-M", *tree.range))
    sizes = parse_numstat(git("diff", "--numstat", "-z", "-M", *tree.range))
    lines = parse_diff(git("diff", "-U0", "-M", *tree.range))
    for path, text in tree.read(tree.untracked()).items():
        status[path] = "A"
        lines[path] = text.split("\n")
        sizes[path] = (text.count("\n"), 0)
    return dict(sorted(status.items())), renamed, sizes, lines


def page_texts(tree: Tree, all_files: list[str]) -> tuple[dict[str, str], set[str]]:
    """The feature pages of the head, or of the working tree when the head has none
    (a commit from before the pages), and the top-level names of that tree."""
    def is_page(path: str) -> bool:
        return path.startswith(FEATURE_MAP.FEATURES + "/") and path.endswith(".md") and not path.endswith("/README.md")
    listed = [p for p in all_files if is_page(p)]
    if listed or not tree.head:
        return tree.read(listed), {p.split("/", 1)[0] for p in all_files}
    here = Tree("HEAD", None)
    files = here.files()
    return here.read([p for p in files if is_page(p)]), {p.split("/", 1)[0] for p in files}


def invariant_homes(paths: list[str]) -> dict[str, list[str]]:
    """{path: invariant ids} for the paths ARCHITECTURE.md names as homes, as the code map shows them."""
    return load_script("gen-code-map.py", "gen_code_map").invariant_homes(ROOT, set(paths))


def build(base: str, head: str | None) -> dict:
    tree = Tree(base, head)
    status, renamed, sizes, lines = changes(tree)
    paths = list(status)
    present = [p for p in paths if status[p] != "D"]
    homes = invariant_homes(paths + list(renamed.values()))
    all_files = tree.files()
    corpus = tree.read([p for p in all_files if is_test(p) and p.endswith((".rs", ".js", ".py"))
                        and "fixtures" not in p.split("/")])
    product = compiled_in(tree.read([p for p in all_files if p.startswith("crates/") and "/src/" in p
                                     and p.endswith(".rs") and not is_test(p)]))
    named, common, unmapped = {}, {}, []
    for path in present:
        if is_test(path) or not (path.endswith(CODE_EXT) or path in product):
            continue
        tokens = dom_tokens(path, lines.get(path, [])) if path.startswith("web/") else []
        named[path], common[path] = tests_naming(path, tokens, corpus)
        if not named[path]:
            unmapped.append(path)
    texts = tree.read(["docs/code-terms.json", EXPORT.ALLOW, EXPORT.DENY])
    pages = feature_pages(*page_texts(tree, all_files))
    features = features_of(present, pages)
    code_present = [p for p in present if not is_test(p) and p.endswith(CODE_EXT)]
    groups: dict[str, list[str]] = {}
    for path in paths:
        groups.setdefault(group_of(path), []).append(path)
    server_lines = [line for p, ls in lines.items() if p.startswith("crates/") for line in ls]
    code = [p for p in paths if not is_test(p) and p.endswith(CODE_EXT)]
    return {
        "base": base, "merge_base": tree.merge_base, "head": head or "working tree",
        "status": status,
        "size": {"files": len(paths), "added": sum(a for a, _ in sizes.values()),
                 "removed": sum(r for _, r in sizes.values()),
                 "code_lines": sum(sum(sizes.get(p, (0, 0))) for p in code)},
        "groups": dict(sorted(groups.items())),
        "renamed": renamed,
        "central": central_hits(paths, renamed, homes),
        "web_features": web_features(present, json.loads(texts.get("docs/code-terms.json", "{}"))),
        "server_modules": server_modules(paths),
        "invariants": sorted({f"{i} ({p})" for p, ids in homes.items() for i in ids}),
        "route_lines": sum(1 for line in server_lines if ROUTE_LINE.search(line)),
        "table_lines": sum(1 for line in server_lines if TABLE_LINE.search(line)),
        "features": features,
        "no_feature_page": [p for p in code_present if p not in features],
        "tests_naming": named, "too_common_tokens": {p: c for p, c in common.items() if c},
        "unmapped": unmapped,
        "new_files": classify_new([p for p in paths if status[p] in "ARC"],
                                  texts.get(EXPORT.ALLOW, ""), texts.get(EXPORT.DENY, "")),
    }


# --- the report ----------------------------------------------------------------------------

def render_features(report: dict) -> list[str]:
    out = ["", "Feature pages that list each changed file (docs/dev/features/, \"Where it lives\"):"]
    for path, hits in report["features"].items():
        for hit in hits:
            out.append(f"  {path}: {hit['page']}" + (" (also uses it)" if hit.get("also") else ""))
            out.append("    the feature's own tests: " + (", ".join(hit["tests"]) or "the page names none"))
    out += [f"  {p}: on no feature page" for p in report["no_feature_page"]]
    if not report["features"] and not report["no_feature_page"]:
        out.append("  none")
    return out


def render(report: dict) -> str:
    out = [f"Change insight: {report['head']} against {report['base']} "
           f"(merge base {report['merge_base'][:12]})", ""]
    out.append("Changed files by group:")
    for group, paths in report["groups"].items():
        out.append(f"  {group}:")
        out.extend(f"    {report['status'][p]} {report['renamed'][p] + ' -> ' if p in report['renamed'] else ''}{p}"
                   for p in paths)
    out += ["", "Central paths touched:"]
    out += [f"  {h['old'] + ' -> ' if 'old' in h else ''}{h['path']} [{h['area']}]: {h['why']}"
            for h in report["central"]] or ["  none"]
    out += render_features(report)
    out += ["", "Tests that name each changed code or compiled-in file (a text match, not coverage):"]
    for path, tests in report["tests_naming"].items():
        out.append(f"  {path}: " + ("no test names it" if not tests else f"{len(tests)} test file(s)"))
        out.extend(f"    {t} ({'; '.join(why)})" for t, why in tests.items())
        if report["too_common_tokens"].get(path):
            out.append(f"    left out, named by more than {TOO_COMMON} test files: "
                       + ", ".join(report["too_common_tokens"][path]))
    out += ["", "Changed code or compiled-in files no test names (a reason to test more, not less):"]
    out += [f"  {p}" for p in report["unmapped"]] or ["  none"]
    out += ["", "New files and their export class (packaging/*-source-paths.txt):"]
    out += [f"  {c}: {p}" for p, c in report["new_files"].items()] or ["  none"]
    out += ["", "Facts for choosing a lane (the agent chooses and writes why):"]
    out += [f"  - {line}" for line in facts(report)]
    return "\n".join(out)


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("--base", default="origin/master", help="the target branch (default origin/master)")
    parser.add_argument("--head", help="a commit to compare instead of the working tree")
    parser.add_argument("--json", action="store_true", help="print the facts as JSON")
    args = parser.parse_args(argv)
    try:
        report = build(args.base, args.head)
    except InsightError as error:
        print(f"change-insight: {error}", file=sys.stderr)
        return 2
    report["facts"] = facts(report)
    print(json.dumps(report, indent=2) if args.json else render(report))
    return 0


if __name__ == "__main__":
    sys.exit(main())
