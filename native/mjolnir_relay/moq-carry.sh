#!/usr/bin/env bash
# Materialize the carry runtime before `cargo build` in this crate.
# Fetches public base 4a6f52248, applies the accepted runtime.patch and
# checks tree 414417c3, then applies the declared successor delta
# runtime-setup-account.patch (review 172ad773 R1) and checks the successor
# tree, then the two moq-net deltas runtime-fetch-count.patch and
# runtime-gap-give-up.patch, each with its own hash and tree. Does not publish a
# fork and does not edit vendor.
#
# The production carry lives in ./carry (byte-identical copies of the accepted
# assets; see carry/README.md). It does not depend on the add-relay-metering
# change record, which keeps the full history and the test overlays.
set -euo pipefail

HERE=$(cd "$(dirname "$0")" && pwd)
CARRY=$HERE/carry
DEST=$HERE/../.moq-carry
ACCEPTED_TREE=414417c3c6e3499ff972e57ca99579f5d074ba0a
ACCOUNT_TREE=205fc771098e7e2a73aac400d9466a9f7c6adf61
FETCH_COUNT_TREE=2bf52ec059e049c1318b6ed28992ed1e1f496075
EXPECT_TREE=88391e316ca33cb251324bc01cec86320b5a6c87
EXPECT_SUCCESSOR_PATCH=2551387c7fc5d42a786b881426a58dc6d1c88287098e5be4f844a951b5ec4e66
EXPECT_FETCH_COUNT_PATCH=5aa5207cc199064d4c4109b2ac3bf0f220c530eb9ea83d39293940961c1842cb
EXPECT_GAP_GIVE_UP_PATCH=ba3efcce9a4a2a5760c71477fd4ac3b26c56b888229e76f883a57464b044a9fb
EXPECT_GRAPH_TREE=c107fb07d1067171991b71d53f2314f30e8e168c
EXPECT_LOCK=55d760026b8efffda43b8d213e2cc6addca8c7d1bce43cd962350503adbd665f
EXPECT_PATCH=0c1ed479325379993540caed18ac1d5ef4a1d93d55b8595fc0fbbf5b73700070
# shellcheck source=native/mjolnir_relay/carry/source-gate.sh
source "$CARRY/source-gate.sh"

hash_of() {
  sha256sum "$1" | awk '{print $1}'
}

PATCH_HASH=$(hash_of "$CARRY/runtime.patch")
SUCCESSOR_HASH=$(hash_of "$CARRY/runtime-setup-account.patch")
if [ "$SUCCESSOR_HASH" != "$EXPECT_SUCCESSOR_PATCH" ]; then
  echo "runtime-setup-account.patch hash $SUCCESSOR_HASH" >&2
  exit 1
fi
FETCH_COUNT_HASH=$(hash_of "$CARRY/runtime-fetch-count.patch")
if [ "$FETCH_COUNT_HASH" != "$EXPECT_FETCH_COUNT_PATCH" ]; then
  echo "runtime-fetch-count.patch hash $FETCH_COUNT_HASH" >&2
  exit 1
fi
GAP_GIVE_UP_HASH=$(hash_of "$CARRY/runtime-gap-give-up.patch")
if [ "$GAP_GIVE_UP_HASH" != "$EXPECT_GAP_GIVE_UP_PATCH" ]; then
  echo "runtime-gap-give-up.patch hash $GAP_GIVE_UP_HASH" >&2
  exit 1
fi
LOCK_HASH=$(hash_of "$HERE/Cargo.lock")
if [ "$PATCH_HASH" != "$EXPECT_PATCH" ]; then
  echo "runtime.patch hash $PATCH_HASH" >&2
  exit 1
fi
if [ "$LOCK_HASH" != "$EXPECT_LOCK" ]; then
  echo "Cargo.lock hash $LOCK_HASH" >&2
  exit 1
fi

python3 - "$CARRY/consumer-graph.json" "$EXPECT_GRAPH_TREE" "$EXPECT_LOCK" << 'PY'
import json, sys
path, tree, lock = sys.argv[1:]
doc = json.load(open(path))
if doc["moq_tree"] != tree:
    raise SystemExit(f"graph moq_tree {doc['moq_tree']}")
