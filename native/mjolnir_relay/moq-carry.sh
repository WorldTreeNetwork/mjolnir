#!/usr/bin/env bash
# Materialize the accepted carry runtime before `cargo build` in this crate.
# Fetches public base 4a6f52248 and applies carry/runtime.patch. Refuses a
# tree that is not 414417c3. Does not publish a fork and does not edit vendor.
set -euo pipefail

HERE=$(cd "$(dirname "$0")" && pwd)
REPO=$(cd "$HERE/../.." && pwd)
CARRY=$REPO/openspec/changes/add-relay-metering/carry
DEST=$HERE/../.moq-carry
EXPECT_TREE=414417c3c6e3499ff972e57ca99579f5d074ba0a
EXPECT_GRAPH_TREE=c107fb07d1067171991b71d53f2314f30e8e168c
EXPECT_LOCK=449efdac5ac45397673ec036ab21a30cd88d659f93306bcc3af21ecc580803bd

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

if [ -d "$DEST/.git" ]; then
    TREE=$(git -C "$DEST" write-tree)
    if [ "$TREE" != "$EXPECT_TREE" ]; then
        echo "existing .moq-carry tree $TREE is not $EXPECT_TREE" >&2
        exit 1
    fi
    echo "MOQ_CARRY_TREE=$TREE"
    exit 0
fi

"$CARRY/reproduce.sh" "$DEST"
TREE=$(git -C "$DEST" write-tree)
if [ "$TREE" != "$EXPECT_TREE" ]; then
    echo "materialized tree $TREE is not $EXPECT_TREE" >&2
    exit 1
fi
echo "MOQ_CARRY_TREE=$TREE"
