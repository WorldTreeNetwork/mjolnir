#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-or-later
# Strict tsc over the call page (app, boot, call-session, ports) against the REAL pinned Hang,
# @moq/net, @moq/e2ee and DOM types: no stubs, no `any` shims. The page is checked the way Vite
# resolves it: every `@moq/<pkg>[/sub]` maps to the pinned workspace source named by that package's
# `exports` (the same rule as page/vite.config.ts `pinAliases`), so one copy of each package exists.
#
#   MOQ_ROOT  a moq workspace at $PIN with a frozen `bun install --frozen-lockfile --ignore-scripts`
#             (same requirements as scripts/build-page.sh: lock hash, js/ equal to the pin).
#   MOQ_GIT   a moq git repository containing $PIN (default: MOQ_ROOT).
#   TSC       a tsc 6.0.3 command (default `npx -p typescript@6.0.3 tsc`).
#
# Exit 0 only when tsc reports no error. Prints the generated tsconfig's location on failure.
set -euo pipefail
PIN=4a6f522483168ace392718d68b58a402533c897d
LOCK_SHA=57106f14f04da60cf3627bb753d30139db54db11774751dad2a3caf44854c131
HERE=$(cd "$(dirname "$0")/.." && pwd)
MOQ_ROOT=${MOQ_ROOT:?set MOQ_ROOT to a frozen moq workspace at the pin}
MOQ_GIT=${MOQ_GIT:-$MOQ_ROOT}
TSC=${TSC:-npx -y -p typescript@6.0.3 tsc}

[ -d "$MOQ_ROOT/node_modules/@types" ] || { echo "typecheck-page: $MOQ_ROOT has no installed node_modules" >&2; exit 1; }
got=$(sha256sum "$MOQ_ROOT/bun.lock" 2>/dev/null || shasum -a 256 "$MOQ_ROOT/bun.lock")
[ "${got%% *}" = "$LOCK_SHA" ] || { echo "typecheck-page: bun.lock ${got%% *} != $LOCK_SHA" >&2; exit 1; }
git -C "$MOQ_GIT" cat-file -e "$PIN^{commit}" 2>/dev/null || { echo "typecheck-page: $MOQ_GIT lacks $PIN" >&2; exit 1; }
v=$($TSC --version)
[ "$v" = "Version 6.0.3" ] || { echo "typecheck-page: need tsc 6.0.3, got $v" >&2; exit 1; }

WORK=$(mktemp -d "${TMPDIR:-/tmp}/call-page-tsc.XXXXXX")
ok=0
trap '[ "$ok" = 1 ] && rm -rf "$WORK"' EXIT

# The sources tsc reads must be byte-identical to the pin.
mkdir -p "$WORK/pin"
git -C "$MOQ_GIT" archive --format=tar "$PIN" -- js | tar -x -C "$WORK/pin"
node - "$WORK/pin/js" "$MOQ_ROOT/js" <<'NODE'
const { createHash } = require("node:crypto");
const fs = require("node:fs"), path = require("node:path");
const skip = new Set(["node_modules", "dist", ".vite", ".vite-temp", ".turbo"]);
function list(root) {
  const out = new Map();
  (function walk(d) {
    for (const n of fs.readdirSync(d)) {
      if (skip.has(n)) continue;
      const p = path.join(d, n), st = fs.lstatSync(p);
      if (st.isSymbolicLink()) throw new Error(`symlink in sources: ${p}`);
      if (st.isDirectory()) walk(p);
      else out.set(path.relative(root, p), createHash("sha256").update(fs.readFileSync(p)).digest("hex"));
    }
  })(root);
  return out;
}
const [a, b] = [list(process.argv[2]), list(process.argv[3])];
const diff = [...new Set([...a.keys(), ...b.keys()])].filter((k) => a.get(k) !== b.get(k));
if (diff.length) { console.error(`typecheck-page: MOQ_ROOT js differs from pin at ${diff.length} paths, e.g. ${diff.slice(0, 5).join(", ")}`); process.exit(1); }
console.log(`typecheck-page: MOQ_ROOT js equals pin (${a.size} files)`);
NODE

node - "$MOQ_ROOT" "$HERE" "$WORK/tsconfig.json" <<'NODE'
const fs = require("node:fs"), path = require("node:path");
const [moq, here, out] = process.argv.slice(2);
const js = path.join(moq, "js");
const paths = {};
for (const name of fs.readdirSync(js).sort()) {
  const metaPath = path.join(js, name, "package.json");
  if (!fs.existsSync(metaPath)) continue;
  const meta = JSON.parse(fs.readFileSync(metaPath, "utf8"));
  for (const [key, exp] of Object.entries(meta.exports ?? {})) {
    const file = typeof exp === "string" ? exp : exp?.import || exp?.default;
    if (!file) continue;
    paths[key === "." ? `@moq/${name}` : `@moq/${name}/${key.slice(2)}`] = [path.join(js, name, file)];
  }
}
const nm = path.join(moq, "node_modules");
fs.writeFileSync(out, JSON.stringify({
  compilerOptions: {
    strict: true, noEmit: true, target: "ES2024", lib: ["ESNext", "DOM", "DOM.Iterable"],
    module: "ESNext", moduleResolution: "bundler", allowImportingTsExtensions: true,
    skipLibCheck: true, isolatedModules: true, types: [], typeRoots: [path.join(nm, "@types")], paths,
  },
  files: [
    ...["app.ts", "boot.ts", "call-session.ts", "ports.ts", "video-player.ts", "dial.ts"].map((f) => path.join(here, "page", f)),
    path.join(js, "common", "worklet.d.ts"),          // `?worklet` imports inside Hang
    path.join(nm, "vite", "client.d.ts"),             // `?raw` / `?inline` and import.meta.env
    path.join(nm, "@types", "audioworklet", "index.d.ts"),
  ],
}, null, 1));
NODE

if $TSC -p "$WORK/tsconfig.json"; then
  ok=1
  echo "typecheck-page: OK (tsc $v, pin $PIN)"
else
  echo "typecheck-page: FAILED; tsconfig kept at $WORK/tsconfig.json" >&2
  exit 1
fi
