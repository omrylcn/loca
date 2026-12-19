# Work lanes

Every change goes through one lane, chosen by its risk before the work
starts. The lane sets the checks and the review. A ten-minute fix inside one
feature should not wait for the checks a protocol change needs, and a
protocol change should not get by on the checks of a small fix.

## The lanes

- **T0: docs, tests or tooling only.** No product code changes.
- **T1: a fix inside one feature.** The change stays in one feature's
  files and touches no central path.
- **T2: a change that reaches past one feature.** The protocol,
  authentication or identity, a WebSocket, the database schema, a new entry
  point (a route, a served file, a binary), or several features at once.
- **Release:** cutting a release from a tested `master`.

## Who chooses

The agent doing the work chooses the lane and writes it, with its reason,
in the pull request: one or two sentences naming the facts it rests on. When
the owner is steering the work, the agent asks the owner instead.

No script chooses a lane. `scripts/change-insight.py` reports facts and
stops there.

## The facts

```bash
python3 scripts/change-insight.py                  # working tree against origin/master
python3 scripts/change-insight.py --base REF --head REF
python3 scripts/change-insight.py --json
```

It lists the changed files by group; the central paths touched and why each
matters (a table at the top of the script, plus every file ARCHITECTURE.md
names as the home of an AUTH, DATA or SEC invariant, renamed files by their
old name too); the feature page (`docs/dev/features/`) that lists each
changed file and that feature's own specs; for each changed code file, the
test files that name it; the changed code files no test names; the size of
the diff; and whether new files are classified for the public export. It
ends with a list of facts for choosing a lane.

"Names it" is a text match (the file name, the module, or a DOM id or class
the diff changed), not coverage. A file no test names is a reason to test
more, not less.

Facts that speak for each lane:

| Lane | Facts |
|------|-------|
| T0 | groups touched are only docs, tests, scripts and CI; no code under `crates/**/src`, `web/assets` or the kit's runtime files |
| T1 | one web feature or one server module; no central path; tests name the changed files |
| T2 | a central path in protocol, auth, websocket, schema or entry point; route or `CREATE TABLE` lines changed; several features or modules; an invariant's home changed (ARCHITECTURE.md) |
| Release | the release protocol, not the diff |

A fact can point two ways; the reason written in the pull request says which
facts decided it.

## Checks for each lane

Every lane runs `make quick` before it pushes. It takes seconds and needs no
Docker, cargo or npm: the arch ratchet (against `origin/master` too), the
code map, the skill bundle file list, the export classification, the
documentation links, the brief and feature pages, the panic surface,
ShellCheck on the shell scripts (where it is not installed the line says
it was skipped; the full gate runs it) and the scripts' unit tests. `make hooks` installs a pre-push hook that runs it;
`git push --no-verify` skips it deliberately. `make quick` reads the working
tree, so the hook checks the pushed commit by refusing a push while tracked
files have uncommitted changes or when the pushed commit is not the
checked-out one: commit or stash first. Format and Clippy need the CI image
and run in the full gate.

