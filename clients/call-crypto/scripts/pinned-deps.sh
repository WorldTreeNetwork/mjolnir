#!/usr/bin/env bash
# Pinned JS dependencies for the C2 adapter tests, materialized into gitignored node_modules.
#
#   scripts/pinned-deps.sh            install: stage, verify against scripts/pinned-deps.lock, swap in
#   scripts/pinned-deps.sh verify     verify the installed tree against the lock (run before tests)
#   scripts/pinned-deps.sh lock       (maintainers) print a lock for the staged inputs; review the diff
#
# Inputs (nothing is downloaded):
#   MOQ        a moq git repository containing commit $PIN; sources are taken with `git archive`
#              from that commit's objects, so the working tree, HEAD, untracked or modified files
#              cannot enter. Fresh acquisition: git clone https://github.com/moq-dev/moq && git -C moq
#              fetch origin 4a6f522483168ace392718d68b58a402533c897d
#   BUN_CACHE  a directory holding uuid@14.0.3, pako@3.0.3, zod@4.6.7 and @types/node@26.6.11 as
#              unpacked npm tarballs (Bun's cache layout `<name>@<version>@@@1`). Fresh acquisition:
#              `bun install` of those exact versions, or unpack `npm pack <name>@<version>` into
#              `<name>@<version>@@@1`. Their bytes are accepted only if every file matches the lock.
# Every staged file (mode + SHA-256 + path) must equal the lock before node_modules is replaced; a
# symlink or non-regular file anywhere fails. A mismatch leaves the previous node_modules untouched.
set -euo pipefail
PIN=4a6f522483168ace392718d68b58a402533c897d
MOQ=${MOQ:-$HOME/.cargo/git/checkouts/moq-71b39088639cef96/4a6f522}
CACHE=${BUN_CACHE:-$HOME/.bun/install/cache}
HERE=$(cd "$(dirname "$0")/.." && pwd)
LOCK="$HERE/scripts/pinned-deps.lock"
TREE="$HERE/scripts/pinned-tree.mjs"
OUT="$HERE/node_modules"
MOQ_PKGS=(net clock e2ee pattern qmux signals)
NPM_PKGS=(uuid@14.0.3 pako@3.0.3 zod@4.6.7 @types/node@26.6.11)
mode=${1:-install}

lockfiles() { grep -E '^[0-7]{3} [0-9a-f]{64} ' "$LOCK"; }

if [ "$mode" = verify ]; then
  [ -d "$OUT" ] || { echo "pinned-deps: $OUT missing; run scripts/pinned-deps.sh" >&2; exit 1; }
  if ! diff <(node "$TREE" "$OUT" --exclude PROVENANCE) <(lockfiles) >/dev/null; then
    echo "pinned-deps: installed tree differs from lock:" >&2
    diff <(node "$TREE" "$OUT" --exclude PROVENANCE) <(lockfiles) | head -20 >&2 || true
    exit 1
  fi
  echo "pinned-deps: verified $(lockfiles | wc -l | tr -d ' ') files against lock (pin $PIN)"
  exit 0
fi

STAGE=$(mktemp -d "${TMPDIR:-/tmp}/pinned-deps.XXXXXX")
trap 'rm -rf "$STAGE"' EXIT
git -C "$MOQ" cat-file -e "$PIN^{commit}" 2>/dev/null || { echo "pinned-deps: $MOQ lacks commit $PIN" >&2; exit 1; }
paths=(LICENSE-MIT LICENSE-APACHE)
for p in "${MOQ_PKGS[@]}"; do paths+=("js/$p/package.json" "js/$p/src"); done
mkdir -p "$STAGE/moq" "$STAGE/out/@moq"
git -C "$MOQ" archive --format=tar "$PIN" -- "${paths[@]}" | tar -x -C "$STAGE/moq"
for p in "${MOQ_PKGS[@]}"; do
  mkdir -p "$STAGE/out/@moq/$p"
  mv "$STAGE/moq/js/$p/package.json" "$STAGE/moq/js/$p/src" "$STAGE/out/@moq/$p/"
done
mv "$STAGE/moq/LICENSE-MIT" "$STAGE/moq/LICENSE-APACHE" "$STAGE/out/@moq/"
for spec in "${NPM_PKGS[@]}"; do
  name=${spec%@*}
  src="$CACHE/$spec@@@1"
  [ -d "$src" ] || { echo "pinned-deps: missing $src" >&2; exit 1; }
  # Refuse links before copying, so nothing outside the package directory is read.
  node "$TREE" "$src" >/dev/null || { echo "pinned-deps: refused $src" >&2; exit 1; }
  mkdir -p "$(dirname "$STAGE/out/$name")"
  cp -Rp "$src" "$STAGE/out/$name"
done
# Normalize modes: regular files 644 (no package needs an executable bit to be imported).
find "$STAGE/out" -type f -exec chmod 644 {} +
node "$TREE" "$STAGE/out" > "$STAGE/tree"

if [ "$mode" = lock ]; then
  echo "# pinned-deps.lock: moq $PIN + ${NPM_PKGS[*]}; mode sha256 path"
  cat "$STAGE/tree"
  exit 0
fi

if ! diff "$STAGE/tree" <(lockfiles) > "$STAGE/diff"; then
  echo "pinned-deps: staged inputs differ from lock; node_modules left unchanged:" >&2
  head -20 "$STAGE/diff" >&2
  exit 1
fi
{
  echo "pin $PIN"
  for p in "${MOQ_PKGS[@]}"; do f="$STAGE/out/@moq/$p/package.json"; node -e 'const p=require(process.argv[1]);console.log(p.name,p.version,p.license)' "$f"; done
  for spec in "${NPM_PKGS[@]}"; do f="$STAGE/out/${spec%@*}/package.json"; node -e 'const p=require(process.argv[1]);console.log(p.name,p.version,p.license)' "$f"; done
  echo "license texts: @moq/LICENSE-MIT @moq/LICENSE-APACHE uuid/LICENSE.md pako/LICENSE zod/LICENSE @types/node/LICENSE"
  for f in @moq/LICENSE-MIT @moq/LICENSE-APACHE uuid/LICENSE.md pako/LICENSE zod/LICENSE @types/node/LICENSE; do
    [ -f "$STAGE/out/$f" ] || { echo "pinned-deps: license text missing: $f" >&2; exit 1; }
  done
  echo "lock-sha256 $(shasum -a 256 "$LOCK" | cut -d' ' -f1)"
} > "$STAGE/out/PROVENANCE"
rm -rf "$OUT.new" && mv "$STAGE/out" "$OUT.new" && rm -rf "$OUT" && mv "$OUT.new" "$OUT"
cat "$OUT/PROVENANCE"
