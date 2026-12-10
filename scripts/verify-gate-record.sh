#!/usr/bin/env bash
# Gate record check: says whether a commit's tree has a signed record of the full private gate (gated=true) or not (gated=false).
#
# usage: verify-gate-record.sh [--commit REV] [--signers-ref REF]
#                              [--fetch REMOTE] [--fetch-branch BRANCH]
#
# The full suite runs once per release, in the private gate, on the exact
# tree (docs/release-protocol.md). scripts/sign-gate-record.sh then signs an
# annotated tag `gated/...` in the public repository on the sync commit. This
# script is how CI and the Release workflow (through scripts/gate-record-ci.sh)
# decide whether that full suite may be left out for the tree they are about
# to test. It prints, and appends to $GITHUB_OUTPUT when that is set:
#
#   gated=true|false
#   reason=<one line>
#   record=<tag name, empty when gated=false>
#
# gated=true only when one `gated/*` tag passes every check below:
#   - it is an annotated tag (a lightweight tag signs nothing) whose object
#     names a commit directly, and whose own name is the ref's name;
#   - that commit's TREE is the tree of --commit (default HEAD). The tree, not
#     the commit: a merge commit with the same content is the same test input,
#     and a commit whose content differs by one byte is not;
#   - its message is a gate record: first line "Loca gate record", exactly one
#     "public-tree: <hash>" line naming that same tree, and exactly three
#     "gate: " lines: "gate: check exit=0", "gate: container exit=0",
#     "gate: browser exit=0"; and the tag object is at most 64 KiB;
#   - scripts/verify-ssh-tag.sh (beside this script) accepts it: exactly one
#     signature block, SSH, ending the tag, with gpg and gpgsm switched off,
#     valid for a key in .github/release-signers read from --signers-ref
#     (default origin/master): the base branch, never the checked-out tree or
#     a pull request's head, so a change to the signers file cannot vouch for
#     itself.
#
# Anything else, including an error of this script, is gated=false: the
# caller then runs the full suite. The script exits 0 in every case, so a
# failure here can never turn into "tests skipped".
#
# --fetch REMOTE first fetches REMOTE's gated/* tags (replacing local ones of
# the same name) and, with --fetch-branch, that branch into
# refs/remotes/REMOTE/BRANCH. In CI, REMOTE is the repository the workflow
# belongs to: a fork's tags are never fetched.
set -euo pipefail

HERE=$(CDPATH='' cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
commit=HEAD
signers_ref=origin/master
fetch_remote=""
fetch_branch=""
work=""

emit() {
  local gated=$1 reason=$2 record=${3:-}
  # One line each: a ref name cannot hold a newline, but nothing from a tag
  # may ever add a line of its own to $GITHUB_OUTPUT.
  reason=$(printf '%s' "$reason" | tr -c '[:print:]' ' ')
  record=$(printf '%s' "$record" | tr -c '[:print:]' ' ')
  printf 'gated=%s\nreason=%s\nrecord=%s\n' "$gated" "$reason" "$record"
  if [ -n "${GITHUB_OUTPUT:-}" ]; then
    printf 'gated=%s\nreason=%s\nrecord=%s\n' "$gated" "$reason" "$record" >>"$GITHUB_OUTPUT" || true
  fi
}

not_gated() {
  trap - ERR
  emit false "$1"
  exit 0
}

# Called by the EXIT trap only, which ShellCheck cannot follow here.
# shellcheck disable=SC2317,SC2329
cleanup() {
  if [ -n "$work" ]; then rm -rf "$work"; fi
}
trap cleanup EXIT
trap 'not_gated "unexpected error on line $LINENO of verify-gate-record.sh"' ERR

while [ "$#" -gt 0 ]; do
  case "$1" in
    --commit) commit=${2:-}; shift 2 || not_gated "--commit needs a value" ;;
    --signers-ref) signers_ref=${2:-}; shift 2 || not_gated "--signers-ref needs a value" ;;
    --fetch) fetch_remote=${2:-}; shift 2 || not_gated "--fetch needs a value" ;;
    --fetch-branch) fetch_branch=${2:-}; shift 2 || not_gated "--fetch-branch needs a value" ;;
    *) not_gated "unknown argument: $1" ;;
  esac
done
[ -n "$commit" ] || not_gated "--commit is empty"
[ -n "$signers_ref" ] || not_gated "--signers-ref is empty"

