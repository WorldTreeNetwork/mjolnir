#!/bin/bash
# Deadline for one owned container id.
# Wall clock and CLOCK_BOOTTIME both count. A suspend freezes CLOCK_MONOTONIC,
# which is what GNU sleep uses, so a bare `sleep 7200` does not.
# now_epoch and boot_epoch are overridable for the fake-clock test.
set -eu

deadline_now_epoch() {
  if [[ -n "${DEADLINE_NOW_EPOCH:-}" ]]; then
    printf '%s\n' "$DEADLINE_NOW_EPOCH"
  else
    date +%s
  fi
}

deadline_boot_epoch() {
  if [[ -n "${DEADLINE_BOOT_EPOCH:-}" ]]; then
    printf '%s\n' "$DEADLINE_BOOT_EPOCH"
  else
    python3 -c 'import time; print(int(time.clock_gettime(time.CLOCK_BOOTTIME)))'
  fi
}

# An exited container still exists. Only State.Running == true keeps the waiter.
deadline_keep_waiting() {
  if [[ "${1:-}" == true ]]; then
    printf 'wait\n'
  else
    printf 'stop\n'
  fi
}

# Echo "stop" or "wait". Arguments: utc_deadline boot_deadline
deadline_decision() {
  local utc_deadline="$1" boot_deadline="$2"
  local now boot
  now=$(deadline_now_epoch)
  boot=$(deadline_boot_epoch)
  if (( now >= utc_deadline || boot >= boot_deadline )); then
    printf 'stop\n'
  else
    printf 'wait\n'
  fi
}

# Kill and remove one container id. Refuse a name lookup.
# Writes a status file even when docker wait fails.
deadline_reap_container() {
  local cid="$1" status_file="$2" marker="$3" released="$4" label="$5"
  local code
  docker kill "$cid" >/dev/null 2>&1 || true
  code=$(docker wait "$cid" 2>/dev/null || true)
  docker rm -f "$cid" >/dev/null 2>&1 || true
  {
    echo "FULL_CONTAINER_STATUS ${code:-unknown}"
    date -u +%Y-%m-%dT%H:%M:%SZ
  } > "$status_file"
  rm -f "$marker"
  printf 'released %s %s status %s\n' "$(date -u +%Y-%m-%dT%H:%M:%SZ)" "$label" "${code:-unknown}" > "$released"
  printf '%s\n' "${code:-unknown}"
}
