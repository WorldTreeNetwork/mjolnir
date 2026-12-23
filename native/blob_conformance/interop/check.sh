#!/bin/sh
# Run against local checkouts without adding private repos to the build graph.
set -eu
here=$(cd "$(dirname "$0")" && pwd -P)
: "${HYDRATE_DIR:?provide the Hydrate checkout}"
: "${RECRYPT_DIR:?provide the Recrypt checkout}"
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
mkdir -p "$work/src"
ln -s "$(cd "$HYDRATE_DIR" && pwd -P)/src/hash.rs" "$work/src/hydrate_hash.rs"
ln -s "$(cd "$RECRYPT_DIR" && pwd -P)" "$work/recrypt"
ln -s "$(cd "$here/.." && pwd -P)" "$work/conformance"
cp "$here/stored_bytes.rs" "$work/src/main.rs"
cat >"$work/Cargo.toml" <<'TOML'
[package]
name="stored-byte-check"
version="0.0.1"
edition="2021"
[dependencies]
anyhow="1"
blake3="1"
bs58="0.5"
bao-tree="=0.16.1"
serde={version="1",features=["derive"]}
tokio={version="1",features=["full"]}
tempfile="3"
recrypt-core={path="recrypt/crates/recrypt-core",default-features=false}
mjolnir-blob-conformance={path="conformance"}
TOML
cargo run --manifest-path "$work/Cargo.toml"
