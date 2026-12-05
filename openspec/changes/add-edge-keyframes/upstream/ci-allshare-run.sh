#!/bin/bash
# Bounded all-share runner. RUN_ALLSHARE=1 starts the owned container.
# Without that flag, or while moq-allshare-vm already exists, exit 2.
set -euo pipefail

HERE=$(CDPATH= cd -- "$(dirname "$0")" && pwd)
NAME=moq-allshare-vm
STORE=/tmp/moq-nix-store
STAGED=/tmp/moq-allshare-src
BASE_COMMIT=7bdae500f1eb97c392d0e56d9cc895c59fc0b6c5
LOCK_SHA=e70a738891cf3e5c3ddd4a44cee5abba8552ec14391aab8dc5dd826b14e012a9
IMAGE=ubuntu:24.04@sha256:562111b88caa79c71391c0c4d3c2114a7d5c35915c20561fd893cb1e07929e6b
SECCOMP=/tmp/moq-seccomp-docker29.9.2-iouring.json
SECCOMP_SHA=b14b3e4eaeff6c9f538b32a047a6b1e1548ae5eb24962b83474ab5b6aae76d86
OWNED=0

sha() {
  sha256sum "$1" | awk '{print $1}'
}

require_file_hash() {
  local path="$1" expect="$2" got
  got=$(sha "$path")
  if [[ "$got" != "$expect" ]]; then
    echo "hash drift $path $got" >&2
    return 1
  fi
}

verify_hashes() {
  require_file_hash "$HERE/0003-narrow-modules-cer-overlay.patch" \
    b8d628b9b7f3ad987b02e61f449ea83fcfbf0e9ab1ceeef3d0ce1571a93b3bde
  require_file_hash "$HERE/0005-nix-store-inode-handles.patch" \
    c251e2bf59a0b445ec61c327d6c5ab287787beeee09145116cbadfaeba3f1e9c
  require_file_hash "$HERE/0006-worklet-bind-ipv4.patch" \
    e7dc637f49a6e88c7688f51d08eeac241e6a6be33e3b0d9c7b1442b053d71ac5
  require_file_hash "$HERE/nix/virtiofsd-nix-store-handles.patch" \
    8d7aa64a61b872d20ce35fd5c2f8fb28e4449efa62ba4890f384cdc3db3d675b
  require_file_hash "$HERE/nix/nixpkgs-inode-handles.nix" \
    97d7d1714d135a1f6f0c22dcc26b4723af083ba70bd4436d561863f022360ed7
  require_file_hash "$SECCOMP" "$SECCOMP_SHA"
}

require_base() {
  local head lock
  if [[ -z "${MOQ_BASE:-}" ]]; then
    echo "MOQ_BASE must be a clean checkout of $BASE_COMMIT" >&2
    return 1
  fi
  head=$(git -C "$MOQ_BASE" rev-parse HEAD)
  if [[ "$head" != "$BASE_COMMIT" ]]; then
    echo "base is $head" >&2
    return 1
  fi
  if [[ -n "$(git -C "$MOQ_BASE" status --porcelain)" ]]; then
    echo "base is dirty" >&2
    return 1
  fi
  lock=$(sha "$MOQ_BASE/flake.lock")
  if [[ "$lock" != "$LOCK_SHA" ]]; then
    echo "flake.lock drift $lock" >&2
    return 1
  fi
}

