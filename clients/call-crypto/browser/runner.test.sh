#!/bin/bash
# R3 negative probes for i2-cross.sh + drive.mjs WITHOUT a browser, relay, or Rust build.
# Real runner and real driver; mocked only at the boundaries: CROSS (fixture), VITE_CMD (page
# server) and Playwright (PW/PWFF). Each misbehaviour must give a nonzero exit; the honest case 0.
set -uo pipefail
here=$(cd "$(dirname "$0")" && pwd)
T=$(mktemp -d "${TMPDIR:-/tmp}/c2-runner-test.XXXXXX"); trap 'rm -rf "$T"' EXIT
export PAGE_PORT=${TEST_PORT:-18997}
PATHV="alice/OPAQUEOPAQUEOPAQUEOPAQ/01a2aaaa-0000-7000-8000-000000000000"; EPOCH=${PATHV##*/}
# Mock Playwright: the publisher page reports this publication.
mkdir -p "$T/pw/node_modules/playwright"
cat > "$T/pw/node_modules/playwright/index.mjs" <<JS
const page = { on() {}, async goto() {}, async waitForFunction() {},
  async evaluate(fn) { const t = fn.toString();
    if (t.includes("window.error")) return undefined;
    if (t.includes("location.hash")) return "";
    if (t.includes("window.info")) return { path: "$PATHV", epoch: "$EPOCH" };
    if (t.includes("window.logs")) return [];
    throw new Error("unexpected evaluate " + t); } };
const browser = { version: () => "MOCK", async close() {}, async newContext() { return { async newPage() { return page; } }; } };
export const chromium = { async launch() { return browser; } };
export const firefox = { async launch() { return browser; } };
JS
# Mock page servers: ours (with the needle) and an unrelated one.
mkdir -p "$T/ours" "$T/other"; cp "$here/index.html" "$T/ours/index.html"; echo "<title>unrelated</title>" > "$T/other/index.html"
# Mock complete_cross: MODE selects behaviour.
cat > "$T/cross" <<'SH'
#!/bin/bash
set -u
P=$E2EE_PRIVATE
[ "$MODE" = die ] && { echo "fixture crashed" >&2; exit 2; }
openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:P-256 -nodes -keyout "$P/k.pem" -out "$P/relay.pem.partial" -days 7 -subj /CN=localhost -addext subjectAltName=DNS:localhost 2>/dev/null
mv "$P/relay.pem.partial" "$P/relay.pem"
run=$E2EE_RUN_ID; [ "$MODE" = wrongadmission ] && run=someone-else
printf '127.0.0.1:1\nOWNER\nA\nB\nC\n%s\n' "$run" > "$P/admission.txt.partial" && mv "$P/admission.txt.partial" "$P/admission.txt"
rid=$E2EE_RUN_ID; path=$PATHV; ep=$EPOCH; codecs='["codec:avc1.42e01f"]'
case "$MODE" in stale) rid=old-run ;; foreign) path=not-alice/x/y ;; nocodec) codecs='[]' ;; esac
if [ "$MODE" = partial ]; then printf '{"runId":"%s","path":' "$rid" > "$P/native-read-browser.json";
elif [ "$MODE" != silent ]; then
  printf '{"runId":"%s","path":"%s","epoch":"%s","decodedFrames":20,"codecs":%s,"manifest":["video"]}' "$rid" "$path" "$ep" "$codecs" > "$P/n.partial" && mv "$P/n.partial" "$P/native-read-browser.json"
fi
while [ ! -e "$P/stop" ]; do sleep 0.1; done
[ "$MODE" = badexit ] && exit 3
exit 0
SH
chmod +x "$T/cross"
pass=0; fail=0
probe() { # name expect(0|nonzero) MODE vite-dir [setup]
  local name=$1 want=$2 mode=$3 dir=$4 rc
  [ "${5:-}" = occupy ] && { python3 -m http.server "$PAGE_PORT" --bind 127.0.0.1 --directory "$T/other" >/dev/null 2>&1 & occ=$!; sleep 0.7; }
  MODE=$mode PATHV=$PATHV EPOCH=$EPOCH CROSS="$T/cross" PWFF="$T/pw" PW="$T/pw" NATIVE_WAIT_MS=2500 MOQ_PIN_JS="$T/none" \
    VITE_CMD="python3 -m http.server $PAGE_PORT --bind 127.0.0.1 --directory $dir" \
    timeout 90 bash "$here/i2-cross.sh" > "$T/$name.out" 2>&1; rc=$?
  [ "${5:-}" = occupy ] && { kill "$occ"; wait "$occ" 2>/dev/null; }
  local why; why=$( { grep -m1 "^FAIL:" "$T/$name.out" || grep -m1 -oE "\"reasons\":\[[^]]*\]" "$T/$name.out" || true; } | head -1)
  if { [ "$want" = 0 ] && [ $rc = 0 ]; } || { [ "$want" != 0 ] && [ $rc != 0 ]; }; then pass=$((pass+1)); echo "PASS $name (exit $rc) ${why}"; else fail=$((fail+1)); echo "FAIL $name (exit $rc)"; tail -5 "$T/$name.out"; fi
}
export PATHV EPOCH
probe honest 0 good "$T/ours"
probe stale-run-result nonzero stale "$T/ours"
probe foreign-publication nonzero foreign "$T/ours"
probe codec-missing nonzero nocodec "$T/ours"
probe partial-json nonzero partial "$T/ours"
probe no-result nonzero silent "$T/ours"
probe fixture-dies-early nonzero die "$T/ours"
probe fixture-bad-exit nonzero badexit "$T/ours"
probe admission-not-this-run nonzero wrongadmission "$T/ours"
probe wrong-page-server nonzero good "$T/other"
probe port-already-used nonzero good "$T/ours" occupy
echo "runner probes: $pass pass, $fail fail"
[ "$fail" = 0 ]
