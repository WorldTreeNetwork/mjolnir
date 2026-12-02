#!/usr/bin/env bash
# C5 test-only harness: a separate tree whose pinned @moq/e2ee has LOWERED key-budget constants,
# so exhaustion paths run in milliseconds. Product code and the main node_modules are untouched.
#
#   scripts/lowered-budget.sh          build lowered/ and run c5/*.lowered.test.ts there
#
# Steps (all fail closed):
#   1. scripts/pinned-deps.sh verify   the main tree matches the committed lock
#   2. copy node_modules -> lowered/node_modules; patch ONLY @moq/e2ee/src/limits.ts lines
#        MAX_INVOCATIONS = 2 ** 24  ->  16        MAX_PLAINTEXT_BYTES = 2 ** 36  ->  4096
#      after checking the exact original text; the patched file's diff is printed
#   3. copy product sources byte-identically (sha256 checked) + c5 tests into lowered/
#   4. bun test there; the main tree is re-verified afterwards
set -euo pipefail
HERE=$(cd "$(dirname "$0")/.." && pwd)
L="$HERE/lowered"
INV=${C5_INVOCATIONS:-16}
BYTES=${C5_PLAINTEXT_BYTES:-4096}
"$HERE/scripts/pinned-deps.sh" verify
rm -rf "$L" && mkdir -p "$L"
cp -Rp "$HERE/node_modules" "$L/node_modules"
LIM="$L/node_modules/@moq/e2ee/src/limits.ts"
grep -qx 'export const MAX_INVOCATIONS = 2 \*\* 24;' "$LIM" || { echo "limits.ts: MAX_INVOCATIONS line not as pinned" >&2; exit 1; }
grep -qx 'export const MAX_PLAINTEXT_BYTES = 2 \*\* 36;' "$LIM" || { echo "limits.ts: MAX_PLAINTEXT_BYTES line not as pinned" >&2; exit 1; }
sed -i.orig -e "s/^export const MAX_INVOCATIONS = 2 \*\* 24;\$/export const MAX_INVOCATIONS = $INV; \/\/ C5 LOWERED (test-only)/" \
  -e "s/^export const MAX_PLAINTEXT_BYTES = 2 \*\* 36;\$/export const MAX_PLAINTEXT_BYTES = $BYTES; \/\/ C5 LOWERED (test-only)/" "$LIM"
echo "# lowered constants (test-only tree $L):"
diff "$LIM.orig" "$LIM" || true
rm "$LIM.orig"
for f in bridge.ts owned-reader.ts manifest.ts reader-policy.ts pinned-support.ts test-writable-signal.ts; do
  cp -p "$HERE/$f" "$L/$f"
  [ "$(shasum -a 256 < "$HERE/$f")" = "$(shasum -a 256 < "$L/$f")" ] || { echo "copy mismatch $f" >&2; exit 1; }
  echo "product $f sha256 $(shasum -a 256 < "$HERE/$f" | cut -d' ' -f1)"
done
cp -p "$HERE"/c5/*.lowered.test.ts "$L/"
(cd "$L" && bun test ./*.lowered.test.ts)
"$HERE/scripts/pinned-deps.sh" verify
