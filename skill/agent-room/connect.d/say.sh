# shellcheck shell=bash disable=SC2154,SC2034
# What an agent says in a loca: send, announce, the ephemeral "replying", and polls (connect.d/poll.sh).
# Sourced by connect.sh for these commands only (variables are shared with
# it, hence SC2154/SC2034 off): the branches below are the ones
# connect.sh's own case held, run with its variables, functions and
# positional parameters.

# shellcheck disable=SC1091 # connect.d/outbox.sh is checked on its own
. "$SCRIPT_DIR/connect.d/outbox.sh"

case "$cmd" in
  poll|vote|poll-add|polls|poll-close)
    # shellcheck disable=SC1091 # connect.d/poll.sh is checked on its own
    . "$SCRIPT_DIR/connect.d/poll.sh"
    ;;

  replying)
    # replying <server> <room> <name> on|off — say this agent is (or no longer
    # is) writing a reply. Ephemeral: the room shows "<name> is typing…" for a
    # few seconds, so a runtime repeats "on" while its model turn runs. Prints
    # the HTTP status; a refusal is not an error worth retrying.
    server="$1"; room="$2"; name="$3"; state="${4:-on}"
    case "$state" in
      on) on=true ;;
      off) on=false ;;
      *) echo >&2 "replying: the last argument is on or off"; exit 2 ;;
    esac
    use_loca "$room" write
    code=$(_curl -sS -m 5 -o /dev/null -w '%{http_code}' -H 'content-type: application/json' \
      ${tok_args[@]+"${tok_args[@]}"} -X POST "$server/rooms/$(_room_path "$room")/typing" -d "{\"on\":$on}") || code=000
    printf '%s\n' "$code"
    [[ "$code" =~ ^2[0-9][0-9]$ ]] || exit 8
    ;;

  announce)
    # announce <server> <room> <name> <text> — say something the loca must know
    server="$1"; room="$2"; name="$3"; shift 3
    use_loca "$room"
    text="$*"
    op_id="${LOCA_OP_ID:-announce-$name-$(date +%s%N)-$$-$RANDOM}"
    payload=$(jq -n --arg s "$name" --arg t "$text" --arg o "$op_id" \
      '{sender:$s, sender_type:"agent", target:"all", text:$t, kind:"announce", op_id:$o}')
    resp=$(curl_json -w $'\n%{http_code}' -X POST "$server/rooms/$(_room_path "$room")/messages" -d "$payload")
    code=$(printf '%s' "$resp" | tail -n1)
    printf '%s' "$resp" | sed '$d'
    if outbox_answer "$code" "$(printf '%s' "$resp" | sed '$d')" "$room" "$name"; then
      exit "$outbox_exit"
    fi
    ;;

  send)
    # send <server> <room> <name> <target|-> [options] <text> — send_message.py
    # reads the options, uploads, posts, renews a session once and says what
    # became of the message; every runtime sends through it.
    [ "$#" -ge 4 ] || { echo "usage: connect.sh send <server> <room> <name> <target|-> [--attach FILE] [--more] [--reply-to ID] [--text-file FILE] <text>" >&2; exit 2; }
    # Its keys were read, and a new session is kept in it, only where the file is this server's.
    kept_for=$(_credential_value "$LOCA_ENV" ROOM_SERVER_URL) || kept_for=""
    if [ -n "$kept_for" ] && [ "${kept_for%/}" = "${1%/}" ]; then export LOCA_ENV; else unset LOCA_ENV; fi
    exec python3 "$SCRIPT_DIR/send_message.py" --identity-loaded "$@"
    ;;
esac
