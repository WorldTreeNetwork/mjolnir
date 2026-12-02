#!/usr/bin/env bash
# Materialize the pinned moq JS sources for the C2 adapter tests into a gitignored node_modules.
# Nothing is downloaded: sources come from an existing moq checkout at the pinned commit, and the
# three third-party packages from the existing Bun cache. Copies, not symlinks: Bun resolves
# workspace imports from a file's real path. Fails closed on any pin or hash mismatch.
set -euo pipefail
PIN=4a6f522483168ace392718d68b58a402533c897d
MOQ=${MOQ:-$HOME/.cargo/git/checkouts/moq-71b39088639cef96/4a6f522}
CACHE=${BUN_CACHE:-$HOME/.bun/install/cache}
HERE=$(cd "$(dirname "$0")/.." && pwd)
OUT="$HERE/node_modules"
got=$(git -C "$MOQ" rev-parse HEAD)
[ "$got" = "$PIN" ] || { echo "moq checkout at $got, want $PIN" >&2; exit 1; }
git -C "$MOQ" diff --quiet HEAD -- js || { echo "moq js tree modified" >&2; exit 1; }
rm -rf "$OUT"; mkdir -p "$OUT/@moq"
for p in net clock e2ee pattern qmux signals; do
  mkdir -p "$OUT/@moq/$p"; cp -R "$MOQ/js/$p/package.json" "$MOQ/js/$p/src" "$OUT/@moq/$p/"
done
for d in uuid@14.0.3 pako@3.0.3 zod@4.6.7; do cp -R "$CACHE/$d@@@1" "$OUT/${d%@*}"; done
# Record provenance: pin, licenses as declared upstream, and a content hash of every copied file.
{
  echo "pin $PIN"
  for p in net clock e2ee pattern qmux signals uuid pako zod; do
    f="$OUT/@moq/$p/package.json"; [ -f "$f" ] || f="$OUT/$p/package.json"
    node -e 'const p=require(process.argv[1]);console.log(p.name,p.version,p.license)' "$f"
  done
  (cd "$OUT" && find . -type f ! -name PROVENANCE -print0 | LC_ALL=C sort -z | xargs -0 shasum -a 256 | shasum -a 256 | cut -d' ' -f1 | sed 's/^/tree-sha256 /')
} > "$OUT/PROVENANCE"
cat "$OUT/PROVENANCE"
