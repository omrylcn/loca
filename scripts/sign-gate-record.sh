#!/usr/bin/env bash
# Gate record signing: an SSH-signed gated/* tag on a public sync commit whose source tree passed the full private gate.
#
# usage: sign-gate-record.sh --public-repo DIR --commit REV --branch NAME
#          --private-repo DIR --private-commit SHA --green-dir DIR
#          [--gate-logs DIR] [--version X.Y.Z]
#          [--signing-key KEY] [--signers-ref REF]
#
# Run by the maintainer's release script after the public sync commit is made
# and before it is pushed (docs/release-protocol.md, "Public sync"). It signs
# nothing unless every link from the gate to the public tree holds:
#
#   - the green record GREEN_DIR/<tree of --private-commit> exists (the local
#     gate writes it only after check, container and browser all exited 0 on
#     one commit), and the commit it names has exactly that tree;
#   - the public commit's tree is, byte for byte and mode for mode, the export
#     of --private-commit, which this script makes itself in a temporary
#     directory with scripts/export-public-tree.py as of that commit (no
#     directory from the caller is trusted);
#   - with --gate-logs, a gate log directory (holding `sha` and
#     check/container/browser `.exit` files) for that commit is found and
#     green, each .exit file exactly the one line "<stage> exit=0"; those lines
#     go into the record. Without one, the record says so and carries the exit
#     lines the green record required.
#
# The tag is `gated/<version>-<public tree, 12 hex>`, or `gated/<12 hex>`
# without --version, on --commit. The signing key is git's user.signingkey
# (or --signing-key), in SSH format. After signing, scripts/verify-gate-record.sh
# must accept the tag against .github/release-signers at --signers-ref
# (default origin/master) of the public repository, or the tag is deleted
# again. The tag is not pushed. The tag name is the only line on stdout.
#
# --branch is the sync branch the release pushes: it must be checked out (a
# detached HEAD is refused) and point at --commit, and its name is checked
# with the sync messages, since GitHub's merge commit carries it.
#
# Before it signs, it runs the maintainers' checks of --private-commit in a
# checkout of that commit: scripts/maintainers/release-checks.sh (every
# release tooling test and the full leak check of the export made here). A
# missing or failing script means nothing is signed: this is the one point
# every release passes, whatever runbook or skill drives it.
#
# The public identity: when LOCA_PUBLIC_IDENTITY is set ("Name <e-mail>",
# for example a GitHub noreply address), every commit this record vouches
# for must have that e-mail as author and committer, and the tag is made
# with it as tagger; otherwise nothing is signed. Unset, git's configured
# identity is used, as before. The release runbook sets the same variable
# for the sync commit and the v* tag.
set -euo pipefail

HERE=$(CDPATH='' cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
pub="" commit="" priv="" priv_commit="" green_dir=""
gate_logs="" version="" signing_key="" signers_ref=origin/master branch=""
work=""

die() { echo "sign-gate-record: $*" >&2; exit 1; }
cleanup() { if [ -n "$work" ]; then rm -rf "$work"; fi; }
trap cleanup EXIT

while [ "$#" -gt 0 ]; do
  [ "$#" -ge 2 ] || die "$1 needs a value"
  case "$1" in
    --public-repo) pub=$2 ;;
    --commit) commit=$2 ;;
    --private-repo) priv=$2 ;;
    --private-commit) priv_commit=$2 ;;
    --green-dir) green_dir=$2 ;;
    --gate-logs) gate_logs=$2 ;;
    --version) version=$2 ;;
    --signing-key) signing_key=$2 ;;
    --signers-ref) signers_ref=$2 ;;
    --branch) branch=$2 ;;
    *) die "unknown argument: $1" ;;
  esac
  shift 2
done
for required in pub commit branch priv priv_commit green_dir; do
  [ -n "${!required}" ] || die "missing --${required//_/-} (see the usage at the top of this script)"
done
if [ -n "$version" ] && ! [[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+([+-][0-9A-Za-z.-]+)?$ ]]; then
  die "version $version is not X.Y.Z"
fi
pub=$(CDPATH='' cd -- "$pub" && pwd)
work=$(mktemp -d)

# --- the private side: a green record for the exported commit's tree
priv_commit=$(git -C "$priv" rev-parse --verify -q "$priv_commit^{commit}") || die "no commit $priv_commit in $priv"
priv_tree=$(git -C "$priv" rev-parse "$priv_commit^{tree}")
record_file="$green_dir/$priv_tree"
[ -f "$record_file" ] || die "no green gate record $record_file for private tree $priv_tree"
gate_sha="" record_rest=""
read -r gate_sha record_rest <"$record_file" || true
[[ "$gate_sha" =~ ^[0-9a-f]{40}([0-9a-f]{24})?$ ]] || die "green record $record_file names no commit"
gate_tree=$(git -C "$priv" rev-parse --verify -q "$gate_sha^{tree}") || die "gated commit $gate_sha is not in $priv"
[ "$gate_tree" = "$priv_tree" ] || die "gated commit $gate_sha has tree $gate_tree, not $priv_tree"

