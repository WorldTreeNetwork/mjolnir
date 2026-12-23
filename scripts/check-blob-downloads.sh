#!/usr/bin/env bash
# Deterministic qualification only. No B2 calls, published keys or deployment.
set -euo pipefail

repo=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)
cd "$repo/native"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$repo/native/target/blob-checks}"
export CARGO_PROFILE_TEST_DEBUG=0 CARGO_PROFILE_DEV_DEBUG=0
export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-3}"
unset BLOB_DOOR_B2_TEST BLOB_DOOR_B2_LARGE MJOLNIR_COLD_B2_SEED MJOLNIR_COLD_B2_READ
unset B2_APPLICATION_KEY B2_KEY_ID B2_ENDPOINT B2_BUCKET B2_REGION

# A command-line list is useful for iterating on one workspace.
if (( $# == 0 )); then
  set -- blob_conformance mjolnir_blob_{transfer,sink,http,publication,resolver,cli,door,catalog,public_read,managed,publish,auth,ledger,mesh,erasure,share,private,reclaim,replica}
fi
for crate in "$@"; do
  case "$crate" in
    blob_conformance|mjolnir_blob_[a-z]*) ;;
    *) echo "Expected a blob crate name, got $crate" >&2; exit 2 ;;
  esac
  [[ "$crate" != */* && -f "$crate/Cargo.toml" ]] || exit 2
  echo "Checking $crate"
  (
    cd "$crate"
    cargo fmt --check
    cargo clippy --locked --offline --all-targets -- -D warnings
    cargo test --locked --offline
    case "$crate" in
      mjolnir_blob_share|mjolnir_blob_private|mjolnir_blob_auth) feature=qualification ;;
      mjolnir_blob_cli) feature=mesh ;;
      mjolnir_blob_replica) feature=http ;;
      *) feature= ;;
    esac
    if [[ -n "$feature" ]]; then
      cargo clippy --locked --offline --features "$feature" --all-targets -- -D warnings
      if [[ $crate == mjolnir_blob_replica ]]; then
        cargo test --locked --offline --features http --test http
      else
        cargo test --locked --offline --features "$feature"
      fi
    fi
  )
done

# Real process boundary. Use debug binaries to reuse the test dependency graph.
for crate in mjolnir_blob_cli mjolnir_blob_publish; do
  cargo build --offline --locked --manifest-path "$crate/Cargo.toml"
done
export MJOLNIR_BLOB_CLI="$CARGO_TARGET_DIR/debug/mjolnir-blob"
export MJOLNIR_BLOB_PUBLISH="$CARGO_TARGET_DIR/debug/mjolnir-blob-publish"
cargo test --offline --locked -p mjolnir-blob-door --test proof_stream -- --ignored --exact real_cli_across_gateway
cargo test --offline --locked --manifest-path mjolnir_blob_managed/Cargo.toml --test publication -- --include-ignored
