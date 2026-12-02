#!/usr/bin/env bash
# Production carry: public moq base + runtime.patch, nothing else.
# The production-only branch of the accepted recipe
# carry/reproduce.sh in the add-relay-metering change record (its no-flag path):
# the same base, patch hash, webrtc and scratch-feature refusals, patch
# options, and expected tree. The historical test overlays (test-overlay,
# repair, r4) stay with the change record; production never reads them.
# Usage: reproduce-runtime.sh DEST
set -euo pipefail

BASE=4a6f522483168ace392718d68b58a402533c897d
EXPECT_RUNTIME_SHA=0c1ed479325379993540caed18ac1d5ef4a1d93d55b8595fc0fbbf5b73700070
EXPECT_RUNTIME_TREE=414417c3c6e3499ff972e57ca99579f5d074ba0a
ROOT=$(cd "$(dirname "$0")" && pwd)
DEST=${1:?destination checkout}

if [ ! -e "$DEST" ]; then
  mkdir -p "$DEST"
  git -C "$DEST" init -q
  git -C "$DEST" remote add origin "${MOQ_GIT:-https://github.com/moq-dev/moq}"
  git -C "$DEST" fetch --depth 1 origin "$BASE"
  git -C "$DEST" checkout -q --detach FETCH_HEAD
elif [ ! -d "$DEST/.git" ]; then
  echo "not a git checkout: $DEST" >&2
  exit 1
fi

if [ -n "$(git -C "$DEST" status --porcelain)" ]; then
  echo "dirty tree, refuse: $DEST" >&2
  exit 1
fi

HEAD=$(git -C "$DEST" rev-parse HEAD)
if [ "$HEAD" != "$BASE" ]; then
  echo "HEAD $HEAD is not $BASE" >&2
  exit 1
fi

GOT_RUNTIME=$(sha256sum "$ROOT/runtime.patch" | awk '{print $1}')
if [ "$GOT_RUNTIME" != "$EXPECT_RUNTIME_SHA" ]; then
  echo "runtime.patch hash $GOT_RUNTIME" >&2
  exit 1
fi
if grep -E '^(---|\+\+\+) .*[ /]rs/moq-webrtc/' "$ROOT/runtime.patch" >/dev/null; then
  echo "runtime.patch touches rs/moq-webrtc" >&2
  exit 1
fi
if grep -E '^\+.*(hook-spike|spike-fixture|resolving-hold) = ' "$ROOT/runtime.patch" >/dev/null; then
  echo "runtime.patch adds a scratch feature" >&2
  exit 1
fi

patch -d "$DEST" --batch --fuzz=0 -p1 < "$ROOT/runtime.patch"
if find "$DEST" -name '*.orig' -print | grep -q .; then
  echo "patch left .orig files" >&2
  exit 1
fi

git -C "$DEST" add -A
TREE=$(git -C "$DEST" write-tree)
if [ "$TREE" != "$EXPECT_RUNTIME_TREE" ]; then
  echo "tree $TREE is not $EXPECT_RUNTIME_TREE" >&2
  exit 1
fi
echo "APPLIED base=$BASE tree=$TREE runtime=$GOT_RUNTIME"
