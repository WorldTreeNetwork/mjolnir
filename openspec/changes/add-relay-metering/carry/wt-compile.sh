#!/usr/bin/env bash
# Compile the retained WebTransport datagram fixture. Does not run it.
# Usage: wt-compile.sh RELAY_SRC VENDOR_SRC MOQ_TREE
# MOQ_TREE is the repaired closure. EXPECT_MOQ_TREE must match its write-tree.
# Uses the preserved scratch lock and --locked. Does not edit production.
set -euo pipefail

RELAY=${1:?production mjolnir_relay source}
VENDOR=${2:?vendored moq-webrtc}
MOQ=${3:?patched moq tree}
ROOT=$(cd "$(dirname "$0")" && pwd)
SHIFT=${WT_SHIFT:-/tmp/moq-r4-wt-consumer}
EXPECT_PATCH_SHA=3ce7069d03da2ad0303fdecf9d4ab028ab0141adbae9eac8c8735f5949474c03
EXPECT_FIXTURE_SHA=726670e0406c87f71944973cfbc4c12d5b5d7bb162f227e9549d4441cf57c4d2
EXPECT_MOQ_TREE=${EXPECT_MOQ_TREE:?declared moq write-tree}
EXPECT_RELAY_TREE=51a6594330b1fbf7076765d48fa18217f3d53d8b
EXPECT_VENDOR_TREE=3ec96c5de36872960ab1a8e8263a0d2cb631e83a
EXPECT_LOCK_SHA=449efdac5ac45397673ec036ab21a30cd88d659f93306bcc3af21ecc580803bd
FIXTURE=${WT_FIXTURE:?path to spikes/datagram-compose.rs}

if [ -e "$SHIFT" ]; then
  echo "refuse existing scratch: $SHIFT" >&2
  exit 1
fi
for pair in \
  "$ROOT/test-consumer.patch:$EXPECT_PATCH_SHA" \
  "$FIXTURE:$EXPECT_FIXTURE_SHA" \
  "$ROOT/consumer.lock:$EXPECT_LOCK_SHA"
do
  file=${pair%%:*}
  want=${pair##*:}
  got=$(sha256sum "$file" | awk '{print $1}')
  if [ "$got" != "$want" ]; then
    echo "$file hash $got" >&2
    exit 1
  fi
done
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
cp -f "$FIXTURE" "$SHIFT/native/mjolnir_relay/tests/datagram_compose.rs"
cat >> "$SHIFT/native/mjolnir_relay/Cargo.toml" << EOF

[[test]]
name = "datagram_compose"
required-features = ["spike-fixture"]
EOF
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
echo "WT_BEGIN $(date -u +%Y-%m-%dT%H:%M:%SZ)"
set +e
CARGO_BUILD_JOBS=1 CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-/tmp/moq-hook-target}" \
  cargo test --offline --locked --no-run --test datagram_compose --features spike-fixture
status=$?
set -e
echo "WT_STATUS=$status"
echo "WT_END $(date -u +%Y-%m-%dT%H:%M:%SZ)"
echo "MOQ_TREE=$moq_tree"
echo "LOCK_SHA=$EXPECT_LOCK_SHA"
exit "$status"
