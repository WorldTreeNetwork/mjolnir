#!/bin/bash
# One strict full CI on a fresh 7bdae500 tree. Does not reuse the r2 source.
set -euo pipefail
HERE=$(CDPATH= cd -- "$(dirname "$0")" && pwd)
NAME=moq-allshare-full-r3
STORE=/tmp/moq-nix-store
BASE=/tmp/moq-allshare-base
STAGED=/tmp/moq-allshare-r3-src
MARKER=/tmp/mj132-slot-held
RELEASED=/tmp/mj132-slot-released-r3
STATUS=/tmp/moq-allshare-full-r3.status
LOGNAME=ci-allshare-full-r3.log
BUDGET=7200
IMAGE=ubuntu:24.04@sha256:562111b88caa79c71391c0c4d3c2114a7d5c35915c20561fd893cb1e07929e6b
SECCOMP=/tmp/moq-seccomp-docker29.9.2-iouring-unshare-newuser.json
SECCOMP_SHA=4b871d98dae1297d008141b2fd07e777e29122bd9e3fc022be587dbf5e89df93
LOCK=e70a738891cf3e5c3ddd4a44cee5abba8552ec14391aab8dc5dd826b14e012a9
FLAKE=780886d87d9a307e4d12624c2bccd0b5161bb456e4df99f18cba55adf18b154f
BASE_COMMIT=7bdae500f1eb97c392d0e56d9cc895c59fc0b6c5
PATCH6=84846d34b8d7f1e539da09a52aea5edf628482a09119c038f0802b6c5c871fbf
STARTED=0

sha() { sha256sum "$1" | awk '{print $1}'; }

if docker ps -aq --filter "name=^/${NAME}$" | grep -q .; then
  echo "container already present" >&2
  exit 2
fi
if [[ -e "$STORE/$LOGNAME" || -e "$STATUS" ]]; then
  echo "r3 log or status already present" >&2
  exit 2
fi
if [[ -e "$MARKER" || -e /tmp/mjC2-slot-taken ]]; then
  echo "slot is held" >&2
  exit 2
fi
test "$(sha "$SECCOMP")" = "$SECCOMP_SHA"
test "$(sha "$HERE/0006-worklet-bind-ipv4.patch")" = "$PATCH6"
test -c /dev/kvm
docker image inspect "$IMAGE" >/dev/null
test "$(git -C "$BASE" rev-parse HEAD)" = "$BASE_COMMIT"
test -z "$(git -C "$BASE" status --porcelain)"

echo "held $(date -u +%Y-%m-%dT%H:%M:%SZ) allshare-full-r3" > "$MARKER"
trap 'ec=$?; if [[ "$STARTED" != 1 ]]; then rm -f "$MARKER"; printf "released setup-fail %s %s\n" "$ec" "$(date -u +%Y-%m-%dT%H:%M:%SZ)" > "$RELEASED"; fi' EXIT

rm -rf "$STAGED"
mkdir -p "$STAGED"
cp -a "$BASE"/. "$STAGED"/
patch --fuzz=0 -p1 -d "$STAGED" < "$HERE/0003-narrow-modules-cer-overlay.patch"
patch --fuzz=0 -p1 -d "$STAGED" < "$HERE/0005-nix-store-inode-handles.patch"
patch --fuzz=0 -p1 -d "$STAGED" < "$HERE/0006-worklet-bind-ipv4.patch"
flake=$(sha "$STAGED/flake.nix")
lock=$(sha "$STAGED/flake.lock")
pins=$(grep -c 'host: "127.0.0.1"' "$STAGED/js/common/worklet.test.ts")
echo "STAGED_FLAKE $flake"
echo "STAGED_LOCK $lock"
echo "STAGED_HOST_PIN $pins"
test "$flake" = "$FLAKE"
test "$lock" = "$LOCK"
test "$pins" = 1
git -C "$STAGED" add -- flake.nix nix/aggregate-modules-cer.nix nix/nixpkgs-inode-handles.nix nix/virtiofsd-nix-store-handles.patch js/common/worklet.test.ts
{
  echo "RECORDED $(date -u +%Y-%m-%dT%H:%M:%SZ)"
  echo "HEAD $(git -C "$STAGED" rev-parse HEAD)"
  echo "COMMIT_TREE $(git -C "$STAGED" rev-parse 'HEAD^{tree}')"
  echo "INDEX_TREE $(git -C "$STAGED" write-tree)"
  echo "FLAKE $flake"
  echo "LOCK $lock"
  echo "SECCOMP $SECCOMP_SHA"
  sha256sum "$HERE/0003-narrow-modules-cer-overlay.patch" \
    "$HERE/0005-nix-store-inode-handles.patch" \
    "$HERE/0006-worklet-bind-ipv4.patch" \
    "$SECCOMP"
} | tee "$STORE/ci-allshare-full-r3-identity.txt"

