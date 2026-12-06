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
#   * tools (review 47dd4bcc F3): pins come from the SNAPSHOT's scripts/producer-pins.json. bun
#     from BUN_ZIP, whose sha256 (and the extracted binary's) must equal the pin for this platform;
#     node from NODE_BIN (default: `node` on PATH) is COPIED into the private tree, the copy's
#     sha256 must equal the platform's node_binary_sha256 pin, and only that copy ever runs;
#   * environment: install, build and every helper run under `env -i` with a bounded PATH (the
#     verified node and bun, /usr/bin, /bin), private HOME/TMPDIR, LC_ALL=C and nothing else — no
#     NODE_OPTIONS, NODE_PATH or npm_config_* reaches them;
#   * helpers: tree-receipt.mjs, artifact.py and check-page.py run from the archived snapshot of
#     MJOLNIR_REV, never from the working copy this script was started from.
#
# Inputs: MOQ_GIT (a moq repository containing $PIN), BUN_ZIP (bun-<platform>.zip),
#         PRODUCER_CACHE (persistent bun cache dir; bounded refetch), MJOLNIR_REV (default HEAD),
#         NODE_BIN (optional node executable to verify; default `node` on PATH).
# Output: <out-dir>/call-page-<build_id>.tar (deterministic), provenance.json,
#         node_modules.manifest.gz, SHA256SUMS, and on stdout the provenance.json sha256 the
#         release caller passes as MJOLNIR_CALL_ARTIFACT_SHA256. Nothing is written into the
#         repository.
set -euo pipefail
HERE=$(cd "$(dirname "$0")/.." && pwd)
REPO=$(cd "$HERE/../.." && pwd)
OUT=${1:?out dir required}
MOQ_GIT=${MOQ_GIT:?MOQ_GIT must be a moq repository containing the pinned moq commit}
BUN_ZIP=${BUN_ZIP:?BUN_ZIP must be bun-<platform>.zip for the pinned bun}
PRODUCER_CACHE=${PRODUCER_CACHE:?PRODUCER_CACHE must be a cache directory}
MJOLNIR_REV=$(git -C "$REPO" rev-parse --verify "${MJOLNIR_REV:-HEAD}^{commit}")
NODE_SRC=${NODE_BIN:-$(command -v node || true)}
say() { echo "produce-artifact: $*"; }
die() { echo "produce-artifact: $*" >&2; exit 1; }
sha() { (sha256sum "$1" 2>/dev/null || shasum -a 256 "$1") | cut -d' ' -f1; }
[ -e "$OUT" ] && die "out dir exists; refusing to overwrite"
[ -n "$NODE_SRC" ] && [ -f "$NODE_SRC" ] || die "no node executable (set NODE_BIN)"

case "$(uname -s)-$(uname -m)" in
  Darwin-arm64) PLAT=darwin-aarch64 ;;
  Darwin-x86_64) PLAT=darwin-x64 ;;
  Linux-x86_64) PLAT=linux-x64 ;;
  Linux-aarch64) PLAT=linux-aarch64 ;;
  *) die "unsupported platform $(uname -s)-$(uname -m)" ;;
esac

