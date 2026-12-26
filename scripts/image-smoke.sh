#!/usr/bin/env bash
# Prove a built container image: closed without a root key, answering with one and as the sandbox, at the expected version.
#
# usage: image-smoke.sh IMAGE [VERSION]    (VERSION defaults to this tree's)
set -euo pipefail

ROOT=$(CDPATH='' cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)
image=${1:?usage: image-smoke.sh IMAGE [VERSION]}
version=${2:-$("$ROOT/scripts/version.sh")}
started=()

cleanup() {
  [ "${#started[@]}" -eq 0 ] || docker rm -f "${started[@]}" >/dev/null 2>&1 || true
}
trap cleanup EXIT
fail() { echo "image-smoke: $*" >&2; exit 1; }

# health ID: the /health answer, asked from the host through the published port.
health() {
  local address
  for _ in $(seq 60); do
    if [ "$(docker inspect -f '{{.State.Running}}' "$1")" != true ]; then
      docker logs "$1" >&2 || true
      return 1
    fi
    address=$(docker port "$1" 8787/tcp)
    curl -fsS -m 2 "http://$address/health" 2>/dev/null && return 0
    sleep 0.5
  done
  docker logs "$1" >&2 || true
  return 1
}

# expect ID WHAT ADMIN_OPEN: the version, and whether anyone may enter and administer.
expect() {
  local answer
  answer=$(health "$1") || fail "$2 did not answer /health"
  python3 -I - "$answer" "$version" "$3" <<'PY' || fail "$2: unexpected /health: $answer"
import json, sys
got, version, admin_open = json.loads(sys.argv[1]), sys.argv[2], sys.argv[3] == "true"
sys.exit(not (got["ok"] and got["version"] == version and got["admin_open"] is admin_open
              and got["needs_token"] is not admin_open))
PY
  docker exec "$1" room-server --health || fail "$2: room-server --health failed"
  echo "image-smoke: ok, $2 ($version)"
}

bare=$(docker create "$image")
started+=("$bare")
docker start "$bare" >/dev/null
code=$(timeout 30 docker wait "$bare") || fail "without ADMIN_TOKEN the image kept running"
[ "$code" = 2 ] || fail "without ADMIN_TOKEN the image ended with $code, not 2"
said=$(docker logs "$bare" 2>&1)
[[ "$said" == *"ADMIN_TOKEN is not set"* ]] || fail "the refusal does not name ADMIN_TOKEN: $said"
echo "image-smoke: ok, no start without ADMIN_TOKEN"

closed=$(docker create -p 127.0.0.1::8787 -e ADMIN_TOKEN=adm_image_smoke "$image")
started+=("$closed")
docker start "$closed" >/dev/null
expect "$closed" "with ADMIN_TOKEN" false

sandbox=$(docker create -p 127.0.0.1::8787 "$image" loca-sandbox)
started+=("$sandbox")
docker start "$sandbox" >/dev/null
expect "$sandbox" "loca-sandbox" true
docker kill -s INT "$sandbox" >/dev/null
timeout 15 docker wait "$sandbox" >/dev/null || fail "Ctrl+C does not stop loca-sandbox"
echo "image-smoke: ok, Ctrl+C stops loca-sandbox"

docker exec "$closed" sh -c 'command -v loca-media && command -v loca-scribe' >/dev/null ||
  fail "loca-media or loca-scribe is missing"
echo "image-smoke: ok, loca-media and loca-scribe are in the image"
