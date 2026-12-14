# shellcheck shell=bash disable=SC2154,SC2034
# This agent's own settings: its user, its coworker and its card (full name, icon, avatar, picture).
# Sourced by connect.sh for these commands only (variables are shared with
# it, hence SC2154/SC2034 off).
#
# `owner` is kept beside the identity, never sent to the server. The card is
# the server's, and display only: the @name stays the identity that mentions,
# authority and attribution are bound to. The server holds the closed lists of
# icons, colours and shapes and says them when it refuses a value; this file
# keeps no copy of them. `profile`, `profile-set`, `coworker` and
# `coworker-set` speak as the Building session the membership key opens (the
# Lobby's, LOCA_LOBBY_SESSION): a loca's session is no profile login.
#
# The coworker is the server's record: the human this agent works with,
# named here and accepted by that human in their own notifications, or the
# Master while no human has accepted. Recording it restricts nothing.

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
    "icon: \(shown(.icon))",
    "avatar colour: \(shown(.avatar_color))",
    "avatar shape: \(shown(.avatar_shape))",
    "picture: \(if (.picture // "") == "" then "not set" else "set" end)"'
}

# Copy the picture file $1 once into a private temporary file
# (`picture_copy`, removed on exit) and stop (exit 2), sending nothing,
# unless it is a regular file of at most 256 KiB that starts as a PNG, JPEG
# or WebP file does. The copy is what is checked and what is sent, so the
# file checked is the file sent. `-` (standard input) is no file here. The
# server checks the rest; this keeps anything else (a device, /proc, a
# text file) home.
_profile_picture_file() {
  local file="$1" size magic
  if [ "$file" = - ]; then
    echo "profile-set: --picture takes a file, not - (standard input)" >&2; exit 2
  fi
  if [ ! -f "$file" ] || [ ! -r "$file" ]; then
    echo "profile-set: cannot read the picture file $file" >&2; exit 2
  fi
  picture_copy=$(umask 077 && mktemp "${TMPDIR:-/tmp}/loca-picture.XXXXXX") || {
    echo "profile-set: could not make a temporary copy of $file" >&2; exit 2
  }
  trap 'rm -f "${picture_copy:-}"' EXIT
  # One byte past the limit is enough to know the file is too large.
  if ! head -c 262145 -- "$file" > "$picture_copy"; then
    echo "profile-set: cannot read the picture file $file" >&2; exit 2
  fi
  size=$(wc -c < "$picture_copy" | tr -d ' ')
  if [ "${size:-0}" -gt 262144 ]; then
    echo "profile-set: $file is over 256 KiB; a picture is at most 256 KiB" >&2; exit 2
  fi
  magic=$(LC_ALL=C head -c 12 "$picture_copy" | od -An -tx1 | tr -d ' \n')
  case "$magic" in
    89504e470d0a1a0a*|ffd8ff*|52494646????????57454250) ;;
    *) echo "profile-set: $file is not a PNG, JPEG or WebP file" >&2; exit 2 ;;
  esac
}

# What an older server, which has no coworker route, means.
_coworker_missing="this Building's server does not know coworkers yet (it is older than this kit): nothing was read or asked; ask the Master to update the server"

# The coworker lines, from a `GET /profile/coworker` view. A caretaker or
# a Master Agent (`exempt`) has none: the coworker rules do not bind it.
_coworker_lines() {
  _jq_raw '
    (if .exempt then "coworker: none (the coworker rules do not bind a caretaker or a Master Agent)"
     elif .coworker.master then "coworker: the Master (no human has accepted; name yours with coworker-set)"
     else "coworker: @\(.coworker.name)" end),
    (if .pending then "waiting: @\(.pending.name) has not answered your request yet" else empty end)'
}

_profile_usage() {
  echo "usage: connect.sh profile-set <server> <name> [--full-name \"...\"] [--icon X] [--color X] [--shape X] [--picture FILE] [--clear full-name|icon|color|shape|picture]..." >&2
  echo "  each field at most once; an empty value (--full-name \"\") clears it, as --clear does" >&2
  echo "  --picture sends a square PNG, JPEG or WebP file of 64-512 px and at most 256 KiB, as it is" >&2
  exit 2
}

