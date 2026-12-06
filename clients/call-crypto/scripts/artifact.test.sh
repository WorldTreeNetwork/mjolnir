#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-or-later
# Producer acceptance (C3 server review R2/R4). Needs the same inputs as produce-artifact.sh
# (MOQ_GIT, BUN_ZIP, PRODUCER_CACHE) plus RAW_DIR for per-case logs. Each case records its
# exact command, full output and rc in $RAW_DIR/<case>.{log,rc}. Disk: one extra cache copy.
#
#   P0  clean produce (reference digests)
#   P1  a second produce is byte-identical (reproducible)
#   P2  a dirty working tree (changed source after any check) is not an input: identical bytes
#   P3  tampered BUN_ZIP: refused
#   P4  wrong node version: refused
#   P5  tampered installed dependency (a changed file in the package cache): refused, tree pin
#   P6  existing out dir: refused
#   S   staging unit tests (scripts/test_artifact.py) over the P0 artifact
set -uo pipefail
HERE=$(cd "$(dirname "$0")/.." && pwd)
REPO=$(cd "$HERE/../.." && pwd)
RAW_DIR=${RAW_DIR:?RAW_DIR required}
T=$(mktemp -d "${TMPDIR:-/tmp}/artifact-test.XXXXXX")
trap 'chmod -R u+w "$T" 2>/dev/null; rm -rf "$T"' EXIT
mkdir -p "$RAW_DIR"
fails=()
P="$HERE/scripts/produce-artifact.sh"

# case NAME EXPECT(ok|refuse) CMD...
case_() {
  local name=$1 want=$2; shift 2
  { echo "# $*"; "$@"; } > "$RAW_DIR/$name.log" 2>&1
  local rc=$?
  echo "$rc" > "$RAW_DIR/$name.rc"
  local got=ok; [ "$rc" -ne 0 ] && got=refuse
  echo "$name: rc=$rc ($got, want $want) $(tail -1 "$RAW_DIR/$name.log")"
  [ "$got" = "$want" ] || fails+=("$name")
}
digest() { cat "$1/SHA256SUMS"; }

REV=$(git -C "$REPO" rev-parse HEAD)
export MJOLNIR_REV=$REV
case_ P0 ok bash "$P" "$T/p0"
case_ P1 ok bash "$P" "$T/p1"
if diff <(digest "$T/p0") <(digest "$T/p1") > /dev/null; then echo "P1: identical"; else echo "P1: DIFFERENT"; fails+=(P1-bytes); fi

# P2: a shared clone at the same commit with an edited working copy.
git clone -q --shared "$REPO" "$T/clone" && git -C "$T/clone" checkout -q "$REV"
echo "// dirty edit, not committed" >> "$T/clone/clients/call-crypto/page/app.ts"
# The producer tooling under test may itself be uncommitted: the clone runs the same copy.
cp "$HERE"/scripts/{produce-artifact.sh,tree-receipt.mjs,artifact.py} "$T/clone/clients/call-crypto/scripts/"
case_ P2 ok bash "$T/clone/clients/call-crypto/scripts/produce-artifact.sh" "$T/p2"
if diff <(digest "$T/p0") <(digest "$T/p2") > /dev/null; then echo "P2: identical"; else echo "P2: DIFFERENT"; fails+=(P2-bytes); fi

cp "$BUN_ZIP" "$T/bad.zip" && printf 'x' >> "$T/bad.zip"
case_ P3 refuse env BUN_ZIP="$T/bad.zip" bash "$P" "$T/p3"

mkdir -p "$T/fakebin"
REAL_NODE=$(command -v node)
printf '#!/bin/sh\n[ "$1" = --version ] && { echo v0.0.0; exit 0; }\nexec %s "$@"\n' "$REAL_NODE" > "$T/fakebin/node"
chmod +x "$T/fakebin/node"
case_ P4 refuse env PATH="$T/fakebin:$PATH" bash "$P" "$T/p4"

cp -R "$PRODUCER_CACHE" "$T/cache"
victim=$(find "$T/cache" -path '*vite@*' -name 'package.json' -maxdepth 2 | head -1)
victim_js=$(dirname "$victim")/dist/node/index.js
[ -f "$victim_js" ] || victim_js=$victim
chmod u+w "$victim_js" && printf '\n// tampered\n' >> "$victim_js"
echo "P5 tampered: ${victim_js#$T/}"
case_ P5 refuse env PRODUCER_CACHE="$T/cache" bash "$P" "$T/p5"

case_ P6 refuse bash "$P" "$T/p0"

case_ S ok env ARTIFACT_DIR="$T/p0" REPO="$REPO" python3 -m unittest -v "$HERE/scripts/test_artifact.py"

cp "$T/p0/SHA256SUMS" "$T/p0/provenance.json" "$RAW_DIR/" 2>/dev/null
if [ ${#fails[@]} -gt 0 ]; then echo "FAILED: ${fails[*]}"; exit 1; fi
echo "ALL OK"
