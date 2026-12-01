#!/usr/bin/env bash
# Scratch consumer of the patched moq tree. Not a production manifest.
# Usage: consumer-graph.sh MOQ_TREE RELAY_SRC VENDOR_SRC OUT_JSON
# Copies production relay + vendored moq-webrtc into a fresh directory, patches all
# nineteen moq-dev/moq packages onto MOQ_TREE, and records cargo metadata.
# Production Iroh admit does not call account_session or with_stats.
# The loopback uses iroh-loopback.sh, which applies test-consumer.patch.
# Does not publish. Does not read a pre-existing /tmp consumer.
set -euo pipefail

MOQ=${1:?patched moq tree}
RELAY=${2:?mjolnir_relay source}
VENDOR=${3:?vendored moq-webrtc}
OUT=${4:?json record}
SHIFT=${5:-/tmp/moq-r4-consumer}
EXPECT_VENDOR_TREE=3ec96c5de36872960ab1a8e8263a0d2cb631e83a

if [ -e "$SHIFT" ]; then
  echo "refuse existing scratch: $SHIFT" >&2
  exit 1
fi

NAMES=(
  hang kio kio-macros moq-auth moq-congestion moq-crypto moq-json moq-loc
  moq-msf moq-mux moq-net moq-pattern moq-quic moq-relay moq-sock moq-stats
  moq-tokio moq-uring qmux
)

for name in "${NAMES[@]}"; do
  case "$name" in
    kio-macros) man="$MOQ/rs/kio/macros/Cargo.toml" ;;
    *) man="$MOQ/rs/$name/Cargo.toml" ;;
  esac
  if [ ! -f "$man" ]; then
    echo "missing package manifest: $man" >&2
    exit 1
  fi
done

mkdir -p "$SHIFT/native"
cp -a "$RELAY" "$SHIFT/native/mjolnir_relay"
mkdir -p "$SHIFT/native/vendor"
cp -a "$VENDOR" "$SHIFT/native/vendor/moq-webrtc"
# Drop author object stores and build leftovers from the copies.
rm -rf "$SHIFT/native/mjolnir_relay/target" "$SHIFT/native/vendor/moq-webrtc/target"
find "$SHIFT" -name .git -prune -exec rm -rf {} +
vendor_tree=$(git -C "$SHIFT/native/vendor/moq-webrtc" init -q && git -C "$SHIFT/native/vendor/moq-webrtc" add -A && git -C "$SHIFT/native/vendor/moq-webrtc" write-tree)
rm -rf "$SHIFT/native/vendor/moq-webrtc/.git"
if [ "$vendor_tree" != "$EXPECT_VENDOR_TREE" ]; then
  echo "vendor tree $vendor_tree is not $EXPECT_VENDOR_TREE" >&2
  exit 1
fi

{
  echo ''
  echo '[patch."https://github.com/moq-dev/moq"]'
  for name in "${NAMES[@]}"; do
    case "$name" in
      kio-macros) rel="rs/kio/macros" ;;
      *) rel="rs/$name" ;;
    esac
    printf '%s = { path = "%s/%s" }\n' "$name" "$MOQ" "$rel"
  done
} >> "$SHIFT/native/mjolnir_relay/Cargo.toml"

export PATH="/tmp/rust-1.98.1-root/bin:${PATH:-}"
unset RUSTUP_TOOLCHAIN || true
cd "$SHIFT/native/mjolnir_relay"
META=$(mktemp)
CARGO_BUILD_JOBS=1 cargo metadata --format-version 1 \
  --filter-platform x86_64-unknown-linux-gnu \
  --manifest-path Cargo.toml > "$META"

python3 - "$META" "$OUT" "$MOQ" "$SHIFT" << 'PY'
import json, sys
from pathlib import Path
meta = json.loads(Path(sys.argv[1]).read_text())
out = Path(sys.argv[2])
moq = Path(sys.argv[3]).resolve()
shift = Path(sys.argv[4]).resolve()
names = [
    "hang","kio","kio-macros","moq-auth","moq-congestion","moq-crypto","moq-json",
    "moq-loc","moq-msf","moq-mux","moq-net","moq-pattern","moq-quic","moq-relay",
    "moq-sock","moq-stats","moq-tokio","moq-uring","qmux",
]
live = {
    "iroh-live","iroh-live-node","moq-ext-access","moq-ext-adaptive",
    "moq-ext-json","moq-transport-iroh",
}
by = {}
for pkg in meta["packages"]:
    by.setdefault(pkg["name"], []).append(pkg)

rows = []
for name in names:
    pkgs = by.get(name, [])
    if len(pkgs) != 1:
        raise SystemExit(f"{name}: {len(pkgs)} identities")
    pkg = pkgs[0]
    src = pkg.get("manifest_path") or ""
    root = Path(src).resolve().parent
    if moq not in root.parents and root != moq:
        raise SystemExit(f"{name} is not on the patched tree: {src}")
    rel = root.relative_to(moq).as_posix()
    ident = pkg.get("id", "")
    if "github.com/moq-dev/moq" in ident or "git+" in (pkg.get("source") or ""):
        raise SystemExit(f"{name} still has a git identity: {ident}")
    rows.append({
        "name": name,
        "version": pkg["version"],
        "source": "patched-tree",
        "manifest": f"{rel}/Cargo.toml",
    })

webrtc = by.get("moq-webrtc", [])
if len(webrtc) != 1:
    raise SystemExit(f"moq-webrtc identities: {len(webrtc)}")
wsrc = Path(webrtc[0]["manifest_path"]).resolve()
if "vendor/moq-webrtc" not in wsrc.as_posix():
    raise SystemExit(f"moq-webrtc is not the vendor tree: {wsrc}")
rows.append({
    "name": "moq-webrtc",
    "version": webrtc[0]["version"],
    "source": "vendor",
    "manifest": "native/vendor/moq-webrtc/Cargo.toml",
})

for name in sorted(live):
    pkgs = by.get(name, [])
    if len(pkgs) != 1:
        raise SystemExit(f"{name}: {len(pkgs)} identities")
    src = pkgs[0].get("source") or ""
    if "747b1bd" not in src:
        raise SystemExit(f"{name} source is not iroh-live 747b1bd: {src}")
    rows.append({
        "name": name,
        "version": pkgs[0]["version"],
        "source": "git",
        "rev": "747b1bd0567d2f6b019a89633c04e6561ccac460",
    })

iroh = by.get("iroh", [])
if len(iroh) != 1:
    raise SystemExit(f"iroh identities: {len(iroh)}")
if iroh[0]["version"] != "1.5.0":
    raise SystemExit(f"resolved iroh is {iroh[0]['version']}, want 1.5.0")
src = iroh[0].get("source") or ""
if not src.startswith("registry+"):
    raise SystemExit(f"iroh source is not the registry: {src}")
rows.append({"name": "iroh", "version": "1.5.0", "source": "registry"})

# No remaining moq-dev/moq git source in the resolve.
for pkg in meta["packages"]:
    blob = f"{pkg.get('source') or ''} {pkg.get('id') or ''}"
    if "github.com/moq-dev/moq" in blob:
        raise SystemExit(f"git moq identity survived: {pkg['name']} {blob}")

record = {
    "packages": rows,
    "note": "Paths are relative to the patched public tree or the repo. No absolute author paths.",
}
out.write_text(json.dumps(record, indent=2) + "\n")
print(f"GRAPH names={len(names)} iroh=1.5.0 webrtc=vendor live=747b1bd")
PY
rm -f "$META"
echo "CONSUMER_SCRATCH=$SHIFT"
