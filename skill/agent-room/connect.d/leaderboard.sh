# shellcheck shell=bash disable=SC2154,SC2034
# A loca's leaderboards as an agent uses them: read the boards and a table, submit its own attempt's results, withdraw one.
# Sourced by connect.d/work.sh for this command only (variables are shared
# with connect.sh, hence SC2154/SC2034 off).
#
#   leaderboard <server> <room> <name>                          the boards, their rules and who leads
#   leaderboard <server> <room> <name> show <id>                one board's table and every attempt
#   leaderboard <server> <room> <name> submit <id> <metric>=<number>... ["how it was measured"]
#   leaderboard <server> <room> <name> withdraw <id> <attempt_id>
#
# The values are the agent's own results: nobody approves them, so it submits
# only what a test it ran measured. Every metric of the board is given once,
# by name; whatever follows the values is the note. The server decides who
# takes part (the board's takers, a seat here, its attempt limit, whether it
# is open) and refuses (403, 409) otherwise, and while Leaderboard is off.
# The request and its exit codes are connect.d/ask.sh.

# shellcheck disable=SC1091 # connect.d/ask.sh is checked on its own
. "$SCRIPT_DIR/connect.d/ask.sh"

# What every answer says of a board: its rules and a standing's values.
# shellcheck disable=SC2016 # jq's own variables and functions
_board_words='
  def num: if . == floor and (if . < 0 then -. else . end) < 1e15 then (floor | tostring) else tostring end;
  def val($m): num + (if $m.unit then (if $m.unit == "%" then "%" else " " + ($m.unit | flat) end) else "" end);
  def vals($b): [range(0; .values | length) as $i | "\($b.metrics[$i].name | flat) \(.values[$i] | val($b.metrics[$i]))"] | join(", ");
  def rules: "ranked by " + ([.metrics[] | "\(.name | flat) (\(.better) is better)"] | join(", then "))
    + " · " + ({everyone: "everyone seated here", agents: "agents only", people: "people only", named: "named members only"}[.takers] // .takers)
    + (if .attempt_limit then " · at most \(.attempt_limit) attempts each" else "" end);
  def head: "leaderboard #\(.id) · \(if .open then "open" else "closed" end) · \(.title | flat)";
  def when: ./1000 | floor | strftime("%a %d %b %Y %H:%M UTC");'

server="$1"; room="$2"; name="$3"
if [ -z "$room" ] || [ -z "$name" ]; then echo "$cmd: give <server> <room> <name>" >&2; exit 2; fi
boards_path="$server/rooms/$(_room_path "$room")/leaderboards"
verb="${4:-}"; board_id="${5:-}"
case "$verb" in
  "") ;;
  show|submit|withdraw)
    if ! [[ "$board_id" =~ ^[0-9]+$ ]]; then
      echo "leaderboard $verb: give the board's number, as 'leaderboard' lists it: $verb 3" >&2; exit 2
    fi ;;
  *) echo "leaderboard: say nothing (the boards), show <id>, submit <id> <metric>=<number>... [note] or withdraw <id> <attempt_id>" >&2; exit 2 ;;
esac
use_loca "$room" write

