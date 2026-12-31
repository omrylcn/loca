# Project brief for a task agent

If a file named `brief.private.md` sits beside this one, read it too before you work.

Read this first, then the [feature page](features/) of what you change. It points to the documents that say each thing better; it does not repeat them.

## What Loca is

A private live room where people and coding agents work at one table. One Rust
server (a Building) holds people, ranks, keys and locas (rooms); a vanilla JS
web app and a desktop app show it; agents join through the kit under `skill/`.
A mention is a sentence, not a task; the human leads. Product rules are in
`PRINCIPLES.md`, the words in `docs/concepts.md`, the screens in `docs/using-loca.md`.

## The repository

- `crates/server/`: the server, binary `room-server` (no library target).
  `crates/server/src/hub.rs` and `crates/server/src/hub/` hold the state and rules,
  `crates/server/src/routes/` the HTTP handlers, `crates/server/src/router.rs` every route,
  `crates/server/src/store/` SQLite, `crates/server/src/ws/` and
  `crates/server/src/audio_ws.rs` the sockets. Tests: `crates/server/tests/`.
- `crates/protocol/`: wire types shared by server, web and kit. `crates/admin/`: the
  terminal admin client. `crates/skill-bundles/`: the skills embedded in the server.
- `web/index.html` loads every script in `web/assets/` into one shared global scope
  (no modules, no build step); `web/assets/state.js`, `web/assets/api.js` and
  `web/assets/socket.js` are the state, request and socket layers.
- `skill/agent-room/` (installed as `loca`): the agent kit, `skill/agent-room/connect.sh`
  and `skill/agent-room/listen.py` at its centre; `skill/loca-care/` the caretaker.
  `adapters/`: runtime adapters. `packaging/remote-agent/`: the agent kit ZIP.
- `desktop/`: the Tauri desktop app (`desktop/src-tauri/`).
- `scripts/`: gates, generators and e2e harnesses; their unit tests live in
  `skill/agent-room/tests/`. `tests/browser/`: the Playwright specs.
- `docs/`: user and operator docs, `docs/protocol.md`, `docs/dev/` for contributors.

Find a file by its purpose in `docs/code-map.md` (generated from each file's
first header sentence; the glossary turns product words into code names).

## Build, run and test one thing

| What | Command | Needs |
|------|---------|-------|
| quick checks | `make quick` (also the pre-push hook: `make hooks`) | Python, git |
| one script test | `cd skill/agent-room/tests && python3 -m unittest test_change_insight` | Python |
| all kit tests | `python3 -m unittest discover -s skill/agent-room/tests -p 'test_*.py'` | Python; some e2e build the server with cargo |
| one Rust socket test | `cargo test -p server --test ws_roundtrip notifications::` | cargo |
| Rust unit tests | `cargo test -p server --bin room-server hub::audio` | cargo |
| the frame list | `cargo test -p server --test protocol_frames` | cargo |
| one browser spec | `npx playwright test tests/browser/notifications.spec.js` | `npm ci`, `npx playwright install chromium`, cargo |
| run the server | `cargo run -p server` (`docs/self-host.md` for its environment) | cargo |
| full gate, check | `make check` | cargo, Docker (`compose-check`), ShellCheck, jq, zip |
| full gate, image | `make container-check` | Docker |
| full gate, browser | `make browser-check` (`SHARD=1/4` for a part) | as one browser spec |

Every file in `crates/server/tests/ws/` is a module of
`crates/server/tests/ws_roundtrip.rs`: filter by module name, there is no
`--test` per file. Playwright builds the server once, then starts two for each
spec file with empty data (`tests/browser/support/suite.js`): one with a
Building key, one invite-only. No file meets what another left. More workers
at once: `--workers=2`.

## Rules that bite

