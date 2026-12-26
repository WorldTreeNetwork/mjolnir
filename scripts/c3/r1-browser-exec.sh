#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-or-later
# add-call-e2ee C3 runtime packet R1: real browsers execute the staged call page's Worker and
# AudioWorklets under the served policy, through the real gateway (the R3 stack, held up).
#
#   sudo env PATH="$PATH" MIX_HOME="$HOME/.mix" HEX_HOME="$HOME/.hex" \
#     R1_STAGE=<staged page dir> R1_HARNESS=<C2 harness> R1_PW=<dir with node_modules/playwright> \
#     R1_NODE=/usr/bin/node \
#     scripts/c3/r1-browser-exec.sh run OUT
#
# OUT must already hold the gateway build of `r3-gateway-bandit.sh build` (receipt.txt and the
# binary). MIX_HOME must not be under /tmp: the namespace mounts an empty tmpfs there.
#
# run (Linux, root): re-hashes the gateway against the receipt and the harness against its
#   accepted sha256; makes a private tree under /var/tmp with a seven-day private CA and a leaf
#   for call.example.test; then in a NEW mount + network namespace (loopback only):
#     1. the relay harness, as the invoking user;
#     2. the R3 suite's hold test as root (gateway as numeric uid R3_GW_UID via setpriv), with the
#        staged page and the relay's origin as the only policy relay;
#     3. clients/call-crypto/browser/r1-exec.mjs once per browser, as the invoking user.
#   Browsers never run as root. No account, service, firewall, DNS or certificate store on the
#   host is touched: trust lives in disposable profiles inside the private tree.
#
# Mode, R1_MODE:
#   acceptance (default) needs both browsers and every required cell of the coverage matrix
#              (clients/call-crypto/browser/r1-checks.mjs). R1_BROWSERS naming a subset ends in
#              INCOMPLETE and rc=4 (rc=1 with failures).
#   diagnostic tolerates unmet cells and a flagged relay connection. It never prints a gate result.
#   The last lines are the verdict, which always names the OPEN cells: those are not passes.
#
# R1_NO_AUDIO_CASE=1 (default in diagnostic mode) also records what Firefox does with no reachable
#   audio server, in r1-firefox-no-audio.json. An observation: it is not part of any verdict.
#
# R1_HARNESS_RECEIPT names the receipt of scripts/c3/build-r1-relay-harness.sh. It must name the
#   harness bytes in use, and is copied to OUT. Without it the relay bytes are bound to no source.
#
# Tracked evidence: r1-run.txt, r1-hold.txt and r1-relay.txt are the sanitized logs under names Git
#   does not ignore (*.log is ignored); r1-receipt.txt has browser hashes and applied deadlines.
#
# Audio output: Firefox keeps every AudioContext suspended when it reaches no audio server, so no
#   AudioWorkletNode is ever built. The run starts a private PipeWire (with wireplumber and
#   pipewire-pulse) as the invoking user in its own XDG_RUNTIME_DIR inside the private tree. Its
#   hardware monitors are disabled and its only device is a null sink; the host's audio session
#   is not contacted. Both browsers get it. R1_AUDIO=none skips it.
#
# Relay certificate, R1_RELAY_KIND:
#   leaf    (default) the accepted C2 harness mints its own self-signed leaf for localhost.
#   ca      a second run-local CA signs a leaf for relay.example.test; the CA is a trust anchor in
#           the disposable profile. Needs a harness that honours HARNESS_TLS_CERT/KEY: name its
#           sha256 in R1_EXPECT_HARNESS_SHA256. It is then NOT the accepted C2 bytes.
#   public  R1_RELAY_CERT (full chain), R1_RELAY_KEY and R1_RELAY_HOST name a pair issued by a
#           public CA. Nothing is imported for the relay; the name is mapped to 127.0.0.1. The
#           key is copied into the private tree (0640 root:<run gid>) and removed with it.
# Every stage has a deadline. Logs are sanitized (<repo>, <tmp>, <home>, tokens) and end in rc=.
set -euo pipefail

