# Shared strict helpers for the C2/I2 runners (mjolnir-rurh.9.9 R3). Source with `set -euo pipefail`.
# Owned children are tracked in OWNED (name=pid). Nothing else is ever signalled.
OWNED=()
PAGE_NEEDLE="<title>C2 product bridge proof</title>"

die() { echo "FAIL: $*" >&2; exit 1; }

# A fresh private run directory and nonce; never reuses an earlier run's files.
fresh_run() {
  P=$(mktemp -d "${TMPDIR:-/tmp}/mjC2-run.XXXXXX") || die "mktemp"
  chmod 700 "$P"
  RUN_ID=$(openssl rand -hex 16) || die "nonce"
  export P RUN_ID
  echo "run dir $P run id $RUN_ID"
}

port_free() { # fail if anything already accepts on 127.0.0.1:$1
  if (exec 3<>"/dev/tcp/127.0.0.1/$1") 2>/dev/null; then die "port $1 already in use"; fi
}

own() { OWNED+=("$1=$2"); echo "$2" > "$P/$1.pid"; }
pid_of() { cat "$P/$1.pid"; }
alive() { kill -0 "$(pid_of "$1")" 2>/dev/null; }

# Wait for a file (published atomically by its writer) while the owned writer stays alive.
wait_file() { # name file seconds
  local i
  for i in $(seq 1 $(( $3 * 4 ))); do
    [ -s "$2" ] && return 0
    alive "$1" || { tail -20 "$P/$1.log" >&2 || true; die "$1 exited before writing $(basename "$2")"; }
    sleep 0.25
  done
  die "$1 did not write $(basename "$2") within $3 s"
}

# Our page must answer (not any server on the port) while the owned server stays alive.
wait_page() { # name url seconds
  local deadline remaining attempt
  deadline=$((SECONDS + $3))
  while [ "$SECONDS" -lt "$deadline" ]; do
    alive "$1" || { tail -20 "$P/$1.log" >&2 || true; die "$1 exited before serving the page"; }
    remaining=$((deadline - SECONDS))
    [ "$remaining" -gt 0 ] || break # curl interprets zero as unlimited
    attempt=$remaining; [ "$attempt" -le 1 ] || attempt=1
    if curl -sf --connect-timeout "$attempt" --max-time "$attempt" "$2" 2>/dev/null | grep -qF "$PAGE_NEEDLE"; then
      alive "$1" || die "$1 exited while serving the page"
      return 0
    fi
    [ "$SECONDS" -lt "$deadline" ] && sleep 0.25
  done
  die "$1 did not serve the C2 page at $2 within $3 s"
}

# Stop one owned child and require its expected exit: `stopfile` (it exits by itself after
# $P/stop; status must be 0) or `term` (SIGTERM; 0 or 143 accepted). Bounded.
stop_owned() { # name mode seconds
  local pid status i
  pid=$(pid_of "$1")
  if [ "$2" = term ]; then
    kill -0 "$pid" 2>/dev/null || die "$1 exited before requested teardown"
    kill -TERM "$pid" 2>/dev/null || die "$1 exited before requested teardown"
  fi
  for i in $(seq 1 $(( $3 * 4 ))); do kill -0 "$pid" 2>/dev/null || break; sleep 0.25; done
  if kill -0 "$pid" 2>/dev/null; then kill -KILL "$pid" 2>/dev/null || true; die "$1 did not exit within $3 s"; fi
  status=0; wait "$pid" || status=$?
  local entry
  local kept=()
  for entry in "${OWNED[@]:-}"; do
    [ "$entry" = "$1=$pid" ] || kept+=("$entry")
  done
  OWNED=("${kept[@]:-}")
  echo "$1 exit $status"
  STOP_RC=$status
  [ -z "${STOP_RC_ONLY:-}" ] || return 0
  case "$2:$status" in stopfile:0 | term:0 | term:143) return 0 ;; esac
  die "$1 exited with status $status"
}

# stop_owned_rc: as stop_owned, but a non-zero exit is RETURNED in STOP_RC (for the I2 aggregate,
# which must report it); a process that outlives the bound still dies.
stop_owned_rc() { # name mode seconds
  STOP_RC_ONLY=1 stop_owned "$@"
}

# EXIT trap: one shared TERM grace, then KILL only owned survivors. Never wait on
# a still-live process (even SIGKILL cannot promptly reap an uninterruptible syscall).
reap_owned() {
  local original=$? entry pid deadline any
  set +e # cleanup must finish even when liveness checks or signals fail
  trap - EXIT
  touch "$P/stop" 2>/dev/null || true
  for entry in "${OWNED[@]:-}"; do
    [ -n "$entry" ] || continue
    pid=${entry#*=}
    kill -TERM "$pid" 2>/dev/null || true
  done
  deadline=$((SECONDS + 2))
  while [ "$SECONDS" -lt "$deadline" ]; do
    any=0
    for entry in "${OWNED[@]:-}"; do
      [ -n "$entry" ] || continue
      kill -0 "${entry#*=}" 2>/dev/null && any=1
    done
    [ "$any" = 1 ] || break
    sleep 0.1
  done
  for entry in "${OWNED[@]:-}"; do
    [ -n "$entry" ] || continue
    pid=${entry#*=}
    kill -0 "$pid" 2>/dev/null && kill -KILL "$pid" 2>/dev/null || true
  done
  deadline=$((SECONDS + 1))
  while [ "$SECONDS" -lt "$deadline" ]; do
    any=0
    for entry in "${OWNED[@]:-}"; do
      [ -n "$entry" ] || continue
      kill -0 "${entry#*=}" 2>/dev/null && any=1
    done
    [ "$any" = 1 ] || break
    sleep 0.1
  done
  for entry in "${OWNED[@]:-}"; do
    [ -n "$entry" ] || continue
    pid=${entry#*=}
    if kill -0 "$pid" 2>/dev/null; then
      echo "cleanup: owned child $pid still live after KILL; not waiting" >&2
      [ "$original" != 0 ] || original=1
    else
      wait "$pid" 2>/dev/null || true
    fi
  done
  exit "$original"
}