# --- the public side: the commit's tree is the export of the private commit,
# made here, by the export script of that commit
public_commit=$(git -C "$pub" rev-parse --verify -q "$commit^{commit}") || die "no commit $commit in $pub"
public_tree=$(git -C "$pub" rev-parse "$public_commit^{tree}")
git -C "$priv" show "$priv_commit:scripts/export-public-tree.py" >"$work/export-public-tree.py" \
  || die "no scripts/export-public-tree.py at $priv_commit"
# The export refuses files with the module beside it (none before it existed).
if git -C "$priv" cat-file -e "$priv_commit:scripts/export_refusals.py" 2>/dev/null; then
  git -C "$priv" show "$priv_commit:scripts/export_refusals.py" >"$work/export_refusals.py"
fi
python3 -I "$work/export-public-tree.py" --repo "$priv" --commit "$priv_commit" --output "$work/export" >/dev/null \
  || die "the export of $priv_commit failed"
pub_git=$(git -C "$pub" rev-parse --absolute-git-dir)
# -f: an exported file a .gitignore names is still part of the export.
export_hash=$(cd "$work/export/tree" \
  && GIT_INDEX_FILE="$work/index" git --git-dir="$pub_git" --work-tree=. add -A -f . \
  && GIT_INDEX_FILE="$work/index" git --git-dir="$pub_git" --work-tree=. write-tree) \
  || die "could not hash the export of $priv_commit"
[ "$export_hash" = "$public_tree" ] \
  || die "public commit $public_commit (tree $public_tree) is not the export of $priv_commit (tree $export_hash)"

# --- the maintainers' checks, from the private commit itself
git -C "$priv" cat-file -e "$priv_commit:scripts/maintainers/release-checks.sh" 2>/dev/null \
  || die "no scripts/maintainers/release-checks.sh at $priv_commit: the release's own checks are missing"
if ! { git clone -q --shared --no-checkout "$priv" "$work/private-checkout" \
  && git -C "$work/private-checkout" checkout -q --detach "$priv_commit"; }; then
  die "could not check out $priv_commit for its checks"
fi
(cd "$work/private-checkout" && bash scripts/maintainers/release-checks.sh "$work/export/tree" "$priv_commit") \
  >"$work/release-checks.log" 2>&1 \
  || die "the maintainers' checks of $priv_commit failed; nothing signed: $(grep -E 'FAIL|BLOCKING|Error' "$work/release-checks.log" | head -n 5 | tr '\n' ' ')"

# --- the branch that will be pushed is the one checked out, at this commit
head_branch=$(git -C "$pub" symbolic-ref --short -q HEAD) || die "the public clone has a detached HEAD; check out --branch $branch"
[ "$head_branch" = "$branch" ] || die "--branch $branch is not the checked-out branch ($head_branch)"
[ "$(git -C "$pub" rev-parse "refs/heads/$branch^{commit}")" = "$public_commit" ] \
  || die "branch $branch does not point at $public_commit"

# --- the public identity, when one is configured
identity_name="" identity_email=""
if [ -n "${LOCA_PUBLIC_IDENTITY:-}" ]; then
  [[ "$LOCA_PUBLIC_IDENTITY" =~ ^(.+)\ \<([^<>]+@[^<>]+)\>$ ]] \
    || die "LOCA_PUBLIC_IDENTITY must read 'Name <e-mail>'"
  identity_name=${BASH_REMATCH[1]} identity_email=${BASH_REMATCH[2]}
  for c in $(git -C "$pub" rev-list "$signers_ref..$public_commit"); do
    for who in "%an <%ae>" "%cn <%ce>"; do
      [ "$(git -C "$pub" log -1 --format="$who" "$c")" = "$identity_name <$identity_email>" ] \
        || die "commit $c is not by the public identity (LOCA_PUBLIC_IDENTITY), name and e-mail; its author or committer would be published"
    done
  done
else
  echo "sign-gate-record: LOCA_PUBLIC_IDENTITY is not set: the commits and the tag carry git's configured identity, by the owner's choice" >&2
fi

