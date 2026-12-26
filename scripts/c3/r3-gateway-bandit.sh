#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-or-later
# add-call-e2ee C3 runtime packet R3: the real mjolnir-gateway (accepted unix/TLS interface,
# GATEWAY-UNIX.md, review 5c0ab311) in front of the real Bandit call ingress.
#
#   scripts/c3/r3-gateway-bandit.sh build OUT [REV]   # unprivileged: build + hash + crate tests
#   sudo env PATH="$PATH" MIX_HOME="$HOME/.mix" scripts/c3/r3-gateway-bandit.sh run OUT
#
# build: exports the gateway source of REV (default HEAD) with `git archive` (no worktree, no
#   checkout change), refuses unless its tree and Cargo.lock equal the accepted ones, builds the
#   release binary and the crate's test binaries with --locked, runs the accepted crate evidence
#   (`--lib unix_` and the `gateway_ingress` bin tests), and writes OUT/receipt.txt with every hash.
# run (Linux, root): re-hashes the binary against the receipt; makes a private tree under /var/tmp;
#   creates a seven-day private CA and a leaf pair for call.example.test; then in a NEW mount + network
#   namespace (loopback only, so the gateway's Iroh endpoint cannot reach the internet; tmpfs over
#   /tmp so the test app's fixed /tmp/mjolnir-test paths are private) runs
#   test/mjolnir/call_ingress_gateway_test.exs with the gateway as numeric uid/gid R3_GW_UID
#   (default 61001) via setpriv. No account, service, firewall, DNS or certificate store is touched.
# Every stage has a deadline. Logs are sanitized (<repo>, <tmp>, <home>) and end in rc=.
set -euo pipefail

# Pins moved 2026-12-26 to the gateway on main at dc784196. The tree accepted in review 5c0ab311 was
# d14eac00 with lock 7c465016 (the 2026-12-15 runs). Since then 7748f64d stamps X-Forwarded-For on
# the first request of every route, the unix call route included. Moving a pin is not a review.
EXPECT_TREE="${R3_EXPECT_GATEWAY_TREE:-03a379bd1005bb0a31867ccf8f5594f7ddb0d0c8}"
EXPECT_LOCK="${R3_EXPECT_CARGO_LOCK:-2aefd1bfe89ee9ee6e6bd3a511399cec9116689c}"
SPIKE=openspec/changes/add-call-e2ee/spikes/c3-ingress/gateway_ingress_tests.rs
REPO="$(cd "$(dirname "$0")/../.." && pwd)"
mode="${1:?usage: r3-gateway-bandit.sh build|run OUT [REV]}"
OUT="${2:?OUT directory required}"
mkdir -p "$OUT"
OUT="$(cd "$OUT" && pwd)"
WORK=""

sanitize() {
  local s=(-e "s#${REPO}#<repo>#g" -e "s#${HOME:-/nonexistent}#<home>#g")
  [ -n "$WORK" ] && s+=(-e "s#${WORK}#<tmp>#g")
  sed "${s[@]}"
}
sha() { sha256sum "$1" | cut -d' ' -f1; }