HARNESS_SHA="${R1_EXPECT_HARNESS_SHA256:-a13cb7141a36a4e9d710bf34bb39a7b131fd958702225bf812fb36de937c9d15}"
REPO="$(cd "$(dirname "$0")/../.." && pwd)"
mode="${1:?usage: r1-browser-exec.sh run OUT}"
OUT="${2:?OUT directory required}"
[ "$mode" = run ] || { echo "unknown mode $mode"; exit 2; }
OUT="$(cd "$OUT" && pwd)"
WORK=""
USER_HOME="${R1_USER_HOME:-$(getent passwd "${SUDO_UID:-0}" | cut -d: -f6)}"

sanitize() {
  local s=(-e "s#${REPO}#<repo>#g" -e "s#${USER_HOME:-/nonexistent}#<home>#g"
    -e 's/eyJ[A-Za-z0-9_-]*\.[A-Za-z0-9_-]*\.[A-Za-z0-9_-]*/[TOKEN]/g'
    -e 's/\([#&]k=\)[A-Za-z0-9_-]\{43\}/\1[KEY]/g')
  [ -n "$WORK" ] && s+=(-e "s#${WORK}#<tmp>#g")
  sed "${s[@]}"
}
sha() { sha256sum "$1" | cut -d' ' -f1; }
# One hash over every file of an installation: the launcher alone does not identify a browser.
tree_sha() { (cd "$1" && find . -type f -print0 | LC_ALL=C sort -z | xargs -0 sha256sum | sha256sum | cut -d' ' -f1); }
is_elf() { [ "$(head -c 4 "$1" | od -An -tx1 | tr -d ' \n')" = 7f454c46 ]; }

[ "$(uname -s)" = Linux ] || { echo "R1 run needs Linux"; exit 2; }
[ "$(id -u)" = 0 ] || { echo "R1 run needs root (namespaces + setpriv)"; exit 2; }
for t in unshare setpriv ip openssl timeout mix getent sha256sum certutil node python3; do
  command -v "$t" > /dev/null || { echo "missing tool: $t"; exit 2; }
done
RUN_UID="${R1_RUN_UID:-${SUDO_UID:?run through sudo, or set R1_RUN_UID/R1_RUN_GID}}"
RUN_GID="${R1_RUN_GID:-${SUDO_GID:?}}"
[ "$RUN_UID" != 0 ] || { echo "REFUSED: browsers must not run as root"; exit 3; }
STAGE="${R1_STAGE:?R1_STAGE (staged page dir) required}"
HARNESS="${R1_HARNESS:?R1_HARNESS (C2 harness binary) required}"
PW="${R1_PW:?R1_PW (dir with node_modules/playwright) required}"
BROWSERS="${R1_BROWSERS:-chromium firefox}"
for b in $BROWSERS; do case "$b" in chromium | firefox) ;; *) echo "unknown browser $b"; exit 2 ;; esac; done
MODE="${R1_MODE:-acceptance}"
case "$MODE" in
  acceptance) NO_AUDIO_CASE="${R1_NO_AUDIO_CASE:-0}" ;;
  diagnostic) NO_AUDIO_CASE="${R1_NO_AUDIO_CASE:-1}" ;;
  *) echo "unknown R1_MODE $MODE"; exit 2 ;;
esac
# Applied deadlines. The packet's R3 values, which §3.1 asks the hold to share, are 300 s per gateway
# and 900 s per run; two browsers with every negative do not fit in them. The hold must outlast both
# browsers and the observation, the gateway the hold, and the namespace everything.
BROWSER_S=1800 OBSERVE_S=300
HOLD_S=$((2 * BROWSER_S + OBSERVE_S + 300))
GATEWAY_S=$((HOLD_S + 300))
RUN_S=$((GATEWAY_S + 900))
# A real node binary: a version-manager shim may try to download inside the offline namespace.
NODE="${R1_NODE:-$(command -v node)}"
AUDIO="${R1_AUDIO:-null-sink}"
case "$AUDIO" in
  null-sink) for t in pipewire wireplumber pipewire-pulse pw-cli; do command -v "$t" > /dev/null || { echo "missing tool: $t (or set R1_AUDIO=none)"; exit 2; }; done ;;
  none) ;;
  *) echo "unknown R1_AUDIO $AUDIO"; exit 2 ;;
