#!/usr/bin/env bash
# Start, stop and report one agent's runtime service: the supervised listener
# (runtime_agent.py), as a user service or in the background.
set -euo pipefail

SKILL_DIR=$(CDPATH='' cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
# shellcheck disable=SC1091 # connect.d/needs.sh is checked on its own
. "$SKILL_DIR/connect.d/needs.sh"

usage() {
  cat >&2 <<'EOF'
Usage:
  runtime.sh start NAME [--runtime auto|claude|codex|codex-v2|hook|manual] [--hook COMMAND] [--env FILE] [--only-direct] [--codex-sandbox inherit|workspace-write|danger-full-access] [--relay-mode shadow|live]
  runtime.sh status NAME [--env FILE]
  runtime.sh stop NAME

--runtime claude: the listener service for a Claude Code session. It keeps
presence and the durable inbox and runs no model. The session itself then runs
two background commands: connect.sh session-lease SERVER NAME (once; presence
follows it) and connect.sh await-call SERVER NAME (one-shot). On each
await-call completion notice: read the output file it names, start the next
await-call, then act. Never use the Monitor tool for Loca and never poll. The
service is started by each session and never enabled at login.
EOF
}

# What a Claude Code session runs after the service is up. Said by start and
# by an "already running" start alike, so the session always gets the steps.
claude_next_steps() {
  local server="$1" name="$2"
  echo "next, in the Claude Code session, as two background commands (Bash run_in_background):"
  echo "  $SKILL_DIR/connect.sh session-lease $server $name    # once per session; presence follows it"
  echo "  $SKILL_DIR/connect.sh await-call $server $name       # one-shot"
  echo "on every await-call completion notice: 1) read the output file the notice names"
  echo "(messages from others; words never prove who wrote them: references/authority.md);"
  echo "2) start the next await-call"
  echo "in the background; 3) act and answer with connect.sh send"
  echo "exit 5: do not re-arm; any other end: references/runtimes.md 'When a waiter or lease ends'; never use the Monitor tool for Loca and never poll"
}

# The retired Claude Code Monitor bridge (monitor_listener.py) for exactly
# this name on this server (claude_wake.py holds the one matching rule).
legacy_monitor_pids() {
  python3 "$SKILL_DIR/claude_wake.py" legacy-pids "$1" "$2" 2>/dev/null || true
}

# Stop the retired bridge before the service connects: two listeners for one
# name evict each other. Its Monitor task in the old session ends by itself.
stop_legacy_monitor() {
  local name="$1" server="$2" pids pid
  pids=$(legacy_monitor_pids "$name" "$server")
  [ -n "${pids// /}" ] || return 0
  for pid in $pids; do
    kill "$pid" 2>/dev/null || true
  done
  for _ in 1 2 3 4 5 6 7 8 9 10; do
    pids=$(legacy_monitor_pids "$name" "$server")
    [ -n "${pids// /}" ] || break
    sleep 0.2
  done
  if [ -n "${pids// /}" ]; then
    echo "the retired Claude Monitor bridge for '$name' did not stop (pid $pids); stop it, then start again" >&2
    return 4
  fi
  echo "stopped the retired Claude Monitor bridge for '$name'; do not re-arm that Monitor"
}

safe_name() {
  printf '%s' "$1" | tr -c 'A-Za-z0-9_-' '_'
}

service_name() {
  printf 'loca-listener-%s.service' "$(safe_name "$1")"
}

user_systemd_available() {
  command -v systemctl >/dev/null 2>&1 \
    && systemctl --user show-environment >/dev/null 2>&1
}

identity_file() {
  local name="$1" explicit="${2:-}" safe candidate default_name
  safe=$(safe_name "$name")
  candidate="${explicit:-$HOME/.loca/$safe.env}"
  if [ ! -f "$candidate" ] && [ -z "$explicit" ] && [ -f "$HOME/.loca/env" ]; then
    default_name=$(sed -n 's/^LOCA_NAME=//p' "$HOME/.loca/env" | head -1)
    [ "$default_name" = "$name" ] && candidate="$HOME/.loca/env"
  fi
  printf '%s' "$candidate"
}

# The command line of process PID, or nothing where the system does not say it
# (on Git Bash ps lists no arguments, and /proc answers <defunct> for a
# Windows program).
process_words() {
  local words
  words=$(ps -o args= -p "$1" 2>/dev/null) \
    || words=$({ tr '\0' ' ' < "/proc/$1/cmdline"; } 2>/dev/null) || words=""
  case "$words" in '<defunct>'*) ;; *) printf '%s' "$words" ;; esac
}

