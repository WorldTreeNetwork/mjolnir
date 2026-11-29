#!/bin/bash
# Status capture for a command. The exit code is saved on the next line,
# before any other command can replace $?. Login shells are not used: bash -l
# resets PATH and drops the Nix devshell, which made every EXIT line 127.
run_status() {
    local name="$1"
    shift
    local status=0
    set +e
    "$@"
    status=$?
    set -e
    printf '%s_STATUS=%s\n' "$name" "$status"
    return 0
}

# Absolute git, even when the devshell PATH has been replaced.
export GIT="${GIT:-/usr/bin/git}"
export PATH="/usr/bin:/bin:${PATH}"
