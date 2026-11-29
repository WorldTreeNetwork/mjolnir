#!/bin/bash
# Framework viewer, seven paced native publishers. Does not touch Brave.
# Native ingress is not a WHIP proof. Aborts before the viewer if send cadence is under 27 fps.
set -u
P=/tmp/eight-pc-native-run
BIN=/tmp/mj13-4bd-tgt/release
HARNESS=/tmp/kf-h1/debug/harness
EV=$P/evidence
ROOT=$P/www
mkdir -p "$EV" "$ROOT/page" "$ROOT/src" "$P/tokens" "$P/state"
redact() { sed -E 's/eyJ[A-Za-z0-9_-]+\.[A-Za-z0-9_-]+\.[A-Za-z0-9_-]+/[jwt]/g'; }
load=$(awk '{print $1}' /proc/loadavg)
echo "load_at_start $load" | tee "$EV/resources.txt"
python3 - <<'PY'
load=float(open("/proc/loadavg").read().split()[0])
if load > 6:
    raise SystemExit(f"load {load} too high")
PY
test -f "$P/counter-pub.mkv"
test -x "$HARNESS"
{
  echo "platform framework"
  echo "ingress native-moq-vp8 paced preencode"
  echo "not_whip_scalability"
  echo "git_host $(git -C /home/dorje/work/IdentiKey/mjolnir rev-parse HEAD)"
  echo "chromium $(/usr/bin/chromium --version)"
  sha256sum "$BIN/mjolnir-edge" "$BIN/mjolnir-relay" "$HARNESS" "$P/counter-pub.mkv"
  ffprobe -hide_banner -v error -show_entries stream=codec_name,width,height,r_frame_rate -of default=nw=1 "$P/counter-pub.mkv"
} > "$EV/identities.txt"

cp -a /tmp/eight-pc-720/src-page/. "$ROOT/page/"
cp -a /tmp/eight-pc-720/src-room/. "$ROOT/src/"
printf 'window.MJOLNIR_ROOM_ORIGIN = "http://127.0.0.1:18481";\n' > "$ROOT/page/config.js"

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
  MIX_ENV=test mix run --no-start --no-deps-check "$P/mint.exs" >"$EV/mix.txt" 2>&1 || { echo MINT_FAIL; tail -20 "$EV/mix.txt"; exit 1; }

export MJOLNIR_RELAY_HOST=localhost MJOLNIR_RELAY_BIND=127.0.0.1:19481
export MJOLNIR_RELAY_TLS_DIR=/tmp/mj15-run/tls
export MJOLNIR_RELAY_KEYS=/var/tmp/mj15-keys/relay-keys.json
export MJOLNIR_RELAY_KEYS_ACTIVE=$P/keys.active
export MJOLNIR_RELAY_STATE_DIR=$P/state
export MJOLNIR_RELAY_LOCATOR=$P/locator.json
export MJOLNIR_RELAY_TOKEN_MAX_TTL=3600
OWNED=$EV/owned.pids
: >"$OWNED"
: >"$EV/cleanup.txt"
note_pid() { echo "$1 $2" >>"$OWNED"; }
stop_one() {
	local pid=$1
	if ! kill -0 "$pid" 2>/dev/null; then
		echo "dead $pid" >>"$EV/cleanup.txt"
		return 0
	fi
	local kids k n=0
	kids=$(pgrep -P "$pid" || true)
	for k in $kids; do
		kill "$k" 2>/dev/null || true
	done
	kill "$pid" 2>/dev/null || true
	while kill -0 "$pid" 2>/dev/null && [ "$n" -lt 20 ]; do
		sleep 0.1
		n=$((n + 1))
	done
	if kill -0 "$pid" 2>/dev/null; then
		kill -9 "$pid" 2>/dev/null || true
		for k in $kids; do
			if kill -0 "$k" 2>/dev/null; then
				kill -9 "$k" 2>/dev/null || true
			fi
		done
		if kill -0 "$pid" 2>/dev/null; then
			echo "still-up $pid" >>"$EV/cleanup.txt"
		else
			echo "sigkill $pid" >>"$EV/cleanup.txt"
		fi
	else
		echo "sigterm $pid" >>"$EV/cleanup.txt"
	fi
}
cleanup() {
	[ -f "$OWNED" ] || return 0
	local pid name
	tac "$OWNED" | while read -r pid name; do
		stop_one "$pid"
	done
}
trap cleanup EXIT
shopt -s huponexit
"$BIN/mjolnir-relay" >"$EV/relay.log" 2>&1 &
RELAY_PID=$!
note_pid "$RELAY_PID" relay
export MJOLNIR_EDGE_KEYS=/var/tmp/mj15-keys/relay-keys.json
export MJOLNIR_EDGE_RELAY=https://localhost:19481
export MJOLNIR_EDGE_TLS_ROOT=/tmp/mj15-run/tls/cert.pem
export MJOLNIR_EDGE_BIND=127.0.0.1:18481
export MJOLNIR_EDGE_MEDIA=127.0.0.1:0
export MJOLNIR_EDGE_ORIGINS=http://127.0.0.1:18181
export MJOLNIR_EDGE_MAX_TTL=3600
"$BIN/mjolnir-edge" >"$EV/edge.log" 2>&1 &
EDGE_PID=$!
note_pid "$EDGE_PID" edge
python3 -m http.server 18181 --bind 127.0.0.1 --directory "$ROOT" >"$EV/pages.log" 2>&1 &
PAGES_PID=$!
note_pid "$PAGES_PID" pages
pubs=()
for i in $(seq 1 50); do grep -q "edge admission listening" "$EV/edge.log" && break; sleep 0.2; done
grep -q "edge admission listening" "$EV/edge.log" || { echo EDGE_NOT_LISTENING; tail -30 "$EV/edge.log"; exit 1; }
echo "pids relay=$RELAY_PID edge=$EDGE_PID pages=$PAGES_PID" | tee "$EV/pids.txt"

