#!/usr/bin/env bash
# SSH-only tag signature check: exactly one signature block, SSH, at the end, valid for a key in the given allowed-signers file.
#
# usage: verify-ssh-tag.sh ALLOWED_SIGNERS_FILE TAG
#
# Exit 0 only when TAG is an annotated tag whose single signature block is an
# SSH signature ending the tag, and `git verify-tag` accepts it against
# ALLOWED_SIGNERS_FILE. Used for the release tag (scripts/check-release.sh)
# and the gate record (scripts/verify-gate-record.sh).
#
# Why not `git verify-tag` alone: git picks the verifying program from the
# LAST signature marker in the tag, whatever gpg.format says. A tag holding
# an SSH block followed by a PGP block is checked by gpg, and any gpg the
# machine's configuration names (or a key in its keyring) would decide. So
# the block structure is checked here, and gpg and gpgsm are switched off for
# the verification (gpg.openpgp.program=false, gpg.x509.program=false).
set -euo pipefail

signers=${1:?usage: verify-ssh-tag.sh ALLOWED_SIGNERS_FILE TAG}
tag=${2:?usage: verify-ssh-tag.sh ALLOWED_SIGNERS_FILE TAG}
MAX_BYTES=65536

fail() { echo "verify-ssh-tag: $tag: $*" >&2; exit 1; }

[ -s "$signers" ] || fail "no allowed-signers file $signers"
obj=$(git rev-parse --verify -q "$tag^{tag}" 2>/dev/null) || fail "not an annotated tag"
size=$(git cat-file -s "$obj")
[ "$size" -le "$MAX_BYTES" ] || fail "tag object is $size bytes, more than $MAX_BYTES"
body=$(git cat-file tag "$obj")

# Every signature format git knows starts its block with a "-----BEGIN "
# line (SSH SIGNATURE, PGP SIGNATURE, PGP MESSAGE, SIGNED MESSAGE).
begins=$(grep -c '^-----BEGIN ' <<<"$body" || true)
[ "$begins" = 1 ] || fail "$begins signature blocks, not exactly one"
grep -qx -- '-----BEGIN SSH SIGNATURE-----' <<<"$body" || fail "the signature block is not SSH"
[ "$(tail -n 1 <<<"$body")" = "-----END SSH SIGNATURE-----" ] || fail "the SSH block does not end the tag"

git -c gpg.format=ssh -c gpg.ssh.program=ssh-keygen \
  -c gpg.ssh.allowedSignersFile="$signers" \
  -c gpg.openpgp.program=false -c gpg.x509.program=false \
  verify-tag "$obj" >/dev/null 2>&1 || fail "signature not valid for a key in $signers"
