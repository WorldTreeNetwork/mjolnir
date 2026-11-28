#!/bin/bash
# Framework eight-PC run. Does not start a CI container. Does not touch Brave.
set -u
P=/tmp/eight-pc-720
BIN=/tmp/mj13-4bd-tgt/release
EV=$P/evidence
ROOT=$P/www
mkdir -p "$EV" "$ROOT/page" "$ROOT/src" "$P/tokens"
redact() { sed -E 's/eyJ[A-Za-z0-9_-]+\.[A-Za-z0-9_-]+\.[A-Za-z0-9_-]+/[jwt]/g'; }

load=$(awk '{print $1}' /proc/loadavg)
echo "load_at_start $load" | tee "$EV/resources.txt"
python3 - <<'PY'
import os
load=float(open("/proc/loadavg").read().split()[0])
if load > 6:
    raise SystemExit(f"load {load} too high")
PY

{
  echo "platform framework"
  echo "git_host $(git -C /home/dorje/work/IdentiKey/mjolnir rev-parse HEAD)"
  echo "chromium $(/usr/bin/chromium --version)"
  sha256sum "$BIN/mjolnir-edge" "$BIN/mjolnir-relay"
  echo "y4m $(python3 -c 'print(open("/tmp/mj15-run/move.y4m","rb").read(80))')"
  echo "wav $(python3 -c 'import wave; w=wave.open("/tmp/mj15-run/move.wav"); print(w.getnchannels(), w.getframerate(), w.getnframes())')"
  echo "thresholds 20s 1280x720 frames>=300 freeze_delta=0 audio_energy pcs=8"
} > "$EV/identities.txt"

cp -a "$P/src-page/." "$ROOT/page/"
cp -a "$P/src-room/." "$ROOT/src/"
printf 'window.MJOLNIR_ROOM_ORIGIN = "http://127.0.0.1:18471";\n' > "$ROOT/page/config.js"
(cd "$ROOT" && find page src -type f -print0 | sort -z | xargs -0 sha256sum) > "$EV/page-hashes.txt"

for port in 18471 19471 18171; do
  pids=$(ss -lntup 2>/dev/null | sed -n "s/.*:${port} .*pid=\\([0-9]*\\).*/\\1/p" | sort -u)
  for pid in $pids; do
    cmd=$(ps -p "$pid" -o args=)
    case "$cmd" in
      *mjolnir-edge*|*mjolnir-relay*|*http.server\ 18171*) kill "$pid" 2>/dev/null || true ;;
    esac
  done
done

SUB=$(python3 -c 'print("09"*32)')
cat > "$P/mint.exs" <<'EXS'
owner = System.fetch_env!("MINT_SUB")
key = System.fetch_env!("MINT_KEY")
env = System.fetch_env!("MINT_ENV")
out = System.fetch_env!("MINT_OUT")
caller = %{kind: :user, scopes: "relay:join", sub: owner}
opts = [key_path: key, env_path: env, uid: 1000]
mint = fn participant, name ->
  case Mjolnir.Relay.Mint.issue(caller, "r8", participant, %{"kind" => "open", "ttl" => 600}, opts) do
    {:ok, minted} ->
      File.write!(Path.join(out, name <> ".tok"), minted.token)
      File.write!(Path.join(out, name <> ".meta"), minted.root)
      IO.puts("minted #{name} root_len=#{String.length(minted.root)}")
    other ->
      IO.inspect(other)
      System.halt(1)
  end
end
Enum.each(~w(view p1 p2 p3 p4 p5 p6 p7), fn name -> mint.(name, name) end)
EXS
cd /home/dorje/work/IdentiKey/mjolnir
PATH="$HOME/.local/share/mise/shims:$PATH" \
  MINT_SUB="$SUB" MINT_KEY=/tmp/mj15-run/mint/current.jwk MINT_ENV=/tmp/mj15-run/relay.env MINT_OUT="$P/tokens" \
  MIX_ENV=test mix run --no-start --no-deps-check "$P/mint.exs" >"$EV/mix.txt" 2>&1 || { echo MINT_FAIL; tail -30 "$EV/mix.txt"; exit 1; }