WORK=$(mktemp -d "${TMPDIR:-/tmp}/call-artifact.XXXXXX")
chmod 700 "$WORK"
trap 'rm -rf "$WORK"' EXIT
mkdir -p "$WORK"/{src,moq,tools/node,home,tmp,build,receipts}
git -C "$REPO" archive --format=tar "$MJOLNIR_REV" -- clients/call-crypto | tar -x -C "$WORK/src"
SNAP="$WORK/src/clients/call-crypto/scripts"
[ -f "$SNAP/producer-pins.json" ] || die "$MJOLNIR_REV has no scripts/producer-pins.json"
# Pins of the selected snapshot, one per line (python3 -I: the snapshot dir is not on sys.path).
pin() { env -i PATH=/usr/bin:/bin python3 -I -c 'import json,sys
p=json.load(open(sys.argv[1])); v=p
for k in sys.argv[2].split("."):
    v=v.get(k) if isinstance(v,dict) else None
print("" if v is None else v)' "$SNAP/producer-pins.json" "$1"; }
PIN=$(pin moq.pin); LOCK_SHA=$(pin moq.bun_lock_sha256)
BUN_VERSION=$(pin bun_version); NODE_VERSION=$(pin node_version)
BUN_ZIP_SHA=$(pin "platforms.$PLAT.bun_zip_sha256"); BUN_BIN_PIN=$(pin "platforms.$PLAT.bun_binary_sha256")
NODE_PIN=$(pin "platforms.$PLAT.node_binary_sha256"); TREE_SHA=$(pin "platforms.$PLAT.tree_sha256")
[ -n "$PIN" ] && [ -n "$LOCK_SHA" ] && [ -n "$BUN_ZIP_SHA" ] || die "no pinned moq/bun for $PLAT"
RECORD=${PRODUCER_RECORD_TREE:-0}

[ "$(sha "$BUN_ZIP")" = "$BUN_ZIP_SHA" ] || die "BUN_ZIP sha256 is not the pinned bun-$PLAT.zip $BUN_VERSION"
# One node: copy it, verify the COPY, run only the copy (no check-then-run gap on NODE_SRC).
NODE="$WORK/tools/node/node"
cp "$NODE_SRC" "$NODE" && chmod 500 "$NODE"
NODE_SHA=$(sha "$NODE")
if [ -n "$NODE_PIN" ]; then
  [ "$NODE_SHA" = "$NODE_PIN" ] || die "node binary sha256 $NODE_SHA != pinned $NODE_PIN for $PLAT"
elif [ "$RECORD" = 1 ]; then
  say "WARNING: no pinned node binary for $PLAT; recording $NODE_SHA"
else
  die "no pinned node binary for $PLAT; run once with PRODUCER_RECORD_TREE=1 and pin $NODE_SHA"
fi
(cd "$WORK/tools" && unzip -q "$BUN_ZIP")
BUN_DIR="$WORK/tools/bun-$PLAT"
BUN_SHA=$(sha "$BUN_DIR/bun")
[ -z "$BUN_BIN_PIN" ] || [ "$BUN_SHA" = "$BUN_BIN_PIN" ] || die "bun binary sha256 $BUN_SHA != pinned $BUN_BIN_PIN"
# The bounded environment for every tool and helper from here on.
clean() { env -i PATH="$WORK/tools/node:$BUN_DIR:/usr/bin:/bin" HOME="$WORK/home" TMPDIR="$WORK/tmp" LC_ALL=C "$@"; }
[ "$(clean node --version)" = "$NODE_VERSION" ] || die "node reports $(clean node --version), pinned $NODE_VERSION"
[ "$(clean bun --version)" = "$BUN_VERSION" ] || die "bun reports $(clean bun --version)"
git -C "$MOQ_GIT" cat-file -e "$PIN^{commit}" 2>/dev/null || die "MOQ_GIT lacks $PIN"
mkdir -p "$PRODUCER_CACHE"

say "sources: mjolnir $MJOLNIR_REV, moq $PIN"
git -C "$MOQ_GIT" archive --format=tar "$PIN" -- package.json bun.lock patches js bench doc demo test LICENSE-MIT LICENSE-APACHE | tar -x -C "$WORK/moq"
[ "$(sha "$WORK/moq/bun.lock")" = "$LOCK_SHA" ] || die "moq bun.lock != $LOCK_SHA"
SOURCES_SHA=$(clean python3 -I "$SNAP/check-page.py" --sources "$WORK/src")
TREE=$(git -C "$REPO" rev-parse "$MJOLNIR_REV^{tree}")

say "frozen install (isolated HOME/cache/TMPDIR, --ignore-scripts)"
(cd "$WORK/moq" && clean BUN_INSTALL_CACHE_DIR="$PRODUCER_CACHE" \
  bun install --frozen-lockfile --ignore-scripts --filter "./js/*") > "$WORK/receipts/install.log" 2>&1 \
  || { cat "$WORK/receipts/install.log" >&2; die "frozen install failed"; }
[ "$(sha "$WORK/moq/bun.lock")" = "$LOCK_SHA" ] || die "install modified bun.lock"

RECEIPT=$(clean node "$SNAP/tree-receipt.mjs" "$WORK/moq/node_modules" "$WORK/moq/bun.lock" "$WORK/receipts/before.manifest") \
  || die "installed tree not covered by the lock: $RECEIPT"

# The installed tree must be the pinned one for this platform (platform-specific bindings differ).
# A platform with no pin yet can only be RECORDED (PRODUCER_RECORD_TREE=1), says so, and is refused
# at ingest (artifact.py stage).
GOT_TREE=$(clean node -e 'process.stdout.write(JSON.parse(process.argv[1]).manifest_sha256)' "$RECEIPT")
TREE_MODE=pinned
if [ -n "${TREE_SHA:-}" ] && [ -n "$NODE_PIN" ]; then
  [ "$GOT_TREE" = "$TREE_SHA" ] || die "installed tree $GOT_TREE != pinned $TREE_SHA (cache or registry content changed)"
elif [ "$RECORD" = 1 ]; then
  TREE_MODE=recorded-unpinned
  say "WARNING: no pinned tree for $PLAT; recording $GOT_TREE"
else
  die "no pinned node_modules tree for $PLAT; run once with PRODUCER_RECORD_TREE=1 and pin $GOT_TREE"
fi

say "build"
clean MOQ_ROOT="$WORK/moq" MOQ_GIT="$MOQ_GIT" bash "$SNAP/build-page.sh" "$WORK/build/call" \
  > "$WORK/receipts/build.log" 2>&1 < /dev/null \
  || { cat "$WORK/receipts/build.log" >&2; die "build failed"; }
# The build consumed exactly the receipted tree.
AFTER=$(clean node "$SNAP/tree-receipt.mjs" "$WORK/moq/node_modules" "$WORK/moq/bun.lock" "$WORK/receipts/after.manifest")
cmp -s "$WORK/receipts/before.manifest" "$WORK/receipts/after.manifest" || die "node_modules changed during the build"

BUILD_ID=$(clean node -e 'process.stdout.write(JSON.parse(require("fs").readFileSync(process.argv[1],"utf8")).build_id)' "$WORK/build/call/manifest.json")
mkdir -p "$OUT"
ARCHIVE="call-page-$BUILD_ID.tar"
clean python3 -I "$SNAP/artifact.py" pack "$WORK/build/call" "$OUT/$ARCHIVE"
gzip -9nc "$WORK/receipts/before.manifest" > "$OUT/node_modules.manifest.gz"
clean node - "$OUT/provenance.json" <<NODE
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
say "provenance sha256 $(sha "$OUT/provenance.json") (MJOLNIR_CALL_ARTIFACT_SHA256 for build-release.sh)"
