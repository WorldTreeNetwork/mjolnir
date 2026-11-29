#!/bin/bash
# Product edge + disposable product relay + Mint.issue open root.
# Does not use the spike edge or the spike mint. No auth bypass.
set -euo pipefail
hw=$(cd "$(dirname "$0")" && pwd)
P=${P:-/tmp/mj131-product}
BIN=${BIN:-/tmp/mj131-target/debug}
PIN_JS=${MOQ_PIN_JS:-$HOME/.cargo/git/checkouts/moq-71b39088639cef96/4a6f522/js}
ROOM=${ROOM:-cam}
EDGE_PORT=${EDGE_PORT:-18471}
RELAY_PORT=${RELAY_PORT:-19471}
# Rustls treats a numeric host as an IP name. cert_usable wants that same
# host string as a DNS SAN. A non-numeric name satisfies both.
RELAY_HOST=${RELAY_HOST:-mj131-proof.test}
mkdir -p "$P/tls" "$P/state" "$P/keys" "$P/mint"
# A rerun leaves the verify-set directory root-owned. That is the product check.
if [ -O "$P/keys" ]; then chmod 755 "$P/keys"; fi
EV=$hw/../logs
mkdir -p "$EV"
exec > >(tee "$EV/hang-watch-13.1-product.log") 2>&1
echo "date=$(date -u +%FT%TZ) rustc=$(rustc --version) src=${SRC_SHA:-unknown}"
sha256sum "$BIN/mjolnir-edge" "$BIN/mjolnir-relay"
(cd "$hw" && sha256sum package.json vite.config.ts index.html main.ts watch.mjs fingerprint.py run-product.sh)

if [ ! -s "$P/mint/current.jwk" ]; then
  "$BIN/mjolnir-relay" --write-mint-key "$P/mint/current.jwk" spike-open > "$P/keys/relay-keys.json"
  chmod 600 "$P/mint/current.jwk"
fi
# Product edge and relay refuse a verify set that is not root-owned.
sudo chown root:root "$P/keys" "$P/keys/relay-keys.json"
sudo chmod 755 "$P/keys"
sudo chmod 644 "$P/keys/relay-keys.json"

if [ ! -s "$P/tls/cert.pem" ]; then
  # WebTransport serverCertificateHashes accepts ECDSA P-256 leaves only, for at most 14 days.
  openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:prime256v1 -nodes \
    -keyout "$P/tls/key.pem" -out "$P/tls/cert.pem" -days 12 \
    -subj "/CN=${RELAY_HOST}" \
    -addext "subjectAltName=DNS:${RELAY_HOST},IP:127.0.0.1" \
    -addext "basicConstraints=critical,CA:FALSE" \
    -addext "keyUsage=critical,digitalSignature" \
    -addext "extendedKeyUsage=serverAuth"
  chmod 600 "$P/tls/key.pem"
fi
python3 - <<PY
import hashlib, pathlib
pem = pathlib.Path("$P/tls/cert.pem").read_text()
body = pem.split("-----BEGIN CERTIFICATE-----",1)[1].split("-----END CERTIFICATE-----",1)[0]
der = __import__("base64").b64decode("".join(body.split()))
print("cert_sha256", hashlib.sha256(der).hexdigest())
PY

cat > "$P/relay.env" <<ENV
MJOLNIR_RELAY_ENABLED=true
MJOLNIR_RELAY_HOST=127.0.0.1
MJOLNIR_RELAY_TOKEN_MAX_TTL=3600
ENV
SUB=$(python3 -c 'print("09"*32)')
cat > "$P/mint.exs" <<'EXS'
owner = System.fetch_env!("MINT_SUB")
key = System.fetch_env!("MINT_KEY")
env = System.fetch_env!("MINT_ENV")
out = System.fetch_env!("MINT_OUT")
room = System.fetch_env!("MINT_ROOM")
caller = %{kind: :user, scopes: "relay:join", sub: owner}
opts = [key_path: key, env_path: env, uid: 1000]
case Mjolnir.Relay.Mint.issue(caller, room, "alice", %{"kind" => "open", "ttl" => 600}, opts) do
  {:ok, minted} ->
    File.write!(Path.join(out, "alice.tok"), minted.token)
    File.write!(Path.join(out, "alice.meta"), [
      minted.root,
      minted.publish,
      minted.subscribe,
      minted.kind,
      Integer.to_string(minted.expires)
    ] |> Enum.join("\n"))
    IO.puts("root_len=#{String.length(minted.root)} kind=#{minted.kind} publish=#{minted.publish}")
  other ->
    IO.inspect(other)
    System.halt(1)
end
EXS
SRC=${SRC:-/tmp/mj131-src}
(cd "$SRC" && PATH="$HOME/.local/share/mise/shims:$PATH" \
  MINT_SUB="$SUB" MINT_KEY="$P/mint/current.jwk" MINT_ENV="$P/relay.env" MINT_OUT="$P" MINT_ROOM="$ROOM" \
  mix run --no-start --no-deps-check "$P/mint.exs")
echo "meta:"
cat "$P/alice.meta"
ROOT=$(head -1 "$P/alice.meta")

if ! grep -q "[[:space:]]${RELAY_HOST}\([[:space:]]\|$\)" /etc/hosts; then
  echo "127.0.0.1 ${RELAY_HOST} # mj131-product" | sudo tee -a /etc/hosts >/dev/null
