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
EXPECT_MOQ_TREE=${EXPECT_MOQ_TREE:?declared moq write-tree}
EXPECT_RELAY_TREE=51a6594330b1fbf7076765d48fa18217f3d53d8b
EXPECT_VENDOR_TREE=3ec96c5de36872960ab1a8e8263a0d2cb631e83a
EXPECT_LOCK_SHA=449efdac5ac45397673ec036ab21a30cd88d659f93306bcc3af21ecc580803bd
ROOT=$(cd "$(dirname "$0")" && pwd)
LOCK_FILE="$ROOT/consumer.lock"

git_prefix_tree() {
  local dir=$1
  local top prefix
  top=$(git -C "$dir" rev-parse --show-toplevel)
  prefix=$(git -C "$dir" rev-parse --show-prefix)
  prefix=${prefix%/}
  if [ -z "$prefix" ]; then
    git -C "$dir" rev-parse 'HEAD^{tree}'
  else
    git -C "$top" rev-parse "HEAD:$prefix"
  fi
}

moq_tree=$(git -C "$MOQ" write-tree)
if [ "$moq_tree" != "$EXPECT_MOQ_TREE" ]; then
  echo "moq tree $moq_tree is not $EXPECT_MOQ_TREE" >&2
  exit 1
fi
relay_tree=$(git_prefix_tree "$RELAY")
if [ "$relay_tree" != "$EXPECT_RELAY_TREE" ]; then
  echo "relay tree $relay_tree is not $EXPECT_RELAY_TREE" >&2
  exit 1
fi
vendor_tree=$(git_prefix_tree "$VENDOR")
if [ "$vendor_tree" != "$EXPECT_VENDOR_TREE" ]; then
  echo "vendor tree $vendor_tree is not $EXPECT_VENDOR_TREE" >&2
  exit 1
fi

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
LOCKED=()
if [ -f "$LOCK_FILE" ]; then
  cp -f "$LOCK_FILE" Cargo.lock
  LOCKED=(--locked)
fi
META=$(mktemp)
CARGO_BUILD_JOBS=1 cargo metadata --format-version 1 \
  "${LOCKED[@]}" \
  --filter-platform x86_64-unknown-linux-gnu \
  --manifest-path Cargo.toml > "$META"
lock_sha=$(sha256sum Cargo.lock | awk '{print $1}')
if [ "$lock_sha" != "$EXPECT_LOCK_SHA" ]; then
  echo "scratch lock $lock_sha is not $EXPECT_LOCK_SHA" >&2
  exit 1
fi
cp -f Cargo.lock "$LOCK_FILE"
if [ ${#LOCKED[@]} -eq 0 ]; then
  CARGO_BUILD_JOBS=1 cargo metadata --format-version 1 --locked \
    --filter-platform x86_64-unknown-linux-gnu \
    --manifest-path Cargo.toml >/dev/null
fi

python3 - "$META" "$OUT" "$MOQ" "$SHIFT" "$moq_tree" "$relay_tree" "$vendor_tree" "$lock_sha" << 'PY'
import json, sys
from pathlib import Path
meta = json.loads(Path(sys.argv[1]).read_text())
out = Path(sys.argv[2])
moq = Path(sys.argv[3]).resolve()
shift = Path(sys.argv[4]).resolve()
moq_tree, relay_tree, vendor_tree, lock_sha = sys.argv[5:9]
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

def norm_id(ident, where):
    if "file://" not in ident:
        return ident
    suffix = ident.split("#", 1)[1] if "#" in ident else ""
    if where == "patched-tree":
        loc = ident.split("file://", 1)[1].split("#", 1)[0]
        marker = "/rs/"
        at = loc.find(marker)
        if at < 0:
            raise SystemExit(f"patched id is not under rs/: {ident}")
        label = "moq-tree/" + loc[at + 1:]
    elif where == "vendor":
        label = "vendor/native/vendor/moq-webrtc"
    elif where == "consumer":
        label = "consumer/native/mjolnir_relay"
    else:
        raise SystemExit(f"absolute id outside declared trees: {ident}")
    body = "path+file://" + label
    return f"{body}#{suffix}" if suffix else body

resolved = []
for pkg in sorted(meta["packages"], key=lambda item: item["name"]):
    manifest = Path(pkg.get("manifest_path") or "")
    try:
        rel = manifest.resolve().relative_to(moq).as_posix()
        where = "patched-tree"
    except ValueError:
        text = manifest.as_posix()
        if "vendor/moq-webrtc" in text:
            rel = "native/vendor/moq-webrtc/Cargo.toml"
            where = "vendor"
        elif text.endswith("mjolnir_relay/Cargo.toml") or "/mjolnir_relay/" in text:
            rel = "native/mjolnir_relay/Cargo.toml"
            where = "consumer"
        else:
            rel = ""
            where = "external"
    source = pkg.get("source") or ""
    ident = pkg.get("id") or ""
    resolved.append({
        "name": pkg["name"],
        "version": pkg["version"],
        "id": norm_id(ident, where),
        "source": source,
        "where": where,
        "manifest": rel,
    })

record = {
    "moq_tree": moq_tree,
    "relay_tree": relay_tree,
    "vendor_tree": vendor_tree,
    "lock_sha256": lock_sha,
    "packages": rows,
    "resolved": resolved,
    "note": "Paths are relative to the patched public tree or the repo. No absolute author paths.",
}
out.write_text(json.dumps(record, indent=2) + "\n")
print(f"GRAPH names={len(names)} iroh=1.5.0 webrtc=vendor live=747b1bd")
PY
rm -f "$META"
echo "CONSUMER_SCRATCH=$SHIFT"
