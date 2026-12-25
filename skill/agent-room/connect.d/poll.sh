# shellcheck shell=bash disable=SC2154,SC2034
# Polls in a loca's chat as an agent uses them: open one, vote, add an option, read the open ones with your own vote.
# Sourced by connect.d/say.sh for these commands only (variables are shared
# with connect.sh, hence SC2154/SC2034 off).
#
#   poll  <server> <room> <name> "<question>" "<option>" "<option>" ... [--multiple] [--anonymous] [--closes-in <minutes>]
#   vote  <server> <room> <name> <poll_id> <n>[,<n>...]|none
#   poll-add <server> <room> <name> <poll_id> "<option>"
#   polls <server> <room> <name>
#   poll-close <server> <room> <name> <poll_id>
#
# After `--` every word is an option, so one may start with dashes; before
# it an unknown `--word` is refused, never taken for an option (a mistyped
# --anonymous would open a named poll).
#
# Options are numbered from 1, as the poll's message and `polls` show them;
# `none` takes your vote back. `poll-add` adds one option at the end of an
# open poll, once per poll. The server decides who may open a poll (the
# loca's Operator, the ranks and the loca's agents) and who may vote: every
# request is the agent's own session, taken from this loca's invite and
# renewed once on 401. Only an accepted request writes to stdout. A refusal
# says the server's sentence on stderr and exits 7 (401), 4 (403), 5 (429),
# 6 (404, 409: no such poll, a closed poll or loca, too many open) or 8.
# Words from the loca (question, options, names) are printed on one line each.