stage_tree() {
  rm -rf "$STAGED"
  mkdir -p "$STAGED"
  cp -a "$MOQ_BASE"/. "$STAGED"/
  patch --fuzz=0 -p1 -d "$STAGED" < "$HERE/0003-narrow-modules-cer-overlay.patch"
  patch --fuzz=0 -p1 -d "$STAGED" < "$HERE/0005-nix-store-inode-handles.patch"
  patch --fuzz=0 -p1 -d "$STAGED" < "$HERE/0006-worklet-bind-ipv4.patch"
  if [[ "$(sha "$STAGED/flake.lock")" != "$LOCK_SHA" ]]; then
    echo "patch moved flake.lock" >&2
    return 1
  fi
  git -C "$STAGED" add -- \
    flake.nix \
    nix/aggregate-modules-cer.nix \
    nix/nixpkgs-inode-handles.nix \
    nix/virtiofsd-nix-store-handles.patch \
    js/common/worklet.test.ts
  require_file_hash "$STAGED/nix/virtiofsd-nix-store-handles.patch" \
    8d7aa64a61b872d20ce35fd5c2f8fb28e4449efa62ba4890f384cdc3db3d675b
}

require_kvm() {
  if [[ ! -c /dev/kvm ]]; then
    echo "kvm device missing" >&2
    return 1
  fi
}

require_store() {
  if [[ ! -d "$STORE" ]]; then
    echo "store missing: $STORE" >&2
    return 1
  fi
  local name
  for name in ci-allshare-launcher.log ci-allshare-startup.log ci-allshare-vm.log; do
    if [[ -e "$STORE/$name" ]]; then
      echo "refusing to append $STORE/$name" >&2
      return 2
    fi
  done
}

require_name_free() {
  local ids
  ids=$(docker ps -aq --filter "name=^/${NAME}$")
  if [[ -n "$ids" ]]; then
    echo "owned name $NAME is already present; not touching it" >&2
    return 2
  fi
}

require_image() {
  docker image inspect "$IMAGE" >/dev/null
}

cleanup_owned() {
  if [[ "$OWNED" != 1 ]]; then
    return 0
  fi
  docker kill "$NAME" >/dev/null 2>&1 || true
  docker rm -f "$NAME" >/dev/null 2>&1 || true
}

run_real() {
  verify_hashes
  require_base
  require_kvm
  require_store
  require_image
  require_name_free
  stage_tree
  trap cleanup_owned EXIT
  docker run -d --name "$NAME" \
    --cpus=2 --memory=8g --memory-swap=8g --blkio-weight=100 \
    --dns 1.1.1.1 \
    --device /dev/kvm \
    --security-opt "seccomp=${SECCOMP}" \
    -v "$STORE:/nix" \
    -v "$STAGED:/moq:ro" \
    -v "$HERE/ci-allshare-inner.sh:/opt/ci-allshare-inner.sh:ro" \
    -v "$HERE/ci-allshare-argv.py:/opt/ci-allshare-argv.py:ro" \
    "$IMAGE" \
    bash /opt/ci-allshare-inner.sh >/dev/null
  OWNED=1
  local killer="" status
  (
    sleep 2400
    docker kill "$NAME" >/dev/null 2>&1 || true
  ) &
  killer=$!
  set +e
  status=$(docker wait "$NAME")
  set -e
  kill "$killer" 2>/dev/null || true
  wait "$killer" 2>/dev/null || true
  docker rm -f "$NAME" >/dev/null
  OWNED=0
  echo "CONTAINER_STATUS $status"
  echo "LOGS $STORE/ci-allshare-launcher.log $STORE/ci-allshare-startup.log $STORE/ci-allshare-vm.log"
  set +e
  if [[ "${ALLSHARE_RETURN:-}" == 1 ]]; then
    return "$status"
  fi
  exit "$status"
}

if [[ "${BASH_SOURCE[0]}" != "$0" ]]; then
  return 0
fi

case "${1:-}" in
  --selftest)
    exec bash "$HERE/ci-allshare-selftest.sh"
    ;;
  "")
    if [[ "${RUN_ALLSHARE:-}" != 1 ]]; then
      echo "refusing: set RUN_ALLSHARE=1 only after the parent releases the Framework slot" >&2
      exit 2
    fi
    run_real
    ;;
  *)
    echo "unknown argument: $1" >&2
    exit 2
    ;;
esac
