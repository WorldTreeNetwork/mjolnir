#!/bin/bash
# One strict full CI. Fresh base plus accepted 0003/0005/0006/0007/0008,
# clock 0009, diagnostic 0011 on 0010, rustfmt 0012, then 0013 held-write.
# Preflight runs just rs lint-changed --all and just rs cross-lint-changed --all
# before just ci --all. CI_STRICT=1 CHECK_JOBS=1. Cache is the cargo target only.
set -euo pipefail
HERE=$(CDPATH= cd -- "$(dirname "$0")" && pwd)
NAME=moq-allshare-full-r8
STORE=/tmp/moq-nix-store
BASE=/tmp/moq-allshare-base
STAGED=/tmp/moq-allshare-r8-src
MARKER=/tmp/mj132-slot-held
RELEASED=/tmp/mj132-slot-released
STATUS=/tmp/moq-allshare-full-r8.status
LOGNAME=ci-allshare-full-r8.log
BUDGET=7200
IMAGE=ubuntu:24.04@sha256:562111b88caa79c71391c0c4d3c2114a7d5c35915c20561fd893cb1e07929e6b
SECCOMP=/tmp/moq-seccomp-docker29.9.2-iouring-unshare-newuser.json
SECCOMP_SHA=4b871d98dae1297d008141b2fd07e777e29122bd9e3fc022be587dbf5e89df93
LOCK=e70a738891cf3e5c3ddd4a44cee5abba8552ec14391aab8dc5dd826b14e012a9
FLAKE=780886d87d9a307e4d12624c2bccd0b5161bb456e4df99f18cba55adf18b154f
BASE_COMMIT=7bdae500f1eb97c392d0e56d9cc895c59fc0b6c5
PARENT_GROUP=d1a561302315b150f43e0d6798f0db90f1a390784df4e176cf309dd91de90c98
PARENT_TRACK=d9a4685c4ab0e9c4df1e530c94784ccf9f0fb849aeba3d2df7a5fdf3070196a4
PARENT_INTERNAL=8eb3bc64f325a313964ab692cc0363763e37dcca30ce90f77374f3e2e4aeb2ef
PARENT_STREAM=74c71373e56812ee6675f163fadcfabccad3313e20aebd06e9effdebc5f57481
PARENT_SERVER=d3a2ec4a9d08942f7996f71e3c921d8d31bb1d92f33b2371098ccf1c52c86702
POST_PUBLISH=c566dddd16a2dd2ea744a9aecea21cc6661d26f3c2b0391c9ee974a0481bfcc9
POST_PUBLISHER=8358d0d695312d4686fd44a199305b1a86cf40345998f53a393ce53eb9b43de6
POST_TRANSPORT_0012=0124c21bb2a365251f170dfb506a6a33c03ab42c92468a44fe64abca0e1b0b14
R6_LOG_SHA=8ed307fe8ad4dd8768c777aa08138a1050cb60c32b5850d899c5e654997e019a
R6_BIN_SHA=a70d2bc8d912d83d86446a685a53dbca4037ca14518302f99e426157046293c5
STARTED=0

sha() { sha256sum "$1" | awk '{print $1}'; }

CONSUMED=(
  flake.nix
  nix/aggregate-modules-cer.nix
  nix/nixpkgs-inode-handles.nix
  nix/virtiofsd-nix-store-handles.patch
  js/common/worklet.test.ts
  js/net/src/group.ts
  js/net/src/internal.ts
  js/net/src/track.ts
  js/json/src/stream/stream.test.ts
  js/clock/src/guard.test.ts
  rs/moq-srt/src/server.rs
  rs/moq-cli/src/publish.rs
  rs/moq-net/src/lite/publisher.rs
  rs/moq-net/src/lite/test_transport.rs
)

if docker ps -aq --filter "name=^/${NAME}$" | grep -q .; then
  echo "container already present" >&2
  exit 2
fi
if [[ -e "$STORE/$LOGNAME" || -e "$STATUS" ]]; then
  echo "r8 log or status already present" >&2
  exit 2
fi
if [[ -e "$MARKER" || -e /tmp/mjC2-slot-taken ]]; then
  echo "slot is held" >&2
  exit 2
fi
test "$(sha "$SECCOMP")" = "$SECCOMP_SHA"
test -c /dev/kvm
docker image inspect "$IMAGE" >/dev/null
test "$(git -C "$BASE" rev-parse HEAD)" = "$BASE_COMMIT"
test -z "$(git -C "$BASE" status --porcelain)"
test -d "$STORE/allshare-full-r2-src/target"
test -f "$STORE/ci-allshare-full-r6.log"
test "$(sha "$STORE/ci-allshare-full-r6.log")" = "$R6_LOG_SHA"
test "$(sha "$STORE/r6-preserved/moq-c8136d4a11a90367")" = "$R6_BIN_SHA"

