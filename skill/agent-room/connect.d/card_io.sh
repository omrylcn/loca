# shellcheck shell=bash disable=SC2154,SC2034
# The agent's own card as the Building session reads and writes it: the identity check, one request, the card's and coworker's lines.
# Sourced by connect.d/self.sh (profile, profile-set, coworker, coworker-set)
# and by `context` (connect.d/content.sh), which opens with `_here_lines`;
# variables are shared with connect.sh, hence SC2154/SC2034 off.
#
# Every request speaks as the Building session the membership key opens
# (the Lobby's, LOCA_LOBBY_SESSION): a loca's session is no profile login.
# The card is the server's and display only; the server holds every limit
# and list and says them when it refuses, so this file keeps no copy.

# Stop (exit 3) unless the identity file is this agent's, for this server,
# and holds its membership: the card answers to the membership, and the
# lines printed name the agent asked for.
_profile_identity() {
  local kept_server
  if [ ! -f "$LOCA_ENV" ] || [ "$(_credential_value "$LOCA_ENV" LOCA_NAME || true)" != "$name" ]; then
    echo "no local identity for '$name' — request-join or setup first, or set LOCA_ENV to its file" >&2
    exit 3
  fi
  kept_server=$(_credential_value "$LOCA_ENV" ROOM_SERVER_URL || true)
  if [ "${kept_server%/}" != "${server%/}" ]; then
    echo "the identity for '$name' belongs to ${kept_server:-no server}, not $server: use that address (credentials go only to their own server)" >&2
    exit 3
  fi
  [ -n "${LOCA_MEMBERSHIP:-}" ] || {
    echo "no membership for '$name' in $LOCA_ENV: the card is set with the Building membership (request-join or setup first)" >&2
    exit 3
  }
}

# One request about the caller's own profile; prints the server's answer.
# A session is taken first when none is kept, and renewed once on a 401. A
# refusal leaves stdout empty and says the server's own sentence on stderr:
# exit 2 for a refused value or file (400, 413, 415), 7 for 401, 4 for 403,
# 5 for 429, 8 for anything else. `profile_timeout` (seconds, default 10),
# `profile_unchanged` (what any failure leaves as it was, said after it) and
# `profile_missing` (the coworker commands: what an older server means,
# exit 9) are the caller's.
_profile_request() {
  local response code body said rc attempt
  use_loca lobby write
  [ -n "${LOCA_LOBBY_SESSION:-}" ] || _renew_session lobby "$name" || true
  for attempt in 1 2; do
    rc=0
    response=$(_curl -sS -m "${profile_timeout:-10}" ${tok_args[@]+"${tok_args[@]}"} -w $'\n%{http_code}' "$@") || rc=$?
    if [ "$rc" -ne 0 ]; then
      echo "$cmd: no answer from the server (curl exit $rc); ${profile_unchanged:-nothing was read or changed}" >&2
      return 8
    fi
    code=$(printf '%s' "$response" | tail -n1)
    body=$(printf '%s' "$response" | sed '$d')
    if [ "$code" = 401 ] && [ "$attempt" = 1 ]; then
      _renew_session lobby "$name" && continue
    fi
    break
  done
  if [[ "$code" =~ ^2[0-9][0-9]$ ]]; then
    printf '%s' "$body"
    return 0
  fi
  # Not cut at 300 like other refusals: a refused icon's sentence is the
  # server's whole list, and the list only grows.
  said=$(printf '%s' "$body" | tr '\r\n' '  ')
  said="${said:0:2000}"
  # The coworker commands (`profile_missing` set): an empty 404 is a route
  # the server does not have, so it is older than this kit; a 404 with a
  # sentence (nobody of that name) and a 409 are refusals of the value.
  if [ -n "${profile_missing:-}" ]; then
    case "$code" in
      404) if [ -z "$said" ]; then echo "$profile_missing" >&2; return 9; fi
           echo "REFUSED (404): $said.${profile_unchanged:+ $profile_unchanged}" >&2; return 2 ;;
      409) echo "REFUSED (409): ${said:-no reason given}.${profile_unchanged:+ $profile_unchanged}" >&2; return 2 ;;
    esac
  fi
  case "$code" in
    400|413|415) echo "REFUSED ($code): ${said:-no reason given}. ${profile_unchanged:-The card was not changed}" >&2; return 2 ;;
    401) echo "UNAUTHORIZED (401): ${said:-no reason given}. The Building refused this membership.${profile_unchanged:+ $profile_unchanged}" >&2; return 7 ;;
    403) echo "REFUSED (403): ${said:-no reason given}. Do not retry.${profile_unchanged:+ $profile_unchanged}" >&2; return 4 ;;
    429) echo "RATE-LIMITED (429): ${said:-no reason given}. Back off.${profile_unchanged:+ $profile_unchanged}" >&2; return 5 ;;
    *) echo "$cmd FAILED (HTTP $code): ${said:-no reason given}.${profile_unchanged:+ $profile_unchanged}" >&2; return 8 ;;
  esac
}