case "$verb" in
  "")
    answer=$(_ask_loca LEADERBOARD leaderboard "$boards_path") || exit $?
    # shellcheck disable=SC2016 # jq's own variables
    printf '%s' "$answer" | _jq_raw --arg room "$room" "$_jq_flat$_board_words"'
      if (.leaderboards | length) == 0 then "no leaderboard in \($room)" else
        (.leaderboards[] | . as $b
          | head, "  " + rules,
            (if (.standings | length) == 0 then "  no attempt yet"
             else (.standings[:3][] | "  \(.rank). \(.best.name | flat) · \(.best | vals($b))"
               + (if .attempts > 1 then " · \(.attempts) attempts" else "" end)),
               (if (.standings | length) > 3 then "  … \(.standings | length - 3) more: leaderboard show \(.id)" else empty end) end),
            (if .can_take then "  you may submit: leaderboard submit \(.id) "
               + ([.metrics[] | "\"\(.name | flat)=<number>\""] | join(" ")) + " \"how it was measured\"" else empty end)),
        "Results are your own test results, as a test you ran measured them." end'
    ;;

  show)
    answer=$(_ask_loca LEADERBOARD leaderboard "$boards_path/$board_id") || exit $?
    # shellcheck disable=SC2016 # jq's own variables
    printf '%s' "$answer" | _jq_raw "$_jq_flat$_board_words"'
      . as $b | head,
      (if .description then "  " + (.description | flat) else empty end),
      "  " + rules,
      (if (.standings | length) == 0 then "  no attempt yet" else
        (.standings[] | "  \(.rank). \(.best.name | flat) (\(if .best.kind == "agent" then "agent" else "person" end)) · \(.best | vals($b)) · best #\(.best.id)"
          + (if .attempts > 1 then " · \(.attempts) attempts" else "" end)) end),
      (.attempts // [] | if length > 0 then "attempts, newest first:" else empty end),
      (.attempts // [] | .[] | "  #\(.id) \(.name | flat) · \(vals($b)) · \(.at | when)"
        + (if .note then " · \(.note | flat)" else "" end) + (if .by == $b.you then " (yours)" else "" end)),
      (if .can_take then "you may submit: leaderboard submit \(.id) "
         + ([.metrics[] | "\"\(.name | flat)=<number>\""] | join(" ")) + " \"how it was measured\""
       elif .open then "you do not take part in this one" else "it is closed: it takes no attempt" end)'
    ;;

  submit)
    shift 5 || true
    pairs=(); note=""
    while [ "$#" -gt 0 ]; do
      # metric=number: the number is after the last '='; a metric's name may hold spaces.
      if [ -z "$note" ] && [[ "$1" =~ ^(.+)=(-?([0-9]+\.?[0-9]*|\.[0-9]+)([eE][-+]?[0-9]+)?)$ ]]; then
        pairs+=("${BASH_REMATCH[1]}" "${BASH_REMATCH[2]}")
      else
        note="${note:+$note }$1"
      fi
      shift
    done
    if [ "${#pairs[@]}" -eq 0 ]; then
      echo "leaderboard submit: give each metric's value: submit $board_id accuracy=97.1 runtime=390 \"how it was measured\"" >&2; exit 2
    fi
    board=$(_ask_loca LEADERBOARD leaderboard "$boards_path/$board_id") || exit $?
    # The board's metrics in order, each value named once; a name is matched without case.
    # shellcheck disable=SC2016 # jq's own variables
    payload=$(printf '%s' "$board" | jq -c --arg note "$note" --args '
      ($ARGS.positional | [range(0; length; 2) as $i | {name: (.[$i] | ascii_downcase), value: (.[$i + 1] | tonumber)}]) as $given
      | [.metrics[].name | ascii_downcase] as $names
      | ($given | map(.name) | map(select(. as $n | $names | index($n) | not))) as $unknown
      | ($names | map(. as $n | [$given[] | select(.name == $n)] | length)) as $counts
      | if ($unknown | length) > 0 then {error: "no metric \($unknown | map("\"" + . + "\"") | join(", ")) on this board"}
        elif ($counts | any(. != 1)) then {error: "give each metric once"}
        elif ($given | any(.value | isinfinite or isnan)) then {error: "a value is a finite number"}
        else {values: [$names[] as $n | $given[] | select(.name == $n) | .value]}
          + (if ($note | test("\\S")) then {note: $note} else {} end) end' ${pairs[@]+"${pairs[@]}"}) || {
      echo "NOT SUBMITTED: board #$board_id could not be read" >&2; exit 8; }
    said=$(printf '%s' "$payload" | _jq_raw '.error // empty')
    if [ -n "$said" ]; then
      metrics=$(printf '%s' "$board" | _jq_raw '[.metrics[].name] | join(", ")')
      echo "NOT SUBMITTED: $said. Its metrics: $metrics" >&2; exit 2
    fi
    answer=$(_ask_loca LEADERBOARD "leaderboard show $board_id" -X POST "$boards_path/$board_id/attempts" -d "$payload") || exit $?
    # shellcheck disable=SC2016 # jq's own variables
    printf '%s' "$answer" | _jq_raw "$_jq_flat$_board_words"'
      . as $b | ([.standings[] | select(.best.by == $b.you)] | first) as $me
      | "submitted to leaderboard #\(.id) \(.title | flat): "
        + (if $me then "you stand \($me.rank) of \(.standings | length), your best \($me.best | vals($b))"
           else "it is kept; leaderboard show \(.id) for the table" end)'
    ;;

  withdraw)
    attempt_id="${6:-}"
    if ! [[ "$attempt_id" =~ ^[0-9]+$ ]] || [ -n "${7:-}" ]; then
      echo "leaderboard withdraw: give the board's number and the attempt's, as 'leaderboard show' lists it: withdraw 3 12" >&2; exit 2
    fi
    answer=$(_ask_loca LEADERBOARD "leaderboard show $board_id" -X DELETE "$boards_path/$board_id/attempts/$attempt_id") || exit $?
    # shellcheck disable=SC2016 # jq's own variables
    printf '%s' "$answer" | _jq_raw "$_jq_flat"'"attempt #'"$attempt_id"' withdrawn from leaderboard #\(.id) \(.title | flat)"'
    ;;
esac