esac
RELAY_KIND="${R1_RELAY_KIND:-leaf}"
case "$RELAY_KIND" in
  leaf) RELAY_HOST=localhost ;;
  ca) RELAY_HOST=relay.example.test ;;
  public)
    RELAY_HOST="${R1_RELAY_HOST:?R1_RELAY_HOST required for R1_RELAY_KIND=public}"
    : "${R1_RELAY_CERT:?R1_RELAY_CERT (full chain) required}" "${R1_RELAY_KEY:?R1_RELAY_KEY required}"
    openssl x509 -in "$R1_RELAY_CERT" -noout -checkhost "$RELAY_HOST" | grep -q "does match" \
      || { echo "REFUSED: relay certificate does not cover $RELAY_HOST"; exit 3; }
    openssl x509 -in "$R1_RELAY_CERT" -noout -checkend 3600 > /dev/null \
      || { echo "REFUSED: relay certificate expires within the hour"; exit 3; }
    ;;
  *) echo "unknown R1_RELAY_KIND $RELAY_KIND"; exit 2 ;;
esac
case "${MIX_HOME:-}" in /tmp/* | "") echo "REFUSED: set MIX_HOME outside /tmp (the namespace hides /tmp)"; exit 3 ;; esac

[ -s "$OUT/receipt.txt" ] && [ -x "$OUT/mjolnir-gateway" ] || { echo "run r3-gateway-bandit.sh build first"; exit 2; }
want="$(sed -n 's/^release_binary_sha256=//p' "$OUT/receipt.txt" < /dev/null)"
[ -n "$want" ] && [ "$(sha "$OUT/mjolnir-gateway")" = "$want" ] || { echo "REFUSED: binary does not match receipt"; exit 3; }
[ "$(sha "$HARNESS")" = "$HARNESS_SHA" ] || { echo "REFUSED: harness is not the expected $HARNESS_SHA"; exit 3; }
ACCEPTED_HARNESS=a13cb7141a36a4e9d710bf34bb39a7b131fd958702225bf812fb36de937c9d15
if [ "$RELAY_KIND" != leaf ] && [ "$HARNESS_SHA" = "$ACCEPTED_HARNESS" ]; then
  echo "REFUSED: the accepted C2 harness always mints its own leaf; R1_RELAY_KIND=$RELAY_KIND needs the patched one"; exit 3
fi
HARNESS_RECEIPT="${R1_HARNESS_RECEIPT:-}"
if [ -n "$HARNESS_RECEIPT" ]; then
  [ "$(sed -n 's/^output_sha256=//p' "$HARNESS_RECEIPT")" = "$HARNESS_SHA" ] || { echo "REFUSED: $HARNESS_RECEIPT is not the receipt of this harness"; exit 3; }
fi
python3 -I "$REPO/clients/call-crypto/scripts/check-page.py" "$STAGE" --require --repo "$REPO" > /dev/null \
  || { echo "REFUSED: staged page fails check-page"; exit 3; }
[ -f "$PW/node_modules/playwright/package.json" ] || { echo "no playwright under $PW"; exit 2; }
# The browsers this run will start. A wrapper script (Arch's /usr/bin/chromium) is hashed together
# with the installation it starts.
CHROMIUM="$(readlink -f "${CHROMIUM_BIN:-/usr/bin/chromium}" || true)"
CHROMIUM_DIR="${R1_CHROMIUM_DIR:-/usr/lib/chromium}"
FIREFOX=""
case " $BROWSERS " in *" chromium "*)
  [ -x "$CHROMIUM" ] || { echo "no chromium at ${CHROMIUM_BIN:-/usr/bin/chromium}"; exit 2; }
  if is_elf "$CHROMIUM"; then CHROMIUM_DIR="$(dirname "$CHROMIUM")"; fi
  [ -x "$CHROMIUM_DIR/chromium" ] || [ -x "$CHROMIUM_DIR/chrome" ] || { echo "REFUSED: no chromium binary in $CHROMIUM_DIR to hash; set R1_CHROMIUM_DIR"; exit 3; } ;;
esac
if [ "$NO_AUDIO_CASE" = 1 ] || [ "$BROWSERS" != "${BROWSERS/firefox/}" ]; then
  FIREFOX="$(setpriv --reuid="$RUN_UID" --regid="$RUN_GID" --init-groups -- env PLAYWRIGHT_BROWSERS_PATH="$PW/browsers" \
    "$NODE" --input-type=module -e 'const p = await import(process.argv[1]); process.stdout.write(p.firefox.executablePath());' "$PW/node_modules/playwright/index.mjs")"
  [ -x "$FIREFOX" ] || { echo "REFUSED: Playwright's firefox is not installed at ${FIREFOX:-<unknown>}"; exit 3; }
fi
for b in native/target/debug/mjolnir-b3 native/target/debug/mjolnir-biscuit; do
  [ -x "$REPO/$b" ] || { echo "prebuild $b as the normal user first (test_helper would build it as root)"; exit 2; }
done

GW_UID="${R3_GW_UID:-61001}"
GW_GID="${R3_GW_GID:-$GW_UID}"
if getent passwd "$GW_UID" > /dev/null || getent group "$GW_GID" > /dev/null; then
  echo "REFUSED: uid $GW_UID or gid $GW_GID is assigned on this host; pick unused numeric ids"; exit 3
fi

WORK="$(mktemp -d /var/tmp/c3-r1.XXXXXX)"
cleanup() {
  pkill -KILL -f "$WORK/" 2> /dev/null || true
  rm -rf "${WORK:?}"
}
trap cleanup EXIT
chmod 0755 "$WORK"
mkdir -m 0755 "$WORK/bin" "$WORK/tls" "$WORK/cases" "$WORK/_build" "$WORK/home" "$WORK/hold" "$WORK/u"
chown "$RUN_UID:$RUN_GID" "$WORK/u"
install -m 0755 "$OUT/mjolnir-gateway" "$WORK/bin/mjolnir-gateway"
install -m 0755 "$HARNESS" "$WORK/bin/harness"
cp -a "$STAGE" "$WORK/page"
chown -R 0:0 "$WORK/page"
chmod -R go-w,a+rX "$WORK/page"
[ -d "$REPO/_build/test" ] && cp -a "$REPO/_build/test" "$WORK/_build/"
# Same pair as R3: a private CA signs the leaf; seven days clears the gateway's expiry refusal.
timeout 30 openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:P-256 -nodes -days 7 \
  -subj "/CN=c3-r1 test CA" -addext basicConstraints=critical,CA:TRUE \
  -addext keyUsage=critical,keyCertSign \
  -keyout "$WORK/tls/ca-key.pem" -out "$WORK/tls/ca.pem" 2> /dev/null
timeout 30 openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:P-256 -nodes -days 7 \
  -CA "$WORK/tls/ca.pem" -CAkey "$WORK/tls/ca-key.pem" \
  -subj /CN=call.example.test -addext subjectAltName=DNS:call.example.test \
  -addext basicConstraints=critical,CA:FALSE \
  -keyout "$WORK/tls/key.pem" -out "$WORK/tls/cert.pem" 2> /dev/null
rm -f "$WORK/tls/ca-key.pem"
chmod 0644 "$WORK/tls/key.pem" "$WORK/tls/cert.pem" "$WORK/tls/ca.pem"
case "$RELAY_KIND" in
  ca)
    # A separate CA, so the relay's anchor is not the page's.
    timeout 30 openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:P-256 -nodes -days 7 \
      -subj "/CN=c3-r1 relay test CA" -addext basicConstraints=critical,CA:TRUE \
      -addext keyUsage=critical,keyCertSign \
      -keyout "$WORK/tls/relay-ca-key.pem" -out "$WORK/tls/relay-ca.pem" 2> /dev/null
    timeout 30 openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:P-256 -nodes -days 7 \
      -CA "$WORK/tls/relay-ca.pem" -CAkey "$WORK/tls/relay-ca-key.pem" \
      -subj "/CN=$RELAY_HOST" -addext "subjectAltName=DNS:$RELAY_HOST" \
      -addext basicConstraints=critical,CA:FALSE -addext keyUsage=critical,digitalSignature \
      -addext extendedKeyUsage=serverAuth \
      -keyout "$WORK/tls/relay-key.pem" -out "$WORK/tls/relay-cert.pem" 2> /dev/null
    rm -f "$WORK/tls/relay-ca-key.pem"
    chmod 0644 "$WORK/tls/relay-ca.pem" "$WORK/tls/relay-cert.pem"
    ;;
  public)
    install -m 0644 "$R1_RELAY_CERT" "$WORK/tls/relay-cert.pem"
    install -m 0640 -g "$RUN_GID" "$R1_RELAY_KEY" "$WORK/tls/relay-key.pem"
    ;;
esac
if [ -f "$WORK/tls/relay-key.pem" ]; then chgrp "$RUN_GID" "$WORK/tls/relay-key.pem"; chmod 0640 "$WORK/tls/relay-key.pem"; fi

# No result of an earlier run may stand in for one this run does not write.
rm -f "$OUT"/r1-{chromium,firefox,firefox-no-audio}.json "$OUT"/r1-{run,hold,relay}.{log,txt} "$OUT/r1-harness-receipt.txt" "$OUT/r1-receipt.txt"
{
  echo "mode=$MODE browsers=$BROWSERS no_audio_case=$NO_AUDIO_CASE"
  echo "gateway_sha256=$want"
  echo "harness_sha256=$HARNESS_SHA$([ "$HARNESS_SHA" = "$ACCEPTED_HARNESS" ] && echo " (accepted C2 bytes)" || echo " (PATCHED: serves a given TLS pair; not the accepted C2 bytes)")"
  if [ -n "$HARNESS_RECEIPT" ]; then
    cp "$HARNESS_RECEIPT" "$OUT/r1-harness-receipt.txt"
    echo "harness_receipt_sha256=$(sha "$HARNESS_RECEIPT") (r1-harness-receipt.txt)"
  else
    echo "harness_receipt=NONE (these relay bytes are bound to no source)"
  fi
  echo "relay_kind=$RELAY_KIND relay_host=$RELAY_HOST"
  echo "audio_output=$AUDIO$([ "$AUDIO" = null-sink ] && echo " (private $(pipewire --version | sed -n 's/^Compiled with libpipewire //p'), null sink only)")"
  if [ -f "$WORK/tls/relay-cert.pem" ]; then
    echo "relay_leaf_issuer=$(openssl x509 -in "$WORK/tls/relay-cert.pem" -noout -issuer | sed 's/^issuer=//')"
    echo "relay_leaf_not_after=$(openssl x509 -in "$WORK/tls/relay-cert.pem" -noout -enddate | sed 's/^notAfter=//')"
  fi
  echo "page_manifest_sha256=$(sha "$WORK/page/manifest.json")"
  echo "page_build=$(python3 -I -c 'import json,sys; print(json.load(open(sys.argv[1]))["build_id"])' "$WORK/page/manifest.json")"
  echo "playwright=$(python3 -I -c 'import json,sys; print(json.load(open(sys.argv[1]))["version"])' "$PW/node_modules/playwright/package.json")"
  case " $BROWSERS " in *" chromium "*)
    echo "chromium=$("$CHROMIUM" --version 2> /dev/null || echo unknown)"
    echo "chromium_launcher_sha256=$(sha "$CHROMIUM") ($CHROMIUM)"
    for f in "$CHROMIUM_DIR/chromium" "$CHROMIUM_DIR/chrome"; do if [ -f "$f" ]; then echo "chromium_binary_sha256=$(sha "$f") ($f)"; fi; done
    echo "chromium_tree_sha256=$(tree_sha "$CHROMIUM_DIR") ($CHROMIUM_DIR)" ;;
  esac
  if [ -n "$FIREFOX" ]; then
    echo "firefox_binary_sha256=$(sha "$FIREFOX") ($FIREFOX)"
    echo "firefox_tree_sha256=$(tree_sha "$(dirname "$FIREFOX")") (libxul and all; $(basename "$(dirname "$(dirname "$FIREFOX")")"))"
  fi
  echo "deadline_gateway_s=$GATEWAY_S (DEVIATION: packet 300)"
  echo "deadline_run_s=$RUN_S (DEVIATION: packet 900)"
  echo "deadline_hold_s=$HOLD_S deadline_browser_s=$BROWSER_S (the packet states none)"
  echo "deadline_gateway_ready_s=30 deadline_gateway_stop_s=10 deadline_wire_read_s=5 (as the packet)"
  echo "node=$("$NODE" --version) ($NODE)"
  echo "kernel=$(uname -r)"
  echo "source=$(git -C "$REPO" rev-parse HEAD 2> /dev/null || echo unknown) dirty=$(git -C "$REPO" status --porcelain 2> /dev/null | wc -l)"
} | sanitize > "$OUT/r1-receipt.txt"

export R3_GATEWAY_BIN="$WORK/bin/mjolnir-gateway" R3_WORK="$WORK/cases" \
  R3_CERT="$WORK/tls/cert.pem" R3_KEY="$WORK/tls/key.pem" R3_CA="$WORK/tls/ca.pem" \
  R3_TLS_PORT=18443 R3_PLAIN_PORT=18080 R3_PAGE_DIR="$WORK/page" \
  R3_GATEWAY_PREFIX="$(command -v setpriv) --reuid=$GW_UID --regid=$GW_GID --clear-groups --" \
  R3_GW_UID="$GW_UID" R3_SOCKET_GID="$GW_GID" MIX_BUILD_ROOT="$WORK/_build" MIX_ENV=test \
  R1_HOLD_DIR="$WORK/hold" R1_HOLD_MS=$((HOLD_S * 1000)) R1_GATEWAY_LIMIT_S="$GATEWAY_S" \
  HOME="$WORK/home" REPO WORK RUN_UID RUN_GID BROWSERS PW NODE RELAY_KIND RELAY_HOST AUDIO \
  MODE NO_AUDIO_CASE BROWSER_S OBSERVE_S

cat > "$WORK/inner.sh" << 'INNER'
set -euo pipefail
ip link set lo up
mount -t tmpfs -o mode=1777 tmpfs /tmp
if [ -d /var/lib/mjolnir/btrfs-test ]; then mount -t tmpfs -o mode=0755 tmpfs /var/lib/mjolnir/btrfs-test; fi
echo "netns: $(ip -o link show | wc -l) link(s); default route: $(ip route show default | wc -l)"
[ "$(ip route show default | wc -l)" = 0 ] || { echo "REFUSED: namespace has a default route"; exit 4; }
U="$WORK/u"
asuser() { setpriv --reuid="$RUN_UID" --regid="$RUN_GID" --init-groups -- env HOME="$U/home" "$@"; }
asuser mkdir -p "$U/home" "$U/relay" "$U/profiles"

xdg=()
audio_pids=()
trap 'for p in "${audio_pids[@]}"; do kill "$p" 2> /dev/null || true; done' EXIT
if [ "$AUDIO" = null-sink ]; then
  A="$U/audio"
  asuser mkdir -p -m 0700 "$A" "$A/xdg" "$A/home/.config/wireplumber/wireplumber.conf.d"
  # No hardware: the private session manager must not open the host's sound cards or Bluetooth.
  asuser tee "$A/home/.config/wireplumber/wireplumber.conf.d/10-r1.conf" > /dev/null << 'WP'
wireplumber.profiles = {
  main = {
    monitor.alsa = disabled
    monitor.alsa-midi = disabled
    monitor.bluez = disabled
    monitor.bluez-midi = disabled
    monitor.v4l2 = disabled
    monitor.libcamera = disabled
    hardware.audio = disabled
    hardware.bluetooth = disabled
    hardware.video-capture = disabled
  }
}
WP
  aenv() { setpriv --reuid="$RUN_UID" --regid="$RUN_GID" --init-groups -- env -u DBUS_SESSION_BUS_ADDRESS -u PULSE_SERVER HOME="$A/home" XDG_RUNTIME_DIR="$A/xdg" "$@"; }
  aenv pipewire > "$A/pipewire.log" 2>&1 &
  audio_pids+=($!)
  for _ in $(seq 1 40); do [ -S "$A/xdg/pipewire-0" ] && break; sleep 0.25; done
  aenv wireplumber > "$A/wireplumber.log" 2>&1 &
  audio_pids+=($!)
  aenv pipewire-pulse > "$A/pipewire-pulse.log" 2>&1 &
  audio_pids+=($!)
  for _ in $(seq 1 40); do [ -S "$A/xdg/pulse/native" ] && break; sleep 0.25; done
  [ -S "$A/xdg/pulse/native" ] || { tail -5 "$A"/*.log; echo "private audio server not up within 10 s"; exit 5; }
  aenv timeout 10 pw-cli create-node adapter '{ factory.name=support.null-audio-sink node.name=r1-null media.class=Audio/Sink object.linger=true audio.position=[FL FR] }' > /dev/null
  sleep 1
  sinks="$(aenv timeout 10 pw-cli ls Node | grep -c 'media.class = "Audio/Sink"' || true)"
  names="$(aenv timeout 10 pw-cli ls Node | sed -n 's/.*node.name = "\(.*\)"/\1/p' | tr '\n' ' ')"
  echo "audio: private PipeWire, $sinks sink(s); nodes: $names"
  [ "$sinks" = 1 ] || { echo "REFUSED: the private audio server has $sinks sinks, expected only the null sink"; exit 5; }
  xdg=(XDG_RUNTIME_DIR="$A/xdg")
fi
relay_leaf="$U/relay/relay.pem"
relay_env=()
if [ "$RELAY_KIND" != leaf ]; then
  relay_leaf="$WORK/tls/relay-cert.pem"
  relay_env=(HARNESS_TLS_CERT="$relay_leaf" HARNESS_TLS_KEY="$WORK/tls/relay-key.pem")
fi
asuser "${relay_env[@]}" "$WORK/bin/harness" relay "$U/relay" > "$U/relay.log" 2>&1 &
relay=$!
for _ in $(seq 1 240); do
  grep -q "relay up" "$U/relay.log" 2> /dev/null && break
  kill -0 "$relay" 2> /dev/null || { tail -20 "$U/relay.log"; echo "relay exited during startup"; exit 5; }
  sleep 0.25
done
grep -q "relay up" "$U/relay.log" || { echo "relay not up within 60 s"; exit 5; }
relay_origin="https://$(sed "s/127.0.0.1/$RELAY_HOST/" "$U/relay/relay.txt")"
[ "$RELAY_KIND" = leaf ] || [ ! -e "$U/relay/relay.pem" ] || { echo "harness minted its own leaf: it ignored HARNESS_TLS_CERT"; exit 5; }
echo "relay up at $relay_origin ($RELAY_KIND; leaf sha256 $(openssl x509 -in "$relay_leaf" -outform der | sha256sum | cut -d' ' -f1))"

(cd "$REPO" && R1_RELAYS="$relay_origin" exec mix test test/mjolnir/call_ingress_gateway_test.exs --only gateway_hold --trace) > "$WORK/hold.log" 2>&1 &
hold=$!
for _ in $(seq 1 2400); do
  [ -s "$WORK/hold/ready" ] && break
  kill -0 "$hold" 2> /dev/null || { tail -40 "$WORK/hold.log"; echo "hold exited before ready"; exit 6; }
  sleep 0.25
done
[ -s "$WORK/hold/ready" ] || { tail -40 "$WORK/hold.log"; echo "hold not ready within 600 s"; exit 6; }
origin="$(cat "$WORK/hold/ready")"
echo "page held at $origin (real gateway TLS -> unix socket -> CallIngress; staged page)"

# The executables that really ran: every browser process of this network namespace, by /proc/exe.
self_net="$(readlink /proc/self/ns/net)"
watch_exes() {
  while sleep 2; do
    for p in /proc/[0-9]*; do
      [ "$(readlink "$p/ns/net" 2> /dev/null)" = "$self_net" ] || continue
      readlink "$p/exe" 2> /dev/null || true
    done | grep -Ei 'chrom|firefox' | sort -u >> "$WORK/exes.txt" || true
  done
}
watch_exes &
audio_pids+=($!)

# drive BROWSER RESULT LIMIT_S [ENV=VALUE ...]
drive() {
  local b="$1" result="$2" limit="$3"
  shift 3
  asuser PLAYWRIGHT_BROWSERS_PATH="$PW/browsers" R1_BROWSER="$b" R1_ORIGIN="$origin" R1_MODE="$MODE" \
    R1_PAGE_CA="$R3_CA" R1_RELAY_DIR="$U/relay" R1_HARNESS="$WORK/bin/harness" R1_PW="$PW" \
    R1_WORK="$U/profiles" R1_OUT="$U/$result" R1_PAGE_CERT="$R3_CERT" R1_PAGE_KEY="$R3_KEY" \
    R1_MANIFEST="$WORK/page/manifest.json" R1_RELAY_KIND="$RELAY_KIND" R1_RELAY_HOST="$RELAY_HOST" \
    R1_RELAY_LEAF="$relay_leaf" R1_RELAY_CA="$WORK/tls/relay-ca.pem" "$@" \
    timeout -k 15 "$limit" "$NODE" "$REPO/clients/call-crypto/browser/r1-exec.mjs"
}
rc=0 # the stack and the drivers; the verdict reads failed cells from the results themselves
for b in $BROWSERS; do
  echo "== $b ($MODE) =="
  brc=0
  drive "$b" "r1-$b.json" "$BROWSER_S" "${xdg[@]}" R1_AUDIO="$AUDIO" || brc=$?
  echo "$b rc=$brc"
  case "$brc" in 0 | 1) ;; *) rc=1 ;; esac
done
if [ "$NO_AUDIO_CASE" = 1 ]; then
  echo "== firefox with no reachable audio server (observation, never a gate cell) =="
  asuser mkdir -p -m 0700 "$U/no-audio"
  orc=0
  drive firefox r1-firefox-no-audio.json "$OBSERVE_S" R1_CASE=no-audio R1_AUDIO=none \
    XDG_RUNTIME_DIR="$U/no-audio" PULSE_SERVER="unix:$U/no-audio/none" PIPEWIRE_REMOTE=none || orc=$?
  echo "no-audio observation rc=$orc (not counted)"
fi

touch "$WORK/hold/stop"
hrc=0
timeout 60 tail --pid="$hold" -f /dev/null || true
if kill -0 "$hold" 2> /dev/null; then kill -KILL "$hold"; hrc=124; else wait "$hold" || hrc=$?; fi
echo "hold rc=$hrc"
grep -E "^\s+\* test|tests?, |Result:|\*\* \(" "$WORK/hold.log" || true
[ "$hrc" = 0 ] || rc=1
kill -0 "$relay" 2> /dev/null || { echo "relay died during the run"; rc=1; }
touch "$U/relay/stop"
timeout 30 tail --pid="$relay" -f /dev/null || kill -KILL "$relay" 2> /dev/null || true
vrc=0
asuser "$NODE" "$REPO/clients/call-crypto/browser/r1-verdict.mjs" "$MODE" "$BROWSERS" "$rc" "$U" || vrc=$?
exit "$vrc"
INNER

set +e
timeout -k 15 "$RUN_S" unshare --mount --net --propagation private bash "$WORK/inner.sh" 2>&1 | sanitize | tee "$OUT/r1-run.log"
rc=${PIPESTATUS[0]}
set -e
for f in "$WORK"/u/r1-*.json; do
  if [ -f "$f" ]; then sanitize < "$f" > "$OUT/$(basename "$f")"; fi
done
if [ -f "$WORK/hold.log" ]; then sanitize < "$WORK/hold.log" > "$OUT/r1-hold.log"; fi
if [ -f "$WORK/u/relay.log" ]; then { echo "# last 200 of $(wc -l < "$WORK/u/relay.log") lines"; tail -200 "$WORK/u/relay.log"; } | sanitize > "$OUT/r1-relay.log"; fi
{
  if [ -s "$WORK/exes.txt" ]; then
    sort -u "$WORK/exes.txt" | while read -r exe; do echo "observed_executable_sha256=$(sha "$exe" 2> /dev/null || echo unreadable) ($exe)"; done
  else
    echo "observed_executable=NONE (no browser process was seen in the namespace)"
  fi
} | sanitize >> "$OUT/r1-receipt.txt"
grep -qE '^R1 (ACCEPTANCE RUN|DIAGNOSTIC)' "$OUT/r1-run.log" || echo "R1: NO VERDICT: the run ended before the browsers' results were judged" | tee -a "$OUT/r1-run.log"
echo "rc=$rc" | tee -a "$OUT/r1-run.log"
# The same sanitized logs under names Git tracks.
for n in run hold relay; do if [ -f "$OUT/r1-$n.log" ]; then cp "$OUT/r1-$n.log" "$OUT/r1-$n.txt"; fi; done
if [ -n "${SUDO_UID:-}" ]; then chown "$SUDO_UID:${SUDO_GID:-$SUDO_UID}" "$OUT"/r1-* 2> /dev/null || true; fi
exit "$rc"
