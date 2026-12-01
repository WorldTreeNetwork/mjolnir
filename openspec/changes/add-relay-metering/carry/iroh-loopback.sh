#!/usr/bin/env bash
# One Iroh loopback on the repaired moq tree plus the accepted test adapter.
# Does not edit production Cargo, the pin, or the vendor tree.
# Usage: iroh-loopback.sh RELAY_SRC VENDOR_SRC MOQ_TREE
#
# RELAY_SRC is an unmodified production mjolnir_relay checkout.
# test-consumer.patch then adds the lite06/account_session/with_stats adapter,
# the SessionGate hold, the crate-root Guard and owner_of_root exports, and
# the scratch spike-fixture test. consumer-graph.sh does not apply that patch.
set -euo pipefail

RELAY=${1:?production mjolnir_relay source}
VENDOR=${2:?vendored moq-webrtc}
MOQ=${3:?patched moq tree}
ROOT=$(cd "$(dirname "$0")" && pwd)
SHIFT=${IROH_LOOP_SHIFT:-/tmp/moq-r4-loop-consumer}
EXPECT_PATCH_SHA=3ce7069d03da2ad0303fdecf9d4ab028ab0141adbae9eac8c8735f5949474c03
EXPECT_MOQ_TREE=${EXPECT_MOQ_TREE:?declared moq write-tree}
EXPECT_RELAY_TREE=51a6594330b1fbf7076765d48fa18217f3d53d8b
EXPECT_VENDOR_TREE=3ec96c5de36872960ab1a8e8263a0d2cb631e83a
EXPECT_LOCK_SHA=449efdac5ac45397673ec036ab21a30cd88d659f93306bcc3af21ecc580803bd

if [ -e "$SHIFT" ]; then
  echo "refuse existing scratch: $SHIFT" >&2
  exit 1
fi

got=$(sha256sum "$ROOT/test-consumer.patch" | awk '{print $1}')
if [ "$got" != "$EXPECT_PATCH_SHA" ]; then
  echo "test-consumer.patch hash $got" >&2
  exit 1
fi
if [ ! -f "$ROOT/consumer.lock" ]; then
  echo "missing $ROOT/consumer.lock" >&2
  exit 1
fi
lock_sha=$(sha256sum "$ROOT/consumer.lock" | awk '{print $1}')
if [ "$lock_sha" != "$EXPECT_LOCK_SHA" ]; then
  echo "consumer.lock $lock_sha" >&2
  exit 1
fi
moq_tree=$(git -C "$MOQ" write-tree)
relay_tree=$(git -C "$(git -C "$RELAY" rev-parse --show-toplevel)" rev-parse "HEAD:$(git -C "$RELAY" rev-parse --show-prefix | sed 's|/$||')")
vendor_tree=$(git -C "$(git -C "$VENDOR" rev-parse --show-toplevel)" rev-parse "HEAD:$(git -C "$VENDOR" rev-parse --show-prefix | sed 's|/$||')")
if [ "$moq_tree" != "$EXPECT_MOQ_TREE" ] || [ "$relay_tree" != "$EXPECT_RELAY_TREE" ] || [ "$vendor_tree" != "$EXPECT_VENDOR_TREE" ]; then
  echo "input trees moq=$moq_tree relay=$relay_tree vendor=$vendor_tree" >&2
  exit 1
fi

mkdir -p "$SHIFT/native/vendor"
cp -a "$RELAY" "$SHIFT/native/mjolnir_relay"
cp -a "$VENDOR" "$SHIFT/native/vendor/moq-webrtc"
rm -rf "$SHIFT/native/mjolnir_relay/target" "$SHIFT/native/vendor/moq-webrtc/target"
find "$SHIFT" -name .git -prune -exec rm -rf {} +

patch -d "$SHIFT/native/mjolnir_relay" --batch --fuzz=0 -p1 < "$ROOT/test-consumer.patch"

{
  echo ''
  echo '[patch."https://github.com/moq-dev/moq"]'
  for name in hang kio moq-auth moq-congestion moq-crypto moq-json moq-loc \
    moq-msf moq-mux moq-net moq-pattern moq-quic moq-relay moq-sock moq-stats \
    moq-tokio moq-uring qmux; do
    printf '%s = { path = "%s/rs/%s" }\n' "$name" "$MOQ" "$name"
  done
  printf 'kio-macros = { path = "%s/rs/kio/macros" }\n' "$MOQ"
} >> "$SHIFT/native/mjolnir_relay/Cargo.toml"
cp -f "$ROOT/consumer.lock" "$SHIFT/native/mjolnir_relay/Cargo.lock"

export PATH="/tmp/rust-1.98.1-root/bin:${PATH:-}"
unset RUSTUP_TOOLCHAIN || true
cd "$SHIFT/native/mjolnir_relay"
echo "LOOP_BEGIN $(date -u +%Y-%m-%dT%H:%M:%SZ)"
set +e
CARGO_BUILD_JOBS=1 CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-/tmp/moq-hook-target}" \
  cargo test --offline --locked --test datagram_compose_iroh --features spike-fixture -- \
  --test-threads=1 --nocapture
status=$?
set -e
echo "LOOP_STATUS=$status"
echo "LOOP_END $(date -u +%Y-%m-%dT%H:%M:%SZ)"
echo "CONSUMER_SCRATCH=$SHIFT"
exit "$status"