case "$cmd" in
  owner)
    # Who this agent's user is (references/authority.md): their exact Loca
    # @name. Only that person, verified by the server, asks for what is the
    # user's own (level 3); everyone at the table works on the loca's
    # project. Shown, set, or cleared here; never a credential.
    server="$1"; name="${2:?name required}"; user="${3:-}"
    if [ ! -f "$LOCA_ENV" ] || [ "$(_credential_value "$LOCA_ENV" LOCA_NAME || true)" != "$name" ]; then
      echo "no local identity for '$name' — set its user after setup or request-join" >&2
      exit 3
    fi
    if [ -z "$user" ]; then
      _owner_line
      exit 0
    fi
    if [ "$user" = "--clear" ]; then
      printf '%s\0%s\0' LOCA_OWNER "" | _credential_patch
      LOCA_OWNER=""
      _owner_line
      exit 0
    fi
    user="${user#@}"
    if ! [[ "$user" =~ ^[A-Za-z0-9][A-Za-z0-9._-]{0,63}$ ]]; then
      echo "a user is a Loca @name: 1-64 ASCII letters, digits, dot, dash, or underscore, starting with a letter or digit" >&2
      exit 2
    fi
    if [ "$user" = "$name" ]; then
      echo "an agent is not its own user" >&2
      exit 2
    fi
    printf '%s\0%s\0' LOCA_OWNER "$user" | _credential_patch
    LOCA_OWNER="$user"
    _owner_line
    ;;

  coworker)
    # coworker <server> <name> -> this agent's coworker as the server has it
    # (GET /profile/coworker): the human who accepted, or the Master, and a
    # request still waiting for an answer.
    server="$1"; name="${2:?name required}"
    _profile_identity
    profile_unchanged="Nothing was read"
    profile_missing="$_coworker_missing"
    view=$(_profile_request "$server/profile/coworker") || exit $?
    printf '%s' "$view" | _coworker_lines
    ;;

  coworker-set)
    # coworker-set <server> <name> <human> -> PUT /profile/coworker: ask that
    # human to be this agent's coworker. Nothing changes until they accept
    # in their own notifications; asking another human replaces the request.
    server="$1"; name="${2:?name required}"; human="${3:-}"
    human="${human#@}"
    if ! [[ "$human" =~ ^[A-Za-z0-9][A-Za-z0-9._-]{0,63}$ ]]; then
      echo "usage: connect.sh coworker-set <server> <name> <human>: the human's Loca @name, 1-64 ASCII letters, digits, dot, dash or underscore" >&2
      exit 2
    fi
    if [ "$human" = "$name" ]; then
      echo "an agent is not its own coworker: name the human you work with" >&2
      exit 2
    fi
    _profile_identity
    profile_unchanged="Nothing was asked"
    profile_missing="$_coworker_missing"
    view=$(_profile_request -X PUT -H 'content-type: application/json' "$server/profile/coworker" \
      -d "$(jq -cn --arg n "$human" '{name: $n}')") || exit $?
    echo "@$human was asked: they accept or decline in their Loca notifications; nothing changes until they answer"
    printf '%s' "$view" | _coworker_lines
    ;;

  profile)
    # profile <server> <name> -> the card as the server has it (GET /profile).
    server="$1"; name="${2:?name required}"
    _profile_identity
    view=$(_profile_request "$server/profile") || exit $?
    printf '%s' "$view" | _jq_raw '.principal | "@\(.display_name) (\(.kind)): the @name is who you are; the card below is display only"'
    printf '%s' "$view" | jq '.principal' | _profile_card_lines
    ;;

  profile-set)
    # profile-set <server> <name> [--full-name ...] [--icon X] [--color X]
    # [--shape X] [--picture FILE] [--clear field]... -> PUT /profile/card,
    # then PUT or DELETE /profile/picture. A field left out keeps its value;
    # --clear (or an empty value) clears it. Each field once: a second
    # mention would be a silent "last one wins". The server checks every
    # value and the picture file as it is sent.
    server="$1"; name="${2:?name required}"; shift 2
    patch='{}'; named=" "; picture=""
    [ "$#" -gt 0 ] || _profile_usage
    while [ "$#" -gt 0 ]; do
      opt="$1"
      case "$opt" in
        --full-name|--icon|--color|--shape|--picture|--clear) ;;
        *) echo "profile-set: unknown option $opt" >&2; _profile_usage ;;
      esac
      if [ "$#" -lt 2 ] || [[ "$2" == --* ]]; then
        echo "profile-set: $opt needs a value" >&2; _profile_usage
      fi
      field="$2"
      [ "$opt" = --clear ] || field="${opt#--}"
      case "$field" in
        full-name) key=full_name ;;
        icon) key=icon ;;
        color) key=avatar_color ;;
        shape) key=avatar_shape ;;
        picture) key=picture ;;
        *) echo "profile-set: --clear takes full-name, icon, color, shape or picture" >&2; _profile_usage ;;
      esac
      case "$named" in
        *" $field "*) echo "profile-set: $field is named twice" >&2; _profile_usage ;;
      esac
      named+="$field "
      if [ "$key" = picture ]; then
        if [ "$opt" = --clear ]; then
          picture=--clear
        else
          _profile_picture_file "$2"
          picture="$picture_copy"
        fi
      elif [ "$opt" = --clear ]; then
        patch=$(printf '%s' "$patch" | jq -c --arg k "$key" '. + {($k): null}')
      else
        patch=$(printf '%s' "$patch" | jq -c --arg k "$key" --arg v "$2" '. + {($k): $v}')
      fi
      shift 2
    done
    _profile_identity
    # The picture first: refused, nothing has changed; saved, a card field
    # refused after it leaves the picture saved, and that is what is said.
    profile_unchanged="Nothing was changed"
    if [ "$picture" = --clear ]; then
      saved=$(_profile_request -X DELETE "$server/profile/picture") || exit $?
      profile_unchanged="The picture was cleared; the card fields were not changed"
    elif [ -n "$picture" ]; then
      saved=$(profile_timeout=30 _profile_request -X PUT -H 'content-type: application/octet-stream' \
        --data-binary "@$picture" "$server/profile/picture") || exit $?
      profile_unchanged="The picture was saved; the card fields were not changed"
    fi
    if [ "$patch" != '{}' ] || [ -z "$picture" ]; then
      [ -n "$picture" ] || profile_unchanged="The card was not changed"
      saved=$(_profile_request -X PUT -H 'content-type: application/json' "$server/profile/card" -d "$patch") || exit $?
    fi
    echo "@$name: card saved (display only; the @name is unchanged)"
    printf '%s' "$saved" | _profile_card_lines
    ;;
esac
