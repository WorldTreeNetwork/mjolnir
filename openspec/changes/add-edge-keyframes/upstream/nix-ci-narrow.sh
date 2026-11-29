#!/bin/bash
# JS worklet control. Two separate tree copies, each installed from its own
# bun.lock. Does not start when PREFLIGHT_ONLY=1. Does not remove a live
# container. Refuses to start while moq-ci-narrow is already present.
set -eu
NAME=moq-ci-narrow
STORE=/tmp/moq-nix-store
PORT=/tmp/moq-ci-8365537e
BASE=/tmp/moq-base-d49d055e
NIXSRC=/tmp/nix-unpack/nix-2.31.2-x86_64-linux
HERE=$(CDPATH= cd -- "$(dirname "$0")" && pwd)
PORT_HEAD=63466e51011caf7ec66b133be700e072b4579454
PORT_TREE=2033974d06b1e6f91beb650c1b6fe8284ea31e93
BASE_HEAD=d49d055e53bebfd6a374ea6696f5e015d287c405
BASE_TREE=cb40f4dcfb637a59b6ac724769f4425d29949e82

preflight() {
    test -f "$PORT/flake.nix"
    test -f "$BASE/flake.nix"
    test -f "$PORT/bun.lock"
    test -f "$BASE/bun.lock"
    test -x "$NIXSRC/install"
    test -f "$HERE/ci-narrow-inner.sh"
    test -f "$HERE/ci-narrow-nix.sh"
    test -f "$HERE/ci-status.sh"
    test ! -L "$PORT"
    test ! -L "$BASE"
    test "$(readlink -f "$PORT")" != "$(readlink -f "$BASE")"
    test "$("$GIT" -C "$PORT" rev-parse HEAD)" = "$PORT_HEAD"
    test "$("$GIT" -C "$PORT" rev-parse 'HEAD^{tree}')" = "$PORT_TREE"
    test "$("$GIT" -C "$BASE" rev-parse HEAD)" = "$BASE_HEAD"
    test "$("$GIT" -C "$BASE" rev-parse 'HEAD^{tree}')" = "$BASE_TREE"
    echo "preflight port $($GIT -C "$PORT" rev-parse HEAD) base $($GIT -C "$BASE" rev-parse HEAD)"
    echo "lock_port $(sha256sum "$PORT/bun.lock")"
    echo "lock_base $(sha256sum "$BASE/bun.lock")"
    if docker ps -a --format '{{.Names}}' | grep -qx "$NAME"; then
        echo "already_present"
        docker ps -a --filter "name=^${NAME}$" --format '{{.Names}} {{.Status}}'
        return 1
    fi
}

GIT=${GIT:-git}
if [[ "${PREFLIGHT_ONLY:-}" == 1 ]]; then
    preflight
    echo PREFLIGHT_ONLY
    exit 0
fi
preflight
mkdir -p "$STORE"
docker run -d --name "$NAME" \
    --cpus=2 --memory=8g --memory-swap=8g --blkio-weight=100 \
    --dns 1.1.1.1 \
    -v "$STORE:/nix" \
    -v "$PORT:/port:ro" \
    -v "$BASE:/base:ro" \
    -v "$NIXSRC:/nixsrc:ro" \
    -v "$HERE/ci-status.sh:/opt/ci-status.sh:ro" \
    -v "$HERE/ci-narrow-inner.sh:/opt/ci-narrow-inner.sh:ro" \
    -v "$HERE/ci-narrow-nix.sh:/opt/ci-narrow-nix.sh:ro" \
    ubuntu:24.04 \
    bash -c 'exec >> /nix/ci-narrow.log 2>&1; bash /opt/ci-narrow-inner.sh'
echo "started $NAME log=$STORE/ci-narrow.log"
