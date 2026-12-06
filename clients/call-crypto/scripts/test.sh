#!/usr/bin/env bash
# The exact C2 test/type toolchain. Verifies pinned inputs before any import, then runs:
#   node --test  (transport-free files; Node cannot strip types inside node_modules)
#   bun test     (all files, including pinned-adapter suites)
#   tsc 6.0.3 --strict over every .ts here, types from the verified node_modules/@types
# TSC may point at a local tsc 6.0.3 binary; default is `npx -p typescript@6.0.3 tsc`.
set -euo pipefail
cd "$(dirname "$0")/.."
scripts/pinned-deps.sh verify
node --test browser/events.test.mjs
python3 browser/lifecycle.test.py
echo "# node $(node -v)"
node --test manifest.test.ts reader-policy.test.ts reader-policy.random.test.ts writable-signal.test.ts 2>&1 | grep -E '^ℹ (tests|pass|fail)'
echo "# bun $(bun -v)"
bun test manifest.test.ts reader-policy.test.ts reader-policy.random.test.ts owned-reader.pinned.test.ts bridge.pinned.test.ts c2-review.pinned.test.ts lite06.pinned.test.ts c2-errors.pinned.test.ts session-close.pinned.test.ts c5-tamper.pinned.test.ts c5-order.pinned.test.ts writable-signal.test.ts 2>&1 | grep -E '^\((pass|fail)\) [A-Z][0-9]|^ *[0-9]+ (pass|fail)$|^Ran'
scripts/test-vectors.sh
TSC=${TSC:-npx -p typescript@6.0.3 tsc}
v=$($TSC --version)
[ "$v" = "Version 6.0.3" ] || { echo "need tsc 6.0.3, got $v" >&2; exit 1; }
$TSC --noEmit --strict --target ES2024 --lib ES2024,DOM --module nodenext --allowImportingTsExtensions --skipLibCheck --typeRoots node_modules/@types --types node ./*.ts
echo "tsc $v --strict: exit 0"
