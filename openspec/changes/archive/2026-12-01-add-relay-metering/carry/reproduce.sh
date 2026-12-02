#!/usr/bin/env bash
# Clean recipe for the metering runtime patch.
# Does not edit production Cargo, the vendor tree, or the moq pin.
# Usage: reproduce.sh DEST [--with-tests] [--with-repair]
# --with-repair applies repair-test-overlay.patch after the historical
# postimage. It does not replace that postimage.
#
# A missing DEST is created, the public base is fetched by full hash, and
# HEAD is detached at that commit. An existing checkout that is dirty,
# untracked, or not that commit is refused before any checkout or patch.
set -euo pipefail

BASE=4a6f522483168ace392718d68b58a402533c897d
EXPECT_RUNTIME_SHA=0c1ed479325379993540caed18ac1d5ef4a1d93d55b8595fc0fbbf5b73700070
EXPECT_OVERLAY_SHA=cba5611f192402eb8a8c94ceb4b17e2244c8e9b3a85659b8f97cdf2f80df569d
EXPECT_RUNTIME_TREE=414417c3c6e3499ff972e57ca99579f5d074ba0a
EXPECT_POST_TREE=4f290268c7f6b3405433c903f3527d592759582b
EXPECT_REPAIR_SHA=8fbd662588522c2cc0681ed467f6dc3c04d4ab84853c5ae14951f63dfcdb26d9
EXPECT_REPAIR_TREE=c107fb07d1067171991b71d53f2314f30e8e168c
EXPECT_R4_SHA=685b1bc93eebf5c149b3764916dacf25af6b8bbd0a4998441c303925d27088bc
EXPECT_R4_TREE=d4bde7f9b6b8b0955b5f38afc92783900cbf8493
EXPECT_R4_TEST_SHA=944cf6e5ef8dfaf4142477067d8b11e9ea80590d1e6c44027181e80fef2e8674
EXPECT_R4_TEST_TREE=521dc9d8a04ad5d71f848c66769f23b06fdfc9a9
ROOT=$(cd "$(dirname "$0")" && pwd)
DEST=${1:?destination checkout}
WITH_TESTS=0
WITH_REPAIR=0
WITH_R4=0
WITH_R4_TEST=0
shift
for arg in "$@"; do
  case "$arg" in
    --with-tests) WITH_TESTS=1 ;;
    --with-repair) WITH_TESTS=1; WITH_REPAIR=1 ;;
    --with-r4) WITH_R4=1 ;;
    --with-r4-test) WITH_R4=1; WITH_R4_TEST=1 ;;
    *) echo "unknown argument: $arg" >&2; exit 1 ;;
  esac
done
if [ "$WITH_R4" = 1 ] && [ "$WITH_TESTS" = 1 ]; then
  echo "--with-r4 stays on the stripped runtime" >&2
  exit 1
fi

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

hash_of() {
  sha256sum "$1" | awk '{print $1}'
}

GOT_RUNTIME=$(hash_of "$ROOT/runtime.patch")
GOT_OVERLAY=$(hash_of "$ROOT/test-overlay.patch")
GOT_REPAIR=$(hash_of "$ROOT/repair-test-overlay.patch")
GOT_R4=$(hash_of "$ROOT/runtime-r4.patch")
if [ "$GOT_RUNTIME" != "$EXPECT_RUNTIME_SHA" ]; then
  echo "runtime.patch hash $GOT_RUNTIME" >&2
  exit 1
fi
if [ "$GOT_OVERLAY" != "$EXPECT_OVERLAY_SHA" ]; then
  echo "test-overlay.patch hash $GOT_OVERLAY" >&2
  exit 1
fi
if [ "$WITH_REPAIR" = 1 ] && [ "$GOT_REPAIR" != "$EXPECT_REPAIR_SHA" ]; then
  echo "repair-test-overlay.patch hash $GOT_REPAIR" >&2
  exit 1
fi
GOT_R4_TEST=$(hash_of "$ROOT/runtime-r4-test.patch")
if [ "$WITH_R4_TEST" = 1 ] && [ "$GOT_R4_TEST" != "$EXPECT_R4_TEST_SHA" ]; then
  echo "runtime-r4-test.patch hash $GOT_R4_TEST" >&2
  exit 1
fi
if [ "$WITH_R4" = 1 ] && [ "$GOT_R4" != "$EXPECT_R4_SHA" ]; then
  echo "runtime-r4.patch hash $GOT_R4" >&2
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
if [ "$WITH_TESTS" = 1 ]; then
  patch -d "$DEST" --batch --fuzz=0 -p1 < "$ROOT/test-overlay.patch"
fi
if [ "$WITH_REPAIR" = 1 ]; then
  patch -d "$DEST" --batch --fuzz=0 -p1 < "$ROOT/repair-test-overlay.patch"
fi
if [ "$WITH_R4" = 1 ]; then
  patch -d "$DEST" --batch --fuzz=0 -p1 < "$ROOT/runtime-r4.patch"
fi
if [ "$WITH_R4_TEST" = 1 ]; then
  patch -d "$DEST" --batch --fuzz=0 -p1 < "$ROOT/runtime-r4-test.patch"
fi

if find "$DEST" -name '*.orig' -print | grep -q .; then
  echo "patch left .orig files" >&2
  exit 1
fi

git -C "$DEST" add -A
TREE=$(git -C "$DEST" write-tree)
if [ "$WITH_R4_TEST" = 1 ]; then
  EXPECT=$EXPECT_R4_TEST_TREE
elif [ "$WITH_R4" = 1 ]; then
  EXPECT=$EXPECT_R4_TREE
elif [ "$WITH_REPAIR" = 1 ]; then
  EXPECT=$EXPECT_REPAIR_TREE
elif [ "$WITH_TESTS" = 1 ]; then
  EXPECT=$EXPECT_POST_TREE
else
  EXPECT=$EXPECT_RUNTIME_TREE
fi
if [ "$TREE" != "$EXPECT" ]; then
  echo "tree $TREE is not $EXPECT" >&2
  exit 1
fi

echo "APPLIED base=$BASE tree=$TREE runtime=$GOT_RUNTIME tests=$WITH_TESTS repair=$WITH_REPAIR r4=$WITH_R4 r4_test=$WITH_R4_TEST"
