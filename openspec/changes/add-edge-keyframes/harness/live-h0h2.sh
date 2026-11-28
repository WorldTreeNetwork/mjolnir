#!/usr/bin/env bash
# Live delayed probe and Session cause check on the pinned WHIP route.
# Starts simulcast only after the relay is up, waits until publish is
# established, then opens harness readers. Does not kill foreign Chrome.
# Usage: LAN=10.x BIN=/tmp/kf-after/debug ./live-h0h2.sh
set -u
here=$(cd "$(dirname "$0")" && pwd)
source "$here/lib.sh"
export LAN=${LAN:?set LAN}
export BIN=${BIN:?set BIN}
export P=${P:-/tmp/kf-live-h0}
export HARNESS=${HARNESS:-/tmp/kf-pw}
export CHROMIUM_BIN=${CHROMIUM_BIN:-/usr/bin/chromium}
export KEYFRAME_POLICY=${KEYFRAME_POLICY:-trial}
mkdir -p "$P" "$here/logs"
chmod 700 "$P"
cd "$HARNESS"
cp -f "$here/drive.mjs" "$here/pages/rtc.js" . 2>/dev/null || cp -f "$here/drive.mjs" .
FONT=${FONT:-/usr/share/fonts/noto/NotoSans-Regular.ttf}
trap 'stop_all; [ -n "${PUB:-}" ] && kill "$PUB" 2>/dev/null || true' EXIT
echo "live_h0h2 policy=$KEYFRAME_POLICY lan=$LAN bin=$BIN load=$(awk "{print \$1}" /proc/loadavg)"

if [ ! -f "$P/alice.y4m" ]; then
  ffmpeg -y -hide_banner -loglevel error -f lavfi -i "testsrc2=size=1280x720:rate=30" \
    -vf "drawtext=fontfile=${FONT}:text=%{n}:x=40:y=40:fontsize=48:fontcolor=white" \
    -frames:v 240 -pix_fmt yuv420p "$P/alice.y4m"
  ffmpeg -y -hide_banner -loglevel error -f lavfi -i "sine=frequency=440:sample_rate=48000" -t 8 "$P/alice.wav"
fi

start_relay || { echo relay_failed; cat "$P/relay.log"; exit 1; }
"${EDGE_BIN:-$BIN/edge}" 127.0.0.1:8088 "$LAN:0" "https://$(cat "$P/relay.txt")/" "$P/verify.json" > "$P/edge.log" 2>&1 &
echo $! > "$P/edge.pid"
wait_grep "$P/edge.log" "edge up" || { echo edge_failed; cat "$P/edge.log"; exit 1; }
start_pages || exit 1
for n in alice erin frank; do mint r1 "$n" 1800 > "$P/$n.tok"; done

node drive.mjs simulcast alice alice/cam 25 > "$P/pub.out" 2>&1 &
PUB=$!
for _ in $(seq 1 40); do grep -q '"step":"publish-simulcast"' "$P/pub.out" 2>/dev/null && break; pause 0.5; done
echo "publish_seen wall=$(date +%s.%N)"
pause 4
echo "delayed_probe_open wall=$(date +%s.%N)"
timeout 12 "$BIN/harness" catalog "$(relay_url "$(cat "$P/erin.tok")")" alice/cam > "$P/catalog.out" 2>&1 || true
echo '## catalog'
cat "$P/catalog.out"
timeout 14 "$BIN/harness" raw "$(relay_url "$(cat "$P/erin.tok")")" alice/cam 8 "$P/h0" > "$P/h0.live" 2>&1 || true
# Second reader after the first, on a named lower rendition if the catalog printed one.
track=$(python3 - << 'PY'
import os,re
text=open(os.environ["P"]+"/catalog.out",errors="replace").read()
names=re.findall(r"[0-9]+\.(?:vp8|vp9|avc3|av1)", text)
print(names[-1] if names else "")
PY
)
if [ -n "$track" ]; then
  echo "rendition_open track=$track wall=$(date +%s.%N)"
  timeout 10 "$BIN/harness" frames "$(relay_url "$(cat "$P/frank.tok")")" alice/cam "$track" 4 > "$P/rendition.out" 2>&1 || true
  cat "$P/rendition.out"
else
  echo "rendition_open skipped reason=no-track-name-in-catalog"
fi
kill "$PUB" 2>/dev/null || true
wait "$PUB" 2>/dev/null || true
echo '## session causes'
rg -n "ingest keyframe gate" "$P/edge.log" || true
echo '## viewer pli count'
rg -c "keyframe request from peer" "$P/edge.log" || true
python3 - << 'PY'
import os,re
text=open(os.environ["P"]+"/edge.log",errors="replace").read()
gates=re.findall(r"ingest keyframe gate.*", text)
join=[g for g in gates if "join" in g]
print(f"gate_lines={len(gates)} join_lines={len(join)}")
for name in ("startup","step","period","loss","join"):
    print(f"cause_{name}={sum(name in g for g in gates)}")
PY
echo LIVE_H0H2_DONE
