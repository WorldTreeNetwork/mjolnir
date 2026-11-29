#!/bin/bash
# Proven Hang WHIP + separate reader token, then the native hog.
# Refuses while /tmp/mj132-slot-held exists. Does not rebuild the edge.
# Runnable when the slot is free:
#   RUN=1 bash openspec/changes/add-edge-keyframes/harness/overcap/run-hang-overcap.sh
set -euo pipefail
if [ "${RUN:-}" != "1" ]; then
  echo "refusing: set RUN=1 on the Framework host after the slot is released"
  exit 2
fi
if [ -f /tmp/mj132-slot-held ]; then
  echo "slot held"
  exit 3
fi
EDGE_BIN=${EDGE_BIN:-/tmp/mj132-target/release/mjolnir-edge}
RELAY_BIN=${RELAY_BIN:-/tmp/mj132-target/release/mjolnir-relay}
HOG_BIN=${HOG_BIN:-/tmp/mj134-overcap-target/release/overcap-publisher}
SRC=${SRC:-/tmp/mj132-src}
expect=ce5ec678f24f8eacd9264401f348e8c82812d4ce65baca11c61ca57612d49ddf
got=$(sha256sum "$EDGE_BIN" | awk 'NR==1 { print $1 }')
[ "$got" = "$expect" ]
P=${P:-/tmp/mj134-hang}
HOST=${HOST:-mj134-hang.test}
EDGE_PORT=${EDGE_PORT:-18486}
RELAY_PORT=${RELAY_PORT:-19486}
MEDIA_PORT=${MEDIA_PORT:-24716}
HW=$SRC/openspec/changes/add-edge-keyframes/harness/hang-watch
rm -f /tmp/mj132-slot-released
echo "held $(date -u +%FT%TZ) hang-overcap" > /tmp/mj132-slot-held
mkdir -p "$P/tls" "$P/state" "$P/keys" "$P/mint" "$P/out"
release_slot() {
  mkdir -p /tmp/mj134-hang-keep
  python3 - <<'PY' || true
import pathlib, re
src = pathlib.Path("/tmp/mj134-hang")
dst = pathlib.Path("/tmp/mj134-hang-keep")
dst.mkdir(exist_ok=True)
redact = re.compile(r"eyJ[A-Za-z0-9_\-]+")
names = ["edge.log", "relay.log", "out/hang.out", "out/hang.err", "vite.log", "fp.log", "pages.log"]
for name in names:
    path = src / name
    if path.is_file():
        text = redact.sub("[redacted]", path.read_text(errors="replace"))
        (dst / path.name).write_text(text)
PY
  if [ -f "$P/node.pid" ]; then
    np=$(cat "$P/node.pid")
    kill -TERM -"$np" 2>/dev/null || kill "$np" 2>/dev/null || true
    sleep 0.3
    kill -KILL -"$np" 2>/dev/null || true
  fi
  for f in edge relay pages vite fp; do
    if [ -f "$P/$f.pid" ]; then
      pid=$(cat "$P/$f.pid")
      kill "$pid" 2>/dev/null || true
      sleep 0.2
      kill -9 "$pid" 2>/dev/null || true
    fi
  done
  sudo -n sed -i "/[[:space:]]${HOST} # mj134-hang$/d" /etc/hosts 2>/dev/null || true
  sudo -n rm -rf "$P" || true
  rm -f /tmp/mj132-slot-held
  echo "released $(date -u +%FT%TZ) hang-overcap" > /tmp/mj132-slot-released
}
trap release_slot EXIT TERM INT
if [ ! -s "$P/mint/current.jwk" ]; then
  "$RELAY_BIN" --write-mint-key "$P/mint/current.jwk" hang-overcap > "$P/keys/relay-keys.json"
  chmod 600 "$P/mint/current.jwk"
