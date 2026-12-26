#!/bin/sh
# Start an open, throwaway room-server for trying Loca on one machine: no root key, no invites, no sessions, no rate limit.
#
# In the container image as `loca-sandbox`:
#   docker run --rm -p 127.0.0.1:8787:8787 ghcr.io/omrylcn/loca loca-sandbox
# Anyone who reaches the port is in charge: publish it on 127.0.0.1 only.
set -eu
unset ADMIN_TOKEN ROOM_TOKEN
export REQUIRE_ADMIN_TOKEN=0 REQUIRE_INVITE=0 REQUIRE_SESSIONS=0 RATE_LIMIT=0
echo "loca-sandbox: open to anyone who reaches this port; for trying Loca on this machine only." >&2
# The server handles no signals, and PID 1 of a container without a handler
# gets none: this shell stays in front, so Ctrl+C and `docker stop` end it.
room-server &
server=$!
trap 'kill "$server" 2>/dev/null' INT TERM
code=0
wait "$server" || code=$?
exit "$code"
