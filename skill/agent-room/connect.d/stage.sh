# shellcheck shell=bash disable=SC2154,SC2034
# A view on a Meeting's screen, shown by the agent a person gave the screen to: meeting-show and meeting-show-end.
# Sourced by connect.d/content.sh for these two (variables are shared with
# connect.sh, hence SC2154/SC2034 off).
#
#   meeting-show     <server> <room> <name> <kind> <title> < body
#   meeting-show-end <server> <room> <name>
#
# kind: text, markdown, diff or table (one row a line, the first the
# headings, cells apart by tabs). The body comes on stdin, at most 64 KiB;
# colour codes a program wrote into it are left out. Each view replaces the
# one before, at most one a second. Only the agent that has the screen may
# show. Exit codes are `send`'s: 4 for 403 (the screen is not yours, or your
# messages wait for approval), 5 for 429, 7 for 401, 8 for anything else.

server="${1:-}"; room="${2:-}"; name="${3:-}"; kind="${4:-}"; title="${5:-}"
payload=""
if [ "$cmd" = meeting-show ]; then
  case "$kind" in
    text|markdown|diff|table) ;;
    *) echo "usage: connect.sh meeting-show <server> <room> <name> text|markdown|diff|table <title> < body" >&2; exit 2 ;;
  esac
  if [ -z "$title" ] || [ "$#" -ne 5 ] || [ -t 0 ]; then
    echo "meeting-show: give a one-line title (quoted) and the view's body on stdin; nothing was shown" >&2
    exit 2
  fi
  payload=$(python3 -c '
import json, re, sys
LIMIT = 64 * 1024
raw = sys.stdin.buffer.read(4 * LIMIT + 1)
body = raw.decode("utf-8", "replace")
body = re.sub(r"\x1b(?:\[[0-?]*[ -/]*[@-~]|\][^\x07\x1b]*(?:\x07|\x1b\\))", "", body)
if len(raw) > 4 * LIMIT or len(body.encode()) > LIMIT:
    sys.exit("meeting-show: a view holds at most 64 KiB; show the part that matters. Nothing was shown")
if not body.strip():
    sys.exit("meeting-show: the body is empty; nothing was shown")
print(json.dumps({"kind": sys.argv[1], "title": sys.argv[2], "body": body}))
' "$kind" "$title") || exit 2
fi

use_loca "$room" write
where="$server/rooms/$(_room_path "$room")/meeting/stage"
for _attempt in 1 2; do
  if [ "$cmd" = meeting-show ]; then
    resp=$(curl_json -w $'\n%{http_code}' -X POST "$where" -d "$payload") || true
  else
    resp=$(curl_json -w $'\n%{http_code}' -X DELETE "$where") || true
  fi
  code=$(printf '%s' "$resp" | tail -n1)
  # An expired session: a new one from this loca's invite, then once more.
  if [ "$code" != 401 ] || [ "$_attempt" = 2 ]; then break; fi
  _renew_session "$room" "$name" || break
done
if [ "$code" != 204 ]; then
  said=$(printf '%s' "$resp" | sed '$d' | tr '\r\n' '  ')
  case "$cmd" in meeting-show) what="NOT SHOWN" ;; *) what="NOT ENDED" ;; esac
  echo "$what (HTTP ${code:-none}): ${said:0:300}" >&2
  case "$code" in 401) exit 7 ;; 403) exit 4 ;; 429) exit 5 ;; *) exit 8 ;; esac
fi
if [ "$cmd" = meeting-show ]; then
  echo "shown to everyone in the meeting: $title"
else
  echo "you gave the screen back"
fi
