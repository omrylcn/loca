#!/usr/bin/env bash
# Gate record step of CI and Release: picks the trusted base, takes the verifier from it and checks the checked-out tree's record.
#
# usage: gate-record-ci.sh ci|release
#
# Run as a step inside every job that leaves out tests on a gated tree (CI's
# quality job and browser parts, the Release job), never as a job others
# depend on: a job that `needs` another is skipped when the run is cancelled
# while the other runs, and GitHub counts a skipped required check as passed.
# It always exits 0 and writes `gated=true|false` to $GITHUB_OUTPUT; anything
# unexpected is gated=false, the full suite.
#
# This file is read from the checked-out tree, like the workflow that calls
# it: whoever can change one can change the other. What decides is read from
# the trusted base instead: scripts/verify-gate-record.sh,
# scripts/verify-ssh-tag.sh and .github/release-signers.
#
#   mode     event          base (what the signers and verifier come from)
#   ci       pull_request   origin/master, fetched from this repository, for
#                           a pull request into any branch: another base
#                           branch (dev) is not protected
#   ci       push, master   the commit before the push (github.event.before,
#                           passed as GATE_RECORD_BEFORE): a merge that edits
#                           the signers file is not judged by its own edit
#   ci       push, other    origin/master: a branch's own history never vouches
#   ci       anything else  none: schedule and workflow_dispatch are full runs
#   release  any            origin/master (the tag must be on master)
#
# The tree checked is HEAD's: on pull_request GitHub's merge of head into
# base (refs/pull/N/merge, the content that would land), on push the pushed
# commit, in Release the tag's commit. Tags are fetched from `origin`, the
# repository the workflow runs in, never a fork.
set -uo pipefail

mode=${1:-}
event=${GITHUB_EVENT_NAME:-}
ref=${GITHUB_REF:-}
output=${GITHUB_OUTPUT:-/dev/null}

full() {
  echo "gated=false"
  echo "reason=$1"
  printf 'gated=false\n' >>"$output" 2>/dev/null || true
  exit 0
}

base=""
case "$mode:$event" in
  ci:pull_request)
    # Always master, whatever the pull request's base: another base branch
    # (dev) is not protected, so its signers file is not trusted.
    git fetch --quiet --no-tags origin "+refs/heads/master:refs/remotes/origin/master" \
      || full "could not fetch master"
    base=origin/master ;;
  ci:push)
    if [ "$ref" = refs/heads/master ]; then
      base=${GATE_RECORD_BEFORE:-}
    else
      git fetch --quiet --no-tags origin "+refs/heads/master:refs/remotes/origin/master" \
        || full "could not fetch master"
      base=origin/master
    fi ;;
  ci:*) full "a ${event:-manual} run is always the full suite" ;;
  release:*)
    git fetch --quiet --no-tags origin "+refs/heads/master:refs/remotes/origin/master" \
      || full "could not fetch master"
    base=origin/master ;;
  *) full "usage: gate-record-ci.sh ci|release" ;;
esac
git rev-parse --verify -q "$base^{commit}" >/dev/null 2>&1 \
  || full "the base ${base:-(none)} is not a commit here"

dir=$(mktemp -d "${RUNNER_TEMP:-${TMPDIR:-/tmp}}/gate-record.XXXXXX") || full "no temporary directory"
for script in verify-gate-record.sh verify-ssh-tag.sh; do
  git show "$base:scripts/$script" >"$dir/$script" 2>/dev/null \
    || full "no scripts/$script at the base $base"
done
bash "$dir/verify-gate-record.sh" --fetch origin --commit HEAD --signers-ref "$base" \
  || full "the verifier failed"
rm -rf "$dir"
