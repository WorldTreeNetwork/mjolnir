#!/usr/bin/env bash
# Compile native artifacts in a staged tree; never starts the controller.
# Object caches live in MJOLNIR_CARGO_CACHE (one directory per kind), outside
# the release tree. Release binaries are copies, never hardlinks.
set -euo pipefail
ROOT="${1:?release source root required}"
KIND="${2:?agent, blob, aie, gateway or relay required}"
shift 2
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
export PATH=/root/.local/bin:/root/.cargo/bin:$PATH
# Limit concurrent rustc/linker memory as well as the containing systemd unit.
export CARGO_BUILD_JOBS=1
cd "$ROOT"

CACHE="$(python3 "$HERE/release_control.py" cargo-cache "$KIND")"
case "$CACHE" in
    "$ROOT"|"$ROOT"/*)
        echo "cargo cache must stay outside the release tree: $CACHE" >&2
        exit 1
        ;;
esac
export CARGO_TARGET_DIR="$CACHE"

lockdir="$CACHE.lockdir"
acquired=0
for _ in $(seq 1 600); do
    if mkdir "$lockdir" 2>/dev/null; then
        echo $$ > "$lockdir/pid"
        acquired=1
        break
    fi
    holder="$(cat "$lockdir/pid" 2>/dev/null || true)"
    if [[ -n "$holder" ]] && ! kill -0 "$holder" 2>/dev/null; then
        rm -rf "$lockdir"
        continue
    fi
    sleep 1
done
if [[ "$acquired" != 1 ]]; then
    echo "cargo cache lock held: $lockdir" >&2
    exit 1
fi
trap 'rm -rf "$lockdir"' EXIT

publish() {
    local src="$1" dest="$2"
    if [[ -f "$src" ]]; then
        python3 "$HERE/release_control.py" publish "$src" "$dest"
    fi
}

case "$KIND" in
    agent)
        mise exec -- bash scripts/build-guest-agent.sh "$@"
        publish "$CARGO_TARGET_DIR/x86_64-unknown-linux-musl/release/mjolnir-agent" \
            "$ROOT/native/target/x86_64-unknown-linux-musl/release/mjolnir-agent"
        ;;
    blob)
        (cd native && mise exec -- cargo build -p mjolnir-blob-door --release --locked)
        publish "$CARGO_TARGET_DIR/release/mjolnir-blob-door" "$ROOT/native/target/release/mjolnir-blob-door"
        publish "$CARGO_TARGET_DIR/release/mjolnir-b3" "$ROOT/native/target/release/mjolnir-b3"
        ;;
    aie)
        (cd native && mise exec -- cargo build -p mjolnir-aie-sidecar --release --locked)
        publish "$CARGO_TARGET_DIR/release/mjolnir-aie" "$ROOT/native/target/release/mjolnir-aie"
        ;;
    gateway)
        (cd native/mjolnir_gateway && mise exec -- cargo build --release --locked)
        publish "$CARGO_TARGET_DIR/release/mjolnir-gateway" "$ROOT/native/target/release/mjolnir-gateway"
        ;;
    relay)
        cd native/mjolnir_relay
        # The host's default toolchain can be older than the relay needs, and mise
        # pins RUSTUP_TOOLCHAIN, which outranks rust-toolchain.toml. Select the
        # relay's own toolchain here and leave the host default alone.
        RELAY_RUST="$(sed -n 's/^channel *= *"\(.*\)"/\1/p' rust-toolchain.toml)"
        [[ -n "$RELAY_RUST" ]] || { echo 'relay: no channel in rust-toolchain.toml' >&2; exit 1; }
        rustup toolchain install "$RELAY_RUST" --profile minimal
        # Cargo resolves the path patch as soon as it reads the manifest.
        # A build.rs hook would run after that failure.
        bash "$ROOT/native/mjolnir_relay/moq-carry.sh"
        mise exec -- env RUSTUP_TOOLCHAIN="$RELAY_RUST" cargo build --release --locked
        publish "$CARGO_TARGET_DIR/release/mjolnir-relay" \
            "$ROOT/native/mjolnir_relay/target/release/mjolnir-relay"
        ;;
    *) echo "Unknown native build: $KIND" >&2; exit 1 ;;
esac