utc_start=$(date +%s)
utc_deadline=$((utc_start + BUDGET))
boot_start=$(python3 -c 'import time; print(int(time.clock_gettime(time.CLOCK_BOOTTIME)))')
boot_deadline=$((boot_start + BUDGET))
printf '%s\n%s\n' "$utc_deadline" "$boot_deadline" > /tmp/moq-allshare-full-r3.deadline

cid=$(docker run -d --name "$NAME" \
  --cpus=2 --memory=8g --memory-swap=8g --blkio-weight=100 \
  --dns 1.1.1.1 \
  --device /dev/kvm \
  --security-opt "seccomp=${SECCOMP}" \
  -e FULL_LOG=/nix/ci-allshare-full-r3.log \
  -v "$STORE:/nix" \
  -v "$STAGED:/moq:ro" \
  -v "$HERE/ci-allshare-full-r3-preflight.sh:/opt/ci-allshare-full-r3-preflight.sh:ro" \
  -v "$HERE/ci-allshare-full-r3-inner.sh:/opt/ci-allshare-full-r3-inner.sh:ro" \
  "$IMAGE" \
  bash /opt/ci-allshare-full-r3-inner.sh)
printf '%s\n' "$cid" > /tmp/moq-allshare-full-r3.container
docker inspect "$cid" > "$STORE/ci-allshare-full-r3-hostconfig.json"
STARTED=1

inhibit=( )
if systemd-inhibit --what=sleep --mode=block --who="$NAME" --why='bounded strict CI' -- true; then
  inhibit=(systemd-inhibit --what=sleep --mode=block --who="$NAME" --why='bounded strict CI' --)
  echo "INHIBIT block sleep"
else
  echo "INHIBIT_UNAVAILABLE"
fi

nohup "${inhibit[@]}" bash -c "
set -eu
cid=$cid
utc_deadline=$utc_deadline
boot_deadline=$boot_deadline
status_file=$STATUS
marker=$MARKER
released=$RELEASED
# shellcheck disable=SC1091
. \"$HERE/ci-deadline-guard.sh\"
while [[ \$(deadline_keep_waiting \"\$(docker inspect -f '{{.State.Running}}' \"\$cid\" 2>/dev/null || true)\") == wait ]]; do
  if [[ \$(deadline_decision \"\$utc_deadline\" \"\$boot_deadline\") == stop ]]; then
    docker kill \"\$cid\" >/dev/null 2>&1 || true
    break
  fi
  sleep 15
done
code=\$(docker wait \"\$cid\" 2>/dev/null || true)
docker rm -f \"\$cid\" >/dev/null 2>&1 || true
{
  echo \"FULL_CONTAINER_STATUS \${code:-unknown}\"
  date -u +%Y-%m-%dT%H:%M:%SZ
} > \"\$status_file\"
rm -f \"\$marker\"
printf 'released %s allshare-full-r3 status %s\n' \"\$(date -u +%Y-%m-%dT%H:%M:%SZ)\" \"\${code:-unknown}\" > \"\$released\"
" >/tmp/moq-allshare-full-r3-wait.log 2>&1 &
echo $! > /tmp/moq-allshare-full-r3-wait.pid
echo "WAITPID $(cat /tmp/moq-allshare-full-r3-wait.pid)"
echo "CID $cid"
echo "UTC_DEADLINE $utc_deadline"
docker ps --filter "id=$cid" --format '{{.ID}} {{.Names}} {{.Status}}'
