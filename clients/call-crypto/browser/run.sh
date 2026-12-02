#!/bin/bash
# C2 integration (b) on a disposable relay. Framework-local only; nothing is installed or deployed.
#   HARNESS  prebuilt keyframe-lane harness binary (moq-relay 4a6f52248 + mjolnir_relay decider)
#   MOQ_PIN_JS  pinned JS (git archive of moq 4a6f522 + frozen bun.lock install, --ignore-scripts)
#   PW       directory holding node_modules/playwright
set -u
here=$(cd "$(dirname "$0")" && pwd)
HARNESS=${HARNESS:?harness binary}
P=${P:-/tmp/mjC2-proof}
PW=${PW:-/tmp/mjolnir-hang-pw}
export MOQ_PIN_JS=${MOQ_PIN_JS:-$HOME/c2-proof/moq/js} PAGE_PORT=${PAGE_PORT:-18126}
mkdir -p "$P" && chmod 700 "$P"
cleanup() { touch "$P/stop"; for f in relay vite; do [ -f "$P/$f.pid" ] && kill "$(cat "$P/$f.pid")" 2>/dev/null; done; }
trap cleanup EXIT
rm -f "$P/stop" "$P/relay.txt"
"$HARNESS" relay "$P" > "$P/relay.log" 2>&1 & echo $! > "$P/relay.pid"
for _ in $(seq 1 80); do grep -q "relay up" "$P/relay.log" 2>/dev/null && break; sleep 0.25; done
grep "relay up" "$P/relay.log" || { cat "$P/relay.log"; exit 1; }
for who in alice bob tap; do "$HARNESS" mint "$P" room "$who" 900 > "$P/$who.tok"; done
ln -sfn "$MOQ_PIN_JS/../node_modules" "$here/node_modules"
(cd "$here" && "$MOQ_PIN_JS/../node_modules/.bin/vite" --config vite.config.ts) > "$P/vite.log" 2>&1 & echo $! > "$P/vite.pid"
for _ in $(seq 1 80); do curl -sf -o /dev/null "http://127.0.0.1:$PAGE_PORT/index.html" && break; sleep 0.25; done
rc=0
for run in "${@:-product}"; do
  mode=${run%%:*}; versions=""; [ "$run" != "$mode" ] && versions=${run#*:}
  echo "=== run $mode ${versions:-default}"
  PW="$PW" node "$here/drive.mjs" "$P" "$mode" "$versions" || rc=1
done
exit $rc
