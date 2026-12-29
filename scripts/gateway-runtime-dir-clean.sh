#!/bin/sh
# Line 2 of the gateway rollback: make sure nothing is left at
# /run/mjolnir-gateway before the old gateway binary and unit are put back.
#
#   gateway-runtime-dir-clean.sh     as root, on the gateway's host
#
# Run it after `systemctl stop mjolnir-gateway` and before `daemon-reload`.
# After a stop in the right order systemd has removed the directory, and this
# prints that nothing is there. A leftover serving.sock is an entry at the
# socket path, so a controller on `auto` refuses to confirm by the marker and
# every publication stays unconfirmed until the entry is gone.
#
# It removes serving.sock, serving.lock and the directory only when all of
# this holds, and otherwise removes nothing:
#   - /run/mjolnir-gateway is a real directory, not a link, owned by mjolnir
#   - it holds nothing but the socket serving.sock and the regular file
#     serving.lock (either may be missing)
#   - no process has the socket or the lock file open
# A check that cannot be made counts as a refusal.
#
# Exit 0: nothing is there now. Exit 1: refused or failed; stop and look.
#
# The socket is looked up in /proc/net/unix. `ss -xl` does not list a socket
# that is bound and does not listen, and /proc/<pid>/fd shows only its inode.
#
# Procedure: docs/runbooks/application-releases.md, "Roll back the gateway".
# Design: openspec/changes/add-gateway-serving-query/design.md, "Rollout".
set -u

DIR=/run/mjolnir-gateway
OWNER=mjolnir
SOCK=$DIR/serving.sock
LOCK=$DIR/serving.lock

refuse() {
    echo "gateway-runtime-dir-clean: REFUSED, nothing removed: $1" >&2
    exit 1
}

present() {
    [ -e "$1" ] || [ -L "$1" ]
}

# Only root sees the open files of every process.
[ "$(id -u)" = 0 ] || refuse "run as root"

if ! present "$DIR"; then
    echo "gateway-runtime-dir-clean: nothing at $DIR"
    exit 0
fi

if [ -L "$DIR" ] || [ ! -d "$DIR" ]; then
    refuse "$DIR is not a directory"
fi
owner=$(stat -c %U "$DIR") || refuse "cannot read the owner of $DIR"
[ "$owner" = "$OWNER" ] || refuse "$DIR is owned by $owner, not $OWNER"

extra=$(find "$DIR" -mindepth 1 -maxdepth 1 ! -path "$SOCK" ! -path "$LOCK") ||
    refuse "cannot list $DIR"
[ -z "$extra" ] || refuse "another entry: $extra"

if present "$SOCK"; then
    if [ -L "$SOCK" ] || [ ! -S "$SOCK" ]; then
        refuse "$SOCK is not a socket"
    fi
    # The last column is the name the socket was bound with, which may be
    # relative or go through /var/run. Any serving.sock counts.
    open=$(awk '$8 ~ /(^|\/)serving\.sock$/' /proc/net/unix) ||
        refuse "cannot read /proc/net/unix"
    [ -z "$open" ] || refuse "a process has a serving.sock open (see ss -xap): $open"
fi

if present "$LOCK"; then
    if [ -L "$LOCK" ] || [ ! -f "$LOCK" ]; then
        refuse "$LOCK is not a regular file"
    fi
    command -v fuser >/dev/null || refuse "fuser is not installed (package psmisc)"
    # fuser exits 1 both when no process has the file open and when it fails.
    # Only the first is silent.
    if open=$(fuser "$LOCK" 2>&1) || [ -n "$open" ]; then
        refuse "a process has serving.lock open, or fuser failed: $open"
    fi
fi

if rm -f "$SOCK" "$LOCK" && rmdir "$DIR"; then
    echo "gateway-runtime-dir-clean: removed the leftovers and $DIR"
else
    echo "gateway-runtime-dir-clean: FAILED while removing; look at $DIR" >&2
    exit 1
fi
