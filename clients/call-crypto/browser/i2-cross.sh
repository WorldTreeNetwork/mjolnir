#!/bin/bash
# I2 (Firefox -> native emitted codec + native decode) on the spike's complete_cross fixture.
# Run only under a Framework slot grant. Needs:
#   CROSS = the built test binary (fixture closure: spikes/fixture/README.md; native-media)
#   PWFF  = a Playwright whose firefox revision is installed, Firefox >= 153 (the pinned @moq/net
#           WebTransport gate). 2026-12-06: PWFF=~/c2-proof/moq (1.64.1) with
#           PLAYWRIGHT_BROWSERS_PATH=/tmp/mjC2-pwff/browsers (firefox-1555, 157.0; disposable)
# CODEC uses Hang RFC 6381 prefixes: avc1 requests H.264; h264 matches no candidate.
# This fixture request does not select the product mixed-room codec policy.
# Browser trust is normal (pinned serverCertificateHashes; TRUST=normal enforced, no
# ignoreHTTPSErrors). Separately, the fixture's NATIVE client hop uses tls.insecure=true
# (complete/common.rs client()): the browser label does not extend to that hop.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
# shellcheck source=lib.sh
source "$here/lib.sh"
CROSS=${CROSS:?complete_cross test binary}; PWFF=${PWFF:?playwright for firefox}
MOQ_PIN_JS=${MOQ_PIN_JS:-$HOME/c2-proof/moq/js}; PAGE_PORT=${PAGE_PORT:-18126}
VITE_CMD=${VITE_CMD:-"$MOQ_PIN_JS/../node_modules/.bin/vite --config vite.config.ts"}
export MOQ_PIN_JS PAGE_PORT
fresh_run
trap reap_owned EXIT
port_free "$PAGE_PORT"
E2EE_PRIVATE="$P" E2EE_RUN_ID="$RUN_ID" "$CROSS" --ignored --nocapture cross > "$P/cross.log" 2>&1 & own cross $!
wait_file cross "$P/admission.txt" 120
# admission.txt (atomic): addr, owner, alice, bob, carol, run id. It must be THIS run's fixture.
[ "$(sed -n 6p "$P/admission.txt")" = "$RUN_ID" ] || die "admission.txt is not bound to this run"
[ -s "$P/relay.pem" ] || die "fixture did not publish relay.pem"
sed -n 1p "$P/admission.txt" > "$P/relay.txt"
sed -n 3p "$P/admission.txt" > "$P/alice.tok"
sed -n 4p "$P/admission.txt" > "$P/bob.tok"
sed -n 5p "$P/admission.txt" > "$P/tap.tok"
[ -L "$here/node_modules" ] || [ ! -e "$here/node_modules" ] || die "$here/node_modules is not ours to replace"
ln -sfn "$MOQ_PIN_JS/../node_modules" "$here/node_modules"
(cd "$here" && exec $VITE_CMD) > "$P/vite.log" 2>&1 & own vite $!
wait_page vite "http://127.0.0.1:$PAGE_PORT/index.html" 60
drive=0
E2EE_RUN_ID="$RUN_ID" TRUST=normal PWFF="$PWFF" PW="${PW:-/tmp/mjolnir-hang-pw}" CODEC="${CODEC:-avc1}" \
  node "$here/drive.mjs" "$P" i2native || drive=$?
touch "$P/stop"
# R2 (mjolnir-rurh.9.10): the driver printed only a PROVISIONAL observation. The final RESULT is
# computed here, after the owned cross exited (bounded) and wrote its FINAL publisher health.
stop_owned_rc cross stopfile 60
cross_rc=$STOP_RC
stop_owned vite term 15
final=0
node "$here/final-result.mjs" "$P" "$RUN_ID" "$cross_rc" || final=$?
echo "driver exit $drive (provisional); cross exit $cross_rc; final exit $final; evidence in $P"
exit "$final"