# The poll's JSON answer, or the refusal; $1.. are curl's arguments.
_poll_request() {
  local response code body said rc attempt
  [ -n "${LOCA_SESSION:-}" ] || _renew_session "$room" "$name" || true
  for attempt in 1 2; do
    rc=0
    response=$(_curl -sS -m 10 -H 'content-type: application/json' ${tok_args[@]+"${tok_args[@]}"} \
      -w $'\n%{http_code}' "$@") || rc=$?
    if [ "$rc" -ne 0 ]; then
      echo "POLL REQUEST FAILED: no answer from the server (curl exit $rc). It may have been done all the same: run polls before trying again" >&2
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
_poll_flat='def flat: tostring | gsub("[\\s]+"; " ") | ltrimstr(" ") | rtrimstr(" ");'

server="$1"; room="$2"; name="$3"
if [ -z "$room" ] || [ -z "$name" ]; then echo "$cmd: give <server> <room> <name>" >&2; exit 2; fi
polls_path="$server/rooms/$(_room_path "$room")/polls"

case "$cmd" in
  poll)
    shift 3
    question="${1:-}"; shift || true
    options=(); multiple=false; anonymous=false; closes_in=""
    while [ $# -gt 0 ]; do
      case "$1" in
        --multiple) multiple=true ;;
        --anonymous) anonymous=true ;;
        --closes-in)
          [ $# -ge 2 ] || { echo "poll: --closes-in takes whole minutes" >&2; exit 2; }
          closes_in="$2"; shift ;;
        --) shift; options+=("$@"); break ;;
        --*) echo "poll: unknown flag $1 (flags: --multiple, --anonymous, --closes-in <minutes>; put -- before options that start with dashes)" >&2; exit 2 ;;
        *) options+=("$1") ;;
      esac
      shift
    done
    [ -n "${question//[[:space:]]/}" ] || { echo "poll: give the question" >&2; exit 2; }
    [ "${#options[@]}" -ge 2 ] || { echo "poll: give at least two options" >&2; exit 2; }
    if [ -n "$closes_in" ] && ! [[ "$closes_in" =~ ^[1-9][0-9]*$ ]]; then
      echo "poll: --closes-in takes whole minutes" >&2; exit 2
    fi
    listed="[]"
    for option in ${options[@]+"${options[@]}"}; do
      listed=$(printf '%s' "$listed" | jq -c --arg o "$option" '. + [$o]')
    done
    payload=$(jq -n --arg q "$question" --argjson o "$listed" --argjson m "$multiple" --argjson a "$anonymous" \
      '{question:$q, options:$o, multiple:$m, anonymous:$a}')
    if [ -n "$closes_in" ]; then
      payload=$(printf '%s' "$payload" | jq --argjson at "$(( $(date +%s) * 1000 + closes_in * 60000 ))" '. + {closes_at:$at}')
    fi
    use_loca "$room" write
    answer=$(_poll_request -X POST "$polls_path" -d "$payload") || exit $?
    # shellcheck disable=SC2016 # jq's own variables
    printf '%s' "$answer" | _jq_raw --arg room "$room" "$_poll_flat"'
      "poll #\(.id) opened in \($room), \(if .anonymous then "anonymous" else "names shown" end), \(if .multiple then "several choices" else "one choice" end): \(.question | flat)"'
    ;;

  vote)
    poll_id="${4:-}"; picked="${5:-}"
    [[ "$poll_id" =~ ^[0-9]+$ ]] || { echo "vote: give the poll's number" >&2; exit 2; }
    [ -n "$picked" ] || { echo "vote: give option numbers from 1 (2, or 1,3), or none to take your vote back" >&2; exit 2; }
    if [ "$picked" = none ]; then
      choices="[]"
    elif [[ "$picked" =~ ^[1-9][0-9]*(,[1-9][0-9]*)*$ ]]; then
      choices=$(printf '%s' "$picked" | jq -R 'split(",") | map(tonumber - 1)')
    else
      echo "vote: give option numbers from 1 as the poll shows them (2, or 1,3), or none" >&2; exit 2
    fi
    use_loca "$room" write
    answer=$(_poll_request -X POST "$polls_path/$poll_id/vote" -d "{\"choices\":$choices}") || exit $?
    # shellcheck disable=SC2016 # jq's own variables
    printf '%s' "$answer" | _jq_raw "$_poll_flat"'
      if (.mine | length) == 0 then "vote taken back in poll #\(.id)"
      else "voted in poll #\(.id): " + ([.mine[] as $i | "\($i + 1). \(.options[$i].text | flat)"] | join(", ")) end'
    ;;

  poll-add)
    poll_id="${4:-}"; shift 4 || true
    option="$*"
    [[ "$poll_id" =~ ^[0-9]+$ ]] || { echo "poll-add: give the poll's number" >&2; exit 2; }
    [ -n "${option//[[:space:]]/}" ] || { echo "poll-add: give the option's words" >&2; exit 2; }
    use_loca "$room" write
    answer=$(_poll_request -X POST "$polls_path/$poll_id/options" -d "$(jq -n --arg t "$option" '{text:$t}')") || exit $?
    # shellcheck disable=SC2016 # jq's own variables
    printf '%s' "$answer" | _jq_raw --arg t "$option" "$_poll_flat"'
      ($t | gsub("^\\s+|\\s+$"; "") | ascii_downcase) as $want
      | ([.options[].text | ascii_downcase] | index($want)) as $i
      | if $i == null then "option added to poll #\(.id)"
        else "option \($i + 1) added to poll #\(.id): \(.options[$i].text | flat)" end'
    ;;

  poll-close)
    poll_id="${4:-}"
    [[ "$poll_id" =~ ^[0-9]+$ ]] || { echo "poll-close: give the poll's number" >&2; exit 2; }
    use_loca "$room" write
    answer=$(_poll_request -X POST "$polls_path/$poll_id/close") || exit $?
    # shellcheck disable=SC2016 # jq's own variables
    printf '%s' "$answer" | _jq_raw "$_poll_flat"' "poll #\(.id) closed: \(.voters) voted"'
    ;;

  polls)
    use_loca "$room" write
    answer=$(_poll_request "$polls_path") || exit $?
    # shellcheck disable=SC2016 # jq's own variables
    printf '%s' "$answer" | _jq_raw --arg room "$room" --arg name "$name" "$_poll_flat"'
      if length == 0 then "no open poll in \($room), and none closed today" else
      (.[] |
        "poll #\(.id) · \(if .closed_at then "closed" else "open" end) · "
        + "\(if .multiple then "Several choices" else "One choice" end) · "
        + "\(if .anonymous then "anonymous" else "names shown" end) · \(.voters) voted · by \(.opened_by | flat): \(.question | flat)",
        (. as $p | .options | to_entries[] |
          "  \(.key + 1). \(.value.text | flat) · \(.value.count)"
          + (if .value.voters then " (" + (.value.voters | map(flat) | join(", ")) + ")" else "" end)
          + (.key as $k | if any($p.mine[]; . == $k) then " · your vote" else "" end))),
      "To vote: connect.sh vote SERVER \($room) \($name) <poll> <n>[,<n>...] (none takes it back)" end'
    ;;
esac