fi
sudo -n chown root:root "$P/keys" "$P/keys/relay-keys.json"
sudo -n chmod 755 "$P/keys"
sudo -n chmod 644 "$P/keys/relay-keys.json"
sudo -n chown 1000:1000 "$P/mint/current.jwk"
sudo -n chmod 600 "$P/mint/current.jwk"
if [ ! -s "$P/tls/cert.pem" ]; then
  openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:prime256v1 -nodes \
    -keyout "$P/tls/key.pem" -out "$P/tls/cert.pem" -days 12 \
    -subj "/CN=${HOST}" \
    -addext "subjectAltName=DNS:${HOST},IP:127.0.0.1" \
    -addext "basicConstraints=critical,CA:FALSE" \
    -addext "keyUsage=critical,digitalSignature" \
    -addext "extendedKeyUsage=serverAuth"
  chmod 600 "$P/tls/key.pem"
fi
printf '%s\n' 'MJOLNIR_RELAY_ENABLED=true' 'MJOLNIR_RELAY_HOST=127.0.0.1' 'MJOLNIR_RELAY_TOKEN_MAX_TTL=3600' > "$P/relay.env"
SUB=$(python3 -c 'print("09"*32)')
cat > "$P/mint.exs" <<'EXS'
owner = System.fetch_env!("MINT_SUB")
key = System.fetch_env!("MINT_KEY")
envp = System.fetch_env!("MINT_ENV")
out = System.fetch_env!("MINT_OUT")
room = System.fetch_env!("MINT_ROOM")
caller = %{kind: :user, scopes: "relay:join", sub: owner}
opts = [key_path: key, env_path: envp, uid: 1000]
Enum.each(["alice", "watch", "hog"], fn participant ->
  case Mjolnir.Relay.Mint.issue(caller, room, participant, %{"kind" => "open", "ttl" => 600}, opts) do
    {:ok, minted} ->
      File.write!(Path.join(out, participant <> ".tok"), minted.token)
      File.write!(Path.join(out, participant <> ".exp"), Integer.to_string(minted.expires))
      if participant == "alice", do: File.write!(Path.join(out, "root"), minted.root)
      IO.puts("participant=#{participant} kind=#{minted.kind} exp=#{minted.expires}")
    other ->
      IO.inspect(other)
      System.halt(1)
  end
end)
EXS
(cd "$SRC" && PATH="$HOME/.local/share/mise/shims:$PATH" MIX_OFFLINE=1 \
  MINT_SUB="$SUB" MINT_KEY="$P/mint/current.jwk" MINT_ENV="$P/relay.env" MINT_OUT="$P" MINT_ROOM=cam \
  mix run --no-start --no-deps-check "$P/mint.exs")
if ! grep -q "[[:space:]]${HOST}\([[:space:]]\|$\)" /etc/hosts; then
  echo "127.0.0.1 ${HOST} # mj134-hang" | sudo -n tee -a /etc/hosts >/dev/null
