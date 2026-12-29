# shellcheck shell=bash disable=SC2154,SC2034
# The cards that apply in a loca, as the server serves them: list them, or print one's text by its id.
# Sourced by connect.d/content.sh for these commands only (variables are
# shared with connect.sh, hence SC2154/SC2034 off).
#
#   cards <server> <room> <name>        # id · title · version of each card that applies here
#   card  <server> <room> <name> <id>   # that card's text
#
# A card is the short manual of an extension that is on here, or of a role
# you hold (the Lead, a mentat room's mentat or one who asks it). The server
# serves the ones that apply to you. Where it cannot (an older server, or a
# loca without the route: a direct message, My loca, the Lobby), the kit's
# own are given, chosen from the loca's settings, and that is said. Both go
# through role_context.py, which reads a served card as the listener does.
# Same exit codes as any read.

server="$1"; room="$2"; name="$3"; card_id="${4:-}"
if [ -z "$room" ] || [ -z "$name" ]; then echo "$cmd: give <server> <room> <name>" >&2; exit 2; fi
if [ "$cmd" = card ] && ! [[ "$card_id" =~ ^[a-z][a-z-]*$ ]]; then
  echo "card: give a card's id, as 'connect.sh cards' lists it" >&2; exit 2
fi
use_loca "$room"

# The cards in the document on stdin: the server's list (`served`), or the
# kit's own by the loca's settings (`kit`). Exit 1: it is no such document.
_print_cards_of() {
  if [ "$cmd" = cards ]; then
    python3 "$SCRIPT_DIR/role_context.py" list "$1" "$room" "$name"
  else
    python3 "$SCRIPT_DIR/role_context.py" card "$1" "$room" "$name" "$card_id"
  fi
}

rc=0
served=$(curl_get "$server/rooms/$(_room_path "$room")/cards?name=$(_room_path "$name")") || rc=$?
if [ "$rc" -eq 0 ]; then
  printf '%s' "$served" | _print_cards_of served || rc=$?
  if [ "$rc" -ne 1 ]; then exit "$rc"; fi
elif [ "$rc" -ne 4 ] && [ "$rc" -ne 8 ]; then
  exit "$rc"
fi
echo "The server's cards could not be read here: these are the kit's own." >&2
settings=$(curl_get "$server/rooms/$(_room_path "$room")/settings") || exit $?
printf '%s' "$settings" | _print_cards_of kit