echo "held $(date -u +%Y-%m-%dT%H:%M:%SZ) allshare-full-r8" > "$MARKER"
trap 'ec=$?; if [[ "$STARTED" != 1 ]]; then rm -f "$MARKER"; printf "released setup-fail %s %s\n" "$ec" "$(date -u +%Y-%m-%dT%H:%M:%SZ)" > "$RELEASED" || true; fi' EXIT

rm -rf "$STAGED"
mkdir -p "$STAGED"
cp -a "$BASE"/. "$STAGED"/
patch --fuzz=0 -p1 -d "$STAGED" < "$HERE/0003-narrow-modules-cer-overlay.patch"
patch --fuzz=0 -p1 -d "$STAGED" < "$HERE/0005-nix-store-inode-handles.patch"
patch --fuzz=0 -p1 -d "$STAGED" < "$HERE/0006-worklet-bind-ipv4.patch"
patch --fuzz=0 -p1 -d "$STAGED" < "$HERE/0007-json-live-tail-past-shed.patch"
patch --fuzz=0 -p1 -d "$STAGED" < "$HERE/0008-srt-wire-bytes-follow-the-counters.patch"
patch --fuzz=0 -p1 -d "$STAGED" < "$HERE/0009-clock-guard-arm-deterministically.patch"
patch --fuzz=0 -p1 -d "$STAGED" < "$HERE/0010-lite06-gated-publisher-probe.patch"
patch --fuzz=0 -p1 -d "$STAGED" < "$HERE/0011-lite06-relay-hop-and-passthrough-diag.patch"
patch --fuzz=0 -p1 -d "$STAGED" < "$HERE/0012-rustfmt-gated-tests.patch"
test "$(sha "$STAGED/rs/moq-net/src/lite/test_transport.rs")" = "$POST_TRANSPORT_0012"
patch --fuzz=0 -p1 -d "$STAGED" < "$HERE/0013-held-write-single-check.patch"
flake=$(sha "$STAGED/flake.nix")
lock=$(sha "$STAGED/flake.lock")
pins=$(grep -c 'host: "127.0.0.1"' "$STAGED/js/common/worklet.test.ts")
echo "STAGED_FLAKE $flake"
echo "STAGED_LOCK $lock"
echo "STAGED_HOST_PIN $pins"
test "$flake" = "$FLAKE"
test "$lock" = "$LOCK"
test "$pins" = 1
test "$(sha "$STAGED/js/net/src/group.ts")" = "$PARENT_GROUP"
test "$(sha "$STAGED/js/net/src/track.ts")" = "$PARENT_TRACK"
test "$(sha "$STAGED/js/net/src/internal.ts")" = "$PARENT_INTERNAL"
test "$(sha "$STAGED/js/json/src/stream/stream.test.ts")" = "$PARENT_STREAM"
test "$(sha "$STAGED/rs/moq-srt/src/server.rs")" = "$PARENT_SERVER"
test "$(sha "$STAGED/rs/moq-cli/src/publish.rs")" = "$POST_PUBLISH"
test "$(sha "$STAGED/rs/moq-net/src/lite/publisher.rs")" = "$POST_PUBLISHER"
transport=$(sha "$STAGED/rs/moq-net/src/lite/test_transport.rs")
test "$transport" != "$POST_TRANSPORT_0012"
echo "POST_TRANSPORT_0013 $transport"
echo "PARENT_POSTIMAGE_MATCH"
gated=$(grep -c 'fn lite06_gated_' "$STAGED/rs/moq-net/src/lite/publisher.rs" "$STAGED/rs/moq-net/src/lite/test_transport.rs" | awk -F: '{s+=$2} END {print s}')
echo "GATED_TESTS $gated"
test "$gated" = 10
git -C "$STAGED" add -- "${CONSUMED[@]}"
index=$(git -C "$STAGED" write-tree)
{
  echo "RECORDED $(date -u +%Y-%m-%dT%H:%M:%SZ)"
  echo "HEAD $(git -C "$STAGED" rev-parse HEAD)"
  echo "COMMIT_TREE $(git -C "$STAGED" rev-parse 'HEAD^{tree}')"
  echo "INDEX_TREE $index"
  echo "FLAKE $flake"
  echo "LOCK $lock"
  echo "SECCOMP $SECCOMP_SHA"
  echo "CHECK_JOBS 1"
  echo "CI_STRICT 1"
  sha256sum \
    "$HERE/0003-narrow-modules-cer-overlay.patch" \
    "$HERE/0005-nix-store-inode-handles.patch" \
    "$HERE/0006-worklet-bind-ipv4.patch" \
    "$HERE/0007-json-live-tail-past-shed.patch" \
    "$HERE/0008-srt-wire-bytes-follow-the-counters.patch" \
    "$HERE/0009-clock-guard-arm-deterministically.patch" \
    "$HERE/0010-lite06-gated-publisher-probe.patch" \
    "$HERE/0011-lite06-relay-hop-and-passthrough-diag.patch" \
    "$HERE/0012-rustfmt-gated-tests.patch" \
    "$HERE/0013-held-write-single-check.patch" \
    "$SECCOMP"
  echo "POSTIMAGE"
  sha256sum "${CONSUMED[@]/#/$STAGED/}"
} | tee "$STORE/ci-allshare-full-r8-identity.txt"
{
  echo "FLAKE $flake flake.nix"
  echo "LOCK $lock flake.lock"
  echo "INDEX $index ."
  for path in "${CONSUMED[@]}"; do
    echo "FILE $(sha "$STAGED/$path") $path"
  done
} > "$STORE/ci-allshare-full-r8-expect.txt"