- **T0:** `make quick`, and any test the change adds or edits, run on its own.
- **T1:** `make quick`; the feature's tests (those `change-insight.py` lists,
  and the new failing test); one review. Then merge and ship through the
  [fast lane](#the-fast-lane-t1). The full gate runs on the merged `master`
  right after the merge, and a red result there reverts the change.
- **T2:** `make quick`; the full gate (check, container, browser, as in
  [CONTRIBUTING.md](../../CONTRIBUTING.md#pull-request-rules)) on the exact
  commit before it merges; an architecture check against
  [ARCHITECTURE.md](../../ARCHITECTURE.md); one review.
- **Release:** the full gate once, on the release commit, then the
  [release protocol](../release-protocol.md).

## The fast lane (T1)

After the review, the maintainer's ship script takes a T1 change to
production:

```bash
ship.sh <PR> <full clone> --lane T1 --reason "<why this is T1>" \
  --tests "<test files: tests/browser/*.spec.js, crates/server/tests/**.rs, crates/server/src/**.rs, skill/*/tests/test_*.py>"
```

The agent chooses the lane and writes `--reason`; the script never chooses
it. It refuses the fast lane, changes nothing and says which fact holds,
when:

- `--reason` or `--tests` is missing, or a named test does not exist at the
  pull request's head;
- the pull request is behind `master`;
- `master`'s own tree has no green full-gate record (an earlier fast-lane
  change whose gate is still running or red, or an ungated merge): one
  unverified change at a time;
- `change-insight.py --json` (`master`'s copy) reports a central path, or a
  route or `CREATE TABLE` line, or its report cannot be read;
- a changed file that is neither a test nor documentation is not covered by
  `--tests` (the file itself, a test that names it, or a test its feature
  page lists): code, CSS, JSON, SVG and Markdown the server compiles in
  alike; a deleted file is never covered. Documentation is Markdown outside
  `web/`, `skill/`, `adapters/`, `crates/`, `desktop/` and `docs/protocol*`;
- the change touches `.github/`, `scripts/`, `packaging/`, `crates/protocol/`,
  `docs/protocol*`, a migration, SQL, `ARCHITECTURE.md`, `PRINCIPLES*.md`, or
  configuration at any depth (`Makefile`, `Dockerfile*`, compose files,
  `.env*`, `Cargo.toml`, `Cargo.lock`, `package*.json`,
  `playwright.config.*`, `rust-toolchain*`);
- it changes more than 10 files, or more than 200 lines outside tests and
  documentation.

A named test that runs no test (a filter that matches nothing, a spec that
is all skipped) stops the ship before the merge, as a red one does.

Otherwise it runs `make quick` and the named tests on the exact head, merges
that head (`--match-head-commit`), starts the full gate on the merge commit
in the background at once, then backs up the database, deploys and checks
health. The gate starts whatever happens after the merge; if it cannot
start, that is recorded and counts as red. `--dry-run` prints the checks and the steps without merging,
deploying or taking the gate's lock.

When that gate ends, its result is read (no result counts as red):

- green: the merged tree is recorded as gated, and `master` may take the
  next fast-lane change;
- red: revert the merge at once (`git revert -m 1` on a branch from
  `master`, its own pull request, shipped through the full gate, which backs
  up the database before it deploys), tell the owner, record the red gate on
  the pull request, then fix on a new branch.

Every fast-lane ship and its gate's result are logged, so the count of red
follow-up gates can be measured.

## The review rule

One independent review per change. A finding counts only when it is shown
by running something: a failing test, or a command and its output. Style
notes and findings nobody has shown go to a list in the pull request for
later, not to another review round.

## What the work taught

A change is finished when what it taught is kept: [the work loop](loop.md)
says what the agent leaves, who checks it, and where it goes.

## The bug-fix path

1. Reproduce the bug with a test, and see that test fail on the current code.
2. Make the smallest fix the evidence supports.
3. Run `make quick`.
4. Run the affected tests: the new one, and those `change-insight.py` lists
   for the changed files.
5. One review.
6. Ship through the [fast lane](#the-fast-lane-t1).
7. The full gate runs on the merged `master` right after the merge.
8. If it is red, revert the merge first, then fix on a new branch.

A fix that touches a central path is T2, and its full gate runs before the
merge instead.

## The feature path

1. Run `change-insight.py` once the shape of the change is clear; choose the
   lane and write the reason.
2. Write the tests for the new behaviour and see them fail on the code
   before it.
3. Build it; `make quick` on every push.
4. Run the checks of the lane.
5. One review.
6. Merge. For T1, ship and run the full gate right after; for T2, the full
   gate has already run on the commit that merged.

## The release path

1. Start from the merged `master` commit.
2. Before the version commit, bring the pages of the areas that changed up to
   the code: `python3 scripts/area-status.py` lists them with their commits.
   Compare each with the code, correct it, and only then write the version
   being released on its `Verified:` line. `--check` then passes; pages
   never verified are listed, not failed, so look at the ones this release
   touched too.
3. Run the full gate once on that exact commit. It is the only full run of
   that tree: the public sync commit gets a signed record of it (a `gated/*`
   tag), and the public CI and Release workflows then build, scan and audit
   that tree without running the full suite again.
4. Follow the [release protocol](../release-protocol.md).

## Budgets

Before starting, set a time budget and a token budget for the work and write
them down where the work is tracked. A budget is a measure, not a limit:
going over is not a failure, but say so and why in the report, so the next
estimate is better.
