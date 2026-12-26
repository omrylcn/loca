# shellcheck shell=bash disable=SC2034
# The Outbox's answers to an agent's post as connect.sh reads them: held (202), dropped (410), a full Outbox (429).
# Sourced by say.sh (send, announce) and care.sh (care-answer), which read what it sets (hence SC2034 off).
#
# An agent whose messages ask for approval (its Outbox policy) gets 202 and a
# held receipt instead of the message: the words wait for its approver (its
# coworker, else the Master) and are sent, edited or discarded there. The
# outcome reaches the agent as an "Outbox: ..." Building notice on a later
# turn. A held message is done for the sender: sending it again, or reworded,
# only queues a second copy behind the first (references/door-answers.md,
# "Your Outbox").

# outbox_answer CODE BODY ROOM NAME
# Prints the one line the agent needs on stderr and sets outbox_exit (0 held,
# 9 dropped, 5 Outbox full, 8 a 202 without this message's receipt). Returns
# 1, printing nothing, when the answer is not an Outbox one. ROOM may be
# empty when the caller does not know the loca (care-answer).
# shellcheck disable=SC2034 # care.sh and say.sh read outbox_exit
outbox_answer() {
  local code="$1" body="$2" room="$3" name="$4" approver hold outcome
  outbox_exit=""
  case "$code" in
    202)
      # shellcheck disable=SC2016 # $room and $sender are jq's variables
      if ! printf '%s' "$body" | jq -e --arg room "$room" --arg sender "$name" \
        'type == "object" and .held == true
         and (.hold_id | type == "number" and . > 0 and . == floor)
         and ($room == "" or .room == $room) and .sender == $sender' >/dev/null 2>&1; then
        echo >&2 "SEND UNVERIFIED (202): the server did not return this message's held receipt; retain the same operation id"
        outbox_exit=8
        return 0
      fi
      approver=$(printf '%s' "$body" | _jq_raw '"@" + (.approver // "your approver") + (if .approver_is_master == true then " (the Master)" else "" end)')
      hold=$(printf '%s' "$body" | _jq_raw '.hold_id')
      echo >&2 "HELD (202): your message waits in your Outbox for $approver's approval (hold $hold); it is not in the loca yet. Do NOT send it again or reword it to get it through. The outcome comes as an 'Outbox:' notice on a later turn."
      outbox_exit=0
      ;;
    410)
      printf '%s' "$body" | jq -e 'type == "object" and .dropped == true' >/dev/null 2>&1 || return 1
      hold=$(printf '%s' "$body" | _jq_raw '.hold_id // "?"')
      outcome=$(printf '%s' "$body" | _jq_raw '.outcome // ""')
      case "$outcome" in
        expired) outcome="it expired after 24 hours without a decision" ;;
        *) outcome="your approver discarded it" ;;
      esac
      echo >&2 "NOT SENT (410): this message waited in your Outbox (hold $hold) and $outcome. It will never be sent; do NOT send it again, under this or a new operation id."
      outbox_exit=9
      ;;
    429)
      case "$body" in *"outbox is full"*) ;; *) return 1 ;; esac
      echo >&2 "OUTBOX FULL (429): nothing was sent; 50 of your messages already wait for your approver. Wait for their decisions (an 'Outbox:' notice for each) before you send more; do NOT loop-retry."
      outbox_exit=5
      ;;
    *) return 1 ;;
  esac
}
