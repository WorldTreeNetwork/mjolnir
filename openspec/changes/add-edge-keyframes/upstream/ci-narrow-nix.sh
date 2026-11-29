#!/bin/bash
# Runs under `nix develop --command` so git, bun, and rustc stay on PATH.
# Not a login shell.
set -eu
# shellcheck disable=SC1091
. /opt/ci-status.sh
export STATUS_LOG=/nix/ci-narrow-status.txt
run_status() {
    local name="$1"
    shift
    local status=0
    set +e
    "$@"
    status=$?
    set -e
    printf '%s_STATUS=%s\n' "$name" "$status" | tee -a "$STATUS_LOG"
    return 0
}
export GIT=/usr/bin/git
export PATH="/usr/bin:/bin:${PATH}"
command -v git
command -v bun
command -v rustc
rustc --version
bun --version
"$GIT" --version

install_js() {
    local name="$1" root="$2"
    echo "INSTALL_$name $root"
    run_status "BUN_INSTALL_$name" bash -c 'cd "$1" && bun install --frozen-lockfile' _ "$root"
    local vite
    vite=$(cd "$root" && bun -e 'console.log(Bun.resolveSync("vite", process.cwd()))')
    echo "VITE_$name=$vite"
    case "$vite" in
        "$root"/*) ;;
        *)
            echo "vite for $name resolved outside $root" >&2
            printf 'VITE_%s_STATUS=1\n' "$name" | tee -a "$STATUS_LOG"
            return 0
            ;;
    esac
    printf 'VITE_%s_STATUS=0\n' "$name" | tee -a "$STATUS_LOG"
}

install_js PORT /nix/work/port
install_js BASE /nix/work/base

echo WORKLET_PORT
run_status WORKLET_PORT bash -c 'cd "$1" && bun --no-env-file test js/common/worklet.test.ts' _ /nix/work/port
echo WORKLET_BASE
run_status WORKLET_BASE bash -c 'cd "$1" && bun --no-env-file test js/common/worklet.test.ts' _ /nix/work/base

echo REPORT
cat "$STATUS_LOG"
# Non-zero if any recorded status is non-zero. The report is already printed.
if grep -E '_STATUS=[^0]' "$STATUS_LOG" >/dev/null; then
    echo NARROW_DONE=1
    exit 1
fi
echo NARROW_DONE=0
exit 0
