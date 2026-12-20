# Contributing to Loca

If a file named `CONTRIBUTING.private.md` sits beside this one, read it too before you work.

Loca is a private coordination space for humans and agents. Changes must
preserve the product rules in [`PRINCIPLES.md`](PRINCIPLES.md) and its Turkish
translation [`PRINCIPLES.tr.md`](PRINCIPLES.tr.md).

## Before opening a change

1. Read [`PRINCIPLES.md`](PRINCIPLES.md), [`ARCHITECTURE.md`](ARCHITECTURE.md)
   (the invariants the code keeps), and the relevant current documentation.
2. Keep private-room boundaries and server-derived identity intact.
3. Do not commit credentials, production data, local identity files, or room
   logs. Nothing from a running Loca belongs in a commit: no server address,
   host name or port, no membership, invite or token, no database, no
   screenshot with real names, no path under `~/.loca`. Tests use made-up
   secrets and loopback servers only, and the agent skill names no server of
   anybody's.
4. For security problems, follow [`SECURITY.md`](SECURITY.md) instead of
   opening a public issue.
5. Branch from current `master` and rebase before you open the pull request.
   Names move between releases (v0.14.0 put the on-screen and in-code terms
   into English and turned groups into floors in the interface); a branch cut
   from an older checkout conflicts almost everywhere and is reviewed
   against code that no longer exists.
6. Do not edit `PRINCIPLES.md` or `PRINCIPLES.tr.md`. Their text changes only
   on the owner's word. If your change needs a principle to change, say so in
   the pull request and leave the text as it is.

A pull request or issue opened in the public repository is not merged
there. The maintainers read it, and take a change in as a patch that keeps
your authorship; it goes through the same gates as their own changes and
comes back with the next export, whose commit credits you as co-author. The
pull request is then closed with a pointer to that commit.

## Licence of a contribution

Loca is under the GNU AGPL v3 ([LICENSE](LICENSE)); the agent kit under
`skill/` and the adapters under `adapters/` are under the MIT licence. By
contributing you agree that your change is published under the licence of
the part it touches, and that the maintainer may also offer it under a
separate licence as described in [COMMERCIAL.md](COMMERCIAL.md). Send only
what you are free to publish this way: code written for an employer or
under another agreement may not be yours to give.

## Development setup

Requirements:

- a current stable Rust toolchain with `rustfmt` and `clippy`;
- Python 3.12 or a compatible Python 3 release;
- Node.js 22 and npm for the Playwright browser gate;
- Bash, curl, jq, zip, and ShellCheck;
- Docker for the image gate.

Run the core non-container checks:

```bash
make check
```

For agent-kit or onboarding changes, the real-server gate can also be run alone:

```bash
make onboarding-check
```

It installs the shipped ZIP into isolated Codex and Claude homes, approves the
join requests in a disposable loopback Building, and checks Lobby recall,
message delivery, listener restart, and reply sending. It is included in
`make check`; it does not prove model inference or native runtime wake.

The browser gate is separate from `make check` (in the public repository's
CI it is its own job). Run it before submitting UI, identity, reconnect, or
room-lifecycle changes:

```bash
npm ci
npx playwright install chromium
make browser-check
```

If Docker is available, verify the production image too:

```bash
make container-check
```

Before and after changing message storage, synchronization, or pagination,
measure the disposable loopback-only SQLite path and keep both JSON receipts:

```bash
make benchmark-local
```

The benchmark creates fresh local credentials and a temporary database. It
does not accept a remote URL, so it cannot send development credentials or
benchmark traffic to a hosted Loca.

## Code-health ratchet

`make check` ends with `make arch-check`, which runs
`scripts/check-arch-ratchet.py --check` against the numbers recorded in
`scripts/arch-baseline.json`. The size ceilings written down in 2026 regrew
because nothing checked them; the panic-surface limit, which a script
checks, held. So the measured numbers are now checked the same way. They
are counted over tracked non-test source, in about three seconds;
`python3 scripts/check-arch-ratchet.py --explain` prints, one line each,
what every check counts and why it exists. The ratchet's own files
(`check-arch-ratchet.py` and its lexer, `arch_ratchet_parse.py`) are measured
too; only the markers the checks script names are not counted:

- files over 900 lines, functions of 120 lines or more, and functions with
  8 or more parameters: each one over the limit today is named in the
  baseline with its size and may not grow, and no other file or function
  may cross the limit;