fi
trap 'sudo sed -i "/[[:space:]]${RELAY_HOST} # mj131-product$/d" /etc/hosts 2>/dev/null || true' EXIT
export MJOLNIR_RELAY_HOST=$RELAY_HOST
export MJOLNIR_RELAY_BIND=127.0.0.1:$RELAY_PORT
export MJOLNIR_RELAY_TLS_DIR=$P/tls
export MJOLNIR_RELAY_KEYS=$P/keys/relay-keys.json
export MJOLNIR_RELAY_KEYS_ACTIVE=$P/keys.active
export MJOLNIR_RELAY_STATE_DIR=$P/state
export MJOLNIR_RELAY_LOCATOR=$P/locator.json
export MJOLNIR_RELAY_TOKEN_MAX_TTL=3600
"$BIN/mjolnir-relay" > "$P/relay.log" 2>&1 &
echo $! > "$P/relay.pid"
export MJOLNIR_EDGE_KEYS=$P/keys/relay-keys.json
export MJOLNIR_EDGE_RELAY=https://$RELAY_HOST:$RELAY_PORT
export MJOLNIR_EDGE_TLS_ROOT=$P/tls/cert.pem
export MJOLNIR_EDGE_BIND=127.0.0.1:$EDGE_PORT
export MJOLNIR_EDGE_MEDIA=127.0.0.1:0
export MJOLNIR_EDGE_ORIGINS=http://127.0.0.1:18126
export MJOLNIR_EDGE_MAX_TTL=3600
"$BIN/mjolnir-edge" > "$P/edge.log" 2>&1 &
echo $! > "$P/edge.pid"
for _ in $(seq 1 50); do grep -q "edge admission listening" "$P/edge.log" && break; sleep 0.2; done
grep -q "edge admission listening" "$P/edge.log"
echo "$RELAY_PORT" > "$P/relay.port"
# fingerprint server expects relay.txt as host:port and relay.pem
echo "127.0.0.1:$RELAY_PORT" > "$P/relay.txt"
cp "$P/tls/cert.pem" "$P/relay.pem"
python3 "$hw/fingerprint.py" "$P" > "$P/fp.log" 2>&1 &
echo $! > "$P/fp.pid"

python3 -m http.server 18126 --bind 127.0.0.1 --directory "$SRC/openspec/changes/add-edge-keyframes/harness/pages" > "$P/pages.log" 2>&1 &
echo $! > "$P/pages.pid"

if [ ! -s "$P/alice.y4m" ]; then
  ffmpeg -hide_banner -loglevel error -y -f lavfi -i "testsrc2=size=1280x720:rate=30" -t 4 -pix_fmt yuv420p "$P/alice.y4m"
  ffmpeg -hide_banner -loglevel error -y -f lavfi -i "sine=frequency=440:sample_rate=48000" -t 10 -ac 1 "$P/alice.wav"
fi
if [ ! -d /tmp/mjolnir-hang-pw/node_modules/playwright ]; then
  mkdir -p /tmp/mjolnir-hang-pw
  (cd /tmp/mjolnir-hang-pw && npm init -y >/dev/null && npm install --no-fund --no-audit --ignore-scripts playwright@1.49.1)
fi
export MOQ_PIN_JS=$PIN_JS
# The pin worklet plugin imports vite and rolldown from its own directory.
rm -rf "$PIN_JS/common/node_modules" "$PIN_JS/node_modules"
ln -sfn /tmp/mj131-linux/node_modules "$PIN_JS/common/node_modules"
ln -sfn /tmp/mj131-linux/node_modules "$PIN_JS/node_modules"
if [ ! -e "$hw/node_modules/vite" ]; then
  ln -sfn /tmp/mj131-linux/node_modules "$hw/node_modules"
fi
VITE_BIN=${VITE_BIN:-/tmp/mj131-linux/node_modules/.bin/vite}
(cd "$hw" && "$VITE_BIN" --host 127.0.0.1 --port 18125 --strictPort) > "$P/vite.log" 2>&1 &
echo $! > "$P/vite.pid"
for _ in $(seq 1 40); do curl -sf -o /dev/null http://127.0.0.1:18125/ && break; sleep 0.25; done
curl -sf -o /dev/null http://127.0.0.1:18125/ || { echo vite_down; tail -40 "$P/vite.log"; exit 1; }

export P EDGE=http://127.0.0.1:$EDGE_PORT PAGES=http://127.0.0.1:18126
export WATCH=http://127.0.0.1:18125 ROOT="$ROOT" ROOM=$ROOM
export RELAY_HOST
export CHROMIUM_BIN=${CHROMIUM_BIN:-/usr/bin/chromium}
export BROWSER_NAME=${BROWSER_NAME:-chromium}
cleanup() {
  for f in edge relay fp pages vite; do
    [ -f "$P/$f.pid" ] && kill "$(cat "$P/$f.pid")" 2>/dev/null || true
  done
  sudo sed -i "/[[:space:]]${RELAY_HOST} # mj131-product$/d" /etc/hosts 2>/dev/null || true
}
trap cleanup EXIT
for vc in VP8 H264; do
  echo "=== $vc ==="
  node "$hw/watch.mjs" "$vc" || echo "codec $vc exit=$?"
done
echo done
python3 - <<'PY'
import pathlib,re
p=pathlib.Path("/tmp/mj131-product/edge.log")
text=p.read_text(errors="replace") if p.exists() else ""
text=re.sub(r"eyJ[A-Za-z0-9_-]+\.[A-Za-z0-9_-]+\.[A-Za-z0-9_-]+","[jwt]",text)
print(text[-2000:])
PY
