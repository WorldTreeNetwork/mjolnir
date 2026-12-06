#!/bin/bash
# C5 shared vectors in browsers: stage the pinned @moq/e2ee src + exact draft JSON, serve with
# Vite on 127.0.0.1 (a secure context), drive Chromium and Firefox. Framework-local.
#   MOQ_ROOT  pinned moq JS archive root (has js/e2ee/src, drafts/, node_modules); default ~/c2-proof/moq
#   VITE_CMD  e.g. "/usr/bin/node $MOQ_ROOT/node_modules/vite/bin/vite.js"
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
MOQ_ROOT=${MOQ_ROOT:-$HOME/c2-proof/moq}
EXPECTED_SHA=b3327368cd46a16aa23967b0290963cd6eaafc3715d29c96d7665839e1399f6f
PORT=${VECTORS_PORT:-18132}
VITE_CMD=${VITE_CMD:-"/usr/bin/node $MOQ_ROOT/node_modules/vite/bin/vite.js"}
die() { echo "FAIL: $*" >&2; exit 1; }
actual=$(sha256sum "$MOQ_ROOT/drafts/moq-e2ee-01-wip.json" | cut -d' ' -f1)
[ "$actual" = "$EXPECTED_SHA" ] || die "draft JSON $actual is not the reviewed pin"
! (exec 3<>/dev/tcp/127.0.0.1/$PORT) 2>/dev/null || die "port $PORT busy"
stage=$(mktemp -d /tmp/mjC2-vectors.XXXXXX)
vite=""
cleanup() { # keep the driver's status; Vite's TERM status is not the result
  local rc=$?
  set +e
  [ -z "$vite" ] || { kill -TERM "$vite" 2>/dev/null; wait "$vite" 2>/dev/null; }
  rm -rf "$stage"
  exit "$rc"
}
trap cleanup EXIT
mkdir -p "$stage/js/e2ee" "$stage/drafts"
cp -R "$MOQ_ROOT/js/e2ee/src" "$stage/js/e2ee/src"
cp "$MOQ_ROOT/js/e2ee/package.json" "$stage/js/e2ee/package.json"
cp "$MOQ_ROOT/drafts/moq-e2ee-01-wip.json" "$stage/drafts/"
if [ "${VECTORS_NEGATIVE:-}" = 1 ]; then
  # Negative control: flip one hex digit of groups[0].payload in the STAGED copy only.
  node -e '
    const fs = require("fs"), f = process.argv[1], j = JSON.parse(fs.readFileSync(f, "utf8"));
    const p = j.groups[0].payload; j.groups[0].payload = (p[0] === "0" ? "1" : "0") + p.slice(1);
    fs.writeFileSync(f, JSON.stringify(j));' "$stage/drafts/moq-e2ee-01-wip.json"
  echo "# NEGATIVE control: staged JSON $(sha256sum "$stage/drafts/moq-e2ee-01-wip.json" | cut -d' ' -f1) (groups[0].payload altered)"
fi
ln -s "$MOQ_ROOT/node_modules" "$stage/node_modules"
cp "$here"/{index.html,vectors-page.ts,bun-test-shim.ts,vite.config.ts} "$stage/"
echo "# pin JSON $actual"
echo "# vectors.test.ts source $(sha256sum "$MOQ_ROOT/js/e2ee/src/vectors.test.ts" | cut -d' ' -f1) staged $(sha256sum "$stage/js/e2ee/src/vectors.test.ts" | cut -d' ' -f1)"
echo "# e2ee src tree $(cd "$MOQ_ROOT/js/e2ee/src" && find . -type f -print0 | sort -z | xargs -0 sha256sum | sha256sum | cut -c1-64)"
(cd "$stage" && exec $VITE_CMD --config vite.config.ts --port "$PORT") > "$stage.vite.log" 2>&1 &
vite=$!
for _ in $(seq 1 240); do curl -fsS "http://127.0.0.1:$PORT/index.html" >/dev/null 2>&1 && break; sleep 0.25; done
curl -fsS "http://127.0.0.1:$PORT/index.html" >/dev/null || { cat "$stage.vite.log"; die "vite did not serve"; }
EXPECTED_SHA=$EXPECTED_SHA EXPECT_NEGATIVE=${VECTORS_NEGATIVE:-} node "$here/drive-vectors.mjs" "http://127.0.0.1:$PORT/index.html"
