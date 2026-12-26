#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-or-later
# add-call-e2ee C3 R1: builds the relay harness that serves a given TLS pair
# (HARNESS_TLS_CERT/HARNESS_TLS_KEY) from committed source, with a receipt that binds the bytes to
# it. The harness used on 2026-12-15 (b6fcba5d…) has no such receipt.
#
#   scripts/c3/build-r1-relay-harness.sh plan  OUT [REV] [BASE]   # source identity only, no build
#   scripts/c3/build-r1-relay-harness.sh build OUT [REV] [BASE]   # Linux, unprivileged
#
# REV (default HEAD) is what is built, exported with `git archive`: no worktree state enters. BASE
# (default cea7541d, the source of the accepted C2 harness a13cb714…) is what the carried diff is
# taken against, over the three source trees the harness links from this repository.
#
# build materializes the pinned moq carry with native/mjolnir_relay/moq-carry.sh, which refuses any
# other tree. It fetches the public moq base unless R1_MOQ_CARRY names an existing checkout to copy
# (verified the same way). R1_CARGO_OFFLINE=1 adds --offline. The profile is C2's (dev, --locked).
#
# OUT gets harness, harness-build-receipt.txt, harness-carried-diff.txt and harness-build.txt, all
# under names Git tracks (do not commit the binary). Then:
#   R1_HARNESS=OUT/harness R1_EXPECT_HARNESS_SHA256=<output_sha256> \
#     R1_HARNESS_RECEIPT=OUT/harness-build-receipt.txt scripts/c3/r1-browser-exec.sh run ...
set -euo pipefail

REPO="$(cd "$(dirname "$0")/../.." && pwd)"
mode="${1:?usage: build-r1-relay-harness.sh plan|build OUT [REV] [BASE]}"
OUT="${2:?OUT directory required}"
case "$mode" in plan | build) ;; *) echo "unknown mode $mode"; exit 2 ;; esac
CRATE=openspec/changes/add-edge-keyframes/harness/rust
TREES=("$CRATE" native/mjolnir_relay native/vendor/moq-webrtc)
REV="$(git -C "$REPO" rev-parse "${3:-HEAD}^{commit}")"
BASE="$(git -C "$REPO" rev-parse "${4:-cea7541dd068f60040a1f0f60b3583386c4174f4}^{commit}")"
if [ "$mode" = build ] && [ "$(uname -s)" != Linux ]; then echo "R1 runs on Linux; build there"; exit 2; fi
for t in git tar sha256sum; do command -v "$t" > /dev/null || { echo "missing tool: $t"; exit 2; }; done
mkdir -p "$OUT"
OUT="$(cd "$OUT" && pwd)"
SRC="$OUT/src"
RECEIPT="$OUT/harness-build-receipt.txt"
sha() { sha256sum "$1" | cut -d' ' -f1; }
sanitize() { sed -e "s#${OUT}#<out>#g" -e "s#${REPO}#<repo>#g" -e "s#${HOME:-/nonexistent}#<home>#g"; }

# A failed or interrupted build leaves no receipt and no binary behind.
rm -f "$RECEIPT" "$OUT/harness" "$OUT/harness-carried-diff.txt" "$OUT/harness-build.txt"
git -C "$REPO" diff --no-color --no-ext-diff --full-index "$BASE" "$REV" -- "${TREES[@]}" > "$OUT/harness-carried-diff.txt"
identity() {
  echo "rev=$REV"
  echo "base=$BASE"
  for t in "${TREES[@]}"; do echo "tree $t=$(git -C "$REPO" rev-parse "$REV:$t")"; done
  echo "harness_rs_blob=$(git -C "$REPO" rev-parse "$REV:$CRATE/src/bin/harness.rs")"
  echo "cargo_lock_blob=$(git -C "$REPO" rev-parse "$REV:$CRATE/Cargo.lock")"
  echo "carried_diff_sha256=$(sha "$OUT/harness-carried-diff.txt") (harness-carried-diff.txt)"
  git -C "$REPO" diff --numstat "$BASE" "$REV" -- "${TREES[@]}" | while read -r add del file; do echo "carried_change=+$add -$del $file"; done
}
if [ "$mode" = plan ]; then
  identity
  exit 0
fi

for t in cargo rustc python3 patch timeout; do command -v "$t" > /dev/null || { echo "missing tool: $t"; exit 2; }; done
rm -rf "${SRC:?}"
mkdir -p "$SRC"
git -C "$REPO" archive "$REV" "${TREES[@]}" | tar -x -C "$SRC"
if [ -n "${R1_MOQ_CARRY:-}" ]; then cp -a "$R1_MOQ_CARRY" "$SRC/native/.moq-carry"; fi
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$OUT/target}" CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-1}"
offline=()
[ "${R1_CARGO_OFFLINE:-0}" = 1 ] && offline=(--offline)
cmd=(cargo build --locked "${offline[@]}" --bin harness)
set +e
(
  set -euo pipefail
  timeout -k 30 1800 bash "$SRC/native/mjolnir_relay/moq-carry.sh"
  cd "$SRC/$CRATE"
  echo "+ ${cmd[*]}"
  timeout -k 30 7200 "${cmd[@]}" --message-format=json-render-diagnostics > "$OUT/harness-artifacts.json"
) 2>&1 | sanitize > "$OUT/harness-build.txt"
rc=${PIPESTATUS[0]}
set -e
echo "build rc=$rc" >> "$OUT/harness-build.txt"
[ "$rc" = 0 ] || { tail -20 "$OUT/harness-build.txt"; exit 1; }
carry="$(sed -n 's/^MOQ_CARRY_TREE=//p' "$OUT/harness-build.txt" | tail -1)"
[ -n "$carry" ] || { echo "the carry tree was not reported"; exit 1; }
exe="$(python3 -I -c '
import json, sys
found = [m["executable"] for m in map(json.loads, open(sys.argv[1])) if m.get("reason") == "compiler-artifact" and m["target"]["name"] == "harness" and m.get("executable")]
assert len(found) == 1, found
print(found[0])
' "$OUT/harness-artifacts.json")"
install -m 0755 "$exe" "$OUT/harness"
{
  identity
  echo "moq_carry_tree=$carry"
  echo "rustc=$(cd "$SRC/$CRATE" && rustc -vV | paste -sd' ' -)"
  echo "cargo=$(cd "$SRC/$CRATE" && cargo -V)"
  echo "cc=$(cc --version 2> /dev/null | head -1 || echo unknown)"
  echo "host=$(uname -srm)"
  echo "command=(cd $CRATE && ${cmd[*]})"
  echo "env=CARGO_BUILD_JOBS=$CARGO_BUILD_JOBS RUSTFLAGS='${RUSTFLAGS:-}' CARGO_ENCODED_RUSTFLAGS='${CARGO_ENCODED_RUSTFLAGS:-}' RUSTC_WRAPPER='${RUSTC_WRAPPER:-}' target_dir=$([ "$CARGO_TARGET_DIR" = "$OUT/target" ] && echo fresh-under-out || echo SHARED)"
  echo "output_sha256=$(sha "$OUT/harness")"
  echo "build rc=$rc"
} | sanitize > "$RECEIPT"
cat "$RECEIPT"
