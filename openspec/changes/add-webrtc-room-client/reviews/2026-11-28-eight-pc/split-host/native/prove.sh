#!/bin/bash
# Seven paced readers of one pre-encoded IVF. No per-stream encode.
# Logs say native-ingress. A 30/1 header is not the result.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
src=${1:-/tmp/eight-pc-native/counter.ivf}
sec=${2:-8}
log=${3:-/tmp/eight-pc-native/logs}
mkdir -p "$log"
test -f "$src"
pids=()
for n in p1 p2 p3 p4 p5 p6 p7; do
  extra=()
  if [ "$n" = p1 ]; then export PACE_OUT="$log/p1-paced.ivf"; else unset PACE_OUT; fi
  python3 "$here/pace.py" "$src" "$n" "$sec" > "$log/$n.log" &
  pids+=($!)
done
sleep 3
{
  echo "during $(date +%s)"
  ps -o pid=,pcpu=,rss=,command= -p "$(IFS=,; echo "${pids[*]}")"
  sysctl -n vm.loadavg
} > "$log/cpu.txt"
wait "${pids[@]}"
python3 - "$log" <<'PY'
import pathlib, sys
log = pathlib.Path(sys.argv[1])
print("native-ingress summary")
for name in ["p1","p2","p3","p4","p5","p6","p7"]:
    lines = (log/f"{name}.log").read_text().strip().splitlines()
    print(lines[-1])
print((log/"cpu.txt").read_text())
PY
if [ -f "$log/p1-paced.ivf" ]; then
  ffmpeg -hide_banner -i "$log/p1-paced.ivf" -f null - 2>&1 | awk '/Stream|frame=/'
fi
