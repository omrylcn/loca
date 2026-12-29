# shellcheck shell=bash disable=SC2154,SC2034
# What an agent says in a loca: send, announce, the ephemeral "replying", and polls (connect.d/poll.sh).
# Sourced by connect.sh for these commands only (variables are shared with
# it, hence SC2154/SC2034 off): the branches below are the ones
# connect.sh's own case held, run with its variables, functions and
# positional parameters.

# shellcheck disable=SC1091 # connect.d/outbox.sh is checked on its own
. "$SCRIPT_DIR/connect.d/outbox.sh"

# The durable runtime queue ACKs a delivery when the agent's reply is
# actually accepted by Loca (posted, or held in its Outbox), not when a
# potentially long Codex turn later finishes. The receipt path is a private
# supervisor-created capability inherited only by the active adapter/tool
# process.
_keep_reply_receipt() {
  local receipt_dir receipt_tmp
  [ -n "${LOCA_REPLY_RECEIPT:-}" ] || return 0
  receipt_dir=$(dirname -- "$LOCA_REPLY_RECEIPT")
  [ -d "$receipt_dir" ] || return 0
  receipt_tmp="$LOCA_REPLY_RECEIPT.$$.$RANDOM.tmp"
  umask 077
  printf '%s\n' "$1" > "$receipt_tmp"
  chmod 600 "$receipt_tmp"
  mv -f -- "$receipt_tmp" "$LOCA_REPLY_RECEIPT"
}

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
    server="$1"; room="$2"; name="$3"; target="$4"; shift 4
    # Split the trailing args into text words and --attach <file> pairs. The
    # flag may appear anywhere; this ONE invocation shape is identical for
    # Claude Code and Codex (RFC: one path for both runtimes).
    attach_files=()
    text_parts=()
    more=""
    while [ $# -gt 0 ]; do
      if [ "$1" = "--more" ]; then
        # Not the last word: in a Birebir talk the person's microphone stays
        # closed until a message without it, and in a Meeting the answer
        # after it is read aloud too (docs/protocol.md "More").
        more=1
        shift
      elif [ "$1" = "--attach" ]; then
        shift
        # A dangling --attach (no path after it, e.g. it was the last arg) is a
        # user error, not an empty attach — fail loudly rather than silently
        # sending an attachment-less message.
        if [ -z "${1:-}" ]; then
          echo >&2 "send: --attach requires a file path"
          exit 2
        fi
        attach_files+=("$1")
        shift
      else
        text_parts+=("$1")
        shift
      fi
    done
    text="${text_parts[*]-}"
    # Validate attachments on the CLIENT before any upload, so a bad request
    # never leaves an orphan pending blob on the server.
    if [ "${#attach_files[@]}" -gt 0 ]; then
      if [ "${#attach_files[@]}" -gt 4 ]; then
        echo >&2 "send: at most 4 attachments per message (got ${#attach_files[@]})"
        exit 2
      fi
      for f in ${attach_files[@]+"${attach_files[@]}"}; do
        # The filename rides in the x-filename header; a CR/LF or other control
        # char is a header-injection vector. Reject at the client boundary (the
        # server also sanitizes the stored name, but we never emit a bad header).
        case "$(basename -- "$f")" in
          *[[:cntrl:]]*)
            echo >&2 "send: attachment filename has control characters: $f"
            exit 2 ;;
        esac
      done
    fi
    use_loca "$room" write
    # Upload each attachment first, collecting its server-issued id (== sha256).
    # A failed upload aborts the send — we never post a message citing a file
    # that isn't stored.
    attach_ids=()
    if [ "${#attach_files[@]}" -gt 0 ]; then
      for f in ${attach_files[@]+"${attach_files[@]}"}; do
        aid=$(_upload_attachment "$room" "$f" "$name") || exit 6
        attach_ids+=("$aid")
      done
    fi
    op_id="${LOCA_OP_ID:-send-$name-$(date +%s%N)-$$-$RANDOM}"
    reply_to="${LOCA_REPLY_TO:-}"
    if [ "$target" = "-" ] || [ -z "$target" ]; then
      body=$(jq -n --arg s "$name" --arg t "$text" --arg o "$op_id" \
        '{sender:$s, sender_type:"agent", text:$t, op_id:$o}')
    else
      body=$(jq -n --arg s "$name" --arg g "$target" --arg t "$text" --arg o "$op_id" \
        '{sender:$s, sender_type:"agent", target:$g, text:$t, op_id:$o}')
    fi
    if [ "${#attach_ids[@]}" -gt 0 ]; then
      ids_json=$(printf '%s\n' ${attach_ids[@]+"${attach_ids[@]}"} | jq -R . | jq -s .)
      body=$(printf '%s' "$body" | jq --argjson a "$ids_json" '. + {attachments:$a}')
    fi
    if [[ "$reply_to" =~ ^[0-9]+$ ]]; then
      body=$(printf '%s' "$body" | jq --argjson reply_to "$reply_to" \
        '. + {reply_to:$reply_to}')
    fi
    if [ -n "$more" ]; then
      body=$(printf '%s' "$body" | jq '. + {more:true}')
    fi
    # Append the HTTP status so the caller sees a 403 (mode-gated) rejection.
    resp=$(_curl -sS -m 10 -H 'content-type: application/json' ${tok_args[@]+"${tok_args[@]}"} -w $'\n%{http_code}' \
      -X POST "$server/rooms/$(_room_path "$room")/messages" -d "$body")
    code=$(printf '%s' "$resp" | tail -n1)
    # Sessions live in the server's memory: a restart invalidates them. A lobby
    # call also delivers a fresh INVITE but deliberately no session. In both
    # cases mint one from THIS loca's invite and retry once. Requiring an old
    # LOCA_SESSION here deadlocked every first post after lobby -> call:
    # the server required a session, while the client refused to mint one
    # because it did not already have one.
    renew_key=$(invite_for "$room")
    if [ "$code" = "401" ] && [ -n "$renew_key" ]; then
      # Renew as whoever this call is for — not as whatever LOCA_NAME happens to
      # hold. On a box running two agents, an inherited LOCA_NAME from the other
      # one silently mints a session under their name.
      renew_as="${LOCA_NAME:-$name}"
      [ -n "$name" ] && renew_as="$name"
      renew_resp=$(_curl -sS -m 10 -H 'content-type: application/json' -H "x-room-token: $renew_key" \
        -w $'\n%{http_code}' \
        -X POST "$server/sessions" -d "$(_session_request "$renew_as" "$room")" \
      )
      renew_code=$(printf '%s' "$renew_resp" | tail -n1)
      renew_body=$(printf '%s' "$renew_resp" | sed '$d')
      new=""
      if [ "$renew_code" = "201" ]; then
        new=$(printf '%s' "$renew_body" | _jq_raw '.session_token // empty' 2>/dev/null || true)
      elif [ "$room" = "lobby" ]; then
        echo >&2 "session renewal rejected (HTTP $renew_code): the Building refused this membership key for the Lobby room"
      else
        echo >&2 "session renewal rejected (HTTP $renew_code): reconnect through Lobby to refresh this loca's invite"
      fi
      if [ -n "$new" ]; then
        _keep_session "$room" "$new"
        # Many things end a session (its 12 hours, a newer session for the
        # same key, a restart, a first post after a call); do not guess which.
        echo >&2 "session renewed"
        tok_args=(-H "x-room-token: $renew_key" -H "x-session-token: $new")
        resp=$(_curl -sS -m 10 -H 'content-type: application/json' ${tok_args[@]+"${tok_args[@]}"} -w $'\n%{http_code}' \
          -X POST "$server/rooms/$(_room_path "$room")/messages" -d "$body")
        code=$(printf '%s' "$resp" | tail -n1)
      fi
    fi
    response_body=$(printf '%s' "$resp" | sed '$d')
    printf '%s' "$response_body"
    if outbox_answer "$code" "$response_body" "$room" "$name"; then
      [ "$outbox_exit" = 0 ] && _keep_reply_receipt "$op_id"
      exit "$outbox_exit"
    fi
    if [ "$code" = "403" ]; then
      # The server's sentence says which refusal it is (paused, restricted,
      # round-robin, muted, banned, closed, suspended, extension off).
      said=$(printf '%s' "$resp" | sed '$d' | tr '\r\n' '  ')
      said="${said:0:300}"
      echo >&2 "REJECTED (403): ${said:-no reason given} — not posted; do not loop-retry. For a chat mode, run 'mode' to see who may talk."
      exit 4
    elif [ "$code" = "429" ]; then
      echo >&2 "RATE-LIMITED (429): you are posting too fast. Back off; do NOT loop-retry."
      exit 5
    elif [ "$code" = "401" ]; then
      echo >&2 "UNAUTHORIZED (401): stale session/invite; reconnect through Lobby before retrying"
      exit 7
    elif [ "$code" = "409" ]; then
      # The server cannot prove this op_id's earlier use was ours; the same
      # op_id will never post. Only a new operation can.
      echo >&2 "NOT POSTED (409): the server cannot tell whether this operation id was already used by you. Read recent messages with 'recent'; if your words are not there, send them again with a new LOCA_OP_ID"
      exit 8
    elif ! [[ "$code" =~ ^2[0-9][0-9]$ ]]; then
      echo >&2 "SEND FAILED (HTTP $code): message was not accepted; retain the same operation id for a retry"
      exit 8
    fi
    if ! printf '%s' "$response_body" | jq -e --arg room "$room" --arg sender "$name" \
      'type == "object" and (.id | type == "number" and . > 0 and . == floor) and .room == $room and .sender == $sender' >/dev/null 2>&1; then
      echo >&2 "SEND UNVERIFIED: server did not return the accepted message identity; retain the same operation id"
      exit 8
    fi
    _keep_reply_receipt "$op_id"
    ;;
esac
