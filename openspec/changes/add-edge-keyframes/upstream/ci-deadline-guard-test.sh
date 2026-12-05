#!/bin/bash
# Fake clock past the deadline must stop only the owned process.
set -eu
HERE=$(CDPATH= cd -- "$(dirname "$0")" && pwd)
# shellcheck disable=SC1091
. "$HERE/ci-deadline-guard.sh"

fail() { echo "FAIL $*" >&2; exit 1; }

DEADLINE_NOW_EPOCH=1000 DEADLINE_BOOT_EPOCH=100
[[ $(deadline_decision 8200 7300) == wait ]] || fail "inside budget should wait"

DEADLINE_NOW_EPOCH=8200 DEADLINE_BOOT_EPOCH=100
[[ $(deadline_decision 8200 7300) == stop ]] || fail "utc past deadline should stop"

DEADLINE_NOW_EPOCH=1000 DEADLINE_BOOT_EPOCH=7300
[[ $(deadline_decision 8200 7300) == stop ]] || fail "boottime past deadline should stop"
unset DEADLINE_NOW_EPOCH DEADLINE_BOOT_EPOCH

[[ $(deadline_keep_waiting true) == wait ]] || fail "running container should wait"
[[ $(deadline_keep_waiting false) == stop ]] || fail "exited container must stop"
[[ $(deadline_keep_waiting "") == stop ]] || fail "missing inspect must stop"
[[ $(deadline_keep_waiting true) != stop ]] || fail "true is not stop"

owned=$(mktemp)
other=$(mktemp)
rm -f "$owned" "$other"
sleep 300 &
owned_pid=$!
sleep 300 &
other_pid=$!
trap 'kill "$owned_pid" "$other_pid" 2>/dev/null || true; rm -f "$owned" "$other" "$counter"' EXIT

counter=$(mktemp)
printf '0\n' > "$counter"
deadline_now_epoch() {
  local n
  n=$(cat "$counter")
  n=$((n + 1))
  printf '%s\n' "$n" > "$counter"
  if (( n >= 2 )); then printf '9000\n'; else printf '1000\n'; fi
}
deadline_boot_epoch() { printf '100\n'; }

utc_deadline=8200
boot_deadline=7300
stopped=0
for _ in 1 2 3; do
  if [[ $(deadline_decision "$utc_deadline" "$boot_deadline") == stop ]]; then
    kill "$owned_pid"
    wait "$owned_pid" 2>/dev/null || true
    stopped=1
    break
  fi
done
[[ "$stopped" == 1 ]] || fail "owned process was not stopped"
kill -0 "$owned_pid" 2>/dev/null && fail "owned pid still alive"
kill -0 "$other_pid" || fail "unrelated pid was killed"
echo "DEADLINE_GUARD_OK owned=$owned_pid spared=$other_pid"
kill "$other_pid" 2>/dev/null || true
wait "$other_pid" 2>/dev/null || true
trap - EXIT