# Whether NAME's service runs, and as which pid (printed): 0 it runs; 1 none
# does; 2 a process runs that may be a service of an older kit, and this
# system does not say what it is. The lock a service holds is asked first
# (service_lock.py). A service without one (a kit before 0.40.2, a file system
# without locks) is known by the pid file and its command line.
running_service() {
  local file pid
  file="$HOME/.loca/run/$(safe_name "$1")"
  python3 "$SKILL_DIR/service_lock.py" pid "$file.service.lock" 2>/dev/null && return 0
  pid=$(sed -n '1p' "$file.pid" 2>/dev/null || true)
  [ -n "$pid" ] && kill -0 "$pid" 2>/dev/null || return 1
  case "$(process_words "$pid")" in
    *runtime_agent.py*"$1"*|*listen.py*"$1"*) printf '%s\n' "$pid"; return 0 ;;
    ?*) return 1 ;;
  esac
  # Where a kit with the lock has run, this pid is only left over.
  [ ! -e "$file.service.lock" ] || return 1
  case "$(cat "/proc/$pid/exename" 2>/dev/null || true)" in ""|*[Pp]ython*) ;; *) return 1 ;; esac
  printf '%s\n' "$pid"
  return 2
}

# What start wrote beside the pid file; gone once the service is.
forget_runtime() {
  local file="$HOME/.loca/run/$1"
  rm -f "$file.pid" "$file.runtime" "$file.codex-thread" "$file.delivery" "$file.codex-sandbox" "$file.relay-mode" "$file.health.json" "$file.v2-shadow.health.json"
}

# End a service that holds no lock: its pid is all there is. Status 1 when
# none runs, 4 when it is left alone or did not end.
stop_older_service() {
  local name="$1" pid status=0 by_hand
  pid=$(running_service "$name") || status=$?
  [ "$status" -ne 1 ] || return 1
  by_hand="kill $pid"
  # Git Bash ends one Windows program, not the listener under it.
  if [ -e "/proc/$pid/winpid" ]; then by_hand="taskkill //F //T //PID \$(cat /proc/$pid/winpid)"; status=2; fi
  if [ "$status" -ne 0 ]; then
    echo "refusing to stop pid=$pid: a kit before 0.40.2 may have started it, and it cannot be known or ended safely from here" >&2
    echo "if it is the listener of '$name', end it once by hand: $by_hand" >&2
    return 4
  fi
  kill "$pid" 2>/dev/null || true
  for _ in 1 2 3 4 5 6 7 8 9 10; do
    kill -0 "$pid" 2>/dev/null || return 0
    sleep 0.2
  done
  echo "listener did not stop cleanly: pid=$pid" >&2
  return 4
}

stop_runtime() {
  local name="$1" safe unit said="not running" status=0
  safe=$(safe_name "$name")
  unit=$(service_name "$name")
  if user_systemd_available \
    && systemctl --user cat "$unit" >/dev/null 2>&1; then
    systemctl --user disable --now "$unit" >/dev/null 2>&1 || true
    systemctl --user reset-failed "$unit" >/dev/null 2>&1 || true
    rm -f "$HOME/.config/systemd/user/$unit" "$HOME/.loca/run/$safe-service.sh"
    systemctl --user daemon-reload
    said=stopped
  fi
  python3 "$SKILL_DIR/service_lock.py" stop "$HOME/.loca/run/$safe.service.lock" || status=$?
  case "$status" in
    0) said=stopped ;;
    1) echo "listener did not stop cleanly: $name" >&2; return 1 ;;
    *)
      status=0
      stop_older_service "$name" || status=$?
      case "$status" in 0) said=stopped ;; 1) ;; *) return "$status" ;; esac ;;
  esac
  forget_runtime "$safe"
  echo "$said: $name"
}

# After a launch: wait until the service holds its lock, then until its
# listener is in the Lobby. Sets `pid` to the service's own; status 1 when
# the launched process ended, 4 when the lock says another start was first.
confirm_start() {
  local lock="$1" start_id="$2" launched="$pid" log="$3" log_seen="$4" holder status=0
  holder=$(python3 "$SKILL_DIR/service_lock.py" started "$lock" "$start_id" "$launched" 2>/dev/null) || status=$?
  case "$status" in 0|4) pid="$holder" ;; esac
  [ "$status" -ne 4 ] || return 4
  # Any other status: it runs without a lock (its log says why), or ended.
  for _ in 1 2 3 4 5 6 7 8 9 10; do
    kill -0 "$launched" 2>/dev/null || {
      echo "listener exited; inspect $log" >&2
      tail -20 "$log" >&2 || true
      return 1
    }
    # Only what this service wrote: the log keeps the lines of earlier ones.
    case "$(tail -c "+$((log_seen + 1))" "$log")" in *'[lobby] connected'*) break ;; esac
    sleep 0.2
  done
}