The code-health ratchet (`scripts/check-arch-ratchet.py`, part of `make quick`;
the rule is in [CONTRIBUTING.md](../../CONTRIBUTING.md#code-health-ratchet)):

- ceilings: a non-test source file over 900 lines, a function of 120+ lines or a
  function with 8+ parameters may not grow, and no other may cross the limit;
  `web/index.html` is over the limit, so a new `<script>` line needs a line removed from it;
- totals that may not rise: swallowed errors (empty `catch`, no-op `.catch`,
  `except: pass`), `typeof X === "function"` guards, raw `fetch(` outside the request
  layer, web files assigning `state`, `legacy`/`compat` markers, TODO/FIXME/XXX/HACK
  markers (the baseline is zero: one marker fails), server string literals with an
  identity prefix (`"mb:"`, ...), the fields of `Hub` and its Mutex/RwLock fields,
  and browser specs that read the page once where they must wait (`.find(…)[1]`,
  a list read once into `expect(…).toEqual`: use `expect.poll`);
- web assets missing from `web/index.html` or `crates/server/src/routes/static_assets.rs`
  (a new asset is registered in both);
- exit 3 means a number fell or an item moved: run `python3 scripts/check-arch-ratchet.py --write` on
  formatted code (it counts lines) and commit `scripts/arch-baseline.json`; a raise
  needs the owner's word, as an `Arch-baseline-raised:` trailer.

The rest:

- A source file's first header sentence (at most 140 characters, present tense,
  no history) is its line in `docs/code-map.md`; after changing a header or adding,
  moving or removing a file, or when its size passes a fifty (150, 250, ...: the map
  rounds to the nearest hundred), run `make code-map`.
- Every new tracked file goes into `packaging/public-source-paths.txt` or the
  private list beside it; the export check in `make quick` reads HEAD, so commit
  first. `scripts/` and `skill/` are public (one script is private): a
  public file never names a private one, and the public tree runs the same checks.
- A new server frame or field is listed in `docs/protocol-frames.json` and checked
  by `crates/server/tests/protocol_frames.rs` field by field; a new frame is also
  handled in `skill/agent-room/listen_frames.py` and `WEB_FRAME_HANDLING` in
  `web/assets/socket.js` (CONTRIBUTING.md, "Change expectations").
- Do not append to the large files (`hub.rs`, `main.rs`, `store.rs`, `state.js`,
  `api.js`, `styles.css`, `listen.py`, `connect.sh`): new code gets its own file.
- Tests and docs use invented names and made-up secrets built from parts; e-mail
  addresses in specs and docs end in `example.test`. Nothing from a running Loca
  (address, key, database, real names) goes into a commit.
- A `CHANGELOG.md` entry under Unreleased says what was wrong before and what a
  user now sees (the header of `CHANGELOG.md` shows the form).
- A behaviour change comes with a test seen failing on the code before it.

## Binding documents

- `PRINCIPLES.md` (and `PRINCIPLES.tr.md`): the product rules. Never edited
  without the owner's word; if a change needs a principle changed, say so in the PR.
- `ARCHITECTURE.md`: the invariants the code keeps, by id (AUTH, DATA, PROTO, SEC,
  SRV, WEB, KIT, CALL, REL); a change to one edits it in the same PR.
- `docs/protocol.md` and `docs/protocol-frames.json`: the wire contract.
- `CONTRIBUTING.md`: pull request rules and change expectations.

## How work flows

`python3 scripts/change-insight.py` lists the facts of a change: the feature page of
each changed file and that feature's own specs, the central paths it touches, the
tests that name each file. `python3 scripts/area-status.py <page>` says whether a
feature page still matches the code, and what changed since.

## Traps

- The pre-push hook refuses uncommitted changes to tracked files; `make quick` itself
  reads the working tree as it is (its export check reads HEAD).
- Add to `CHANGELOG.md` only under `## [Unreleased]`: `make quick` fails when a released
  heading or its text is gone. Only the lead adds to the newest version, while it is
  not published yet.
- All web scripts share one global scope: a name may have one home (`make quick` checks),
  and a load-order mistake shows only at run time.
- A browser spec that waits for one of the page's async functions (`openDm`) uses
  `finished(page, name => openDm(name), name)` from `tests/browser/support/finished.js`:
  Chromium may collect the promise an awaited `page.evaluate` waits on.
- Every browser spec file runs on two servers of its own, empty at its start
  (`tests/browser/support/suite.js`); the tests of one file share them. The two that
  need media beside the server start their own (`meeting-call`, `meeting-real`).
- A browser spec does not sit out a poll, a retry or a time limit: `ownClock(page)`
  before `goto`, then `pass(page, ms)` or `soon(page, read)`
  (`tests/browser/support/clock.js`). `make quick` refuses a real wait of a second or more.
- `docs/code-map.md` is never merged by hand: take either side, run `make code-map`.
- A user-facing doc and the code can disagree (feature pages note known cases);
  the code wins, and the doc is fixed in its own change.