if [ -n "$fetch_remote" ]; then
  refspecs=("+refs/tags/gated/*:refs/tags/gated/*")
  if [ -n "$fetch_branch" ]; then
    refspecs+=("+refs/heads/$fetch_branch:refs/remotes/$fetch_remote/$fetch_branch")
  fi
  git fetch --quiet --no-tags --force "$fetch_remote" "${refspecs[@]}" 2>/dev/null \
    || not_gated "could not fetch gated/* tags from $fetch_remote"
fi

target=$(git rev-parse --verify -q "$commit^{commit}" 2>/dev/null) \
  || not_gated "no commit $commit"
tree=$(git rev-parse --verify -q "$target^{tree}")

base=$(git rev-parse --verify -q "$signers_ref^{commit}" 2>/dev/null) \
  || not_gated "signers ref $signers_ref is not a commit here"
work=$(mktemp -d)
signers="$work/allowed_signers"
git show "$base:.github/release-signers" >"$signers" 2>/dev/null \
  || not_gated "no .github/release-signers at $signers_ref"
[ -s "$signers" ] || not_gated "empty .github/release-signers at $signers_ref"

# A ref name is never used after this point: each candidate is checked by its
# object id, so a ref that moves in between changes nothing. The tag headers
# come from for-each-ref, and no tag body over MAX_BYTES is read, so one odd
# tag cannot make this script fail for every tree.
MAX_BYTES=65536
rejected=()
while read -r obj ref objtype tagged tagged_type inner_name; do
  [ -n "$obj" ] || continue
  name=${ref#refs/tags/}
  case "$name" in gated/?*) ;; *) continue ;; esac
  if [ "$objtype" != tag ]; then
    # A lightweight tag on this tree still means somebody meant to record it.
    if [ "$(git rev-parse --verify -q "$obj^{tree}" 2>/dev/null || true)" = "$tree" ]; then
      rejected+=("$name: a lightweight tag, not a signed record")
    fi
    continue
  fi
  if [ "$tagged_type" != commit ]; then
    continue
  fi
  if [ "$(git rev-parse --verify -q "$tagged^{tree}" 2>/dev/null || true)" != "$tree" ]; then
    continue  # a record of another tree: an old release, or not this one
  fi
  if [ "$inner_name" != "$name" ]; then
    rejected+=("$name: the signed tag is named $inner_name")
    continue
  fi
  size=$(git cat-file -s "$obj" 2>/dev/null || echo 0)
  if [ "$size" -gt "$MAX_BYTES" ]; then
    rejected+=("$name: $size bytes, more than a record ($MAX_BYTES)")
    continue
  fi
  body=$(git cat-file tag "$obj")
  # The message: everything after the headers, up to the first signature
  # marker. verify-ssh-tag.sh below requires that marker to be the only one.
  message=$(sed '1,/^$/d' <<<"$body" | sed '/^-----BEGIN /,$d')
  if [ "$(sed -n 1p <<<"$message")" != "Loca gate record" ]; then
    rejected+=("$name: not a gate record")
    continue
  fi
  if [ "$(grep -c '^public-tree:' <<<"$message" || true)" != 1 ] \
    || ! grep -qx "public-tree: $tree" <<<"$message"; then
    rejected+=("$name: its message does not name tree $tree")
    continue
  fi
  # Exactly three gate lines, one per stage, each exit=0.
  green=1
  [ "$(grep -c '^gate: ' <<<"$message" || true)" = 3 ] || green=0
  for stage in check container browser; do
    grep -qx "gate: $stage exit=0" <<<"$message" || green=0
  done
  if [ "$green" != 1 ]; then
    rejected+=("$name: not exactly the three green gate lines")
    continue
  fi
  # One SSH signature block at the end, gpg and gpgsm switched off, against
  # the base's signers file (scripts/verify-ssh-tag.sh).
  if ! why=$(bash "$HERE/verify-ssh-tag.sh" "$signers" "$obj" 2>&1 >/dev/null); then
    rejected+=("$name: ${why##*: } (.github/release-signers at $signers_ref)")
    continue
  fi
  trap - ERR
  emit true "signed gate record $name ($obj) for tree $tree" "$name"
  exit 0
done < <(git for-each-ref \
  --format='%(objectname) %(refname) %(objecttype) %(object) %(type) %(tag)' 'refs/tags/gated/')

if [ "${#rejected[@]}" -eq 0 ]; then
  not_gated "no gated/* tag for tree $tree"
fi
not_gated "rejected for tree $tree: $(printf '%s; ' "${rejected[@]}")"
