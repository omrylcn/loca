# Mandatory merge, deployment and release protocol

No merge, deployment or release without evidence for the exact candidate SHA.
Passing source tests or checksums alone does not prove installed functionality.

## Merge gate

- Review the diff, compatibility, credential handling and regression tests.
- Require a green gate on the current PR head. Missing, skipped or stale
  required results are not passes. Two kinds of change merge before that gate:
  a small one inside one feature (the fast lane), and one whose gate fell only
  on a part that was fixed and run again without touching what the other
  parts test. Their own tests, what fell and `make quick` pass on the head,
  the change merges, the full gate runs on the merge commit right after, and
  a red result there reverts it. Within one gate, at most five fallen browser
  tests run once more on a fresh server; the gate is green only if all of them
  pass, and it names them.
  GitHub CI runs only in the public
  repository (quality, container, browser and secret-scan jobs); on a tree
  with a valid signed gate record (stage 4 below) the quality job builds,
  compiles the tests and runs the quick checks instead of the full suite,
  and each browser part passes without running any test. The private
  repository has no GitHub CI: its gate is the full local gate in Docker on
  the exact commit, in three parts (check, container, browser), posted on the
  pull request with the tested SHA. The secret scan runs on the public export
  candidate before the gate (below), and again in the public repository's CI.
- A reviewer's GO, like a gate result, is for one exact SHA: any new commit,
  a rebase or a merge of the base needs it carried to the new SHA, and an
  integration branch merges exactly the approved SHAs.
- Run `make check`; it includes `make onboarding-check`. The onboarding gate
  builds the ZIP, installs it in empty Codex and Claude homes and uses a real,
  disposable loopback server to verify approval, idempotent onboarding, Lobby
  recall, delivery, listener restart and message sending.
- Preserve installed identities and credentials. Incomplete packages must fail
  before replacing an existing installation.
- Test that the gate rejects the known missing-helper regression, not only
  that the fixed candidate passes. Use the canonical skill bundle manifest.

## Authority and data-boundary gate

A change to who may enter, read, moderate or move a loca, or to which records
follow a loca, needs a negative test for the boundary it touches: a request
that must be refused, checked by its status code and by state that did not
change. Report for each test whether it fails on the unfixed code. One that
also passes there guards the outcome; it is not evidence for the fix.

These suites hold the boundaries. All of them run through
`cargo test --workspace` in `make check` (the private gate's check part, and
the public quality job on a tree without a valid gate record); the browser
surface runs in `make browser-check`.

| Boundary | Suite |
|---|---|
| Private pair: its two people, and the Master only as a witness one of them called in, with history only when both allow it. Nobody else, by rank, id spelling, console or scoped invite | `crates/server/tests/ws/dm.rs`, `crates/server/tests/ws/review_regressions.rs` |
| Group loca: its members and the Master. Anyone else, a Smaster outside the group included, gets the refusal a missing loca gets. Moves and membership changes keep that boundary | `crates/server/tests/ws/groups.rs`, `crates/server/tests/ws/review_regressions.rs` |
| Rank over rank: moderation and invite provenance, across a restart | `crates/server/tests/ws/review_regressions.rs`, `crates/server/tests/ws/access.rs` |
| Membership, credentials and keys | `crates/server/tests/ws/membership.rs`, `crates/server/tests/ws/keys.rs` |
| An extension that is off | `crates/server/tests/ws/extensions.rs` |
| Notification audience | `crates/server/tests/ws/notifications.rs` |
| Records that follow a loca through a rename | `crates/server/src/store/tests.rs` |
| What the browser shows and allows | `tests/browser/` |