fi
export MJOLNIR_RELAY_HOST=$HOST MJOLNIR_RELAY_BIND=127.0.0.1:$RELAY_PORT
export MJOLNIR_RELAY_TLS_DIR=$P/tls MJOLNIR_RELAY_KEYS=$P/keys/relay-keys.json
export MJOLNIR_RELAY_KEYS_ACTIVE=$P/keys.active MJOLNIR_RELAY_STATE_DIR=$P/state
export MJOLNIR_RELAY_LOCATOR=$P/locator.json MJOLNIR_RELAY_TOKEN_MAX_TTL=3600
"$RELAY_BIN" > "$P/relay.log" 2>&1 &
echo $! > "$P/relay.pid"
echo "127.0.0.1:$RELAY_PORT" > "$P/relay.txt"
cp -f "$P/tls/cert.pem" "$P/relay.pem"
python3 "$HW/fingerprint.py" "$P" > "$P/fp.log" 2>&1 &
echo $! > "$P/fp.pid"
export MJOLNIR_EDGE_KEYS=$P/keys/relay-keys.json
export MJOLNIR_EDGE_RELAY=https://$HOST:$RELAY_PORT
export MJOLNIR_EDGE_TLS_ROOT=$P/tls/cert.pem
export MJOLNIR_EDGE_BIND=127.0.0.1:$EDGE_PORT
export MJOLNIR_EDGE_MEDIA=127.0.0.1:$MEDIA_PORT
export MJOLNIR_EDGE_MAX_TTL=3600
PAGES_ORIGIN=${PAGES_ORIGIN:-http://127.0.0.1:18126}
export MJOLNIR_EDGE_ORIGINS=$PAGES_ORIGIN
if command -v stdbuf >/dev/null; then
  stdbuf -oL -eL "$EDGE_BIN" > "$P/edge.log" 2>&1 &
else
  "$EDGE_BIN" > "$P/edge.log" 2>&1 &
fi
echo $! > "$P/edge.pid"
for _ in $(seq 1 100); do
  grep -q "edge admission listening" "$P/edge.log" && break
  sleep 0.2
done
grep -q "edge admission listening" "$P/edge.log"
if [ ! -s "$P/alice.y4m" ]; then
  ffmpeg -hide_banner -loglevel error -y -f lavfi -i "testsrc2=size=1280x720:rate=30" -t 8 -pix_fmt yuv420p "$P/alice.y4m"
  ffmpeg -hide_banner -loglevel error -y -f lavfi -i "sine=frequency=440:sample_rate=48000" -t 12 -ac 1 "$P/alice.wav"
fi
python3 -m http.server 18126 --bind 127.0.0.1 --directory "$SRC/openspec/changes/add-edge-keyframes/harness/pages" > "$P/pages.log" 2>&1 &
echo $! > "$P/pages.pid"
# ~/.local/share/vite-plus/bin/node is earlier on PATH and does not start.
export PATH="/usr/bin:${PATH}"
PIN_JS=${MOQ_PIN_JS:-$HOME/.cargo/git/checkouts/moq-71b39088639cef96/4a6f522/js}
export MOQ_PIN_JS=$PIN_JS
if [ ! -e "$HW/node_modules/vite" ]; then
  ln -sfn /tmp/mj131-linux/node_modules "$HW/node_modules"
fi
VITE_BIN=${VITE_BIN:-/tmp/mj131-linux/node_modules/.bin/vite}
(cd "$HW" && "$VITE_BIN" --host 127.0.0.1 --port 18125 --strictPort) > "$P/vite.log" 2>&1 &
echo $! > "$P/vite.pid"
for _ in $(seq 1 120); do curl -sf -o /dev/null http://127.0.0.1:18125/ && break; sleep 0.25; done
if ! curl -sf -o /dev/null http://127.0.0.1:18125/; then
  echo VITE_DOWN
  cat "$P/vite.log" || true
  exit 7
fi
export P EDGE=http://127.0.0.1:$EDGE_PORT PAGES=http://127.0.0.1:18126 WATCH=http://127.0.0.1:18125
export ROOT=$(cat "$P/root") RELAY_HOST=$HOST RELAY_PORT
export PUB_TOKEN=$P/alice.tok WATCH_TOKEN=$P/watch.tok
export HOG_BIN EDGE_LOG=$P/edge.log EDGE_PID=$P/edge.pid
export HOG_TOKEN_FILE=$P/hog.tok CONTROL_TOKEN_FILE=$P/alice.tok
export HOG_EXP=$(cat "$P/hog.exp") CONTROL_EXP=$(cat "$P/alice.exp")
export DEADLINE_SECS=${DEADLINE_SECS:-60} POSTCAP_FILE=$P/postcap EDGE_BIN
export CHROMIUM_BIN=${CHROMIUM_BIN:-/usr/bin/chromium}
# Own process group so the slot trap can stop this node, Chromium, and the hog.
set -m
node "$HW/hang-overcap.mjs" > "$P/out/hang.out" 2> "$P/out/hang.err" &
echo $! > "$P/node.pid"
wait "$(cat "$P/node.pid")"
