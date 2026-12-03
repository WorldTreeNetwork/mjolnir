#!/bin/bash
# Reclaim only the stale allshare-full marker, then one 7200s strict CI.
# A setup failure removes the marker. The container waiter releases it on exit.
set -euo pipefail
HERE=$(CDPATH= cd -- "$(dirname "$0")" && pwd)
NAME=moq-allshare-full
STORE=/tmp/moq-nix-store
BASE=/tmp/moq-allshare-base
STAGED=/tmp/moq-allshare-src
MARKER=/tmp/mj132-slot-held
RELEASED=/tmp/mj132-slot-released
STATUS=/tmp/moq-allshare-full.status
IMAGE=ubuntu:24.04@sha256:562111b88caa79c71391c0c4d3c2114a7d5c35915c20561fd893cb1e07929e6b
SECCOMP=/tmp/moq-seccomp-docker29.9.2-iouring.json
LOCK=e70a738891cf3e5c3ddd4a44cee5abba8552ec14391aab8dc5dd826b14e012a9
BASE_COMMIT=7bdae500f1eb97c392d0e56d9cc895c59fc0b6c5
STALE='held 2026-12-03T07:59:55Z allshare-full'
STARTED=0

if docker ps -aq --filter "name=^/${NAME}$" | grep -q .; then
  echo "container already present" >&2
  exit 2
fi
if [[ -e "$STORE/ci-allshare-full.log" ]]; then
  echo "full log already present" >&2
  exit 2
fi
if [[ -e "$MARKER" && "$(cat "$MARKER")" != "$STALE" ]]; then
  echo "marker is not our stale claim" >&2
  exit 2
fi

echo "held $(date -u +%Y-%m-%dT%H:%M:%SZ) allshare-full" > "$MARKER"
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
lock=$(sha256sum "$STAGED/flake.lock" | awk '{print $1}')
test "$lock" = "$LOCK"
git -C "$STAGED" add -- flake.nix nix/aggregate-modules-cer.nix nix/nixpkgs-inode-handles.nix nix/virtiofsd-nix-store-handles.patch
{
  echo "RECORDED $(date -u +%Y-%m-%dT%H:%M:%SZ)"
  echo "FAILED_PRECONDITION host test -d /tmp/moq-nix-store/home/.nix-profile; symlink target /nix/var/nix/profiles/per-user/root/profile is not a host path"
  echo "HEAD $(git -C "$STAGED" rev-parse HEAD)"
  echo "COMMIT_TREE $(git -C "$STAGED" rev-parse 'HEAD^{tree}')"
  echo "INDEX_TREE $(git -C "$STAGED" write-tree)"
  echo "LOCK $lock"
  sha256sum "$HERE/0003-narrow-modules-cer-overlay.patch" "$HERE/0005-nix-store-inode-handles.patch" \
    "$HERE/nix/virtiofsd-nix-store-handles.patch" "$HERE/nix/nixpkgs-inode-handles.nix" \
    "$SECCOMP" "$HERE/ci-full-preflight.sh"
} | tee "$STORE/ci-allshare-full-identity.txt"

docker run -d --name "$NAME" \
  --cpus=2 --memory=8g --memory-swap=8g --blkio-weight=100 \
  --dns 1.1.1.1 \
  --device /dev/kvm \
  --security-opt "seccomp=${SECCOMP}" \
  -v "$STORE:/nix" \
  -v "$STAGED:/moq:ro" \
  -v "$HERE/ci-full-preflight.sh:/opt/ci-full-preflight.sh:ro" \
  -v "$HERE/ci-allshare-full-inner.sh:/opt/ci-allshare-full-inner.sh:ro" \
  "$IMAGE" \
  bash /opt/ci-allshare-full-inner.sh >/dev/null
STARTED=1
echo "$NAME" > /tmp/moq-allshare-full.container

nohup bash -c "
set -eu
name=$NAME
( sleep 7200; docker kill \"\$name\" >/dev/null 2>&1 || true ) &
killer=\$!
status=\$(docker wait \"\$name\" || true)
kill \"\$killer\" 2>/dev/null || true
wait \"\$killer\" 2>/dev/null || true
docker rm -f \"\$name\" >/dev/null 2>&1 || true
{
  echo \"FULL_CONTAINER_STATUS \$status\"
  date -u +%Y-%m-%dT%H:%M:%SZ
} > \"$STATUS\"
rm -f \"$MARKER\"
printf 'released %s allshare-full status %s\n' \"\$(date -u +%Y-%m-%dT%H:%M:%SZ)\" \"\$status\" > \"$RELEASED\"
" >/tmp/moq-allshare-full-wait.log 2>&1 &
echo $! > /tmp/moq-allshare-full-wait.pid
echo "WAITPID $(cat /tmp/moq-allshare-full-wait.pid)"
docker ps --filter "name=^/${NAME}$" --format '{{.ID}} {{.Names}} {{.Status}}'
