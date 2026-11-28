#!/usr/bin/env bash
# Three comparable WHIP row-F captures (off, trial, saturated) then quality.py.
# The source y4m is the same file Chromium fake-captures ($P/alice.y4m).
# Idle chrome-devtools-mcp watchdogs are recorded and are not a block.
# A busy Chromium capture or a high 1-minute load is a block.
# Does not kill other people's Chrome. Does not unset CI_STRICT.
# Usage, on Framework:
#   LAN=10.x BIN=/tmp/kf-after/debug ./quality-run.sh
set -u
set -o pipefail
here=$(cd "$(dirname "$0")" && pwd)
note() { echo "$@"; }

load1=$(awk '{print $1}' /proc/loadavg 2>/dev/null || echo 0)
note "env load1=$load1 mem=$(free -h 2>/dev/null | awk 'NR==2{print $3"/"$2}')"
if command -v nvidia-smi >/dev/null 2>&1; then
  note "env gpu=$(nvidia-smi --query-gpu=utilization.gpu,memory.used --format=csv,noheader 2>/dev/null | head -1)"
fi
devtools=$(ps -eo pcpu,cmd | awk '/chrome-devtools-mcp/ && !/awk/ {c++; s+=$1} END {printf "%d procs cpu_sum=%.1f", c+0, s+0}')
note "env idle_devtools=$devtools (not a block)"
busy_chrome=$(ps -eo pcpu,cmd | awk '/\/usr\/bin\/chromium|chrome-headless-shell|playwright/ && !/awk/ && $1+0 > 10 {print}' | head -5)
if [ -n "$busy_chrome" ]; then
  echo "quality_blocked reason=busy-chromium"
  echo "$busy_chrome"
  exit 3
fi
awk -v l="$load1" 'BEGIN { exit !(l+0 > 8) }' && {
  echo "quality_blocked reason=load1=$load1"
  exit 3
}

: "${LAN:?set LAN}"
: "${BIN:?set BIN to the pinned harness debug dir}"
export CHROMIUM_BIN=${CHROMIUM_BIN:-/usr/bin/chromium}
export HARNESS=${HARNESS:-/tmp/kf-pw}
P_ROOT=${P_ROOT:-/tmp/kf-quality}
mkdir -p "$P_ROOT"
chmod 700 "$P_ROOT"
if [ ! -x "$BIN/harness" ] || [ ! -x "$BIN/edge" ]; then
  echo "quality_blocked reason=missing-pinned-binaries bin=$BIN"
  exit 3
fi
command -v ffmpeg >/dev/null || { echo "quality_blocked reason=ffmpeg-missing"; exit 3; }
note "env lan=$LAN bin=$BIN harness=$HARNESS chromium=$CHROMIUM_BIN p_root=$P_ROOT"
note "env chromium_version=$($CHROMIUM_BIN --version | head -1)"

for policy in off trial saturated; do
  export KEYFRAME_POLICY=$policy
  export P="$P_ROOT/$policy"
  rm -rf "$P"
  mkdir -p "$P"
  echo "=== row F policy=$policy ==="
  if ! LAN="$LAN" BIN="$BIN" KEYFRAME_POLICY="$policy" P="$P" "$here/adopt-whip.sh" F; then
    echo "quality_difference=missing reason=row-f-failed policy=$policy"
    continue
  fi
  cap="$P/f.ivf"
  if [ ! -s "$cap" ]; then
    echo "quality_difference=missing reason=no-ivf policy=$policy dir=$P"
    ls -la "$P" | head -40
    continue
  fi
  python3 "$here/quality.py" --y4m "$P/alice.y4m" --capture "$cap" --work "$P/quality" \
    | tee "$P/quality.txt"
  echo "quality_py_status=${PIPESTATUS[0]} policy=$policy quality_log=$P/quality.txt capture=$cap y4m=$P/alice.y4m"
done
echo QUALITY_RUN_DONE
