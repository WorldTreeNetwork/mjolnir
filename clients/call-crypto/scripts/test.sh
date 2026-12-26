#!/usr/bin/env bash
# The exact C2 test/type toolchain. Verifies pinned inputs before any import, then runs:
#   node --test  (transport-free files; Node cannot strip types inside node_modules)
#   bun test     (all files, including pinned-adapter suites)
#   tsc 6.0.3 --strict over every .ts here, types from the verified node_modules/@types
# TSC may point at a local tsc 6.0.3 binary; default is `npx -p typescript@6.0.3 tsc`.
#
# Capture: every step's complete raw output is kept in $RAW_DIR/<step>.log (default: a fresh
# directory under $TMPDIR, printed at start and end) with its exit status in
# $RAW_DIR/<step>.rc. The console shows a short summary plus EVERY failing test line
# (any `(fail)` / `not ok` / `✖` line, whatever its name looks like), so a failure is always
# named. All steps run; the script exits non-zero if any step failed.
set -uo pipefail
cd "$(dirname "$0")/.."
RAW_DIR=${RAW_DIR:-$(mktemp -d "${TMPDIR:-/tmp}/call-crypto-test.XXXXXX")}
mkdir -p "$RAW_DIR"
echo "# raw logs: $RAW_DIR ($(date -u +%FT%TZ))"
failed=()

# step NAME SUMMARY_REGEX CMD...   — run CMD, keep raw output and rc, print summary + failures.
step() {
  local name=$1 summary=$2; shift 2
  local log="$RAW_DIR/$name.log"
  "$@" >"$log" 2>&1
  local rc=$?
  echo "$rc" >"$RAW_DIR/$name.rc"
  echo "# $name: rc=$rc"
  [ -n "$summary" ] && grep -E "$summary" "$log" || true
  grep -E '^\(fail\)|^not ok|^✖|^error:|Error:' "$log" | head -200 || true
  [ "$rc" -eq 0 ] || failed+=("$name(rc=$rc)")
  return 0
}

step pinned-deps '' scripts/pinned-deps.sh verify
[ "$(cat "$RAW_DIR/pinned-deps.rc")" = 0 ] || { echo "pinned inputs unverified; stopping" >&2; exit 1; }
step events '^ℹ (tests|pass|fail)' node --test browser/events.test.mjs
# C3 R1 harness: its predicates, and its driver against a model browser (no real browser).
step r1-harness '^ℹ (tests|pass|fail)' node --test browser/r1-checks.test.mjs browser/r1-exec.test.mjs
step lifecycle '^Ran|^OK|^FAILED' python3 browser/lifecycle.test.py
echo "# node $(node -v)"
step node '^ℹ (tests|pass|fail)' node --test manifest.test.ts relay-parity.test.ts reader-policy.test.ts reader-policy.random.test.ts writable-signal.test.ts call/call.test.ts call/session.test.ts page/ports.test.ts
echo "# bun $(bun -v)"
step bun '^ *[0-9]+ (pass|fail)$|^Ran' bun test manifest.test.ts relay-parity.test.ts reader-policy.test.ts reader-policy.random.test.ts owned-reader.pinned.test.ts bridge.pinned.test.ts c2-review.pinned.test.ts lite06.pinned.test.ts c2-errors.pinned.test.ts session-close.pinned.test.ts c5-tamper.pinned.test.ts c5-order.pinned.test.ts writable-signal.test.ts call/call.test.ts call/session.test.ts page/ports.test.ts
# C3 build/serving acceptance over a finalized build (CALL_PAGE_DIR, default <repo>/priv/call); skips without one.
step page-build '^ℹ (tests|pass|fail|skipped)' node --test page/build.test.mjs
step vectors '^ *[0-9]+ (pass|fail)$|^Ran|^# shared' scripts/test-vectors.sh
TSC=${TSC:-npx -p typescript@6.0.3 tsc}
v=$($TSC --version)
if [ "$v" = "Version 6.0.3" ]; then
  step tsc '' $TSC --noEmit --strict --target ES2024 --lib ES2024,DOM --module nodenext --allowImportingTsExtensions --skipLibCheck --typeRoots node_modules/@types --types node ./*.ts ./call/*.ts ./page/ports.ts ./page/ports.test.ts
  grep -E 'error TS' "$RAW_DIR/tsc.log" | head -50 || true
else
  echo "need tsc 6.0.3, got $v" >&2; failed+=("tsc-version")
fi
echo "# raw logs: $RAW_DIR ($(date -u +%FT%TZ))"
if [ ${#failed[@]} -gt 0 ]; then echo "FAILED: ${failed[*]}"; exit 1; fi
echo "ALL OK"