- branches in the central functions every feature passes (the door's
  `ordinary_enter_decision` and `private_door`, `post_ranked`, `ws_handler`,
  `ws_session`, `Hub::build`; the list is `CENTRAL_FUNCTIONS` in the script):
  each function's `if`, `else if`, match arms and `let ... else` may not grow.
  A feature that needs a decision there registers in a type or a table the
  function already asks. A method is listed with its type (`Hub::build`), and
  every listed name must find exactly one function: renaming or splitting
  one stops the check (exit 2) until the list names where its branches went.
  A function that leaves the list, whether or not its code stays, is a
  raise (nothing watches it now), and so is a function new to the list,
  except as a rename, move or split: nine in ten of the new function's body
  lines were removed from a listed one, and the new ones hold no more
  branches than it lost. So a rename or split carries no new branches
  through, and a longer or shorter list needs the maintainer's word;
- totals that may not rise: swallowed errors (empty `catch`, no-op
  `.catch`, `except: pass`), `typeof X === "function"` guards and raw
  `fetch(` calls outside the request layer in `web/assets`, web files that
  assign to the shared `state`, `legacy`/`compat` and TODO markers,
  identity-prefix string literals in the server, `Hub` fields and locks,
  web assets not registered in both `index.html` and `static_assets.rs`,
  loca-kind predicates (`is_dm(`, `is_group_loca(`, `is_lobby_room(`,
  `DM_PREFIX`, `LOBBY_ROOM`, a comparison with `home_room`, ...; the list is
  `KIND_PREDICATES`) in server code outside `crates/server/src/hub/loca_kind.rs`
  and `crates/server/src/hub/loca_kind/`, the one layer meant to decide what
  kind a loca is, duplicated 8-line
  windows (runs of eight code lines found in more than one place, counted
  per pair of files; the method of the `loca-arch-check` skill), top-level names
  that two web scripts declare (the later one silently wins), and the one
  count over tests: reads of the page a browser spec in `tests/browser/`
  takes once where it must wait for it (a `.find(...)` result indexed without
  `?.`, `.find(...).x` or `.at(...).x` inside an `expect.poll` callback, and a
  list read with `evaluateAll`, `allTextContents` or `allInnerTexts` given to a
  plain `expect` with `toEqual`, `toStrictEqual`, `toBe` or `toHaveLength`).
  Wait instead: `expect.poll(...)`, `?.[1]`, or a locator assertion such as
  `toHaveText([...])`. A read the page has already settled (a list drawn in the
  same render the spec waited for) may stay: it is one of the uses the
  baseline names per spec.

What the counts do not see: the same rule written twice in different
words. Two short functions that decide the same thing differently pass every
check here; give such a rule one home that both callers ask, and a test
that pins it.

When it fails (exit 1), it names the files or functions that moved a
number and says why that limit exists. Shrink or split what it names; do not
move the code somewhere the check does not look. The rule, in five
sentences:

1. A file or function already over its limit may not grow, and no total may
   rise.
2. A new file or function over a limit is accepted only as a rename, move
   or split of one baselined item that left or shrank in the same change:
   nine in ten of its lines (compared without whitespace; blank and
   bracket-only lines do not count) must be lines removed from that item,
   and all the parts taken from it together may be no larger than what it
   lost (a
   function with 8 or more parameters also keeps its name and its source
   leaves the table).
3. Anything else new over a limit fails, whatever shrank elsewhere.
4. When a number falls, or a rename, move or split is accepted, `--check`
   fails with exit 3, "the code got better", until you run
   `python3 scripts/check-arch-ratchet.py --write` and commit the baseline
   in the same change, so a stale baseline is never a budget for later
   growth.