if [ "$mode" = build ]; then
  REV="$(git -C "$REPO" rev-parse "${3:-HEAD}^{commit}")"
  tree="$(git -C "$REPO" rev-parse "$REV:native/mjolnir_gateway")"
  lock="$(git -C "$REPO" rev-parse "$REV:native/Cargo.lock")"
  [ "$tree" = "$EXPECT_TREE" ] || { echo "REFUSED: gateway tree $tree != accepted $EXPECT_TREE"; exit 3; }
  [ "$lock" = "$EXPECT_LOCK" ] || { echo "REFUSED: Cargo.lock $lock != accepted $EXPECT_LOCK"; exit 3; }
  SRC="$OUT/src"
  rm -rf "${SRC:?}"
  mkdir -p "$SRC"
  git -C "$REPO" archive "$REV" native "$SPIKE" | tar -x -C "$SRC"
  export CARGO_TARGET_DIR="$OUT/target" CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-2}"
  {
    echo "rev=$REV gateway_tree=$tree cargo_lock=$lock spike_blob=$(git -C "$REPO" rev-parse "$REV:$SPIKE")"
    rustc -V; cargo -V
    set +e
    timeout -k 30 5400 cargo build --locked --release -p mjolnir-gateway --bin mjolnir-gateway --manifest-path "$SRC/native/Cargo.toml"
    echo "build rc=$?"
    timeout -k 30 5400 cargo test --locked -p mjolnir-gateway --no-run --message-format=json \
      --manifest-path "$SRC/native/Cargo.toml" > "$OUT/test-artifacts.json"
    echo "test --no-run rc=$?"
    timeout -k 30 900 cargo test --locked -p mjolnir-gateway --lib unix_ --manifest-path "$SRC/native/Cargo.toml"
    echo "lib unix_ rc=$?"
    timeout -k 30 900 cargo test --locked -p mjolnir-gateway --bin mjolnir-gateway gateway_ingress --manifest-path "$SRC/native/Cargo.toml"
    echo "bin gateway_ingress rc=$?"
    set -e
  } 2>&1 | sanitize > "$OUT/build.log"
  cp "$CARGO_TARGET_DIR/release/mjolnir-gateway" "$OUT/mjolnir-gateway"
  {
    echo "rev=$REV"
    echo "gateway_tree=$tree"
    echo "cargo_lock=$lock"
    echo "gateway_ingress_tests_blob=$(git -C "$REPO" rev-parse "$REV:$SPIKE")"
    echo "rustc=$(rustc -V)"
    echo "cargo=$(cargo -V)"
    echo "release_binary_sha256=$(sha "$OUT/mjolnir-gateway")"
    # Cargo names each executable by its full path. Where it puts them depends on the cargo version
    # (deps/ or a build directory), and the library target is spelt mjolnir_gateway.
    python3 -I -c '
import json, sys
for line in open(sys.argv[1]):
    m = json.loads(line)
    if m.get("reason") == "compiler-artifact" and m.get("executable") and m["target"]["name"].replace("-", "_") == "mjolnir_gateway":
        print("test" if m["profile"]["test"] else "plain", m["target"]["kind"][0], m["executable"])
' "$OUT/test-artifacts.json" | while read -r profile kind exe; do
      echo "${profile}_binary_${kind}_sha256=$(sha "$exe") ($(basename "$exe"))"
    done
    grep -E '^(build|test --no-run|lib unix_|bin gateway_ingress) rc=' "$OUT/build.log"
  } > "$OUT/receipt.txt"
  cat "$OUT/receipt.txt"
  # Both test binaries whose results this receipt reports, each with a real digest.
  for kind in lib bin; do
    grep -qE "^test_binary_${kind}_sha256=[0-9a-f]{64} " "$OUT/receipt.txt" || { echo "INCOMPLETE RECEIPT: no $kind test binary digest"; exit 1; }
  done
  grep -q '^bin gateway_ingress rc=0$' "$OUT/build.log" && grep -q '^lib unix_ rc=0$' "$OUT/build.log"
  exit $?
fi

[ "$mode" = run ] || { echo "unknown mode $mode"; exit 2; }
[ "$(uname -s)" = Linux ] || { echo "R3 run needs Linux"; exit 2; }
[ "$(id -u)" = 0 ] || { echo "R3 run needs root (namespaces + setpriv)"; exit 2; }
for t in unshare setpriv ip openssl timeout mix getent sha256sum; do
  command -v "$t" > /dev/null || { echo "missing tool: $t"; exit 2; }
done
[ -s "$OUT/receipt.txt" ] && [ -x "$OUT/mjolnir-gateway" ] || { echo "run build first"; exit 2; }
want="$(sed -n 's/^release_binary_sha256=//p' "$OUT/receipt.txt" < /dev/null)"
[ -n "$want" ] && [ "$(sha "$OUT/mjolnir-gateway")" = "$want" ] || { echo "REFUSED: binary does not match receipt"; exit 3; }
for b in native/target/debug/mjolnir-b3 native/target/debug/mjolnir-biscuit; do
  [ -x "$REPO/$b" ] || { echo "prebuild $b as the normal user first (test_helper would build it as root)"; exit 2; }
done

