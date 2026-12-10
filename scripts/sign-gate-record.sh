#!/usr/bin/env bash
# Gate record signing: an SSH-signed gated/* tag on a public sync commit whose source tree passed the full private gate.
#
# usage: sign-gate-record.sh --public-repo DIR --commit REV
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
set -euo pipefail

HERE=$(CDPATH='' cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
pub="" commit="" priv="" priv_commit="" green_dir=""
gate_logs="" version="" signing_key="" signers_ref=origin/master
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
    *) die "unknown argument: $1" ;;
  esac
  shift 2
done
for required in pub commit priv priv_commit green_dir; do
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
  log_line="gate-log: $(basename "$gate_log")"
else
  exit_lines=$(printf 'gate: %s exit=0\n' check container browser)
  log_line="gate-log: not found; the green record is written only after these three exit lines"
fi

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
green-record: $gate_sha $record_rest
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
git -C "$pub" "${sign_config[@]}" tag -s -F "$work/message" "$name" "$public_commit"

result=$(verify)
if ! grep -qx "record=$name" <<<"$result"; then
  git -C "$pub" tag -d "$name" >/dev/null
  die "the signed tag does not verify, deleted it again: $(grep '^reason=' <<<"$result")"
fi
echo "sign-gate-record: $name on $public_commit (public tree $public_tree, private $priv_commit)" >&2
printf '%s\n' "$name"
