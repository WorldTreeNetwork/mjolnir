#!/bin/bash
# I2 (Firefox -> native emitted codec + native decode) on the spike's complete_cross fixture.
# NOT RUN. Needs, on the Framework after a parent grant:
#   CROSS  = built test binary: cd openspec/changes/add-call-e2ee/spikes/rust &&
#            cargo test --features native-media --test complete_cross --no-run   (prints the path)
#   PWFF   = a Playwright whose firefox revision is installed (Framework: ~/work/WorldTree/Dreamball, 1.59.1 -> firefox-1511)
# The fixture relay cert is rolling (now-1h .. now+7d, complete/common.rs) so the page pins it by
# serverCertificateHashes: normal trust, TRUST=normal enforced.
set -u
here=$(cd "$(dirname "$0")" && pwd)
CROSS=${CROSS:?complete_cross test binary}; PWFF=${PWFF:?playwright for firefox}
P=${P:-/tmp/mjC2-i2}; mkdir -p "$P" && chmod 700 "$P"; rm -f "$P/stop" "$P/admission.txt" "$P/native-read-browser.json"
export MOQ_PIN_JS=${MOQ_PIN_JS:-$HOME/c2-proof/moq/js} PAGE_PORT=${PAGE_PORT:-18126}
cleanup() { touch "$P/stop"; for f in cross vite; do [ -f "$P/$f.pid" ] && kill "$(cat "$P/$f.pid")" 2>/dev/null; done; }
trap cleanup EXIT
E2EE_PRIVATE="$P" "$CROSS" --ignored --nocapture cross > "$P/cross.log" 2>&1 & echo $! > "$P/cross.pid"
for _ in $(seq 1 240); do [ -s "$P/admission.txt" ] && break; sleep 0.5; done
[ -s "$P/admission.txt" ] || { tail -20 "$P/cross.log"; exit 1; }
# admission.txt: addr, owner, alice, bob, carol (fixture room r1). Driver layout: relay.txt, <who>.tok.
sed -n 1p "$P/admission.txt" > "$P/relay.txt"; sed -n 3p "$P/admission.txt" > "$P/alice.tok"; sed -n 4p "$P/admission.txt" > "$P/bob.tok"; sed -n 5p "$P/admission.txt" > "$P/tap.tok"
ln -sfn "$MOQ_PIN_JS/../node_modules" "$here/node_modules"
(cd "$here" && "$MOQ_PIN_JS/../node_modules/.bin/vite" --config vite.config.ts) > "$P/vite.log" 2>&1 & echo $! > "$P/vite.pid"
for _ in $(seq 1 80); do curl -sf -o /dev/null "http://127.0.0.1:$PAGE_PORT/index.html" && break; sleep 0.25; done
TRUST=normal PWFF="$PWFF" PW="${PW:-/tmp/mjolnir-hang-pw}" CODEC="${CODEC:-h264}" node "$here/drive.mjs" "$P" i2native