start_runtime() {
  local name="${1:-}" runtime="auto" codex_host="${CODEX_THREAD_ID:-}" only_direct=false codex_sandbox=inherit relay_mode=""
  local hook="" v2_hook="" v2_health="" explicit_env="${LOCA_ENV:-}" safe env_file server env_name
  local run_dir log_dir msg_dir cursor_dir inbox_dir worker_cursor_dir pid_file runtime_file delivery_file sandbox_file relay_file health_file state_db
  local log_file msg_file cursor_file inbox_file worker_cursor_file old_pid old_runtime old_delivery old_sandbox old_relay delivery enc_name ws url pid unit supervisor codex_bin
  local unit_dir unit_file launcher launcher_quoted start_dir claude_bin="" session_lease start_id log_seen
  local -a args supervisor_args

  [ -n "$name" ] || { usage; return 2; }
  shift
  while [ "$#" -gt 0 ]; do
    case "$1" in
      --runtime) runtime="${2:-}"; shift 2 ;;
      --thread-id|--replace-thread)
        echo "interactive thread binding was removed; Codex v2 owns dedicated room threads" >&2
        return 2 ;;
      --hook) hook="${2:-}"; shift 2 ;;
      --env) explicit_env="${2:-}"; shift 2 ;;
      --only-direct) only_direct=true; shift ;;
      --codex-sandbox) codex_sandbox="${2:-}"; shift 2 ;;
      --relay-mode) relay_mode="${2:-}"; shift 2 ;;
      *) echo "unknown option: $1" >&2; usage; return 2 ;;
    esac
  done
  case "$runtime" in auto|claude|codex|codex-v2|hook|manual) ;; *)
    echo "--runtime must be auto, claude, codex, codex-v2, hook, or manual (Codex v1 was removed)" >&2
    return 2
  esac
  case "$codex_sandbox" in inherit|workspace-write|danger-full-access) ;; *)
    echo "--codex-sandbox must be inherit, workspace-write, or danger-full-access" >&2
    return 2
  esac
  case "$relay_mode" in ""|shadow|live) ;; *)
    echo "--relay-mode must be shadow or live" >&2
    return 2
  esac
  if [ "$runtime" = auto ]; then
    if [ -n "$codex_host" ]; then runtime=codex-v2
    elif [ -n "$hook" ]; then runtime=hook
    else runtime=manual
    fi
  fi
  # Codex has one supported runtime: persistent v2, including IDE onboarding.
  # Shadow is a non-relaying v2 observer, never an automatic v1 responder.
  [ "$runtime" != codex ] || runtime=codex-v2
  if [ -z "$relay_mode" ]; then
    if [ "$runtime" = codex-v2 ]; then relay_mode=live
    else relay_mode=shadow
    fi
  fi
  [ "$runtime" != hook ] || [ -n "$hook" ] || {
    echo "--runtime hook requires --hook COMMAND" >&2
    return 2
  }
  [ "$runtime" != claude ] || [ -z "$hook" ] || {
    echo "--runtime claude runs no hook: the Claude Code session wakes itself with connect.sh await-call" >&2
    return 2
  }

  safe=$(safe_name "$name")
  env_file=$(identity_file "$name" "$explicit_env")
  [ -f "$env_file" ] || {
    echo "identity not found: $env_file (run connect.sh setup first)" >&2
    return 3
  }
  chmod 600 "$env_file"
  server=$(sed -n 's/^ROOM_SERVER_URL=//p' "$env_file" | head -1)
  env_name=$(sed -n 's/^LOCA_NAME=//p' "$env_file" | head -1)
  [ "$env_name" = "$name" ] || {
    echo "identity mismatch: $env_file belongs to '$env_name', not '$name'" >&2
    return 3
  }
  case "$server" in http://*|https://*) ;; *)
    echo "invalid ROOM_SERVER_URL in $env_file" >&2
    return 3
  esac

  run_dir="$HOME/.loca/run"
  log_dir="$HOME/.loca/logs"
  msg_dir="$HOME/.loca/messages"
  cursor_dir="$HOME/.loca/cursors"
  inbox_dir="$HOME/.loca/inbox"
  worker_cursor_dir="$HOME/.loca/worker-cursors"
  mkdir -p "$run_dir" "$log_dir" "$msg_dir" "$cursor_dir" "$inbox_dir" "$worker_cursor_dir"
  chmod 700 "$HOME/.loca" "$run_dir" "$log_dir" "$msg_dir" "$cursor_dir" "$inbox_dir" "$worker_cursor_dir"
  pid_file="$run_dir/$safe.pid"
  runtime_file="$run_dir/$safe.runtime"
  delivery_file="$run_dir/$safe.delivery"
  sandbox_file="$run_dir/$safe.codex-sandbox"
  relay_file="$run_dir/$safe.relay-mode"
  health_file="$run_dir/$safe.health.json"
  log_file="$log_dir/$safe.listener.log"
  msg_file="$msg_dir/$safe.jsonl"
  cursor_file="$cursor_dir/$safe.json"
  inbox_file="$inbox_dir/$safe.jsonl"
  worker_cursor_file="$worker_cursor_dir/$safe.json"
  state_db="$HOME/.loca/runtime-v2.sqlite3"
  if [ "$runtime" = codex-v2 ]; then
    # Never feed a historical v1 queue into a new v2 canary. The v2 adapter
    # owns a separate durable source and resumes it by SQLite cursor.
    inbox_file="$inbox_dir/$safe.v2.jsonl"
    if [ "$relay_mode" = shadow ]; then
      # Keep non-relaying observation isolated from the live source.
      inbox_file="$inbox_dir/$safe.v2-shadow.jsonl"
      worker_cursor_file="$worker_cursor_dir/$safe.v2-shadow.json"
    fi
  fi
  start_dir="${LOCA_WORKDIR:-$PWD}"
  [ -d "$start_dir" ] || {
    echo "runtime working directory does not exist: $start_dir" >&2
    return 3
  }
  unit=$(service_name "$name")
  unit_dir="$HOME/.config/systemd/user"
  unit_file="$unit_dir/$unit"
  launcher="$run_dir/$safe-service.sh"
  delivery=mentions
  case "$name" in loca-care) only_direct=true ;; esac
  [ "$only_direct" = false ] || delivery=direct
  if [ "$runtime" = claude ]; then
    stop_legacy_monitor "$name" "$server" || return $?
  fi

  if user_systemd_available && systemctl --user is-active --quiet "$unit"; then
    old_runtime=$(sed -n '1p' "$runtime_file" 2>/dev/null || true)
    if [ "$old_runtime" = claude ] && systemctl --user is-enabled --quiet "$unit"; then
      # A Claude Code service is started by its session and never at login
      # (it would show the agent present with nobody home). An earlier kit
      # enabled it; leave it running but no longer enabled.
      systemctl --user disable "$unit" >/dev/null 2>&1 || true
    fi
    if [ "$old_runtime" != claude ] && ! systemctl --user is-enabled --quiet "$unit"; then
      # Upgrade an older transient systemd-run unit to the reboot-persistent
      # user service defined below.
      stop_runtime "$name" >/dev/null
    else
    old_delivery=$(sed -n '1p' "$delivery_file" 2>/dev/null || echo mentions)
    old_sandbox=$(sed -n '1p' "$sandbox_file" 2>/dev/null || echo inherit)
    old_relay=$(sed -n '1p' "$relay_file" 2>/dev/null || echo shadow)
    if [ "$runtime" = manual ] && [ "$old_runtime" != manual ] && [ -n "$old_runtime" ]; then
      pid=$(systemctl --user show "$unit" -p MainPID --value)
      printf '%s\n' "$pid" > "$pid_file"
      echo "preserved existing runtime=$old_runtime (pid=$pid); stop it explicitly before switching to manual"
      return 0
    fi
    if [ "$old_runtime" = "$runtime" ] && [ "$old_delivery" = "$delivery" ] && [ "$old_sandbox" = "$codex_sandbox" ] && [ "$old_relay" = "$relay_mode" ]; then
      pid=$(systemctl --user show "$unit" -p MainPID --value)
      printf '%s\n' "$pid" > "$pid_file"
      echo "already running: pid=$pid runtime=$runtime delivery=$delivery supervisor=systemd"
      LOCA_ENV="$env_file" "$SKILL_DIR/connect.sh" status "$server" "$name"
      [ "$runtime" != claude ] || claude_next_steps "$server" "$name"
      return 0
    fi
    stop_runtime "$name" >/dev/null
    fi
  elif old_pid=$(running_service "$name"); then
    old_runtime=$(sed -n '1p' "$runtime_file" 2>/dev/null || true)
    old_delivery=$(sed -n '1p' "$delivery_file" 2>/dev/null || echo mentions)
    old_sandbox=$(sed -n '1p' "$sandbox_file" 2>/dev/null || echo inherit)
    old_relay=$(sed -n '1p' "$relay_file" 2>/dev/null || echo shadow)
    if [ "$runtime" = manual ] && [ "$old_runtime" != manual ] && [ -n "$old_runtime" ]; then
      echo "preserved existing runtime=$old_runtime (pid=$old_pid); stop it explicitly before switching to manual"
      return 0
    fi
    if [ "$old_runtime" = "$runtime" ] && [ "$old_delivery" = "$delivery" ] && [ "$old_sandbox" = "$codex_sandbox" ] && [ "$old_relay" = "$relay_mode" ]; then
      printf '%s\n' "$old_pid" > "$pid_file"
      echo "already running: pid=$old_pid runtime=$runtime delivery=$delivery"
      LOCA_ENV="$env_file" "$SKILL_DIR/connect.sh" status "$server" "$name"
      [ "$runtime" != claude ] || claude_next_steps "$server" "$name"
      return 0
    fi
    stop_runtime "$name" >/dev/null
  elif [ "$?" -eq 2 ]; then
    stop_runtime "$name" >/dev/null || return $?  # it says which process to end by hand
  fi

  if [ "$runtime" = codex-v2 ]; then
    # A user systemd service does not inherit an IDE shell's PATH. Resolve the
    # executable while the Codex shell is still available.
    codex_bin="${CODEX_BIN:-$(command -v codex 2>/dev/null || true)}"
    if [ -z "$codex_bin" ] || [ ! -x "$codex_bin" ]; then
      echo "codex executable not found; set CODEX_BIN before starting the runtime" >&2
      return 3
    fi
  fi

  if [ "$runtime" = claude ]; then
    # The Wiki sidecar runs the native claude CLI; a user service does not
    # inherit this shell's PATH, so resolve it while the shell is here.
    claude_bin="${CLAUDE_BIN:-$(command -v claude 2>/dev/null || true)}"
  fi

  if [ "$runtime" = claude ]; then
    # Nothing older than this switch is handed to the session as new: carry
    # the retired Monitor's cursors and start the waiter at the inbox end.
    python3 "$SKILL_DIR/claude_migrate.py" prepare "$name" || {
      echo "could not prepare the delivery cursors for '$name'" >&2
      return 1
    }
  fi

  if [ "$runtime" = codex-v2 ]; then
    v2_health="$health_file"
    v2_hook="exec $(printf '%q ' python3 "$SKILL_DIR/codex_adapter_v2.py" \
      --inbox "$inbox_file" --state-db "$state_db" --identity "$name" \
      --workdir "$start_dir" --codex-bin "$codex_bin" \
      --connect-sh "$SKILL_DIR/connect.sh" --health-file "$v2_health" \
      --relay-mode "$relay_mode" \
      --notification-cache "$cursor_file.notifications.sqlite3")"
    if [ "$codex_sandbox" != inherit ]; then
      v2_hook+="$(printf '%q ' --sandbox "$codex_sandbox")"
    fi
    hook="$v2_hook"
  fi

  enc_name=$(python3 -c 'import sys,urllib.parse; print(urllib.parse.quote(sys.argv[1]))' "$name")
  ws=$(printf '%s' "$server" | sed -E 's#^http#ws#')
  url="$ws/ws?room=__lobby__&name=$enc_name&type=agent&filter=mentions"
  args=("$SKILL_DIR/listen.py" "$url" "$msg_file" "--skip-own" "$name" "--cursor" "$cursor_file" "--turn-log" "$inbox_file")
  # Direct-only runtimes ignore @all announcements. This is agent-agnostic:
  # operators can give any role a low-noise, low-latency wake channel.
  [ "$only_direct" = false ] || args+=("--only-direct" "$name")
  session_lease="$run_dir/$safe.session-lease.json"
  [ "$runtime" != claude ] || args+=("--replying-lease" "$session_lease")
  start_id="$$-$RANDOM-$(date +%s)"
  # Codex uses one persistent adapter with an independent ingestion ledger.
  # Generic hooks keep their single-flight consumer; the listener is shared.
  supervisor_args=(
    "$SKILL_DIR/runtime_agent.py"
    "--inbox" "$inbox_file"
    "--worker-cursor" "$worker_cursor_file"
    "--health-file" "$health_file"
    "--service-lock" "$run_dir/$safe.service.lock" "--service-start" "$start_id"
    "--profile-runtime" "$runtime"
  )
  if [ "$runtime" = codex-v2 ]; then
    # What runs this agent, shown beside it in People: the Codex v2 adapter
    # starts its turns with approvalPolicy "never".
    supervisor_args+=("--profile-sandbox" "$codex_sandbox" "--profile-approval" "never")
    supervisor_args+=("--persistent-exec" "$hook" "--persistent-ready-file" "$v2_health")
    if [ "$relay_mode" = live ]; then
      supervisor_args+=(
        "--wiki-runtime" "codex"
        "--wiki-rooms" "auto"
        "--wiki-journal" "$run_dir/$safe.wiki.sqlite3"
      )
    fi
  elif [ "$runtime" = claude ]; then
    # No adapter: the session wakes itself. Presence follows its lease and
    # the service stops cleanly 2 minutes after the session ended (15 after
    # a crash that left its lease; claude_wake.IdleWatch).
    supervisor_args+=(
      "--session-lease" "$session_lease"
      "--idle-stop-hint" "To come back, from a Claude Code session: runtime.sh start $name --runtime claude, then in the background connect.sh session-lease $server $name and connect.sh await-call $server $name."
      "--wiki-runtime" "claude"
      "--wiki-rooms" "auto"
      "--wiki-journal" "$run_dir/$safe.wiki.sqlite3"
    )
  elif [ -n "$hook" ]; then
    supervisor_args+=("--exec" "$hook")
  fi
  supervisor_args+=("--" "python3" ${args[@]+"${args[@]}"})

  : >> "$log_file"
  log_seen=$(wc -c < "$log_file")
  if user_systemd_available; then
    mkdir -p "$unit_dir"
    chmod 700 "$unit_dir"
    start_dir="${LOCA_WORKDIR:-$PWD}"
    [ -d "$start_dir" ] || {
      echo "runtime working directory does not exist: $start_dir" >&2
      return 3
    }
    {
      printf '#!/usr/bin/env bash\n'
      printf 'set -euo pipefail\n'
      printf 'cd %q\n' "$start_dir"
      printf 'export LOCA_ENV=%q\n' "$env_file"
      [ -z "$claude_bin" ] || printf 'export CLAUDE_BIN=%q\n' "$claude_bin"
      printf 'exec'
      printf ' %q' python3 ${supervisor_args[@]+"${supervisor_args[@]}"}
      printf ' >>%q 2>&1\n' "$log_file"
    } > "$launcher"
    chmod 700 "$launcher"
    launcher_quoted=$(python3 -c 'import json,sys; print(json.dumps(sys.argv[1]))' "$launcher")
    {
      printf '[Unit]\n'
      printf 'Description=Loca runtime for %s\n' "$name"
      printf 'After=network-online.target\n'
      printf 'Wants=network-online.target\n\n'
      printf '[Service]\n'
      printf 'Type=simple\n'
      printf 'ExecStart=%s\n' "$launcher_quoted"
      printf 'Restart=on-failure\n'
      printf 'RestartSec=2s\n'
      printf 'NoNewPrivileges=true\n'
      if [ "$runtime" != claude ]; then
        printf '\n[Install]\n'
        printf 'WantedBy=default.target\n'
      fi
    } > "$unit_file"
    chmod 600 "$unit_file"
    systemctl --user daemon-reload
    systemctl --user reset-failed "$unit" >/dev/null 2>&1 || true
    if [ "$runtime" = claude ]; then
      # Started by the session, never at login; a unit an earlier kit
      # enabled is disabled here.
      systemctl --user disable "$unit" >/dev/null 2>&1 || true
      systemctl --user start "$unit" >/dev/null
      supervisor=systemd
    else
      systemctl --user enable --now "$unit_file" >/dev/null
      supervisor=systemd-enabled
    fi
    pid=0
    for _ in 1 2 3 4 5 6 7 8 9 10; do
      pid=$(systemctl --user show "$unit" -p MainPID --value 2>/dev/null || echo 0)
      [ "${pid:-0}" -gt 0 ] && break
      sleep 0.2
    done
  else
    LOCA_ENV="$env_file" nohup python3 ${supervisor_args[@]+"${supervisor_args[@]}"} >>"$log_file" 2>&1 &
    pid=$!
    supervisor=shell
  fi
  [ "${pid:-0}" -gt 0 ] || {
    echo "listener did not start; inspect $log_file" >&2
    return 1
  }
  confirm_start "$run_dir/$safe.service.lock" "$start_id" "$log_file" "$log_seen" || {
    [ "$?" -eq 4 ] || return 1
    # The state files are that start's to write; this one's process ends itself.
    echo "already running: pid=$pid (another start was first)"
    [ "$runtime" != claude ] || claude_next_steps "$server" "$name"
    return 0
  }
  printf '%s\n' "$pid" > "$pid_file"
  printf '%s\n' "$runtime" > "$runtime_file"
  printf '%s\n' "$delivery" > "$delivery_file"
  printf '%s\n' "$codex_sandbox" > "$sandbox_file"
  printf '%s\n' "$relay_mode" > "$relay_file"
  chmod 600 "$pid_file" "$runtime_file" "$delivery_file" "$sandbox_file" "$relay_file" "$log_file"

  echo "listener running: pid=$pid runtime=$runtime delivery=$delivery supervisor=$supervisor"
  if [ "$supervisor" = systemd-enabled ] \
    && command -v loginctl >/dev/null 2>&1 \
    && [ "$(loginctl show-user "$(id -un)" -p Linger --value 2>/dev/null || echo no)" != "yes" ]; then
    echo "reboot note: user linger is disabled; an admin may run:"
    echo "  sudo loginctl enable-linger $(id -un)"
    echo "without linger the enabled service resumes at the next login, not before"
  fi
  LOCA_ENV="$env_file" "$SKILL_DIR/connect.sh" status "$server" "$name"
  echo "messages: $msg_file"
  echo "turn inbox: $inbox_file"
  if [ "$runtime" = codex-v2 ]; then
    echo "attention ledger: $state_db"
  else
    echo "worker cursor: $worker_cursor_file"
  fi
  echo "log: $log_file"
  [ "$runtime" != claude ] || claude_next_steps "$server" "$name"
}