for name in p1 p2 p3 p4 p5 p6 p7; do
  tok=$(cat "$P/tokens/$name.tok")
  bash -c "ffmpeg -hide_banner -loglevel error -re -stream_loop -1 -i '$P/counter-pub.mkv' -c copy -f matroska -live 1 -cluster_time_limit 20 -cluster_size_limit 4096 -progress '$P/$name.progress' - | PUBLISH_FORMAT=mkv '$HARNESS' publish 'https://127.0.0.1:19481/?jwt=${tok}' '$name/cam'" >"$P/$name.pub.log" 2>&1 &
  pubs+=($!)
  note_pid "${pubs[-1]}" "$name"
done
sleep 6
python3 - <<PY
from pathlib import Path
bad=[]
for name in "p1 p2 p3 p4 p5 p6 p7".split():
    text=Path("$P")/f"{name}.progress"
    frame=0
    if text.exists():
        for line in text.read_text(errors="replace").splitlines():
            if line.startswith("frame="):
                frame=int(line.split("=",1)[1])
    fps=frame/6.0
    err=""
    log=Path("$P")/f"{name}.pub.log"
    if log.exists() and "Error:" in log.read_text(errors="replace"):
        err=" import-error"
        bad.append(name)
    print(f"warmup {name} frames={frame} fps={fps:.1f}{err}")
    if fps < 27:
        bad.append(name)
if bad:
    raise SystemExit("cadence not ready: "+", ".join(bad))
PY
if [ $? -ne 0 ]; then echo CADENCE_ABORT; exit 1; fi
echo WARMUP_OK | tee "$EV/warmup.txt"
# The pipe's ffmpeg pid is not $!. Record children before the viewer.
pgrep -P "${pubs[0]}" -a > "$EV/pub-children.txt" || true
export FRAMEWORK_SLOT=released
export PW_PACKAGE=/tmp/kf-pw/package.json
export PAGE_ORIGIN=http://127.0.0.1:18181
export TOKEN_DIR=$P/tokens
export CHROMIUM=/usr/bin/chromium
export Y4M=/tmp/mj15-run/move.y4m
export WAV=/tmp/mj15-run/move.wav
export REPORT=$EV/summary.json
export SECONDS=20
date +%s > "$EV/viewer-start.txt"
node "$P/viewer.mjs" >"$EV/viewer.txt" 2>&1
NODE_RC=$?
date +%s > "$EV/viewer-end.txt"
echo "node_rc=$NODE_RC" | tee -a "$EV/viewer.txt"
python3 - <<'PY'
from pathlib import Path
p=Path("/tmp/eight-pc-native-run")
start=int((p/"evidence/viewer-start.txt").read_text())
end=int((p/"evidence/viewer-end.txt").read_text())
span=max(1, end-start)
lines=[]
for name in "p1 p2 p3 p4 p5 p6 p7".split():
    frame=0
    prog=p/f"{name}.progress"
    if prog.exists():
        for line in prog.read_text(errors="replace").splitlines():
            if line.startswith("frame="):
                frame=int(line.split("=",1)[1])
    lines.append(f"{name} frames={frame} over_viewer_window_s={span} fps={frame/span:.2f} native-ingress")
(p/"evidence/source-during-viewer.txt").write_text("\n".join(lines)+"\n")
print("\n".join(lines))
PY
redact < "$EV/edge.log" > "$EV/edge.sanitized.log"
redact < "$EV/relay.log" > "$EV/relay.sanitized.log"
echo "load_at_end $(cat /proc/loadavg)" >> "$EV/resources.txt"
echo NATIVE_8_DONE rc=$NODE_RC
exit $NODE_RC
