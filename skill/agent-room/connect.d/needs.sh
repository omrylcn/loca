# shellcheck shell=bash
# Names the programs a kit command needs and this machine lacks, before the command starts.

# Python on Windows writes a file or a pipe in the system's code page, which
# has no emoji and few letters: one message that holds such a character would
# end every waiter that prints it.
case "${OSTYPE:-}" in msys*|cygwin*) export PYTHONUTF8=1 ;; esac

# On Windows `python3` may be the Microsoft Store's shortcut: it is found and
# runs nothing, so there it is tried, not only looked for.
loca_needs() {
  local tool missing="" windows=false
  case "${OSTYPE:-}" in msys*|cygwin*) windows=true ;; esac
  for tool in "$@"; do
    if ! command -v "$tool" >/dev/null 2>&1; then
      missing="$missing $tool"
    elif [ "$tool" = python3 ] && [ "$windows" = true ] && ! python3 -c '' >/dev/null 2>&1; then
      missing="$missing python3"
    fi
  done
  [ -n "$missing" ] || return 0
  echo "the Loca kit needs, and does not find here:$missing" >&2
  if [ "$windows" = true ]; then
    echo "in PowerShell: winget install jqlang.jq; for python3: winget install astral-sh.uv" >&2
    echo "then, in a NEW PowerShell window: uv python install --default; uv python update-shell" >&2
    echo "then open a new Git Bash; if python3 still opens the Microsoft Store, put ~/.local/bin first in PATH" >&2
  fi
  return 127
}

# What a connect.sh command, given with its arguments, needs. The commands a
# Claude Code session waits on run in Python alone, and a plain read prints
# what the server answered; every other command builds or reads JSON with jq.
loca_needs_for() {
  case "${1:-}" in
    ""|help|-h|--help) ;;
    health) loca_needs curl ;;
    session-lease|await-call|move-server|stop|listen|notifications) loca_needs python3 ;;
    rooms|since|recent|mode|settings|release|memory|memory-entries|notes|note-get|goals|brief|tasks|waits)
      loca_needs python3 curl ;;
    journal)
      # With a name after the loca it writes.
      if [ "$#" -gt 3 ]; then loca_needs python3 curl jq; else loca_needs python3 curl; fi ;;
    *) loca_needs python3 curl jq ;;
  esac
}
