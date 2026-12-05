#!/bin/bash
# Reclaim only the stale allshare-full marker, then one 7200s strict CI.
# A setup failure removes the marker. The container waiter releases it on exit.
set -euo pipefail
HERE=$(CDPATH= cd -- "$(dirname "$0")" && pwd)
NAME=moq-allshare-full-r2
STORE=/tmp/moq-nix-store
BASE=/tmp/moq-allshare-base
STAGED=/tmp/moq-allshare-src
MARKER=/tmp/mj132-slot-held
RELEASED=/tmp/mj132-slot-released-r2
STATUS=/tmp/moq-allshare-full-r2.status
LOGNAME=ci-allshare-full-r2.log
PRIOR_LOG="$STORE/ci-allshare-full.log"
PRIOR_STATUS=/tmp/moq-allshare-full.status
BUDGET=7200
IMAGE=ubuntu:24.04@sha256:562111b88caa79c71391c0c4d3c2114a7d5c35915c20561fd893cb1e07929e6b
SECCOMP=/tmp/moq-seccomp-docker29.9.2-iouring.json
LOCK=e70a738891cf3e5c3ddd4a44cee5abba8552ec14391aab8dc5dd826b14e012a9
BASE_COMMIT=7bdae500f1eb97c392d0e56d9cc895c59fc0b6c5
STARTED=0

if docker ps -aq --filter "name=^/${NAME}$" | grep -q .; then
  echo "container already present" >&2
  exit 2
fi
if [[ -e "$STORE/$LOGNAME" || -e "$STATUS" ]]; then
  echo "r2 log or status already present" >&2
  exit 2
fi
if [[ -e "$MARKER" ]]; then
  echo "slot is held" >&2
  exit 2
fi
test -f "$PRIOR_LOG"
test -f "$PRIOR_STATUS"
prior_hash=$(sha256sum "$PRIOR_LOG" | awk '{print $1}')

echo "held $(date -u +%Y-%m-%dT%H:%M:%SZ) allshare-full-r2" > "$MARKER"
trap 'ec=$?; if [[ "$STARTED" != 1 ]]; then rm -f "$MARKER"; printf "released setup-fail %s %s\n" "$ec" "$(date -u +%Y-%m-%dT%H:%M:%SZ)" > "$RELEASED"; fi' EXIT

test -c /dev/kvm
docker image inspect "$IMAGE" >/dev/null
test "$(git -C "$BASE" rev-parse HEAD)" = "$BASE_COMMIT"
test -z "$(git -C "$BASE" status --porcelain)"
rm -rf "$STAGED"
mkdir -p "$STAGED"
cp -a "$BASE"/. "$STAGED"/
patch --fuzz=0 -p1 -d "$STAGED" < "$HERE/0003-narrow-modules-cer-overlay.patch"
patch --fuzz=0 -p1 -d "$STAGED" < "$HERE/0005-nix-store-inode-handles.patch"
patch --fuzz=0 -p1 -d "$STAGED" < "$HERE/0006-worklet-bind-ipv4.patch"
lock=$(sha256sum "$STAGED/flake.lock" | awk '{print $1}')
test "$lock" = "$LOCK"
git -C "$STAGED" add -- flake.nix nix/aggregate-modules-cer.nix nix/nixpkgs-inode-handles.nix nix/virtiofsd-nix-store-handles.patch js/common/worklet.test.ts
{
  echo "RECORDED $(date -u +%Y-%m-%dT%H:%M:%SZ)"
  echo "FAILED_PRECONDITION host test -d /tmp/moq-nix-store/home/.nix-profile; symlink target /nix/var/nix/profiles/per-user/root/profile is not a host path"
  echo "HEAD $(git -C "$STAGED" rev-parse HEAD)"
  echo "COMMIT_TREE $(git -C "$STAGED" rev-parse 'HEAD^{tree}')"
  echo "INDEX_TREE $(git -C "$STAGED" write-tree)"
  echo "LOCK $lock"
  sha256sum "$HERE/0003-narrow-modules-cer-overlay.patch" "$HERE/0005-nix-store-inode-handles.patch" \
    "$HERE/0006-worklet-bind-ipv4.patch" \
    "$HERE/nix/virtiofsd-nix-store-handles.patch" "$HERE/nix/nixpkgs-inode-handles.nix" \
    "$SECCOMP" "$HERE/ci-full-preflight.sh"
} | tee "$STORE/ci-allshare-full-r2-identity.txt"
test "$(sha256sum "$PRIOR_LOG" | awk '{print $1}')" = "$prior_hash"

utc_start=$(date +%s)
utc_deadline=$((utc_start + BUDGET))
boot_start=$(python3 -c 'import time; print(int(time.clock_gettime(time.CLOCK_BOOTTIME)))')
boot_deadline=$((boot_start + BUDGET))
printf '%s\n%s\n' "$utc_deadline" "$boot_deadline" > /tmp/moq-allshare-full-r2.deadline

cid=$(docker run -d --name "$NAME" \
  --cpus=2 --memory=8g --memory-swap=8g --blkio-weight=100 \
  --dns 1.1.1.1 \
  --device /dev/kvm \
  --security-opt "seccomp=${SECCOMP}" \
  -e FULL_LOG=/nix/ci-allshare-full-r2.log \
  -v "$STORE:/nix" \
  -v "$STAGED:/moq:ro" \
  -v "$HERE/ci-full-preflight.sh:/opt/ci-full-preflight.sh:ro" \
  -v "$HERE/ci-allshare-full-inner.sh:/opt/ci-allshare-full-inner.sh:ro" \
  "$IMAGE" \
  bash /opt/ci-allshare-full-inner.sh)
printf '%s\n' "$cid" > /tmp/moq-allshare-full-r2.container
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
printf 'released %s allshare-full-r2 status %s\n' \"\$(date -u +%Y-%m-%dT%H:%M:%SZ)\" \"\${code:-unknown}\" > \"\$released\"
" >/tmp/moq-allshare-full-r2-wait.log 2>&1 &
echo $! > /tmp/moq-allshare-full-r2-wait.pid
echo "WAITPID $(cat /tmp/moq-allshare-full-r2-wait.pid)"
echo "CID $cid"
echo "UTC_DEADLINE $utc_deadline"
docker ps --filter "id=$cid" --format '{{.ID}} {{.Names}} {{.Status}}'
