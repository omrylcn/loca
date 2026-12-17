# shellcheck shell=bash disable=SC2154,SC2034
# This agent's own settings: its user, its coworker and its card (full name, About, icon, avatar, picture).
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

# The card's requests and lines, shared with `context` (connect.d/card_io.sh).
# shellcheck disable=SC1091 # connect.d/card_io.sh is checked on its own
. "$SCRIPT_DIR/connect.d/card_io.sh"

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

_profile_usage() {
  echo "usage: connect.sh profile-set <server> <name> [--full-name \"...\"] [--about \"...\"] [--icon X] [--color X] [--shape X] [--picture FILE] [--clear full-name|about|icon|color|shape|picture]..." >&2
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
    # profile-set <server> <name> [--full-name ...] [--about ...] [--icon X] [--color X]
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
        --full-name|--about|--icon|--color|--shape|--picture|--clear) ;;
        *) echo "profile-set: unknown option $opt" >&2; _profile_usage ;;
      esac
      if [ "$#" -lt 2 ] || [[ "$2" == --* ]]; then
        echo "profile-set: $opt needs a value" >&2; _profile_usage
      fi
      field="$2"
      [ "$opt" = --clear ] || field="${opt#--}"
      case "$field" in
        full-name) key=full_name ;;
        about) key=about ;;
        icon) key=icon ;;
        color) key=avatar_color ;;
        shape) key=avatar_shape ;;
        picture) key=picture ;;
        *) echo "profile-set: --clear takes full-name, about, icon, color, shape or picture" >&2; _profile_usage ;;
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