This paragraph is about GitHub CI, which runs in the public repository only;
in the private repository the local gate takes its place (see "Pull request
rules" in `CONTRIBUTING.md`). The quality, container, browser and
secret-scan jobs start by themselves only
for a pull request into `master` (the workflows also still name a `dev`
branch, which is not part of any flow). The dependency audit has its own
triggers: any pull request that changes a Cargo manifest or lockfile, pushes
to `master`, and a weekly run. A pull request stacked on another branch
therefore lacks the required quality, container, browser and secret-scan
results, and under the merge gate a missing required result is not a pass.

What starts those jobs is the target branch, not the merge of the branch
underneath. Retargeting a stacked pull request to `master` runs them on that
head; it also widens the pull request to everything its former base had not
merged. The base keeps its own decision, on its own exact SHA and gates: a
review pass on the stacked change does not approve it.

## Distinct runtime gate

Installation and message transport do not prove automatic model wake-up.
For changes affecting adapters, wake, reply relay or ACK, separately verify:
direct attention -> durable delivery -> exactly one model turn -> one accepted
room reply -> ACK advancement. Record runtime identity, candidate SHA and
delivery/response evidence. No manual send or fixture responder may stand in
for a model reply. Untested paths remain unverified and block claims or
publication of affected runtime functionality.

## Release and deployment gates

Merge, deployment and tag are separate decisions; each is taken only when the
owner asked for it. A release that is also deployed goes in this order, and
each stage stops on the first red result:

1. **Version commit and gate** on a branch from private `master`: the version
   surfaces, the CHANGELOG entry, the path classification and kit manifest
   checks, and the secret scan of the export candidate, then the full local
   gate on that exact commit.
2. **Private merge** of exactly the gated SHA (`--match-head-commit`); the
   merged tree must equal the gated tree, or the merged commit is gated again.
3. **Production**, for the merged commit: a verified database snapshot first
   (`VACUUM INTO` on a read-only connection, `pragma integrity_check`, a
   message count; never sqlite `.backup` on a live database), then the
   deployment of that SHA and the check of live health, version and record
   counts. A commit that changes the database schema is first started on a
   copy of the production database with the container's environment and
   limits.
4. **Public sync**, started as soon as stage 2's merge exists, while stage 3
   deploys: the export of the merged commit, the leak checks, and a pull
   request in the public repository whose CI, Security gates and
   Dependency security audit must pass on the first attempt. It merges only
   after stage 3's deployment of that commit is done. A red check is
   never re-run: the fix is a new private commit through stages 1 to 3.
   The full suite runs once, in stage 1's gate: the sync commit carries a
   signed gate record, a `gated/*` tag made by `scripts/sign-gate-record.sh`
   only from the green record of the exported private tree, and naming the
   public tree, the private commit and its tree, the gate's commit and its
   three exit lines. On a tree whose record `scripts/verify-gate-record.sh`
   accepts (signed with a key of `.github/release-signers` on `master`, for
   exactly that tree), CI's quality job builds, compiles the tests and runs
   `make quick` instead of the full suite, and each browser part passes
   without running a test; container build, secret scan, CodeQL and the
   dependency audit always run. Without a valid record (a fork, an unsigned
   change, a tree that differs by one byte) CI runs the full suite; it also
   runs it on `master` once a week. The first sync after the gate record
   came in is never gated: its base has no verifier yet.
5. **Signed tag** on the public merge commit as soon as it merges, then the
   **release** (below). The release workflow checks the gate record of the
   tagged tree instead of re-running the gates, and re-runs them when the
   record is missing or invalid. It builds while the merge commit's CI,
   Security gates and Dependency security audit run, and creates the draft
   only after all three passed on the first attempt; the release is published
   only then. If one is red, nothing is published: the release stays a draft
   (or is never created), the tag is never moved, and the fix ships as the
   next version.

Before each stage, fetch and check that private `master` has not moved since
the gate and that production serves the version you expect: someone else may
have merged or deployed in between. A documentation-only change goes through
the gate, the private pull request and a public sync; it needs no deployment
and no tag, and is noted under `[Unreleased]` in the CHANGELOG.

The gates on the candidate:

1. Verify required workflow success for the exact source SHA, version surfaces,
   public/private runtime-content parity and rollback readiness.
2. Test the exact candidate artifact, not a newly rebuilt substitute: ZIP
   content/manifest parity, checksums, fresh installation and real-server
   onboarding. Use `scripts/onboarding-e2e.py --binary PATH --archive FINAL_ZIP`
   to test without rebuilding. The release workflow runs this against the
   final ZIP and release server before publication. Desktop artifacts also
   require their platform package tests.
3. Require publication jobs to depend on these successful gates. Do not
   override failures, silently replace released assets or reuse a version for
   changed code. Keep releases draft until all applicable gates pass. The two
   release workflows differ in where that ends. The server workflow creates a
   draft and stops: publishing it (`gh release edit TAG --draft=false`) is a
   separate, approved step taken after step 5's checks have been run on the
   draft's assets, and `scripts/check-release.sh` refuses a server workflow
   that would publish directly. The desktop workflow creates a draft, gates
   the packages on it and then publishes it itself in its last job; a desktop
   tag is therefore a decision to publish if those gates pass.
4. Deploy only the tested SHA, retain rollback (the previous image and the
   snapshot) and verify live health, version and SHA. A release approval does
   not automatically authorize deploy.
5. Re-download published assets, verify checksums and repeat installation
   checks. Report source, artifact, installed code and live service separately.

## Public source export

The public tree is built from one approved private commit by
`scripts/export-public-tree.py --commit SHA --output DIR`. It copies only the
files `packaging/public-source-paths.txt` allows, as committed (blob and
mode), into `DIR/tree`, and writes `DIR/export-manifest.json` with each
file's git blob id and SHA-256. Every tracked file must be in that list or in
`packaging/private-source-paths.txt`; any other file stops the export and is
named, so a new file is classified before it can be published or dropped. A
file in both lists stays private. A file is public or private as a whole:
nothing inside a file is cut out, so text with no public reader goes into a
private file of its own (`AGENTS.private.md` beside `AGENTS.md`, for
example). The export also refuses, as the leak check blocks
(`scripts/export_refusals.py`): a public file with the content of a private
one; a text file that holds a NUL byte or is not UTF-8; a binary whose type
is not listed in `packaging/export-file-types.txt` with its magic bytes, or
an image that carries text metadata; a file named `X.private.EXT`; and a
leftover private marker (a short HTML comment around the word private),
which no mechanism honours any more. `--check` classifies and runs these
refusals without writing. The
script reads the local repository only: it does not fetch, push or change
any repository. Copying `DIR/tree` into the public repository and the leak
checks on it are separate steps of the public sync (stage 4 above).

## Evidence and enforcement

Record command/job URL, SHA, artifact digest, result and tested boundary.
`FAIL`, `MISSING` and `INCONCLUSIVE` block the applicable action; they cannot
be relabelled green because other tests passed. Do not copy live status or
test totals into durable memory; store the rule and evidence location.

A written rule is not a technical interlock. Verify branch protection and
workflow dependencies through their actual configuration, including admin
bypass. If plan/permissions prevent enforcement, report that limitation.
Privileged direct deployment access needs separate restrictions. Never claim
all routes are protected without measuring those controls.