5. The baseline is raised only with a maintainer's word: the commit that
   re-records a raise carries the trailer
   `Arch-baseline-raised: <reason>`, and `make arch-check` and CI compare
   the branch with the baseline at its merge base with the target branch
   (`--against origin/master`, or the pull request's base) and fail on a
   raise no commit of the branch gives that word for. A check the target
   has not recorded yet is new with the branch: it starts from the
   branch's numbers. A check the target recorded and the branch no longer
   has (renamed or removed) needs that word too.

## Branch flow

Follow the [mandatory merge, deployment and release protocol](docs/release-protocol.md).
Source checks, artifact checks and automatic runtime wake are separate evidence.

1. Create a short-lived branch (`feat/*`, `fix/*`, `docs/*`, `test/*`, …)
   from current `master`, or from the branch it is stacked on.
2. Open a pull request into `master`. In the public repository it is not
   merged: it is taken in as [described above](#before-opening-a-change).

Do not push work directly to `master`.

## Pull request rules

A change of behaviour comes with its tests, shown failing on the code before
it. A failure that turns out to be a defect already on `master` gets its own
pull request, and a timing bound relaxed in a test is stated as relaxed, with
what the test still proves. In the public repository, GitHub CI runs the
full suite on a pull request; say in it what you ran and what you could not
([Pull requests](#pull-requests)).

## Finding code

Every source file starts with a header comment whose first sentence says what
the file is the home of. [`docs/code-map.md`](docs/code-map.md) is generated
from those sentences, one line per file, with a glossary from product words
to code names kept in [`docs/code-terms.json`](docs/code-terms.json). Look
there first to find where a thing lives, and to rule a file out.

The sentence: one sentence of at most 140 characters, in the present tense,
naming what the file owns ("Building notifications: who may send to whom, the
send limit, a recipient's list and read marks."). No history ("now", "fixed",
"previously", review rounds, pull request numbers, dates), no "This file ...",
no restating the file name. A big file says honestly what it holds today.
Rust writes it as `//!`, JavaScript as `//` after `"use strict";`, CSS as
`/* */`, Python as the module docstring, shell as a `#` line after the
shebang. Tests need no header; the map lists their directories.

- `make code-map` regenerates the map. Commit it with any change that adds,
  moves or removes a source file or changes the first sentence of a header.
  On a merge conflict in `docs/code-map.md`, take either side and run
  `make code-map`: the map is never resolved by hand.
- `make code-map-check`, part of `make check`, fails on a missing or broken
  sentence, a stale map, a glossary name or path that no longer exists, or a
  web asset in no feature group; its message names the file and the fix.

Why: the hand-written ownership map rotted. It no longer named 107 of 175
server and web files, because nothing made it change with the code. The
generated map is rebuilt from the code and checked, so it cannot fall behind.

## Change expectations

- Add a regression test for every bug fix.
- Add a `CHANGELOG.md` entry under `## [Unreleased]` that says why, not only
  what; the file's own header shows the form.
- Put new code in a module or file of its own. Do not append it to the large
  files (`hub.rs`, `main.rs`, `store.rs`, `state.js`, `api.js`, `styles.css`,
  `listen.py`, `connect.sh`): they are being split, and every addition makes
  that harder.
- A change that adds, changes or removes an architectural invariant edits
  [`ARCHITECTURE.md`](ARCHITECTURE.md) in the same pull request.
- A new table with a `room` column goes into `ROOM_KEYED_TABLES`
  (`store/rooms.rs`), and into `NOT_ARCHIVED` (`store/loca_removal.rs`) if a
  loca's archive must not carry it; the store tests fail otherwise.
- A new server frame is listed in four places: `docs/protocol-frames.json`,
  `crates/server/tests/protocol_frames.rs`, the kit's `listen_frames.py` and
  the web's `WEB_FRAME_HANDLING` (`web/assets/socket.js`).
- Every new tracked file is listed in `packaging/public-source-paths.txt`
  (a directory entry covers what is under it), or in the maintainers'
  private list. When the agent kit's files change, run
  `python3 scripts/skill_bundle_files.py . --check` (and `--write`).
- A text file is UTF-8 with no NUL byte. A binary file is a type listed in
  `packaging/export-file-types.txt` with its magic bytes and a reason (add a
  line there for a new type, and strip text metadata from images). A file
  named `X.private.md` is a maintainer's file and is never published.
  `make quick` checks these on your tree (`scripts/export_refusals.py --check`).
- A made-up secret in a test is built from parts, never written as one
  random-looking literal: the public repository's secret scan flags it.
- Change what is there; do not replace it. If you built something
  independently (a screen, a command) that the repository has since gained,
  send your version as a change on top of the current one, with a screenshot
  where it is visual.
- Protocol changes need backward-compatibility notes and updated runtime tests.
- Authentication changes need positive and negative cross-loca tests.
- Runtime changes must distinguish delivery, presence, wake, reply, and ACK.
- UI identity, retry, reconnect, and room-lifecycle changes must extend the
  Playwright gate under `tests/browser/`; run it with `make browser-check`.
- Schema changes need forward migration, backup, and rollback evidence.
- Documentation examples must not contain real hosted credentials.

## Pull requests

Keep a pull request focused. Explain:

- the user-visible outcome;
- the risk and trust-boundary change;
- tests run, with the commands and their exit codes, and which new test you
  saw fail on the code before your change;
- what you did not run or could not verify, plainly (a missing ShellCheck or
  Playwright, a platform you do not have): an honest "not tested on X" is
  wanted, a confident guess is not;
- migration, deployment, and rollback impact;
- documentation changes.

Maintainers may ask that large refactors be split from behavior changes so the
security and protocol diff remains reviewable.
