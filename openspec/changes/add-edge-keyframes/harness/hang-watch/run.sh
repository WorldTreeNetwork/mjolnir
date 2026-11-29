#!/bin/bash
# .13.1 Hang watch against WHIP. Harness only. Does not touch product processes.
set -u
hw=$(cd "$(dirname "$0")" && pwd)
# shellcheck disable=SC1091
source "$hw/../lib.sh"
BIN=${BIN:-$here/rust/target/debug}
P=${P:-/tmp/mjolnir-hang-131}
export P BIN EDGE PAGES=http://127.0.0.1:18124 PAGES_PORT=18124
set -e
CHROMIUM_BIN=${CHROMIUM_BIN:-"/Applications/Brave Browser.app/Contents/MacOS/Brave Browser"}
PIN=${PIN:-$HOME/.cargo/git/checkouts/moq-71b39088639cef96/4a6f522}
log=$hw/../logs/hang-watch-13.1.log
mkdir -p "$P" "$hw/../logs"
exec > >(tee "$log") 2>&1
echo "pin=$PIN rustc=$(rustc --version) bun=$(bun --version) date=$(date -u +%FT%TZ)"
echo "bin=$BIN chromium=$CHROMIUM_BIN"
test -x "$BIN/harness" && test -x "$BIN/edge" || { echo "missing harness bins"; exit 1; }
test -d "$PIN/js/watch/node_modules/@moq/hang" || { echo "missing pin js install"; exit 1; }
ln -sfn "$PIN/js/watch/node_modules" "$hw/node_modules"

if [ ! -s "$P/alice.y4m" ]; then
  ffmpeg -hide_banner -loglevel error -y -f lavfi -i "testsrc2=size=1280x720:rate=30" -t 4 -pix_fmt yuv420p "$P/alice.y4m"
fi
if [ ! -s "$P/alice.wav" ]; then
  ffmpeg -hide_banner -loglevel error -y -f lavfi -i "sine=frequency=440:sample_rate=48000" -t 10 -ac 1 "$P/alice.wav"
fi

if [ ! -d /tmp/mjolnir-hang-pw/node_modules/playwright ]; then
  mkdir -p /tmp/mjolnir-hang-pw
  (cd /tmp/mjolnir-hang-pw && npm init -y >/dev/null && npm install --no-fund --no-audit playwright@1.49.1)
fi

cleanup() {
  touch "$P/stop"
  for f in edge pages relay vite fp; do
    [ -f "$P/$f.pid" ] && kill "$(cat "$P/$f.pid")" 2>/dev/null || true
  done
}
trap cleanup EXIT
rm -f "$P/stop"
start_relay
python3 "$hw/fingerprint.py" "$P" > "$P/fp.log" 2>&1 &
echo $! > "$P/fp.pid"
for _ in $(seq 1 40); do grep -q '^fingerprint ' "$P/fp.log" 2>/dev/null && break; pause 0.25; done
echo "fp=$(head -1 "$P/fp.log")"
EDGE_INGEST_MBPS=2.5 start_edge
start_pages
mint cam alice 600 > "$P/alice.tok"
# root is t/<owner>/cam ; broadcast name for the player is alice/cam
python3 - <<PY
import json,base64,pathlib
t=pathlib.Path("$P/alice.tok").read_text().split(".")[1]
t+="="*((4-len(t)%4)%4)
print("claims", json.loads(base64.urlsafe_b64decode(t)))
PY

(cd "$hw" && "$PIN/js/watch/node_modules/.bin/vite" --host 127.0.0.1 --port 18125 --strictPort) > "$P/vite.log" 2>&1 &
echo $! > "$P/vite.pid"
for _ in $(seq 1 40); do curl -sf -o /dev/null "http://127.0.0.1:18125/" && break; pause 0.25; done
echo "vite=$(curl -sf -o /dev/null -w '%{http_code}' http://127.0.0.1:18125/)"

export CHROMIUM_BIN WATCH=http://127.0.0.1:18125
for vc in VP8 H264 VP9 AV1; do
  echo "=== $vc ==="
  node "$hw/watch.mjs" "$vc" || echo "codec $vc exit=$?"
  # one publisher at a time: the previous browser is closed by the driver
  pause 1
done
echo "done"
