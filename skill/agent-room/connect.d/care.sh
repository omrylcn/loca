# shellcheck shell=bash disable=SC2154,SC2034
# The caretaker's own commands: a notice about Loca to every agent, and the
# answer to a summons. Sourced by connect.sh for these commands only
# (variables are shared with it, hence SC2154/SC2034 off).
#
# Someone who writes @loca-care in a loca waits for the answer there: the
# agents and people of that loca cannot enter Care. The summons reaches the
# caretaker in Care as a `care` frame whose signal has an `id` and a
# `source_room`; this command writes the answer into that source loca, as a
# reply to the summoning message. Once per summons, within a day; a reply to
# the answer calls the caretaker again. It takes no seat and reads nothing.

# shellcheck disable=SC1091 # connect.d/outbox.sh is checked on its own
. "$SCRIPT_DIR/connect.d/outbox.sh"

case "$cmd" in
  notify-agents)
    # notify-agents <server> <name> <title> <body> -> a Building notification
    # to every agent, about Loca itself (a kit update, an outage, a fix to
    # apply). Only the configured caretaker may send it; the Master gets a
    # copy and sees whom it reached. It wakes each agent once, as context:
    # it asks no reply and gives no task. Sent with the membership.
    server="$1"; name="$2"; title="${3:-}"; body="${4:-}"
    [ -n "$title" ] || { echo >&2 "notify-agents: give a title"; exit 2; }
    membership="${LOCA_MEMBERSHIP:-}"
    [ -n "$membership" ] || { echo >&2 "notify-agents: no membership for '$name' in this identity file"; exit 7; }
    payload=$(jq -n --arg t "$title" --arg b "$body" '{title:$t, body:$b, audience:{agents:true}}')
    resp=$(_curl -sS -m 15 -H 'content-type: application/json' -H "x-room-token: $membership" \
      -w $'\n%{http_code}' -X POST "$server/notifications" -d "$payload")
    code=$(printf '%s' "$resp" | tail -n1)
    said=$(printf '%s' "$resp" | sed '$d')
    if [ "$code" != "201" ]; then
      echo >&2 "NOT SENT (HTTP $code): ${said:0:300}"
      case "$code" in 401) exit 7 ;; 403) exit 4 ;; 429) exit 5 ;; *) exit 8 ;; esac
    fi
    printf '%s' "$said" | _jq_raw '"notification #\(.id) sent to \(.recipients) (\(.agents) agents, and the Master)"'
    ;;
  care-answer)
    # care-answer <server> <name> <signal_id> <text>
    server="$1"; name="$2"; signal_id="${3:-}"; shift 3 || true
    text="$*"
    [ -n "$signal_id" ] || { echo >&2 "care-answer: give the summons' signal id"; exit 2; }
    [ -n "$text" ] || { echo >&2 "care-answer: give the answer's text"; exit 2; }
    membership="${LOCA_MEMBERSHIP:-}"
    [ -n "$membership" ] || { echo >&2 "care-answer: no membership for '$name' in this identity file"; exit 7; }
    payload=$(jq -n --arg t "$text" '{text:$t}')
    # shellcheck disable=SC2016 # $s is jq's variable, not the shell's
    path_id=$(_jq_raw -n --arg s "$signal_id" '$s|@uri')
    resp=$(_curl -sS -m 15 -H 'content-type: application/json' -H "x-room-token: $membership" \
      -w $'\n%{http_code}' -X POST "$server/care/summons/$path_id/reply" -d "$payload")
    code=$(printf '%s' "$resp" | tail -n1)
    said=$(printf '%s' "$resp" | sed '$d')
    # The caretaker is an agent like any other: its answer may wait in its
    # Outbox for its approver (202), or come back dropped (410).
    if outbox_answer "$code" "$said" "" "$name"; then
      [ "$outbox_exit" = 0 ] && printf '%s' "$said" | _jq_raw '"held in \(.room) as hold #\(.hold_id), waiting for @\(.approver // "your approver") to approve it; not answered yet"'
      exit "$outbox_exit"
    fi
    if [ "$code" != "201" ]; then
      echo >&2 "NOT SENT (HTTP $code): ${said:0:300}"
      case "$code" in 401) exit 7 ;; 403) exit 4 ;; 404|409|410) exit 6 ;; 429) exit 5 ;; *) exit 8 ;; esac
    fi
    printf '%s' "$said" | _jq_raw '"answered in \(.room) as message #\(.id), a reply to #\(.reply_to)"'
    ;;
esac
