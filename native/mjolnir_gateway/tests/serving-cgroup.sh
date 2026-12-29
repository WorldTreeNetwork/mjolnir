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
# reload, the one process that systemd names as the /bin/kill of that reload.
# Exit 1 when one did not. Exit 2 when it could not run here, which is not a
# pass.

set -eu

cannot() {
    echo "not run: $1" >&2
    exit 2
}
work=
fail() {
    echo "FAILED: $1" >&2
    [ -z "$work" ] || touch "$work/said"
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
# No exit without a reason: `set -e` ends the script silently.
finish() {
    status=$?
    if [ "$status" -ne 0 ] && [ ! -e "$work/said" ]; then
        echo "FAILED: a command ended with status $status, $step" >&2
        status=1
    fi
    touch "$work/stop"
    [ -z "$sampler" ] || wait "$sampler"
    rm -rf "$work"
    exit "$status"
}
step="before the first reload"
trap finish EXIT
: >"$work/bad"
: >"$work/during"
: >"$work/between"
: >"$work/named"
: >"$work/unnamed"
reloads=0

# What process $1 is. systemd's process for ExecReload is in the group a moment
# before it is /bin/kill, so it has a second to become that: `kill`, `gone` when
# it ended before that was seen, or the name it kept.
what_is() {
    tries=0
    name=
    while [ "$tries" -lt 50 ]; do
        name=$(cat "/proc/$1/comm" 2>/dev/null) || {
            echo gone
            return
        }
        case $name in
        kill | '(kill)')
            echo kill
            return
            ;;
        esac
        tries=$((tries + 1))
        sleep 0.02
    done
    echo "$name"
}

# `reloading` is there from before `systemctl reload` until well after it, and
# holds the number of that reload. A process beside the MainPID is only written
# down here, in `extra.<number>`. `judge` decides, when systemd has said which
# process the reload was.
sample() {
    while [ ! -e "$work/stop" ]; do
        number=$(cat "$work/reloading" 2>/dev/null) || number=
        pids=$(cat "$procs") || {
            echo "cannot read $procs" >>"$work/bad"
            return
        }
        # A reload may have begun between the two lines above.
        [ -n "$number" ] || number=$(cat "$work/reloading" 2>/dev/null) || number=
        found=no
        for pid in $pids; do
            if [ "$pid" = "$main" ]; then
                found=yes
            elif [ -z "$number" ]; then
                echo "process $pid beside $main, and no reload" >>"$work/bad"
            else
                echo "$pid $(what_is "$pid")" >>"$work/extra.$number"
            fi
        done
        [ "$found" = yes ] || echo "$main is not in the group" >>"$work/bad"
        if [ -n "$number" ]; then echo . >>"$work/during"; else echo . >>"$work/between"; fi
    done
}

# Every process seen beside the MainPID during reload $1 is the one that
# systemd started for it. The process id settles that also for one that was
# gone before its name was read.
judge() {
    [ -e "$work/extra.$1" ] || return 0
    helper=$(cat "$work/helper.$1")
    while read -r pid what; do
        if [ "$pid" != "$helper" ]; then
            echo "reload $1: process $pid ($what) beside $main, and its kill was $helper" >>"$work/bad"
        elif [ "$what" = gone ]; then
            echo . >>"$work/unnamed"
        elif [ "$what" = kill ]; then
            echo . >>"$work/named"
        else
            echo "reload $1: process $pid is $what and not kill" >>"$work/bad"
        fi
    done <"$work/extra.$1"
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
    reloads=$((reloads + 1))
    step="in reload $reloads"
    echo "$reloads" >"$work/next"
    mv "$work/next" "$work/reloading"
    systemctl reload "$unit"
    helper=$(show ExecReload | sed -n 's/.*; pid=\([0-9][0-9]*\) ;.*/\1/p')
    case $helper in
    '' | 0) fail "systemd does not name the process of ExecReload: $(show ExecReload)" ;;
    esac
    echo "$helper" >"$work/helper.$reloads"
    tries=0
    now=$before
    while [ "$now" -le "$before" ]; do
        tries=$((tries + 1))
        [ "$tries" -lt 300 ] || fail "reload $reloads was not applied: the generation is still $now"
        sleep 0.1
        now=$(generation)
    done
    sleep 0.5
    rm "$work/reloading"
}

sample &
sampler=$!

reload
step="storing a certificate"
had=$(stored)
sh -c "$store" || fail "the store command failed"
tries=0
now=$had
while [ "$now" -le "$had" ]; do
    tries=$((tries + 1))
    [ "$tries" -lt 300 ] || fail "no certificate was stored after '$store'. The journal says of it:
$(sed -n '/issuance/p' "$work/journal" | tail -n 5)"
    sleep 0.2
    now=$(stored)
done
reload
reload
step="asking twenty times"
asked=0
while [ "$asked" -lt 20 ]; do
    ask
    asked=$((asked + 1))
done
sleep 0.5

step="after the requests"
touch "$work/stop"
wait "$sampler"
sampler=
for number in 1 2 3; do judge "$number"; done
[ ! -s "$work/bad" ] || fail "$(sort -u "$work/bad")"
[ -s "$work/during" ] || fail "no sample was taken during a reload"
[ -s "$work/between" ] || fail "no sample was taken between reloads"
[ "$(show MainPID)" = "$main" ] || fail "the MainPID changed"
[ "$(cat "$procs")" = "$main" ] || fail "at the end the group holds: $(cat "$procs")"
children=$(find "$group" -mindepth 1 -type d)
[ -z "$children" ] || fail "the control group has a child: $children"
count() {
    echo $(($(wc -l <"$work/$1")))
}
echo "$unit held process $main alone: $(count during) samples during three reloads, $(count between) between"
echo "beside it only the process of ExecReload: seen $(count named) times as kill, $(count unnamed) times gone before its name was read and known by its id"
