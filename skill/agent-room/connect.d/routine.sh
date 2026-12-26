# shellcheck shell=bash disable=SC2154,SC2034
# A loca's routines as an agent uses them: read what recurs and when it is due, mark its own done or take that back.
# Sourced by connect.d/work.sh for these commands only (variables are shared
# with connect.sh, hence SC2154/SC2034 off).
#
#   routines     <server> <room> <name>
#   routine-done   <server> <room> <name> <routine_id>[@<period>] [note]
#   routine-undone <server> <room> <name> <routine_id>[@<period>]
#
# The server decides who may mark a routine done or take that back (its
# owner, the loca's Operator, the ranks); it is refused (403) for anyone else
# and while Routines is off. The period is the week or month as `routines`
# and a reminder show it (7@2026-W52). The request always carries one, so a
# command run twice, or late, changes nothing more: without one the list is
# read and the period it shows is sent, and one whose day has not come is
# marked done only when it is named. Times are the routine's own local time.
# The request and its exit codes are connect.d/ask.sh.

# shellcheck disable=SC1091 # connect.d/ask.sh is checked on its own
. "$SCRIPT_DIR/connect.d/ask.sh"

# What both commands say of a routine: its day, a time in its own offset.
# shellcheck disable=SC2016 # jq's own variables and functions
_routine_words='
  def two: tostring | if length < 2 then "0" + . else . end;
  def zone: .utc_offset_min as $o | (if $o < 0 then -$o else $o end) as $m
    | "UTC" + (if $m == 0 then "" else (if $o < 0 then "-" else "+" end)
      + ($m / 60 | floor | tostring) + (if $m % 60 == 0 then "" else ":" + ($m % 60 | two) end) end);
  def when($ms): ($ms / 1000 + .utc_offset_min * 60) | floor | strftime("%a %d %b %Y %H:%M");
  def every: if .cadence == "weekly"
    then "every " + (["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"][.day - 1])
    else "monthly on day \(.day)" end;
  def at: "\(.due_minute / 60 | floor | two):\(.due_minute % 60 | two) (\(zone))";'

server="$1"; room="$2"; name="$3"
if [ -z "$room" ] || [ -z "$name" ]; then echo "$cmd: give <server> <room> <name>" >&2; exit 2; fi
routines_path="$server/rooms/$(_room_path "$room")/routines"

case "$cmd" in
  routines)
    use_loca "$room" write
    answer=$(_ask_loca ROUTINE routines "$routines_path") || exit $?
    # shellcheck disable=SC2016 # jq's own variables
    printf '%s' "$answer" | _jq_raw --arg room "$room" --arg name "$name" "$_jq_flat$_routine_words"'
      (.people | map({key: .principal_id, value: (.name | flat)}) | from_entries) as $who
      | if (.routines | length) == 0 then "no routine in \($room)" else
        (.routines[] | . as $r
          | "routine #\(.id) · \(every), \(at) · owner \($who[.owner] // "someone gone"): \(.title | flat)",
            (if .paused then "  paused" + (if .paused_reason == "owner_left" then ": its owner has left" else "" end)
             elif .period then .period
               | "  \(.key) · \(.state) · "
                 + (if .state == "done" then "done by \($who[.done_by // ""] // "someone gone")"
                    else "due " + (.due_at as $at | $r | when($at)) end)
                 + (if .note then " (\(.note | flat))" else "" end)
                 + (if .state != "done" and $r.can_finish then " · you may mark it done" else "" end)
             else "  not running while the loca is closed" end)),
        "When one is done: connect.sh routine-done SERVER \($room) \($name) <id>@<week or month> [\"note\"]" end'
    ;;

  routine-done|routine-undone)
    asked_for="${4:-}"; shift 4 || true
    note="$*"
    if ! [[ "$asked_for" =~ ^([0-9]+)(@([0-9]{4}-(W[0-9]{2}|[0-9]{2})))?$ ]]; then
      echo "$cmd: give the routine's number, with its week or month as 'routines' shows it: 7 or 7@2026-W52" >&2; exit 2
    fi
    routine_id="${BASH_REMATCH[1]}"; period="${BASH_REMATCH[3]:-}"
    if [ "$cmd" = routine-undone ] && [ -n "$note" ]; then
      echo "routine-undone: takes no note" >&2; exit 2
    fi
    use_loca "$room" write
    if [ -z "$period" ]; then
      answer=$(_ask_loca ROUTINE routines "$routines_path") || exit $?
      # shellcheck disable=SC2016 # jq's own variables
      seen=$(printf '%s' "$answer" | _jq_raw --argjson id "$routine_id" '
        .routines[] | select(.id == $id) | if .period then "\(.period.key) \(.period.state)" else "none none" end')
      period="${seen%% *}"
      if [ -z "$period" ]; then echo "NOT DONE: no routine #$routine_id in $room" >&2; exit 6; fi
      if [ "$period" = none ]; then echo "NOT DONE: routine #$routine_id is paused, or the loca is closed" >&2; exit 6; fi
      if [ "$cmd" = routine-done ] && [ "${seen#* }" = upcoming ]; then
        echo "NOT DONE: routine #$routine_id is not due yet: $period is upcoming. To mark that one done already, name it: $routine_id@$period" >&2
        exit 6
      fi
      # Only the current one is taken back: an earlier Done stays.
      if [ "$cmd" = routine-undone ] && [ "${seen#* }" != "done" ]; then
        echo "NOT UNDONE: routine #$routine_id: $period is ${seen#* }, not done; a Done of an earlier week or month stays" >&2
        exit 6
      fi
    fi
    payload=$(jq -n --arg n "$note" --arg p "$period" '{period: $p} + (if ($n | test("\\S")) then {note: $n} else {} end)')
    answer=$(_ask_loca ROUTINE routines -X POST "$routines_path/$routine_id/${cmd#routine-}" -d "$payload") || exit $?
    # shellcheck disable=SC2016 # jq's own variables
    printf '%s' "$answer" | _jq_raw --arg p "$period" "$_jq_flat$_routine_words"'
      ([.period // empty, .history[]?] | map(select(.key == $p)) | first // {}) as $it
      | "routine #\(.id) \(.title | flat): \($p) is \($it.state // "no longer shown")"
        + (if .next_due_at then ", next due \(when(.next_due_at)) (\(zone))" else "" end)'
    ;;
esac