GW_UID="${R3_GW_UID:-61001}"
GW_GID="${R3_GW_GID:-$GW_UID}"
if getent passwd "$GW_UID" > /dev/null || getent group "$GW_GID" > /dev/null; then
  echo "REFUSED: uid $GW_UID or gid $GW_GID is assigned on this host; pick unused numeric ids"; exit 3
fi

WORK="$(mktemp -d /var/tmp/c3-r3.XXXXXX)"
cleanup() {
  pkill -KILL -f "$WORK/bin/mjolnir-gateway" 2> /dev/null || true
  rm -rf "${WORK:?}"
}
trap cleanup EXIT
chmod 0755 "$WORK"
mkdir -m 0755 "$WORK/bin" "$WORK/tls" "$WORK/cases" "$WORK/_build" "$WORK/home"
install -m 0755 "$OUT/mjolnir-gateway" "$WORK/bin/mjolnir-gateway"
[ -d "$REPO/_build/test" ] && cp -a "$REPO/_build/test" "$WORK/_build/"
# A private CA signs the leaf. Erlang's ssl rejects a lone self-signed peer (selfsigned_peer)
# even when that certificate is the cacertfile, so the verifying client needs a real chain.
# Seven days, not one: the gateway refuses every handshake (TLS alert access_denied) once the
# certificate is within tls_expiry_fail_secs of expiry, and that default is 86400.
timeout 30 openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:P-256 -nodes -days 7 \
  -subj "/CN=c3-r3 test CA" -addext basicConstraints=critical,CA:TRUE \
  -addext keyUsage=critical,keyCertSign \
  -keyout "$WORK/tls/ca-key.pem" -out "$WORK/tls/ca.pem" 2> /dev/null
timeout 30 openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:P-256 -nodes -days 7 \
  -CA "$WORK/tls/ca.pem" -CAkey "$WORK/tls/ca-key.pem" \
  -subj /CN=call.example.test -addext subjectAltName=DNS:call.example.test \
  -addext basicConstraints=critical,CA:FALSE \
  -keyout "$WORK/tls/key.pem" -out "$WORK/tls/cert.pem" 2> /dev/null
rm -f "$WORK/tls/ca-key.pem"
# Ephemeral key for a fake name, deleted at exit; readable by the gateway uid.
chmod 0644 "$WORK/tls/key.pem" "$WORK/tls/cert.pem" "$WORK/tls/ca.pem"

export R3_GATEWAY_BIN="$WORK/bin/mjolnir-gateway" R3_WORK="$WORK/cases" \
  R3_CERT="$WORK/tls/cert.pem" R3_KEY="$WORK/tls/key.pem" R3_CA="$WORK/tls/ca.pem" R3_TLS_PORT=18443 R3_PLAIN_PORT=18080 \
  R3_GATEWAY_PREFIX="$(command -v setpriv) --reuid=$GW_UID --regid=$GW_GID --clear-groups --" \
  R3_GW_UID="$GW_UID" R3_SOCKET_GID="$GW_GID" MIX_BUILD_ROOT="$WORK/_build" MIX_ENV=test \
  HOME="$WORK/home" REPO
[ -n "${R3_PAGE_DIR:-}" ] && export R3_PAGE_DIR

set +e
timeout -k 15 900 unshare --mount --net --propagation private bash -euc '
  ip link set lo up
  mount -t tmpfs -o mode=1777 tmpfs /tmp
  if [ -d /var/lib/mjolnir/btrfs-test ]; then mount -t tmpfs -o mode=0755 tmpfs /var/lib/mjolnir/btrfs-test; fi
  echo "netns: $(ip -o link show | wc -l) link(s); default route: $(ip route show default | wc -l)"
  [ "$(ip route show default | wc -l)" = 0 ] || { echo "REFUSED: namespace has a default route"; exit 4; }
  cd "$REPO"
  exec mix test test/mjolnir/call_ingress_gateway_test.exs --include gateway_integration --trace
' 2>&1 | sanitize | tee "$OUT/r3-run.log"
rc=${PIPESTATUS[0]}
set -e
echo "rc=$rc" | tee -a "$OUT/r3-run.log"
cp "$OUT/r3-run.log" "$OUT/r3-run.txt" # the same sanitized log under a name Git tracks
exit "$rc"