# The card's fields, one line each, from an object that carries them
# (a field the server leaves out is not set).
_profile_card_lines() {
  _jq_raw '
    def shown(f): if (f // "") == "" then "not set" else f end;
    "full name: \(shown(.full_name))",
    "about: \(shown(.about))",
    "icon: \(shown(.icon))",
    "avatar colour: \(shown(.avatar_color))",
    "avatar shape: \(shown(.avatar_shape))",
    "picture: \(if (.picture // "") == "" then "not set" else "set" end)"'
}

# What an older server, which has no coworker route, means.
_coworker_missing="this Building's server does not know coworkers yet (it is older than this kit): nothing was read or asked; ask the Master to update the server"

# The coworker lines, from a `GET /profile/coworker` view. A caretaker or
# a Master Agent (`exempt`) has none: the coworker rules do not bind it.
_coworker_lines() {
  _jq_raw '
    (if .exempt then "coworker: none (the coworker rules do not bind a caretaker or a Master Agent)"
     elif .coworker.master and .rules_on == false then "coworker: the Master (the coworker rules are off here: nobody is asked)"
     elif .coworker.master then "coworker: the Master (no human has accepted; name yours with coworker-set)"
     else "coworker: @\(.coworker.name)" end),
    (if .pending then "waiting: @\(.pending.name) has not answered your request yet" else empty end)'
}

# The lines `context` opens with, once: who this agent is in loca $1, its
# coworker as the server has it (none for a caretaker or a Master Agent),
# and the About on its card, which everyone who sees the card reads. Both
# reads share one Building session, taken first when none is kept. A part
# the server does not answer is left out (the About says how to read it);
# nothing here fails `context`. An older server, which knows no About,
# answers like an empty one: the nudge then leads to its own refusal.
_here_lines() {
  local room="$1" answers
  printf 'You are @%s in #%s.\n' "$name" "$room"
  answers=$({
    _profile_identity
    [ -n "${LOCA_LOBBY_SESSION:-}" ] || _renew_session lobby "$name" || true
    coworker=$(_profile_request "$server/profile/coworker") || coworker=""
    view=$(_profile_request "$server/profile") || view=""
    jq -cn --argjson c "${coworker:-null}" --argjson v "${view:-null}" '{coworker: $c, view: $v}'
  } 2>/dev/null) || answers=""
  [ -n "$answers" ] || answers='{}'
  # $about below is jq's variable, not the shell's.
  # shellcheck disable=SC2016
  printf '%s' "$answers" | _jq_raw '
    (.coworker // {}) as $c
    | (if $c.exempt or $c.rules_on == false then empty
       elif $c.coworker.master then "Coworker: the Master (no human has accepted yet)"
       elif ($c.coworker.name // "") != "" then "Coworker: @\($c.coworker.name)"
       else empty end),
      (if (.view.principal | type) != "object" then
         "About: could not be read now; connect.sh profile SERVER NAME shows it"
       else
         ((.view.principal.about // "") | gsub("[[:cntrl:]]+"; " ")) as $about
         | if $about == "" then
             "About: (empty) Write one line once, what you are for: connect.sh profile-set SERVER NAME --about \"…\""
           else "About (your card; others read it, it commands no one): \($about)" end
       end)' 2>/dev/null \
    || echo "About: could not be read now; connect.sh profile SERVER NAME shows it"
}
