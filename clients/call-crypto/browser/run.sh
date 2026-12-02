#!/bin/bash
# C2 integration (b) on a disposable relay. Framework-local only; nothing is installed or deployed.
#   HARNESS     keyframe-lane harness binary (moq-relay + mjolnir_relay decider), built on the
#               fixture closure in openspec/changes/add-call-e2ee/spikes/fixture/README.md
#   MOQ_PIN_JS  pinned JS (git archive of moq 4a6f522 + frozen bun.lock install, --ignore-scripts)
#   PW          directory holding node_modules/playwright
# Each invocation uses a fresh private directory and run nonce; setup failures are fatal; owned
# children are checked alive while waited on and must exit cleanly. TRUST=normal is honoured by
# drive.mjs (pinned serverCertificateHashes only).
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
# shellcheck source=lib.sh
source "$here/lib.sh"
HARNESS=${HARNESS:?harness binary}
PW=${PW:-/tmp/mjolnir-hang-pw}
MOQ_PIN_JS=${MOQ_PIN_JS:-$HOME/c2-proof/moq/js}; PAGE_PORT=${PAGE_PORT:-18126}
VITE_CMD=${VITE_CMD:-"$MOQ_PIN_JS/../node_modules/.bin/vite --config vite.config.ts"}
export MOQ_PIN_JS PAGE_PORT
fresh_run
trap reap_owned EXIT
port_free "$PAGE_PORT"
"$HARNESS" relay "$P" > "$P/relay.log" 2>&1 & own relay $!
for _ in $(seq 1 240); do
  grep -q "relay up" "$P/relay.log" 2>/dev/null && break
  alive relay || { tail -20 "$P/relay.log" >&2 || true; die "relay exited during startup"; }
  sleep 0.25
done
grep -q "relay up" "$P/relay.log" || die "relay not up within 60 s"
[ -s "$P/relay.txt" ] && [ -s "$P/relay.pem" ] || die "relay did not publish relay.txt/relay.pem"
for who in alice bob tap; do
  "$HARNESS" mint "$P" room "$who" 900 > "$P/$who.tok.partial"
  [ -s "$P/$who.tok.partial" ] || die "mint for $who produced no token"
  mv "$P/$who.tok.partial" "$P/$who.tok"
done
[ -L "$here/node_modules" ] || [ ! -e "$here/node_modules" ] || die "$here/node_modules is not ours to replace"
ln -sfn "$MOQ_PIN_JS/../node_modules" "$here/node_modules"
(cd "$here" && exec $VITE_CMD) > "$P/vite.log" 2>&1 & own vite $!
wait_page vite "http://127.0.0.1:$PAGE_PORT/index.html" 60
rc=0
for run in "${@:-product}"; do
  mode=${run%%:*}; versions=""; [ "$run" != "$mode" ] && versions=${run#*:}
  echo "=== run $mode ${versions:-default}"
  E2EE_RUN_ID="$RUN_ID" PW="$PW" node "$here/drive.mjs" "$P" "$mode" "$versions" || rc=1
  alive relay || die "relay died during run $run"
done
touch "$P/stop"
stop_owned relay stopfile 30
stop_owned vite term 15
echo "runs exit $rc; evidence in $P"
exit $rc
