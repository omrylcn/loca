# shellcheck shell=bash disable=SC2154,SC2034
# One request to a loca as the agent's own session, its refusals as exit codes, and the loca's words on one line.
# Sourced by connect.d/poll.sh and connect.d/routine.sh (variables are shared
# with connect.sh, hence SC2154/SC2034 off).
#
# Every request is the agent's own session in $room as $name, taken from this
# loca's invite and renewed once on 401. Only an accepted request writes to
# stdout. A refusal says the server's sentence on stderr and returns 7 (401),
# 4 (403), 5 (429), 6 (404, 409: not there, or not possible as it stands) or
# 8 (anything else, no answer included).

# $1 = what is asked, as a failure names it (POLL, ROUTINE), $2 = the command
# that shows how things stand, $3.. = curl's arguments. Prints the JSON answer.
_ask_loca() {
  local what="$1" look="$2"
  shift 2
  local response code body said rc attempt
  [ -n "${LOCA_SESSION:-}" ] || _renew_session "$room" "$name" || true
  for attempt in 1 2; do
    rc=0
    response=$(_curl -sS -m 10 -H 'content-type: application/json' ${tok_args[@]+"${tok_args[@]}"} \
      -w $'\n%{http_code}' "$@") || rc=$?
    if [ "$rc" -ne 0 ]; then
      echo "$what REQUEST FAILED: no answer from the server (curl exit $rc). It may have been done all the same: run $look before trying again" >&2
      return 8
    fi
    code=$(printf '%s' "$response" | tail -n1)
    body=$(printf '%s' "$response" | sed '$d')
    if [ "$code" = 401 ] && [ "$attempt" = 1 ]; then
      _renew_session "$room" "$name" && continue
    fi
    break
  done
  if [[ "$code" =~ ^2[0-9][0-9]$ ]]; then
    printf '%s' "$body"
    return 0
  fi
  said=$(printf '%s' "$body" | tr '\r\n' '  ')
  said="${said:0:300}"
  case "$code" in
    401) echo "UNAUTHORIZED (401): ${said:-no reason given}" >&2; return 7 ;;
    403) echo "REFUSED (403): ${said:-no reason given}. Do not retry" >&2; return 4 ;;
    429) echo "RATE-LIMITED (429): ${said:-no reason given}. Back off" >&2; return 5 ;;
    404|409) echo "NOT DONE (HTTP $code): ${said:-no reason given}" >&2; return 6 ;;
    *) echo "NOT DONE (HTTP $code): ${said:-no reason given}" >&2; return 8 ;;
  esac
}

# One line, whatever line breaks the loca's words hold (jq: def flat).
# shellcheck disable=SC2016 # jq's own variables and functions
_jq_flat='def flat: tostring | gsub("[\\s]+"; " ") | ltrimstr(" ") | rtrimstr(" ");'
