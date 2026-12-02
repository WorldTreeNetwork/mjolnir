#!/usr/bin/env node
// Print a canonical manifest of a directory tree: "<mode> <sha256> <path>" per regular file, sorted
// by path (byte order). Exits non-zero on any symlink, device, socket or other non-regular entry,
// so a tree that passes cannot redirect reads outside itself. `--exclude NAME` skips top-level NAME.
import { createHash } from "node:crypto";
import { lstatSync, readdirSync, readFileSync } from "node:fs";
import { join, relative } from "node:path";

const args = process.argv.slice(2);
const root = args[0];
const exclude = new Set();
for (let i = 1; i < args.length; i++) if (args[i] === "--exclude") exclude.add(args[++i]);
if (!root) {
  console.error("usage: pinned-tree.mjs <dir> [--exclude NAME]...");
  process.exit(2);
}
const out = [];
function walk(dir) {
  for (const name of readdirSync(dir)) {
    const p = join(dir, name);
    const rel = relative(root, p);
    if (dir === root && exclude.has(name)) continue;
    const st = lstatSync(p);
    if (st.isSymbolicLink()) throw new Error(`symlink refused: ${rel}`);
    if (st.isDirectory()) walk(p);
    else if (st.isFile()) {
      const mode = (st.mode & 0o777).toString(8).padStart(3, "0");
      out.push(`${mode} ${createHash("sha256").update(readFileSync(p)).digest("hex")} ${rel.split("\\").join("/")}`);
    } else throw new Error(`non-regular entry refused: ${rel}`);
  }
}
try {
  walk(root);
} catch (e) {
  console.error(String(e.message ?? e));
  process.exit(1);
}
out.sort((a, b) => (a.split(" ")[2] < b.split(" ")[2] ? -1 : a.split(" ")[2] > b.split(" ")[2] ? 1 : 0));
process.stdout.write(out.join("\n") + "\n");