python3 - <<PY
from pathlib import Path
p=Path("$P/tokens")
lines=[]
for name in "view p1 p2 p3 p4 p5 p6 p7".split():
    root=(p/f"{name}.meta").read_text().strip()
    lines.append(f"{name} root_len={len(root)}")
Path("$EV/mint.txt").write_text("\\n".join(lines)+"\\n")
print(lines[0])
PY

export MJOLNIR_RELAY_HOST=localhost MJOLNIR_RELAY_BIND=127.0.0.1:19471
export MJOLNIR_RELAY_TLS_DIR=/tmp/mj15-run/tls
export MJOLNIR_RELAY_KEYS=/var/tmp/mj15-keys/relay-keys.json
export MJOLNIR_RELAY_KEYS_ACTIVE=$P/keys.active
export MJOLNIR_RELAY_STATE_DIR=$P/state
export MJOLNIR_RELAY_LOCATOR=$P/locator.json
export MJOLNIR_RELAY_TOKEN_MAX_TTL=3600
mkdir -p "$P/state"
nohup "$BIN/mjolnir-relay" >"$EV/relay.log" 2>&1 &
RELAY_PID=$!
export MJOLNIR_EDGE_KEYS=/var/tmp/mj15-keys/relay-keys.json
export MJOLNIR_EDGE_RELAY=https://localhost:19471
export MJOLNIR_EDGE_TLS_ROOT=/tmp/mj15-run/tls/cert.pem
export MJOLNIR_EDGE_BIND=127.0.0.1:18471
export MJOLNIR_EDGE_MEDIA=127.0.0.1:0
export MJOLNIR_EDGE_ORIGINS=http://127.0.0.1:18171
export MJOLNIR_EDGE_MAX_TTL=3600
nohup "$BIN/mjolnir-edge" >"$EV/edge.log" 2>&1 &
EDGE_PID=$!
nohup python3 -m http.server 18171 --bind 127.0.0.1 --directory "$ROOT" >"$EV/pages.log" 2>&1 &
PAGES_PID=$!
echo "pids relay=$RELAY_PID edge=$EDGE_PID pages=$PAGES_PID" | tee "$EV/pids.txt"
cleanup() { kill "$RELAY_PID" "$EDGE_PID" "$PAGES_PID" 2>/dev/null || true; }
trap cleanup EXIT
for i in $(seq 1 50); do
  grep -q "edge admission listening" "$EV/edge.log" && break
  sleep 0.2
done
grep -q "edge admission listening" "$EV/edge.log" || { echo EDGE_NOT_LISTENING; tail -40 "$EV/edge.log"; exit 1; }

ROOT_VALUE=$(head -1 "$P/tokens/view.meta")
export ROOT="$ROOT_VALUE" PAGE_ORIGIN=http://127.0.0.1:18171
export Y4M=/tmp/mj15-run/move.y4m WAV=/tmp/mj15-run/move.wav REPORT=$EV/summary.json
for name in view p1 p2 p3 p4 p5 p6 p7; do
  export "TOK_${name}=$(cat "$P/tokens/$name.tok")"
done
# Resource samples of our edge only, during the driver.
( while kill -0 "$EDGE_PID" 2>/dev/null; do
    ps -p "$EDGE_PID" -o pid,pcpu,rss,etime= >> "$EV/resources.txt"
    sleep 1
  done ) &
SAMP=$!
node "$P/driver.mjs" >"$EV/driver.txt" 2>&1
NODE_RC=$?
kill "$SAMP" 2>/dev/null || true
echo "node_rc=$NODE_RC" | tee -a "$EV/driver.txt"
redact < "$EV/edge.log" > "$EV/edge.sanitized.log"
redact < "$EV/relay.log" > "$EV/relay.sanitized.log"
echo "load_at_end $(awk '{print $1}' /proc/loadavg)" >> "$EV/resources.txt"
echo EIGHT_PC_DONE rc=$NODE_RC
exit $NODE_RC
