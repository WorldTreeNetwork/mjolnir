#!/usr/bin/env bash
# Three WHIP row-F captures (off, trial, saturated) then quality.py.
# Refuses while another Chromium capture is already on this machine.
# Does not start a browser, does not unset CI_STRICT, does not deploy.
# Usage, on Framework, from this directory:
#   LAN=10.x BIN=/tmp/kf-gate/debug ./quality-run.sh
# Optional: P_ROOT=/tmp/kf-quality CHROMIUM_BIN=/usr/bin/chromium
set -u
here=$(cd "$(dirname "$0")" && pwd)
if pgrep -af "npm exec chrome" | grep -v "pgrep" >/dev/null \
  || pgrep -af chrome-devtools | grep -v pgrep >/dev/null; then
  echo "quality_blocked reason=chrome-devtools-or-npm-exec-chrome-already-running"
  exit 3
fi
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
  echo "policy=$policy quality_log=$P/quality.txt capture=$cap"
done
echo QUALITY_RUN_DONE