# --- every commit this record vouches for has a message fit to be public:
# no session link, private pull request number, card id or private
# repository name (the private commit's scripts/maintainers/check-sync-message.py).
if git -C "$priv" cat-file -e "$priv_commit:scripts/maintainers/check-sync-message.py" 2>/dev/null; then
  git -C "$priv" show "$priv_commit:scripts/maintainers/check-sync-message.py" >"$work/check-sync-message.py"
  # Merges too: GitHub's merge commit carries the head branch's name.
  for c in $(git -C "$pub" rev-list "$signers_ref..$public_commit"); do
    python3 -I "$work/check-sync-message.py" --repo "$pub" --commit "$c" >"$work/message-check" \
      || die "commit $c's message is not fit for the public repository: $(grep REFUSED "$work/message-check" | tr '\n' ' ')"
  done
  python3 -I "$work/check-sync-message.py" --branch "$branch" - </dev/null >"$work/message-check" \
    || die "branch $branch's name is not fit for the public repository: $(grep REFUSED "$work/message-check" | tr '\n' ' ')"
fi

# --- the gate's own exit lines, when its log is still there
gate_log="" exit_lines=""
if [ -n "$gate_logs" ]; then
  for dir in "$gate_logs"/*/; do
    dir=${dir%/}
    [ -f "$dir/sha" ] || continue
    [ "$(cat "$dir/sha")" = "$gate_sha" ] || continue
    green=1
    for stage in check container browser; do
      # Exactly one line, exactly "<stage> exit=0".
      [ "$(cat "$dir/$stage.exit" 2>/dev/null)" = "$stage exit=0" ] || green=0
      [ "$(wc -l <"$dir/$stage.exit" 2>/dev/null)" = 1 ] || green=0
    done
    if [ "$green" = 1 ]; then gate_log=$dir; fi  # the glob is sorted: the newest wins
  done
fi
if [ -n "$gate_log" ]; then
  exit_lines=$(for stage in check container browser; do printf 'gate: %s\n' "$(cat "$gate_log/$stage.exit")"; done)
  # The public tag names when the gate ran, not the private pull request or
  # the tool that ran it: a log directory's name carries both.
  stamp=$(basename "$gate_log" | grep -oE '[0-9]{8}-[0-9]{6}' | tail -n 1 || true)
  log_line="gate-log: ${stamp:-found}"
else
  exit_lines=$(printf 'gate: %s exit=0\n' check container browser)
  log_line="gate-log: not found; the green record is written only after these three exit lines"
fi

# Only the date and time of the green record; its other words name private tools.
record_when=$(grep -oE '^[0-9]{4}-[0-9]{2}-[0-9]{2}( [0-9]{2}:[0-9]{2}(:[0-9]{2})?)?' <<<"$record_rest" || true)

short=${public_tree:0:12}
name="gated/${version:+$version-}$short"
cat >"$work/message" <<EOF
Loca gate record

public-tree: $public_tree
private-commit: $priv_commit
private-tree: $priv_tree
gate-sha: $gate_sha
$exit_lines
$log_line
green-record: $gate_sha${record_when:+ $record_when}
version: ${version:-none}
date: $(date -u +%Y-%m-%dT%H:%M:%SZ)
EOF

verify() {
  (cd "$pub" && "$HERE/verify-gate-record.sh" --commit "$public_commit" --signers-ref "$signers_ref")
}

# A second run for the same tree: a valid record is already there.
result=$(verify)
if grep -qx "gated=true" <<<"$result"; then
  existing=$(sed -n 's/^record=//p' <<<"$result")
  echo "sign-gate-record: tree $public_tree already has the signed record $existing" >&2
  printf '%s\n' "$existing"
  exit 0
fi
if git -C "$pub" rev-parse -q --verify "refs/tags/$name" >/dev/null; then
  die "tag $name exists and is not a valid record for $public_commit: $(grep '^reason=' <<<"$result")"
fi

sign_config=(-c gpg.format=ssh)
if [ -n "$signing_key" ]; then sign_config+=(-c "user.signingkey=$signing_key"); fi
if [ -n "$identity_email" ]; then
  # The tagger is git's committer identity.
  GIT_COMMITTER_NAME=$identity_name GIT_COMMITTER_EMAIL=$identity_email \
    git -C "$pub" "${sign_config[@]}" tag -s -F "$work/message" "$name" "$public_commit"
  tagger=$(git -C "$pub" for-each-ref --format='%(taggername) %(taggeremail)' "refs/tags/$name")
  if [ "$tagger" != "$identity_name <$identity_email>" ]; then
    git -C "$pub" tag -d "$name" >/dev/null
    die "the tag's tagger is not the public identity, deleted it again"
  fi
else
  git -C "$pub" "${sign_config[@]}" tag -s -F "$work/message" "$name" "$public_commit"
fi

result=$(verify)
if ! grep -qx "record=$name" <<<"$result"; then
  git -C "$pub" tag -d "$name" >/dev/null
  die "the signed tag does not verify, deleted it again: $(grep '^reason=' <<<"$result")"
fi
echo "sign-gate-record: $name on $public_commit (public tree $public_tree, private $priv_commit)" >&2
printf '%s\n' "$name"
