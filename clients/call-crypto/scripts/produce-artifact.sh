#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-or-later
# Reproducible call-page artifact producer (C3 server review R2/R4).
#
#   scripts/produce-artifact.sh <out-dir>
#
# Builds ONLY from git objects into a private temporary tree — never from a working copy:
#   * Mjolnir sources: `git archive $MJOLNIR_REV clients/call-crypto` (default HEAD; uncommitted
#     edits are not inputs);
#   * moq: `git archive $PIN` from MOQ_GIT, bun.lock must hash to $LOCK_SHA;
#   * dependencies: a FRESH `bun install --frozen-lockfile --ignore-scripts` with an isolated
#     HOME (no user npmrc or token), cache and TMPDIR; the installed tree (build tools included)
#     is receipted before and after the build and must be unchanged, and every package must be
#     in the lock;
#   * tools: bun 1.4.4 from BUN_ZIP, whose sha256 must equal the pinned value for this platform
#     (from the release's signed SHASUMS256.txt); node must be $NODE_VERSION.
#
# Inputs: MOQ_GIT (a moq repository containing $PIN), BUN_ZIP (bun-<platform>.zip),
#         PRODUCER_CACHE (persistent bun cache dir; bounded refetch), MJOLNIR_REV (default HEAD).
# Output: <out-dir>/call-page-<build_id>.tar (deterministic), provenance.json,
#         node_modules.manifest.gz, SHA256SUMS. Nothing is written into the repository.
set -euo pipefail
PIN=4a6f522483168ace392718d68b58a402533c897d
LOCK_SHA=57106f14f04da60cf3627bb753d30139db54db11774751dad2a3caf44854c131
BUN_VERSION=1.4.4
NODE_VERSION=v26.3.0
HERE=$(cd "$(dirname "$0")/.." && pwd)
REPO=$(cd "$HERE/../.." && pwd)
OUT=${1:?out dir required}
MOQ_GIT=${MOQ_GIT:?MOQ_GIT must be a moq repository containing $PIN}
BUN_ZIP=${BUN_ZIP:?BUN_ZIP must be bun-<platform>.zip for bun $BUN_VERSION}
PRODUCER_CACHE=${PRODUCER_CACHE:?PRODUCER_CACHE must be a cache directory}
MJOLNIR_REV=$(git -C "$REPO" rev-parse --verify "${MJOLNIR_REV:-HEAD}^{commit}")
say() { echo "produce-artifact: $*"; }
die() { echo "produce-artifact: $*" >&2; exit 1; }
sha() { (sha256sum "$1" 2>/dev/null || shasum -a 256 "$1") | cut -d' ' -f1; }

case "$(uname -s)-$(uname -m)" in
  Darwin-arm64) PLAT=darwin-aarch64; BUN_ZIP_SHA=c240d7f0ccb90c263a849fcdb09b7ee62630d921348ed6aafda86b9d577bc510
    TREE_SHA=2b5a0cf305ca6152eebde70b88a70a37204ac21060bdc4c55f6bb317065fd8d7 ;;
  Darwin-x86_64) PLAT=darwin-x64; BUN_ZIP_SHA=50a3491f73abc2fe81673171a85762d3bc2cc1680ccecadd983de99adf77977e ;;
  Linux-x86_64) PLAT=linux-x64; BUN_ZIP_SHA=bf8ccbfb2b0b80159e0f9a6d15c55317add8077534dbc6130a3edb52fccb395c ;;
  Linux-aarch64) PLAT=linux-aarch64; BUN_ZIP_SHA=baa6bb36f51d6e58561e02bbea825038a9df454f673d6d776e8bbf86f8c7850e ;;
  *) die "no pinned bun $BUN_VERSION for $(uname -s)-$(uname -m)" ;;
esac
[ "$(sha "$BUN_ZIP")" = "$BUN_ZIP_SHA" ] || die "BUN_ZIP sha256 is not the pinned bun-$PLAT.zip $BUN_VERSION"
[ "$(node --version)" = "$NODE_VERSION" ] || die "node $(node --version) != pinned $NODE_VERSION"
NODE_SHA=$(sha "$(command -v node)")
git -C "$MOQ_GIT" cat-file -e "$PIN^{commit}" 2>/dev/null || die "MOQ_GIT lacks $PIN"
[ -e "$OUT" ] && die "out dir exists; refusing to overwrite"
mkdir -p "$PRODUCER_CACHE"

WORK=$(mktemp -d "${TMPDIR:-/tmp}/call-artifact.XXXXXX")
chmod 700 "$WORK"
trap 'rm -rf "$WORK"' EXIT
mkdir -p "$WORK"/{src,moq,tools,home,tmp,build,receipts}

say "sources: mjolnir $MJOLNIR_REV, moq $PIN"
git -C "$REPO" archive --format=tar "$MJOLNIR_REV" -- clients/call-crypto | tar -x -C "$WORK/src"
git -C "$MOQ_GIT" archive --format=tar "$PIN" -- package.json bun.lock patches js bench doc demo test LICENSE-MIT LICENSE-APACHE | tar -x -C "$WORK/moq"
[ "$(sha "$WORK/moq/bun.lock")" = "$LOCK_SHA" ] || die "moq bun.lock != $LOCK_SHA"
SOURCES_SHA=$(python3 "$WORK/src/clients/call-crypto/scripts/check-page.py" --sources "$WORK/src")
TREE=$(git -C "$REPO" rev-parse "$MJOLNIR_REV^{tree}")

