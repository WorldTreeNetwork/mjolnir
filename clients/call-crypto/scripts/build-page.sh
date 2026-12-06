#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-or-later
# Build the protected call page into a closed, versioned directory (amendment §4).
#
#   scripts/build-page.sh [OUT]      OUT defaults to <repo>/priv/call
#
# Inputs (nothing is downloaded here):
#   MOQ_ROOT  a moq workspace at pin $PIN with a frozen `bun install --frozen-lockfile --ignore-scripts`
#             (default ~/c2-proof/moq). Its js/ sources must equal `git archive $PIN js` from MOQ_GIT,
#             and its bun.lock must hash to $LOCK_SHA, or the build refuses.
#   MOQ_GIT   a moq git repository containing $PIN (default: MOQ_ROOT if it is a repository).
# Output: OUT/{index.html,security-headers.json,manifest.json,assets/<build-id>/*}, verified by
# scripts/check-page.py (the same check the release hook runs).
set -euo pipefail
PIN=4a6f522483168ace392718d68b58a402533c897d
LOCK_SHA=57106f14f04da60cf3627bb753d30139db54db11774751dad2a3caf44854c131
HERE=$(cd "$(dirname "$0")/.." && pwd)
REPO=$(cd "$HERE/../.." && pwd)
OUT=${1:-$REPO/priv/call}
MOQ_ROOT=${MOQ_ROOT:-$HOME/c2-proof/moq}
MOQ_GIT=${MOQ_GIT:-$MOQ_ROOT}

[ -x "$MOQ_ROOT/node_modules/.bin/vite" ] || { echo "build-page: $MOQ_ROOT has no installed vite" >&2; exit 1; }
got=$(sha256sum "$MOQ_ROOT/bun.lock" 2>/dev/null || shasum -a 256 "$MOQ_ROOT/bun.lock")
[ "${got%% *}" = "$LOCK_SHA" ] || { echo "build-page: bun.lock ${got%% *} != $LOCK_SHA" >&2; exit 1; }
git -C "$MOQ_GIT" cat-file -e "$PIN^{commit}" 2>/dev/null || { echo "build-page: $MOQ_GIT lacks $PIN" >&2; exit 1; }

WORK=$(mktemp -d "${TMPDIR:-/tmp}/call-page.XXXXXX")
cleanup() { rm -rf "$WORK"; [ -L "$HERE/page/node_modules" ] && rm -f "$HERE/page/node_modules"; return 0; }
trap cleanup EXIT

# The JS sources Vite will read must be byte-identical to the pin (no edits, no HOME alias).
mkdir -p "$WORK/pin"
git -C "$MOQ_GIT" archive --format=tar "$PIN" -- js LICENSE-MIT LICENSE-APACHE | tar -x -C "$WORK/pin"
node - "$WORK/pin/js" "$MOQ_ROOT/js" <<'NODE'
const { createHash } = require("node:crypto");
const fs = require("node:fs"), path = require("node:path");
const skip = new Set(["node_modules", "dist", ".vite", ".vite-temp", ".turbo"]);
function list(root) {
  const out = new Map();
  (function walk(d) {
    for (const n of fs.readdirSync(d)) {
      if (skip.has(n)) continue;
      const p = path.join(d, n), st = fs.lstatSync(p);
      if (st.isSymbolicLink()) throw new Error(`symlink in sources: ${p}`);
      if (st.isDirectory()) walk(p);
      else out.set(path.relative(root, p), createHash("sha256").update(fs.readFileSync(p)).digest("hex"));
    }
  })(root);
  return out;
}
const [a, b] = [list(process.argv[2]), list(process.argv[3])];
const diff = [...new Set([...a.keys(), ...b.keys()])].filter((k) => a.get(k) !== b.get(k));
if (diff.length) { console.error(`build-page: MOQ_ROOT js differs from pin at ${diff.length} paths, e.g. ${diff.slice(0, 5).join(", ")}`); process.exit(1); }
console.log(`build-page: MOQ_ROOT js equals pin (${a.size} files)`);
NODE

SOURCES_SHA=$(python3 "$HERE/scripts/check-page.py" --sources "$REPO")
[ -e "$HERE/page/node_modules" ] && [ ! -L "$HERE/page/node_modules" ] && { echo "build-page: page/node_modules is not ours" >&2; exit 1; }
ln -sfn "$MOQ_ROOT/node_modules" "$HERE/page/node_modules"
( cd "$HERE/page" && MOQ_PIN_JS="$MOQ_ROOT/js" CALL_PAGE_OUT="$WORK/raw" "$MOQ_ROOT/node_modules/.bin/vite" build --config vite.config.ts )
node "$HERE/page/finalize.mjs" "$WORK/raw" "$OUT" --pin "$PIN" --lock-sha "$LOCK_SHA" --sources-sha "$SOURCES_SHA" --pin-root "$MOQ_ROOT"
python3 "$HERE/scripts/check-page.py" "$OUT" --repo "$REPO" --require
