#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-or-later
# Run the page's pinned @moq/watch tests (page/*.pinned.test.ts that import @moq/watch) against
# the frozen moq workspace, the same verified MOQ_ROOT build-page.sh and typecheck-page.sh use.
# call-crypto's own test deps do not include @moq/watch, so a private harness directory links
# MOQ_ROOT/node_modules (one copy of every @moq package) and runs the workspace's bun.
#
#   MOQ_ROOT=<frozen workspace at the pin> MOQ_GIT=<moq repo> BUN=<bun 1.4.4> scripts/test-watch-pinned.sh
set -euo pipefail
PIN=4a6f522483168ace392718d68b58a402533c897d
LOCK_SHA=57106f14f04da60cf3627bb753d30139db54db11774751dad2a3caf44854c131
HERE=$(cd "$(dirname "$0")/.." && pwd)
MOQ_ROOT=${MOQ_ROOT:?MOQ_ROOT required}
MOQ_GIT=${MOQ_GIT:-$MOQ_ROOT}
BUN=${BUN:?BUN (bun 1.4.4) required}
got=$(sha256sum "$MOQ_ROOT/bun.lock" 2>/dev/null || shasum -a 256 "$MOQ_ROOT/bun.lock")
[ "${got%% *}" = "$LOCK_SHA" ] || { echo "test-watch-pinned: bun.lock != $LOCK_SHA" >&2; exit 1; }
git -C "$MOQ_GIT" cat-file -e "$PIN^{commit}" || { echo "test-watch-pinned: MOQ_GIT lacks $PIN" >&2; exit 1; }
[ "$("$BUN" --version)" = "1.4.4" ] || { echo "test-watch-pinned: need bun 1.4.4" >&2; exit 1; }

H=$(mktemp -d "${TMPDIR:-/tmp}/watch-pinned.XXXXXX")
trap 'rm -rf "$H"' EXIT
ln -s "$MOQ_ROOT/node_modules" "$H/node_modules"
cp "$HERE/page/video-player.ts" "$HERE/page/video-player.pinned.test.ts" "$H/"
cd "$H"
MOQ_ROOT="$MOQ_ROOT" "$BUN" test ./video-player.pinned.test.ts
