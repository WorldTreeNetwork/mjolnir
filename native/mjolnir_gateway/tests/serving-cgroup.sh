#!/bin/sh
# Regression check for the unit invariant (D16, U1). It catches a gateway
# that has forked or left a child control group. It does not prove the
# invariant. The rollout rehearsal runs it on Linux as root under systemd,
# after the unit is installed. It is a script, not a cargo test, so a machine
# without systemd cannot turn it into a passing test by returning early.
#
# Usage: serving-cgroup.sh [unit]
# Exit 0 when cgroup.procs is exactly the unit MainPID.
# Exit 2 when systemd or root is missing (this is not a pass).

set -eu
unit=${1:-mjolnir-gateway.service}

if [ "$(uname -s)" != "Linux" ]; then
    echo "skipped: cgroup.procs is Linux" >&2
    exit 2
fi
if [ "$(id -u)" != "0" ]; then
    echo "skipped: reading the unit control group needs root" >&2
    exit 2
fi
if [ ! -d /run/systemd/system ]; then
    echo "skipped: systemd is not running" >&2
    exit 2
fi

main=$(systemctl show -p MainPID --value "$unit")
case $main in
    ''|0) echo "unit $unit has no MainPID" >&2; exit 1 ;;
esac
cgroup=$(systemctl show -p ControlGroup --value "$unit")
if [ -z "$cgroup" ]; then
    echo "unit $unit has no control group" >&2
    exit 1
fi
procs=/sys/fs/cgroup${cgroup}/cgroup.procs
if [ ! -f "$procs" ]; then
    echo "no $procs" >&2
    exit 1
fi
children=$(find "/sys/fs/cgroup${cgroup}" -mindepth 1 -type d 2>/dev/null || true)
if [ -n "$children" ]; then
    echo "control group has a child group: $children" >&2
    exit 1
fi
got=$(sort -n "$procs" | tr '\n' ' ')
if [ "$got" != "$main " ]; then
    echo "cgroup.procs is '$got', MainPID is $main" >&2
    exit 1
fi
echo "cgroup.procs is MainPID $main and the group has no child"
exit 0
