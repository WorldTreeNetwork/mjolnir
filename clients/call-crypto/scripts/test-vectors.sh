#!/usr/bin/env bash
# Pin-bound JS vectors; no downloads and no changes to installed dependencies.
set -euo pipefail
cd "$(dirname "$0")/.."
scripts/pinned-deps.sh verify
PIN=4a6f522483168ace392718d68b58a402533c897d
MOQ=${MOQ:-$HOME/.cargo/git/checkouts/moq-71b39088639cef96/4a6f522}
EXPECTED=b3327368cd46a16aa23967b0290963cd6eaafc3715d29c96d7665839e1399f6f
stage=$(mktemp -d "${TMPDIR:-/tmp}/call-vectors.XXXXXX")
trap 'rm -rf "$stage"' EXIT
mkdir -p "$stage/js/e2ee" "$stage/drafts"
git -C "$MOQ" show "$PIN:drafts/moq-e2ee-01-wip.json" > "$stage/drafts/moq-e2ee-01-wip.json"
actual=$(shasum -a 256 "$stage/drafts/moq-e2ee-01-wip.json" | cut -d' ' -f1)
[ "$actual" = "$EXPECTED" ] || { echo 'shared-vector JSON differs from reviewed pin' >&2; exit 1; }
cp -R node_modules/@moq/e2ee/src "$stage/js/e2ee/src"
cp -f node_modules/@moq/e2ee/package.json "$stage/js/e2ee/package.json"
ln -s "$PWD/node_modules" "$stage/node_modules"
echo "# shared JS vectors: pin $PIN JSON $actual"
(cd "$stage" && bun test js/e2ee/src/vectors.test.ts)
