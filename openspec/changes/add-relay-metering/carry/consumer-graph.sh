#!/usr/bin/env bash
# Scratch consumer of the patched moq tree. Not a production manifest.
# Usage: consumer-graph.sh MOQ_TREE RELAY_SRC VENDOR_SRC OUT_JSON
# Copies production relay + vendored moq-webrtc into a fresh directory, patches all
# nineteen moq-dev/moq packages onto MOQ_TREE, and records cargo metadata.
# Production Iroh admit does not call account_session or with_stats.
# The loopback uses iroh-loopback.sh, which applies test-consumer.patch.
# Does not publish. Does not read a pre-existing /tmp consumer.
set -euo pipefail

MOQ=${1:?patched moq tree}
RELAY=${2:?mjolnir_relay source}
VENDOR=${3:?vendored moq-webrtc}
OUT=${4:?json record}
SHIFT=${5:-/tmp/moq-r4-consumer}
EXPECT_MOQ_TREE=${EXPECT_MOQ_TREE:?declared moq write-tree}
EXPECT_RELAY_TREE=51a6594330b1fbf7076765d48fa18217f3d53d8b
EXPECT_VENDOR_TREE=3ec96c5de36872960ab1a8e8263a0d2cb631e83a
EXPECT_LOCK_SHA=449efdac5ac45397673ec036ab21a30cd88d659f93306bcc3af21ecc580803bd
ROOT=$(cd "$(dirname "$0")" && pwd)
LOCK_FILE="$ROOT/consumer.lock"

# shellcheck source=source-gate.sh
source "$ROOT/source-gate.sh"

if [ -e "$SHIFT" ]; then
  echo "refuse existing scratch: $SHIFT" >&2
  exit 1
fi

NAMES=(
  hang kio kio-macros moq-auth moq-congestion moq-crypto moq-json moq-loc
  moq-msf moq-mux moq-net moq-pattern moq-quic moq-relay moq-sock moq-stats
  moq-tokio moq-uring qmux
)

for name in "${NAMES[@]}"; do
  case "$name" in
    kio-macros) man="$MOQ/rs/kio/macros/Cargo.toml" ;;
    *) man="$MOQ/rs/$name/Cargo.toml" ;;
  esac
  if [ ! -f "$man" ]; then
    echo "missing package manifest: $man" >&2
    exit 1
  fi
done

materialize_declared "$MOQ" "$RELAY" "$VENDOR" "$SHIFT"   "$EXPECT_MOQ_TREE" "$EXPECT_RELAY_TREE" "$EXPECT_VENDOR_TREE"
MOQ=$MOQ_CONSUMED
moq_tree=$EXPECT_MOQ_TREE
relay_tree=$EXPECT_RELAY_TREE
vendor_tree=$EXPECT_VENDOR_TREE

{
  echo ''
  echo '[patch."https://github.com/moq-dev/moq"]'
  for name in "${NAMES[@]}"; do
    case "$name" in
      kio-macros) rel="rs/kio/macros" ;;
      *) rel="rs/$name" ;;
    esac
    printf '%s = { path = "%s/%s" }\n' "$name" "$MOQ" "$rel"
  done
} >> "$SHIFT/native/mjolnir_relay/Cargo.toml"

export PATH="/tmp/rust-1.98.1-root/bin:${PATH:-}"
unset RUSTUP_TOOLCHAIN || true
cd "$SHIFT/native/mjolnir_relay"
LOCKED=()
if [ -f "$LOCK_FILE" ]; then
  cp -f "$LOCK_FILE" Cargo.lock
  LOCKED=(--locked)
fi
META=$(mktemp)
CARGO_BUILD_JOBS=1 cargo metadata --format-version 1 \
  "${LOCKED[@]}" \
  --filter-platform x86_64-unknown-linux-gnu \
  --manifest-path Cargo.toml > "$META"
lock_sha=$(sha256sum Cargo.lock | awk '{print $1}')
if [ "$lock_sha" != "$EXPECT_LOCK_SHA" ]; then
  echo "scratch lock $lock_sha is not $EXPECT_LOCK_SHA" >&2
  exit 1
fi
cp -f Cargo.lock "$LOCK_FILE"
if [ ${#LOCKED[@]} -eq 0 ]; then
  CARGO_BUILD_JOBS=1 cargo metadata --format-version 1 --locked \
    --filter-platform x86_64-unknown-linux-gnu \
    --manifest-path Cargo.toml >/dev/null
fi

python3 "$ROOT/graph_paths.py" "$META" "$OUT" "$MOQ" "$SHIFT"   "$moq_tree" "$relay_tree" "$vendor_tree" "$lock_sha"
rm -f "$META"
echo "CONSUMER_SCRATCH=$SHIFT"
