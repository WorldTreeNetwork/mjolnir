#!/bin/bash
# SPDX-License-Identifier: AGPL-3.0-or-later
# C3 finite browser acceptance of the BUILT call page. Framework-local; nothing installed or deployed.
#   HARNESS   harness binary (moq-relay 4a6f522 + mjolnir_relay decider)
#   BUILT     finalized page dir from scripts/build-page.sh
#   PW        dir with node_modules/playwright
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
# shellcheck source=lib.sh
source "$here/lib.sh"
HARNESS=${HARNESS:?harness binary}
BUILT=${BUILT:?built page dir}
PW=${PW:-/tmp/mjolnir-hang-pw}
PAGE_PORT=${PAGE_PORT:-18131}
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
relay_origin="https://$(sed "s/127.0.0.1/localhost/" "$P/relay.txt")"
node "$here/../page/serve-built.mjs" "$BUILT" --port "$PAGE_PORT" --relays "$relay_origin" > "$P/serve.log" 2>&1 & own serve $!
for _ in $(seq 1 40); do grep -q listening "$P/serve.log" 2>/dev/null && break; alive serve || die "serve-built exited"; sleep 0.25; done
grep -q listening "$P/serve.log" || die "serve-built not listening"
echo "relay $relay_origin; $(cat "$P/serve.log")"
rc=0
HARNESS="$HARNESS" PW="$PW" PAGE_URL="http://127.0.0.1:$PAGE_PORT" node "$here/c3-accept.mjs" "$P" || rc=$?
alive relay || echo "WARN relay died during run"
touch "$P/stop"
stop_owned relay stopfile 30
stop_owned serve term 15
echo "c3-accept exit $rc; evidence $P/c3-accept.json"
exit $rc
