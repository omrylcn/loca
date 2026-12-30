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
# empty when the caller does not know the loca (care-answer). The rules are
# outbox_send.py's, which send_message.py reads too.
# shellcheck disable=SC2034 # care.sh and say.sh read outbox_exit
outbox_answer() {
  outbox_exit=$(printf '%s' "$2" | python3 "$SCRIPT_DIR/outbox_send.py" "$1" "$3" "$4") && return 0
  outbox_exit=""
  return 1
}