utc_start=$(date +%s)
utc_deadline=$((utc_start + BUDGET))
boot_start=$(python3 -c 'import time; print(int(time.clock_gettime(time.CLOCK_BOOTTIME)))')
boot_deadline=$((boot_start + BUDGET))
printf '%s\n%s\n' "$utc_deadline" "$boot_deadline" > /tmp/moq-allshare-full-r8.deadline

cid=$(docker run -d --name "$NAME" \
  --cpus=2 --memory=8g --memory-swap=8g --blkio-weight=100 \
  --dns 1.1.1.1 \
  --device /dev/kvm \
  --security-opt "seccomp=${SECCOMP}" \
  -e FULL_LOG=/nix/ci-allshare-full-r8.log \
  -e CHECK_JOBS=1 \
  -e CI_STRICT=1 \
  -v "$STORE:/nix" \
  -v "$STAGED:/moq:ro" \
  -v "$STORE/ci-allshare-full-r8-expect.txt:/opt/ci-allshare-full-r8-identity.txt:ro" \
  -v "$HERE/ci-allshare-full-r8-preflight.sh:/opt/ci-allshare-full-r8-preflight.sh:ro" \
  -v "$HERE/ci-allshare-full-r8-inner.sh:/opt/ci-allshare-full-r8-inner.sh:ro" \
  "$IMAGE" \
  bash /opt/ci-allshare-full-r8-inner.sh)
printf '%s\n' "$cid" > /tmp/moq-allshare-full-r8.container
timeout 30 docker inspect "$cid" > "$STORE/ci-allshare-full-r8-hostconfig.json"
running=$(timeout 30 docker inspect -f '{{.State.Running}}' "$cid")
test "$running" = true
STARTED=1
echo "CID $cid"
echo "UTC_DEADLINE $utc_deadline"
echo "BOOT_DEADLINE $boot_deadline"
timeout 30 docker ps --filter "id=$cid" --format '{{.ID}} {{.Names}} {{.Status}}'

# shellcheck disable=SC1091
. "$HERE/ci-deadline-guard.sh"
while [[ $(deadline_keep_waiting "$(timeout 30 docker inspect -f '{{.State.Running}}' "$cid" 2>/dev/null || true)") == wait ]]; do
  if [[ $(deadline_decision "$utc_deadline" "$boot_deadline") == stop ]]; then
    timeout 30 docker kill "$cid" >/dev/null 2>&1 || true
    break
  fi
  timeout 20 sleep 15
done
code=$(timeout 60 docker wait "$cid" 2>/dev/null || true)
timeout 30 docker rm -f "$cid" >/dev/null 2>&1 || true
{
  echo "FULL_CONTAINER_STATUS ${code:-unknown}"
  date -u +%Y-%m-%dT%H:%M:%SZ
} > "$STATUS"
rm -f "$MARKER"
# /tmp/mj132-slot-released is owned by dorje. Root cannot write it. The
# operator writes the release line as dorje after reading FULL_CONTAINER_STATUS.
printf 'released %s allshare-full-r8 status %s\n' "$(date -u +%Y-%m-%dT%H:%M:%SZ)" "${code:-unknown}" > "$RELEASED" || echo "RELEASE_WRITE_DENIED"
echo "FULL_CONTAINER_STATUS ${code:-unknown}"
exit "${code:-1}"
