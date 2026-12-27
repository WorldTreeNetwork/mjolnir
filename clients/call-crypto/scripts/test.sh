#!/usr/bin/env bash
# The exact C2 test/type toolchain. Verifies pinned inputs before any import, then runs the steps
# listed in scripts/test-manifest.json, the only list of test files:
#   node --test  (transport-free files; Node cannot strip types inside node_modules)
#   bun test     (all files, including pinned-adapter suites)
#   tsc 6.0.3 --strict over every .ts here, types from the verified node_modules/@types
# TSC may point at a local tsc 6.0.3 binary; default is `npx -p typescript@6.0.3 tsc`.
#
# The run fails if a test file in the tree is in no step, if a listed file is missing, if a listed
# step is not reached, or if a file executes fewer tests than listed (scripts/test-manifest.mjs).
# A step whose inputs are not supplied (`needs` in the manifest) is printed as NOT RUN.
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
RAW_DIR=$(cd "$RAW_DIR" && pwd)
echo "# raw logs: $RAW_DIR ($(date -u +%FT%TZ))"
failed=()
accounted=()
not_run=()

# step NAME SUMMARY_REGEX CMD...   — run CMD, keep raw output and rc, print summary + failures.
step() {
  local name=$1 summary=$2; shift 2
  local log="$RAW_DIR/$name.log"
  "$@" >"$log" 2>&1
  local rc=$?
  echo "$rc" >"$RAW_DIR/$name.rc"
  echo "# $name: rc=$rc"
  [ -n "$summary" ] && grep -E "$summary" "$log" || true
  grep -E '^\(fail\)|^not ok|^✖|^FAIL |^error:|Error:' "$log" | head -200 || true
  [ "$rc" -eq 0 ] || failed+=("$name(rc=$rc)")
  return 0
}

manifest() { node scripts/test-manifest.mjs "$@"; }
# counted NAME VARIANT SUMMARY_REGEX CMD...   — a step from the manifest, with its executed counts checked.
counted() {
  local name=$1 variant=$2; shift 2
  rm -f "$RAW_DIR/$name.junit.xml"
  step "$name" "$@"
  accounted+=("$name")
  manifest count "$name" "$RAW_DIR/$name.log" "$RAW_DIR/$name.junit.xml" ${variant:+"$variant"} || failed+=("$name(count)")
}
NODE_SUM='^ℹ (tests|pass|fail|skipped)'
BUN_SUM='^ *[0-9]+ (pass|skip|todo|fail)$|^Ran'
PY_SUM='^Ran|^OK|^FAILED'
# File names in the manifest hold no spaces (checked), so the lists may split.
node_step() {
  # shellcheck disable=SC2046
  counted "$1" "${2:-}" "$NODE_SUM" node --test --test-reporter=spec --test-reporter-destination=stdout \
    --test-reporter=junit --test-reporter-destination="$RAW_DIR/$1.junit.xml" $(manifest files "$1")
}
bun_step() {
  # shellcheck disable=SC2046
  counted "$1" '' "$BUN_SUM" bun test --reporter=junit --reporter-outfile="$RAW_DIR/$1.junit.xml" $(manifest files "$1")
}
not_run() { accounted+=("$1"); not_run+=("$1"); echo "# $1: NOT RUN, needs $2"; }

# browser/i2-cross.sh points browser/node_modules at the caller's workspace. Put back what was there.
runner_probes() {
  local link=browser/node_modules was='' rc
  [ -L "$link" ] && was=$(readlink "$link")
  bash browser/runner.test.sh
  rc=$?
  [ -L "$link" ] && rm "$link"
  [ -z "$was" ] || ln -s "$was" "$link"
  return $rc
}

