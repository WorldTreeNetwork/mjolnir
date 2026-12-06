#!/usr/bin/env node
// SPDX-License-Identifier: AGPL-3.0-or-later
// Canonical receipt of an installed dependency tree (review R4: verify the CONSUMED installation,
// not only the lock text).
//
//   node tree-receipt.mjs <node_modules> <bun.lock> <manifest-out>
//
// Writes "f <mode> <sha256> <path>" / "l <target> <path>" lines, sorted, for every file and link
// (a link is recorded, never followed), and prints JSON: the manifest's sha256, counts, and every
// installed package root as name@version — build tools included — each checked against bun.lock's
// resolved entries. A non-regular file, or any package absent from the lock, exits 1.
import { createHash } from "node:crypto";
import fs from "node:fs";
import path from "node:path";

const [root, lockPath, outPath] = process.argv.slice(2);
if (!root || !lockPath || !outPath) {
  console.error("usage: tree-receipt.mjs <node_modules> <bun.lock> <manifest-out>");
  process.exit(2);
}
const out = [];
(function walk(d) {
  for (const n of fs.readdirSync(d).sort()) {
    const p = path.join(d, n), rel = path.relative(root, p), st = fs.lstatSync(p);
    if (st.isSymbolicLink()) out.push(`l ${fs.readlinkSync(p)} ${rel}`);
    else if (st.isDirectory()) walk(p);
    else if (st.isFile()) out.push(`f ${(st.mode & 0o777).toString(8)} ${createHash("sha256").update(fs.readFileSync(p)).digest("hex")} ${rel}`);
    else {
      console.error(`tree-receipt: non-regular ${rel}`);
      process.exit(1);
    }
  }
})(root);
out.sort();
const text = out.join("\n") + "\n";
fs.writeFileSync(outPath, text);
const lock = fs.readFileSync(lockPath, "utf8");
const pkgs = new Set(), missing = [];
for (const l of out) {
  // A package root: "<pkg>/package.json" or ".../node_modules/<pkg>/package.json" (never dist/package.json).
  const m = l.match(/^f \d+ \S+ (?:.*\/node_modules\/)?((?:@[^/]+\/)?[^/@][^/]*)\/package\.json$/);
  if (!m) continue;
  const meta = JSON.parse(fs.readFileSync(path.join(root, l.split(" ").slice(3).join(" ")), "utf8"));
  if (!meta.version) continue;
  const id = `${meta.name}@${meta.version}`;
  pkgs.add(id);
  if (!lock.includes(`"${id}"`)) missing.push(id);
}
const files = out.filter((l) => l.startsWith("f ")).length;
const receipt = {
  manifest_sha256: createHash("sha256").update(text).digest("hex"),
  files,
  links: out.length - files,
  packages: [...pkgs].sort(),
  not_in_lock: missing.sort(),
};
console.log(JSON.stringify(receipt));
if (missing.length) process.exit(1);