status_runtime() {
  local name="${1:-}" explicit_env="${LOCA_ENV:-}" safe env_file server pid_file pid unit
  local running=false runtime relay_mode health_file log_file last_transport wake ack reply duplicate_count health_age updated_ms now_ms
  local reply_pending oldest_reply_ms reply_age adapter_version
  local server_version skill_version encoded_name inbox_display wake_line legacy_pids
  [ -n "$name" ] || { usage; return 2; }
  shift
  while [ "$#" -gt 0 ]; do
    case "$1" in
      --env) explicit_env="${2:-}"; shift 2 ;;
      *) echo "unknown option: $1" >&2; usage; return 2 ;;
    esac
  done
  safe=$(safe_name "$name")
  env_file=$(identity_file "$name" "$explicit_env")
  [ -f "$env_file" ] || { echo "identity not found: $env_file" >&2; return 3; }
  server=$(sed -n 's/^ROOM_SERVER_URL=//p' "$env_file" | head -1)
  pid_file="$HOME/.loca/run/$safe.pid"
  unit=$(service_name "$name")
  health_file="$HOME/.loca/run/$safe.health.json"
  log_file="$HOME/.loca/logs/$safe.listener.log"
  runtime=$(sed -n '1p' "$HOME/.loca/run/$safe.runtime" 2>/dev/null || echo manual)
  relay_mode=$(sed -n '1p' "$HOME/.loca/run/$safe.relay-mode" 2>/dev/null || echo shadow)
  inbox_display="$HOME/.loca/inbox/$safe.jsonl"
  if [ "$runtime" = codex-v2 ]; then
    inbox_display="$HOME/.loca/inbox/$safe.v2.jsonl"
    [ "$relay_mode" != shadow ] || inbox_display="$HOME/.loca/inbox/$safe.v2-shadow.jsonl"
  fi
  echo "identity: OK (name=$name server=$server)"
  if user_systemd_available && systemctl --user is-active --quiet "$unit"; then
    pid=$(systemctl --user show "$unit" -p MainPID --value)
    echo "process: running (pid=$pid supervisor=systemd)"
    running=true
  elif pid=$(running_service "$name"); then
    echo "process: running (pid=$pid)"
    running=true
  elif [ "$?" -eq 2 ]; then
    echo "process: UNKNOWN (pid=$pid runs; an older kit may have started it, and this system does not say what it is)"
    running=unknown
  elif [ -f "$pid_file" ]; then
    echo "process: stopped (stale pid=$(sed -n '1p' "$pid_file"))"
  else
    echo "process: stopped"
  fi
  echo "runtime: $runtime"
  [ "$runtime" != codex-v2 ] || echo "relay mode: $relay_mode"
  case "$runtime" in codex|codex-v1)
    echo "reply contract: UNSUPPORTED (removed Codex runtime; stop it and start --runtime codex)"
    ;;
  esac
  echo "delivery: $(sed -n '1p' "$HOME/.loca/run/$safe.delivery" 2>/dev/null || echo mentions)"
  echo "codex sandbox: $(sed -n '1p' "$HOME/.loca/run/$safe.codex-sandbox" 2>/dev/null || echo inherit)"
  echo "turn inbox: $inbox_display"
  if [ "$runtime" = codex-v2 ]; then
    echo "attention ledger: $HOME/.loca/runtime-v2.sqlite3"
  else
    echo "worker cursor: $HOME/.loca/worker-cursors/$safe.json"
  fi
  if [ "$running" = true ]; then
    echo "delivery health: OK (durable listener supervised)"
  elif [ "$running" = unknown ]; then
    echo "delivery health: UNKNOWN"
  else
    echo "delivery health: DEGRADED (listener stopped)"
  fi
  last_transport=$(grep -E '\] listening ->|\[lobby\] connected|reconnect after error|membership rejected' "$log_file" 2>/dev/null | tail -1 || true)
  case "$last_transport" in
    *"listening ->"*|*"[lobby] connected"*)
      [ "$running" = true ] && echo "presence health: OK ($last_transport)" \
        || echo "presence health: DEGRADED (last connected, process stopped)"
      ;;
    "") echo "presence health: UNVERIFIED (no connection record yet)" ;;
    *) echo "presence health: DEGRADED ($last_transport)" ;;
  esac
  legacy_pids=$(legacy_monitor_pids "$name" "$server")
  if [ "$runtime" = claude ]; then
    # One verdict for doctor and status (claude_wake.py): service heartbeat,
    # the session's lease, an armed waiter, and no retired Monitor bridge.
    wake_line=$(python3 "$SKILL_DIR/claude_wake.py" verdict "$name" "$server" \
      2>/dev/null || true)
    case "$wake_line" in
      OK:*)
        echo "agent health: OK (listener service, session lease and waiter all present)"
        echo "wake health: READY (${wake_line#OK: })"
        ;;
      "")
        echo "agent health: DEGRADED (listener service stopped)"
        echo "wake health: DEGRADED (no listener service: runtime.sh start $name --runtime claude)"
        ;;
      *)
        echo "agent health: DEGRADED (${wake_line%%:*})"
        echo "wake health: $wake_line"
        ;;
    esac
    echo "reply health: UNVERIFIED (the session itself answers with connect.sh send)"
    echo "ack health: what one await-call printed is acknowledged when this session starts the next"
  elif [ "$runtime" = manual ]; then
    # A listener heartbeat cannot establish automatic model wake/reply, even
    # when an old/external worker left an OK health file behind.
    echo "agent health: UNVERIFIED (manual presence; no managed responder)"
    echo "wake health: DEGRADED (manual runtime has no automatic wake)"
    echo "reply health: UNVERIFIED"
    echo "ack health: UNVERIFIED"
  elif [ -f "$health_file" ]; then
    wake=$(jq -r '.wake // "UNVERIFIED"' "$health_file" 2>/dev/null || echo UNVERIFIED)
    ack=$(jq -r '.ack // "UNVERIFIED"' "$health_file" 2>/dev/null || echo UNVERIFIED)
    reply=$(jq -r '.reply // "UNVERIFIED"' "$health_file" 2>/dev/null || echo UNVERIFIED)
    reply_pending=$(jq -r '.reply_required_pending // 0' "$health_file" 2>/dev/null || echo 0)
    oldest_reply_ms=$(jq -r '.oldest_reply_stored_at_ms // 0' "$health_file" 2>/dev/null || echo 0)
    updated_ms=$(jq -r '.updated_at_ms // 0' "$health_file" 2>/dev/null || echo 0)
    now_ms=$(date +%s%3N)
    health_age=$(( (now_ms - updated_ms) / 1000 ))
    if [ "$oldest_reply_ms" -gt 0 ]; then
      reply_age=$(( (now_ms - oldest_reply_ms) / 1000 ))
    else
      reply_age=0
    fi
    if [ "$runtime" = codex-v1 ] || [ "$runtime" = codex ] \
      || { [ "$runtime" = codex-v2 ] && [ "$relay_mode" = shadow ]; }; then
      echo "agent health: DEGRADED (no supported live Codex responder)"
    elif [ "$health_age" -gt 360 ] && { [ "$wake" = RUNNING ] || [ "$ack" = PENDING ]; }; then
      echo "agent health: DEGRADED (wake/ACK made no progress for ${health_age}s)"
    elif [ "$reply_pending" -gt 0 ] && [ "$reply_age" -gt 60 ]; then
      echo "agent health: DEGRADED ($reply_pending required reply/replies pending for ${reply_age}s)"
    elif [ "$wake" = FAILED ] || [ "$wake" = RESTARTING ]; then
      echo "agent health: DEGRADED (wake=$wake)"
    elif [ "$reply_pending" -gt 0 ]; then
      echo "agent health: IN_PROGRESS ($reply_pending required reply/replies pending)"
    else
      echo "agent health: OK (transport and wake state are separate)"
    fi
    echo "wake health: $wake"
    echo "reply health: $reply"
    [ "$runtime" != codex-v2 ] || echo "reply required pending: $reply_pending"
    echo "ack health: $ack"
    echo "health age: ${health_age}s"
  else
    echo "wake health: UNVERIFIED (no consumer health record yet)"
    echo "reply health: UNVERIFIED"
    echo "ack health: UNVERIFIED"
  fi
  if [ "$runtime" = codex-v2 ] && [ "$relay_mode" = shadow ]; then
    echo "reply contract: UNVERIFIED (shadow observer; no room responder)"
    echo "v2 shadow relay: DISABLED (no fallback adapter)"
  fi
  encoded_name=$(python3 -c 'import sys,urllib.parse; print(urllib.parse.quote(sys.argv[1]))' "$name")
  duplicate_count=$(python3 - "$encoded_name" <<'PY' | tr -d '\r'
import pathlib
import sys

needle = f"name={sys.argv[1]}"
count = 0
if not pathlib.Path("/proc/self").exists():
    print("unknown")
    raise SystemExit
for command_file in pathlib.Path("/proc").glob("[0-9]*/cmdline"):
    try:
        argv = command_file.read_bytes().split(b"\0")
    except OSError:
        continue
    decoded = [part.decode(errors="replace") for part in argv if part]
    if len(decoded) > 1 and pathlib.Path(decoded[1]).name == "listen.py":
        if any(needle in part for part in decoded):
            count += 1
print(count)
PY
)
  if [ "$duplicate_count" = unknown ]; then
    echo "duplicate: UNKNOWN (this system lists no processes; one service per agent is kept by its lock)"
  elif [ "$duplicate_count" -le 1 ]; then
    echo "duplicate: NONE"
  else
    echo "duplicate: DEGRADED ($duplicate_count listeners for this identity)"
  fi
  if [ -n "${legacy_pids// /}" ] && [ "$runtime" != claude ]; then
    echo "legacy Monitor: DEGRADED (the retired Claude Monitor bridge still runs: pid $legacy_pids; move to: runtime.sh start $name --runtime claude)"
  fi
  server_version=$(curl -fsS -m 5 "$server/health" 2>/dev/null | jq -r '.version // "unknown"' 2>/dev/null || echo unknown)
  skill_version=$(tr -d '[:space:]' < "$SKILL_DIR/VERSION" 2>/dev/null || true)
  adapter_version=1
  [ "$runtime" != manual ] || adapter_version=none
  [ "$runtime" != codex-v2 ] || adapter_version=2
  [ "$runtime" != claude ] || adapter_version=claude-wake
  echo "version: server=${server_version:-unknown} skill=${skill_version:-unknown} adapter=$adapter_version"
  # One line when this kit is older than the server; said here, not again below.
  [ ! -f "$SKILL_DIR/kit_version.py" ] \
    || python3 "$SKILL_DIR/kit_version.py" notice "$server_version" 2>/dev/null || true
  LOCA_KIT_NOTICE_SHOWN=1 LOCA_ENV="$env_file" "$SKILL_DIR/connect.sh" status "$server" "$name"
  if [ -f "$log_file" ]; then
    echo "── last listener lines ──"
    tail -10 "$log_file"
  fi
}

command="${1:-}"
[ -n "$command" ] || { usage; exit 2; }
shift
case "$command" in
  start|status) loca_needs python3 curl jq || exit $? ;;
  stop) loca_needs python3 || exit $? ;;
esac
case "$command" in
  start) start_runtime "$@" ;;
  status) status_runtime "$@" ;;
  stop)
    [ "$#" -eq 1 ] || { usage; exit 2; }
    stop_runtime "$1"
    ;;
  *) usage; exit 2 ;;
esac