(cd "$WORK/tools" && unzip -q "$BUN_ZIP")
BUN_BIN="$WORK/tools/bun-$PLAT/bun"
[ "$("$BUN_BIN" --version)" = "$BUN_VERSION" ] || die "bun reports $("$BUN_BIN" --version)"
BUN_SHA=$(sha "$BUN_BIN")

say "frozen install (isolated HOME/cache/TMPDIR, --ignore-scripts)"
(cd "$WORK/moq" && env -i PATH="$WORK/tools/bun-$PLAT:$(dirname "$(command -v node)"):/usr/bin:/bin" \
  HOME="$WORK/home" BUN_INSTALL_CACHE_DIR="$PRODUCER_CACHE" TMPDIR="$WORK/tmp" \
  bun install --frozen-lockfile --ignore-scripts --filter "./js/*") > "$WORK/receipts/install.log" 2>&1 \
  || { cat "$WORK/receipts/install.log" >&2; die "frozen install failed"; }
[ "$(sha "$WORK/moq/bun.lock")" = "$LOCK_SHA" ] || die "install modified bun.lock"

RECEIPT=$(node "$HERE/scripts/tree-receipt.mjs" "$WORK/moq/node_modules" "$WORK/moq/bun.lock" "$WORK/receipts/before.manifest") \
  || die "installed tree not covered by the lock: $RECEIPT"

# The installed tree must be the pinned one for this platform (platform-specific bindings differ).
# A platform with no pin yet can only be RECORDED (PRODUCER_RECORD_TREE=1), and says so.
GOT_TREE=$(node -e 'process.stdout.write(JSON.parse(process.argv[1]).manifest_sha256)' "$RECEIPT")
TREE_MODE=pinned
if [ -n "${TREE_SHA:-}" ]; then
  [ "$GOT_TREE" = "$TREE_SHA" ] || die "installed tree $GOT_TREE != pinned $TREE_SHA (cache or registry content changed)"
elif [ "${PRODUCER_RECORD_TREE:-0}" = 1 ]; then
  TREE_MODE=recorded-unpinned
  say "WARNING: no pinned tree for $PLAT; recording $GOT_TREE"
else
  die "no pinned node_modules tree for $PLAT; run once with PRODUCER_RECORD_TREE=1 and pin $GOT_TREE"
fi

say "build"
MOQ_ROOT="$WORK/moq" MOQ_GIT="$MOQ_GIT" bash "$WORK/src/clients/call-crypto/scripts/build-page.sh" "$WORK/build/call" \
  > "$WORK/receipts/build.log" 2>&1 < /dev/null \
  || { cat "$WORK/receipts/build.log" >&2; die "build failed"; }
# The build consumed exactly the receipted tree.
AFTER=$(node "$HERE/scripts/tree-receipt.mjs" "$WORK/moq/node_modules" "$WORK/moq/bun.lock" "$WORK/receipts/after.manifest")
cmp -s "$WORK/receipts/before.manifest" "$WORK/receipts/after.manifest" || die "node_modules changed during the build"

BUILD_ID=$(node -e 'process.stdout.write(JSON.parse(require("fs").readFileSync(process.argv[1],"utf8")).build_id)' "$WORK/build/call/manifest.json")
mkdir -p "$OUT"
ARCHIVE="call-page-$BUILD_ID.tar"
python3 "$HERE/scripts/artifact.py" pack "$WORK/build/call" "$OUT/$ARCHIVE"
gzip -9nc "$WORK/receipts/before.manifest" > "$OUT/node_modules.manifest.gz"
node - "$OUT/provenance.json" <<NODE
const fs = require("fs");
const receipt = $RECEIPT;
const manifest = fs.readFileSync("$WORK/build/call/manifest.json");
const h = (b) => require("crypto").createHash("sha256").update(b).digest("hex");
const archive = fs.readFileSync("$OUT/$ARCHIVE");
fs.writeFileSync(process.argv[2], JSON.stringify({
  schema: "mjolnir-call-artifact/1",
  mjolnir: { rev: "$MJOLNIR_REV", tree: "$TREE", sources_sha256: "$SOURCES_SHA" },
  moq: { pin: "$PIN", bun_lock_sha256: "$LOCK_SHA" },
  tools: { bun: { version: "$BUN_VERSION", platform: "$PLAT", zip_sha256: "$BUN_ZIP_SHA", binary_sha256: "$BUN_SHA" }, node: { version: "$NODE_VERSION", binary_sha256: "$NODE_SHA" } },
  install: { tree: "$TREE_MODE", node_modules_manifest_sha256: receipt.manifest_sha256, files: receipt.files, links: receipt.links, packages: receipt.packages },
  page: { build_id: "$BUILD_ID", manifest_sha256: h(manifest) },
  archive: { name: "$ARCHIVE", sha256: h(archive), size: archive.length },
}, null, 1) + "\n");
NODE
(cd "$OUT" && for f in "$ARCHIVE" provenance.json node_modules.manifest.gz; do echo "$(sha "$f")  $f"; done > SHA256SUMS)
say "OK build $BUILD_ID -> $OUT ($(wc -c < "$OUT/$ARCHIVE" | tr -d ' ') bytes)"
