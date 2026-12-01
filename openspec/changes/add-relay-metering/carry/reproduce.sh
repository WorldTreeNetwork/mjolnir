#!/usr/bin/env bash
# Fetchable clean-CI recipe for the metering runtime patch.
# Does not edit production Cargo, the vendor tree, or the moq pin.
# Usage: reproduce.sh DEST [--with-tests]
# DEST is a git checkout. A missing DEST is cloned from MOQ_GIT
# (default https://github.com/moq-dev/moq). A dirty tree or any HEAD
# other than the public base is a failure.
set -euo pipefail

BASE=4a6f522483168ace392718d68b58a402533c897d
ROOT=$(cd "$(dirname "$0")" && pwd)
DEST=${1:?destination checkout}
WITH_TESTS=0
if [ "${2:-}" = "--with-tests" ]; then
  WITH_TESTS=1
elif [ -n "${2:-}" ]; then
  echo "unknown argument: $2" >&2
  exit 1
fi

if [ ! -d "$DEST/.git" ]; then
  git clone "${MOQ_GIT:-https://github.com/moq-dev/moq}" "$DEST"
fi

if [ -n "$(git -C "$DEST" status --porcelain)" ]; then
  echo "dirty tree, refuse: $DEST" >&2
  exit 1
fi

if ! git -C "$DEST" cat-file -e "${BASE}^{commit}" 2>/dev/null; then
  git -C "$DEST" fetch --no-tags origin "$BASE"
fi

HEAD=$(git -C "$DEST" rev-parse HEAD)
if [ "$HEAD" != "$BASE" ]; then
  echo "HEAD $HEAD is not $BASE" >&2
  exit 1
fi

if grep -E '^(---|\+\+\+) .*[ /]rs/moq-webrtc/' "$ROOT/runtime.patch" >/dev/null; then
  echo "runtime.patch touches rs/moq-webrtc" >&2
  exit 1
fi
if grep -E '^\+.*hook-spike = |^\+.*spike-fixture = |^\+.*resolving-hold = ' "$ROOT/runtime.patch" >/dev/null; then
  echo "runtime.patch adds a scratch feature" >&2
  exit 1
fi

patch -d "$DEST" --batch --fuzz=0 -p1 < "$ROOT/runtime.patch"
if [ "$WITH_TESTS" = 1 ]; then
  patch -d "$DEST" --batch --fuzz=0 -p1 < "$ROOT/test-overlay.patch"
fi

echo "APPLIED base=$BASE runtime=$(sha256sum "$ROOT/runtime.patch" | awk '{print $1}') tests=$WITH_TESTS"