if doc["lock_sha256"] != lock:
    raise SystemExit("graph lock hash drifted")
if doc["relay_tree"] != "51a6594330b1fbf7076765d48fa18217f3d53d8b":
    raise SystemExit("graph relay tree drifted")
if doc["vendor_tree"] != "3ec96c5de36872960ab1a8e8263a0d2cb631e83a":
    raise SystemExit("graph vendor tree drifted")
names = [
    "hang", "kio", "kio-macros", "moq-auth", "moq-congestion", "moq-crypto",
    "moq-json", "moq-loc", "moq-msf", "moq-mux", "moq-net", "moq-pattern",
    "moq-quic", "moq-relay", "moq-sock", "moq-stats", "moq-tokio", "moq-uring", "qmux",
]
selected = {row["name"]: row for row in doc["packages"]}
for name in names:
    row = selected.get(name)
    if row is None or "moq-dev/moq" in row.get("source", "") or not str(row.get("manifest", "")).startswith("rs/"):
        raise SystemExit(f"package {name} is not the single patched path")
if any(row["name"] == "moq-webrtc" and "vendor/moq-webrtc" not in row.get("manifest", "") for row in doc["packages"]):
    raise SystemExit("vendor webrtc path drifted")
iroh = [row for row in doc["resolved"] if row["name"] == "iroh"]
if not iroh or any(row.get("version") != "1.5.0" for row in iroh):
    raise SystemExit("resolved iroh is not 1.5.0")
live = [row for row in doc["resolved"] if "iroh-live" in str(row.get("source", ""))]
if not live or any("747b1bd0567d2f6b019a89633c04e6561ccac460" not in str(row.get("source", "")) for row in live):
    raise SystemExit("iroh-live rev drifted")
print("GRAPH_MATCH names=19 iroh=1.5.0 iroh-live=747b1bd")
PY

# The accepted verifier hashes a directory of consumed files. The checkout's
# .git directory is not part of that tree, so the check runs on a copy of the
# working files. The checkout itself is not reset or rewritten.
verify_consumed() {
    local tree=$1
    local view
    view=$(mktemp -d)
    tar -C "$DEST" --exclude .git -cf - . | tar -C "$view" -xf -
    verify_tree "$DEST" "$tree" "$view"
    local status=$?
    rm -rf "$view"
    return "$status"
}

# Cached checkouts are consumed as working files. The index tree is not
# enough: refuse a dirty, untracked, missing, or mode-changed file and do
# not reset or rewrite it.
if [ -d "$DEST/.git" ]; then
    gate_moq_clean "$DEST" || exit 1
    TREE=$(git -C "$DEST" write-tree)
    if [ "$TREE" != "$EXPECT_TREE" ]; then
        echo "existing .moq-carry tree $TREE is not $EXPECT_TREE" >&2
        exit 1
    fi
    verify_consumed "$TREE" || exit 1
    echo "MOQ_CARRY_TREE=$TREE"
    exit 0
fi

"$CARRY/reproduce-runtime.sh" "$DEST"
TREE=$(git -C "$DEST" write-tree)
if [ "$TREE" != "$ACCEPTED_TREE" ]; then
    echo "accepted tree $TREE is not $ACCEPTED_TREE" >&2
    exit 1
fi

# Applies one declared delta on top of the tree before it and checks the result.
apply_delta() {
    local name=$1 expect=$2
    patch -d "$DEST" --batch --fuzz=0 -p1 < "$CARRY/$name"
    if find "$DEST" -name '*.orig' -print | grep -q .; then
        echo "$name left .orig files" >&2
        exit 1
    fi
    git -C "$DEST" add -A
    TREE=$(git -C "$DEST" write-tree)
    if [ "$TREE" != "$expect" ]; then
        echo "$name tree $TREE is not $expect" >&2
        exit 1
    fi
    echo "MOQ_CARRY_DELTA=$name tree=$TREE"
}

apply_delta runtime-setup-account.patch "$ACCOUNT_TREE"
apply_delta runtime-fetch-count.patch "$FETCH_COUNT_TREE"
apply_delta runtime-gap-give-up.patch "$EXPECT_TREE"
gate_moq_clean "$DEST" || exit 1
verify_consumed "$TREE" || exit 1
echo "MOQ_CARRY_TREE=$TREE"
