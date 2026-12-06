#!/bin/bash
# One bounded cause probe. Does not run just ci. Preserves the r6 test binary.
set -euo pipefail
NAME=moq-r6-cause
STORE=/tmp/moq-nix-store
MARKER=/tmp/mj132-slot-held
RELEASED=/tmp/mj132-slot-released-r6cause
IMAGE=ubuntu:24.04@sha256:562111b88caa79c71391c0c4d3c2114a7d5c35915c20561fd893cb1e07929e6b
SECCOMP=/tmp/moq-seccomp-docker29.9.2-iouring-unshare-newuser.json
SECCOMP_SHA=4b871d98dae1297d008141b2fd07e777e29122bd9e3fc022be587dbf5e89df93
if [[ -e $MARKER || -e /tmp/mjC2-slot-taken ]]; then echo slot held >&2; exit 2; fi
test "$(sha256sum "$SECCOMP" | awk '{print $1}')" = "$SECCOMP_SHA"
BIN=$STORE/allshare-full-r2-src/target/debug/deps/moq-c8136d4a11a90367
mkdir -p "$STORE/r6-preserved"
cp -a "$BIN" "$STORE/r6-preserved/moq-c8136d4a11a90367"
sha256sum "$STORE/r6-preserved/moq-c8136d4a11a90367" | tee "$STORE/r6-preserved/SHA256"
echo "held $(date -u +%Y-%m-%dT%H:%M:%SZ) r6-cause" > "$MARKER"
STARTED=0
trap 'ec=$?; if [[ $STARTED != 1 ]]; then rm -f "$MARKER"; echo "released setup-fail $ec $(date -u +%Y-%m-%dT%H:%M:%SZ)" > "$RELEASED"; fi' EXIT
cid=$(docker run -d --name "$NAME" \
  --cpus=2 --memory=8g --memory-swap=8g --blkio-weight=100 \
  --dns 1.1.1.1 --device /dev/kvm \
  --security-opt "seccomp=${SECCOMP}" \
  -v "$STORE:/nix" \
  -v /tmp/moq-r6-cause-inner.sh:/opt/cause.sh:ro \
  "$IMAGE" bash /opt/cause.sh)
STARTED=1
echo "CID $cid"
deadline=$(( $(date +%s) + 2400 ))
while true; do
  running=$(timeout 20 docker inspect -f '{{.State.Running}}' "$cid" 2>/dev/null || true)
  [[ $running == true ]] || break
  if (( $(date +%s) > deadline )); then timeout 20 docker kill "$cid" >/dev/null || true; break; fi
  timeout 25 sleep 15
done
code=$(timeout 30 docker wait "$cid" 2>/dev/null || true)
timeout 20 docker rm -f "$cid" >/dev/null || true
rm -f "$MARKER"
echo "released $(date -u +%Y-%m-%dT%H:%M:%SZ) cause status ${code:-unknown}" > "$RELEASED"
echo "CAUSE_STATUS ${code:-unknown}"
sha256sum "$BIN" "$STORE/r6-preserved/moq-c8136d4a11a90367"