step pinned-deps '' scripts/pinned-deps.sh verify
[ "$(cat "$RAW_DIR/pinned-deps.rc")" = 0 ] || { echo "pinned inputs unverified; stopping" >&2; exit 1; }
step manifest '^manifest:' manifest check
node_step runner-self
node_step events
# C3 R1 harness: its predicates, and its driver against a model browser (no real browser).
node_step r1-harness
counted lifecycle '' "$PY_SUM" python3 browser/lifecycle.test.py
# The I2 runner and driver against mocks (no browser, relay or Rust build).
counted runner-probes '' '^runner probes:' runner_probes
echo "# node $(node -v)"
node_step node
node_step page-policy
counted header-policy '' "$PY_SUM" python3 -B -m unittest scripts/test_header_policy.py
echo "# bun $(bun -v)"
bun_step bun
bun_step probes
counted lowered-budget '' "$BUN_SUM" scripts/lowered-budget.sh
# C3 build/serving acceptance over a finalized build (CALL_PAGE_DIR, default <repo>/priv/call). Without
# one, all but the no-build count skip. The artifact is named, since a stale one fails here.
page_dir=${CALL_PAGE_DIR:-$(cd ../.. && pwd)/priv/call}
if [ -e "$page_dir/manifest.json" ]; then
  echo "# page artifact: $page_dir"
  python3 -B - "$page_dir/manifest.json" "$(python3 -B scripts/check-page.py --sources ../..)" <<'PY' || true
import json, sys
m = json.load(open(sys.argv[1]))
built, now = m["graph"].get("sources_sha256"), sys.argv[2]
print(f"# page artifact: build {m['build_id']} from sources {built}, current {now}: {'current' if built == now else 'STALE'}")
PY
  node_step page-build
else
  echo "# page artifact: none at $page_dir"
  node_step page-build no-build
fi
counted vectors '' "$BUN_SUM|^# shared" scripts/test-vectors.sh
# Steps over inputs this script does not fetch or build.
if [ -n "${MOQ_ROOT:-}" ]; then node_step page-parsers; else not_run page-parsers "MOQ_ROOT (the frozen moq workspace)"; fi
if [ -n "${MOQ_ROOT:-}" ] && [ -n "${BUN:-}" ]; then
  counted watch-pinned '' "$BUN_SUM" scripts/test-watch-pinned.sh
else not_run watch-pinned "MOQ_ROOT and BUN (1.4.4)"; fi
if [ -n "${ARTIFACT_DIR:-}" ] && [ -n "${REPO:-}" ]; then
  counted artifact-stage '' "$PY_SUM" python3 -B -m unittest -v scripts/test_artifact.py
else not_run artifact-stage "ARTIFACT_DIR and REPO"; fi
if [ -n "${MOQ_GIT:-}" ] && [ -n "${BUN_ZIP:-}" ] && [ -n "${PRODUCER_CACHE:-}" ]; then
  counted artifact-acceptance '' '^(P[0-9]+b?|S):|^FAILED|^ALL OK' env RAW_DIR="$RAW_DIR/artifact-acceptance" bash scripts/artifact.test.sh
else not_run artifact-acceptance "MOQ_GIT, BUN_ZIP and PRODUCER_CACHE"; fi
if [ -n "${BUN_CACHE:-}" ]; then
  counted pinned-deps-mutants '' '' bash scripts/pinned-deps.test.sh
else not_run pinned-deps-mutants "BUN_CACHE"; fi
TSC=${TSC:-npx -p typescript@6.0.3 tsc}
v=$($TSC --version)
if [ "$v" = "Version 6.0.3" ]; then
  step tsc '' $TSC --noEmit --strict --target ES2024 --lib ES2024,DOM --module nodenext --allowImportingTsExtensions --skipLibCheck --typeRoots node_modules/@types --types node ./*.ts ./call/*.ts ./page/ports.ts ./page/ports.test.ts ./page/dial.ts ./page/copy.ts ./page/copy.test.ts ./page/peer-view.ts ./page/peer-view.test.ts ./page/encoder-gate.ts ./page/encoder-gate.test.ts
  grep -E 'error TS' "$RAW_DIR/tsc.log" | head -50 || true
else
  echo "need tsc 6.0.3, got $v" >&2; failed+=("tsc-version")
fi
manifest accounted ${accounted[@]+"${accounted[@]}"} || failed+=("steps")
echo "# raw logs: $RAW_DIR ($(date -u +%FT%TZ))"
[ ${#not_run[@]} -eq 0 ] || echo "NOT RUN: ${not_run[*]}"
if [ ${#failed[@]} -gt 0 ]; then echo "FAILED: ${failed[*]}"; exit 1; fi
echo "ALL OK"
