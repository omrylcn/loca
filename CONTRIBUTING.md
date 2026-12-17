# Contributing to Loca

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

A pull request or issue opened on the public repository is taken into the
private development repository rather than merged where it is; see
[Contributions to the public repository](docs/public-contributions.md).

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

In the private repository everything merges into `master`. An older `dev`
branch still exists on the remote; it is not part of this flow and nothing
is merged into it.

1. Create a short-lived branch (`feat/*`, `fix/*`, `docs/*`, `test/*`, …)
   from current `master`, or from the branch it is stacked on.
2. Open a pull request into `master`. It merges only after the gate in
   [Pull request rules](#pull-request-rules) is green, either by itself or
   as part of an integration branch (`integrate/*`) that is itself a pull
   request into `master`.
3. Delete the short-lived branch after merge.
4. Releases are not cut here. A tested `master` commit is exported to the
   public repository and released from there, as the
   [release protocol](docs/release-protocol.md) says; release tags exist
   only in the public repository.

Do not push work directly to `master`. The remote should normally contain
only `master` and branches with an open pull request.

## Pull request rules

These hold for every pull request in the private repository, stacked or not.
Each rule is followed by its reason.

1. **One change, one branch, one pull request. A change of behaviour comes
   with its tests shown failing on the code before it.** A reviewer can judge
   one thing at a time, and a test that also passes on the old code proves
   nothing about the change. A change with no behaviour to test (a document,
   a comment, a workflow that cannot run locally) says so in the pull request
   and says what was checked instead; it is not held to a failing test it
   cannot have.
2. **A reviewer's GO is for one exact SHA.** Any new commit, a rebase or a
   merge of the base included, needs the GO carried to the new SHA: the
   reviewer reads what changed since the reviewed SHA and says GO for the new
   one. What merges must be what was reviewed.
3. **Several approved pull requests open at once are merged into one
   integration branch, each at exactly its reviewed SHA.** The reviewer
   reviews only the merge resolutions, the full gate set runs once on the
   integration head, and the integration branch is what merges. The
   resolutions are the only code nobody has reviewed, and the combination is
   what ships, so that is what the gate runs on. A merge without conflicts is
   checked too: the reviewer confirms that each approved SHA is an ancestor
   of the integration head and that its tree is exactly the union of the
   approved trees (and of any resolution, named), because a merge can change
   content without a conflict and nobody would have read the difference.
4. **The integration branch is opened as its own pull request that lists
   each merged head (pull request and SHA) and its review status.** Whoever
   merges it sees in one place what goes in and on what approval.
5. **A pull request stacked on another names its base, is reviewed as the
   diff against that base, and merges only after its base.** Its review then
   covers exactly its own change, and a GO for it never approves the base
   underneath.
6. **GitHub CI runs only in the public repository. In the private one, the
   gate is the full local gate, run in Docker on the exact commit, and its
   result is posted as a comment on the pull request with the tested SHA for
   each part.** A result that is not on the pull request for that SHA does
   not exist for the merge decision. The gate has three parts, and
   maintainers run all three before merging, except for a fast-lane T1
   change ([docs/dev/lanes.md](docs/dev/lanes.md#the-fast-lane-t1)): that
   one merges after its own tests and `make quick`, the full gate runs on
   the merged `master` right after the merge, and the change is reverted if
   that gate is red:
   - **check**: `make check` (format, Clippy with warnings denied, the Rust,
     kit and caretaker tests, the panic-surface and release-metadata checks,
     shell syntax and ShellCheck, documentation links, compose, smoke, package, onboarding, Wiki protocol
     and integrity gates);
   - **container**: the production image build (`make container-check`);
   - **browser**: the Playwright suite (`make browser-check`).

   Green means all three passed and the tested SHA is the one that merges
   (for a T1 change, the merge commit, whose tree is the tested head's).
   The gate runs on a full clone, not a git worktree, and one gate at a time
   on a machine: parallel load makes timing tests fail for reasons that are
   not the code. This gate is the one full run of a release's tree: the
   public sync commit gets a signed record of it (a `gated/*` tag,
   `scripts/sign-gate-record.sh`), and on a tree with a valid record the
   public repository's CI and Release workflows build, scan and audit
   without running the full suite again. A pull request or push without a
   valid record (from a fork, unsigned, or a tree that differs by one byte)
   runs the full suite, and the public CI runs it in full every week.
7. **A gate failure is recorded on the pull request even when a rerun is
   green, with the evidence for why it failed. A red result on a
   constituent's own head is recorded on the integration pull request even
   when the integration head is green.** A green rerun or a green
   combination can hide a defect or a flaky test that comes back; the record
   lets the next failure be recognised (see "Evidence and enforcement" in the
   [release protocol](docs/release-protocol.md)).
8. **A failure that turns out to be a defect already on `master` gets its own
   pull request, with the evidence before and after the fix; for a race,
   the failure rate over repeated runs before and after.** It is not folded
   into the change that happened to expose it, and a race is not shown fixed
   by one green run.
9. **A timing bound relaxed in a test is stated as relaxed in the pull
   request, with what the test still proves.** A looser bound weakens a test
   silently unless someone says what it no longer checks.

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
- Every new tracked file is listed in `packaging/public-source-paths.txt` or
  `packaging/private-source-paths.txt` (a directory entry covers what is
  under it). The gate does not check this; check it yourself:
  `python3 scripts/export-public-tree.py --repo . --commit HEAD --output "$(mktemp -d)"`
  must report `0 unclassified`. When the agent kit's files change, run
  `python3 scripts/skill_bundle_files.py . --check` (and `--write`).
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
