#!/bin/sh
# Regression check for the unit invariant (D16, U1, U3, U4). It drives the
# running unit through three reloads, one stored certificate and twenty socket
# requests and samples the control group all the while. It catches a gateway
# that starts a process or leaves a child group. It does not prove that none
# can. `linux_the_unit_holds_one_process_...` in tests/live_gateway/serving.rs
# runs it on a unit of its own.
#
# Usage: serving-cgroup.sh UNIT STORE_COMMAND
#   STORE_COMMAND makes the gateway store one certificate. The script waits
#   for the journal to say that it is served.
# Environment: GATEWAY_BIN, SERVING_SOCKET (the production paths by default).
# Exit 0 when every sample held the MainPID alone, or beside it, during a
# reload, the /bin/kill of ExecReload. Exit 1 when one did not. Exit 2 when it
# could not run here, which is not a pass.

set -eu

cannot() {
    echo "not run: $1" >&2
    exit 2
}
fail() {
    echo "FAILED: $1" >&2
    exit 1
}

[ "$#" -eq 2 ] || cannot "usage: serving-cgroup.sh UNIT STORE_COMMAND"
unit=$1
store=$2
bin=${GATEWAY_BIN:-/usr/local/bin/mjolnir-gateway}
sock=${SERVING_SOCKET:-/run/mjolnir-gateway/serving.sock}

[ "$(uname -s)" = Linux ] || cannot "cgroup.procs is Linux"
[ "$(id -u)" = 0 ] || cannot "needs root"
[ -d /run/systemd/system ] || cannot "systemd is not running"

show() {
    systemctl show -p "$1" --value "$unit"
}

main=$(show MainPID)
case $main in
'' | 0) fail "$unit has no MainPID" ;;
esac
[ "$(show KillMode)" = control-group ] || fail "KillMode is $(show KillMode)"
[ "$(show Delegate)" = no ] || fail "Delegate is $(show Delegate)"
group=/sys/fs/cgroup$(show ControlGroup)
procs=$group/cgroup.procs
[ -f "$procs" ] || fail "no $procs"

work=$(mktemp -d)
sampler=
finish() {
    touch "$work/stop"
    [ -z "$sampler" ] || wait "$sampler"
    rm -rf "$work"
}
trap finish EXIT
: >"$work/bad"
: >"$work/during"
: >"$work/between"

# The process systemd starts for ExecReload is in the group a moment before it
# is /bin/kill. It has to become that, or be gone, within a second.
is_kill() {
    tries=0
    while [ "$tries" -lt 50 ]; do
        name=$(cat "/proc/$1/comm" 2>/dev/null) || return 0
        case $name in
        kill | '(kill)') return 0 ;;
        esac
        tries=$((tries + 1))
        sleep 0.02
    done
    return 1
}

# The flag is up from before `systemctl reload` until well after it.
sample() {
    while [ ! -e "$work/stop" ]; do
        if [ -e "$work/reloading" ]; then kind=during; else kind=between; fi
        pids=$(cat "$procs") || {
            echo "cannot read $procs" >>"$work/bad"
            return
        }
        # A reload may have begun between the two lines above.
        if [ -e "$work/reloading" ]; then kind=during; fi
        found=no
        for pid in $pids; do
            if [ "$pid" = "$main" ]; then
                found=yes
            elif [ "$kind" = between ]; then
                echo "process $pid beside $main, and no reload" >>"$work/bad"
            elif ! is_kill "$pid"; then
                echo "process $pid beside $main is not the kill of ExecReload" >>"$work/bad"
            fi
        done
        [ "$found" = yes ] || echo "$main is not in the group" >>"$work/bad"
        echo . >>"$work/$kind"
    done
}

ask() {
    "$bin" serving --socket "$sock" >"$work/answer" 2>"$work/pid" ||
        fail "no answer: $(cat "$work/pid")"
    [ "$(cat "$work/pid")" = "$main" ] ||
        fail "$(cat "$work/pid") answered, MainPID is $main"
}

generation() {
    ask
    sed -n 's/.*"generation":\([0-9][0-9]*\).*/\1/p' "$work/answer"
}

stored() {
    journalctl -u "$unit" -o cat --no-pager >"$work/journal"
    awk '/stored certificate is now served/ { n++ } END { print n + 0 }' "$work/journal"
}

reload() {
    before=$(generation)
    touch "$work/reloading"
    systemctl reload "$unit"
    tries=0
    now=$before
    while [ "$now" -le "$before" ]; do
        tries=$((tries + 1))
        [ "$tries" -lt 300 ] || fail "the reload was not applied"
        sleep 0.1
        now=$(generation)
    done
    sleep 0.5
    rm "$work/reloading"
}

sample &
sampler=$!

reload
had=$(stored)
sh -c "$store" || fail "the store command failed"
tries=0
now=$had
while [ "$now" -le "$had" ]; do
    tries=$((tries + 1))
    [ "$tries" -lt 300 ] || fail "no certificate was stored"
    sleep 0.2
    now=$(stored)
done
reload
reload
asked=0
while [ "$asked" -lt 20 ]; do
    ask
    asked=$((asked + 1))
done
sleep 0.5

touch "$work/stop"
wait "$sampler"
sampler=
[ ! -s "$work/bad" ] || fail "$(sort -u "$work/bad")"
[ -s "$work/during" ] || fail "no sample was taken during a reload"
[ -s "$work/between" ] || fail "no sample was taken between reloads"
[ "$(show MainPID)" = "$main" ] || fail "the MainPID changed"
[ "$(cat "$procs")" = "$main" ] || fail "at the end the group holds: $(cat "$procs")"
children=$(find "$group" -mindepth 1 -type d)
[ -z "$children" ] || fail "the control group has a child: $children"
echo "$unit held process $main alone: $(wc -l <"$work/during") samples during three reloads, $(wc -l <"$work/between") between"
