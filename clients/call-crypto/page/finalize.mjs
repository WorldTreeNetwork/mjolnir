#!/usr/bin/env node
// SPDX-License-Identifier: AGPL-3.0-or-later
// Turn a raw Vite build into the closed, versioned page directory (amendment §4).
//   node finalize.mjs <raw-vite-out> <final-dir> --pin <commit> --lock-sha <sha> --sources-sha <sha> --pin-root <moq root>
// Fails (non-zero, nothing written to <final-dir>) on: a symlink or non-regular file; a nested or
// unexpected file; a forbidden graph member (libav, the libavjs polyfill, wasm, the worklet blob
// fallback); any WebAssembly or 'wasm-unsafe-eval' text; a graph that is not closed (closure.mjs: the
// bundler's own graph from bundle.json plus the declared hosted files, every JS/CSS/HTML loading form
// parsed with the pinned acorn/lightningcss and refused unless it is a recognized literal edge).
import { existsSync, lstatSync, mkdirSync, readFileSync, readdirSync, renameSync, rmSync, writeFileSync } from "node:fs";
import { dirname, extname, join, relative, sep } from "node:path";
import { fileURLToPath } from "node:url";
import { createRequire } from "node:module";
import { MANIFEST_SCHEMA, NAME, TYPES, loadPage, sha256, validateHeaders } from "./policy.mjs";
import { checkClosure, flatName, pinnedParsers } from "./closure.mjs";

const here = dirname(fileURLToPath(import.meta.url));
const [raw, final, ...rest] = process.argv.slice(2);
const opt = (n) => {
  const i = rest.indexOf(n);
  if (i < 0 || !rest[i + 1]) throw new Error(`missing ${n}`);
  return rest[i + 1];
};
const PLACEHOLDER = "/call/assets/__MJOLNIR_BUILD_ID__/";
const fail = (msg) => {
  console.error(`finalize: ${msg}`);
  process.exit(1);
};

// 1. Raw tree: regular files only.
const files = new Map();
(function walk(dir) {
  for (const n of readdirSync(dir)) {
    const p = join(dir, n);
    const st = lstatSync(p);
    if (st.isSymbolicLink()) fail(`symlink refused: ${relative(raw, p)}`);
    if (st.isDirectory()) walk(p);
    else if (st.isFile()) files.set(relative(raw, p).split(sep).join("/"), readFileSync(p));
    else fail(`non-regular refused: ${relative(raw, p)}`);
  }
})(raw);

// 2. Module graph (from the build's own module list), then drop the list from the served set.
const modules = JSON.parse(files.get("modules.json")?.toString("utf8") ?? fail("modules.json missing"));
files.delete("modules.json");
const bundle = JSON.parse(files.get("bundle.json")?.toString("utf8") ?? fail("bundle.json missing"));
files.delete("bundle.json");
const forbidden = modules.filter((id) => /[\\/]libav[\\/]|@moq[\\/]libav|libavjs-webcodecs-polyfill|\.wasm($|\?)|\?worklet-blob$|^\0mjolnir-call:no-worklet-blob$/.test(id));
if (forbidden.length) fail(`forbidden graph members: ${forbidden.join(", ")}`);
if (!modules.includes("\0mjolnir-call:no-polyfill")) console.log("finalize: note: libav boundary module not referenced (no polyfill edge in graph)");

// 3. Flatten: the worklet plugin's assets/<name>.js join the other emitted files.
const shellRaw = files.get("index.html") ?? fail("index.html missing");
files.delete("index.html");
const flat = new Map();
for (const [name, bytes] of files) {
  const base = flatName(name);
  if (base.includes("/") || !NAME.test(base)) fail(`unexpected emitted path: ${name}`);
  if (!TYPES[extname(base)]) fail(`unexpected file type: ${name}`);
  if (flat.has(base)) fail(`name collision: ${base}`);
  flat.set(base, bytes);
}

// 4. Text checks over everything that will be served.
const text = (b) => b.toString("utf8");
for (const [name, b] of [...flat, ["index.html", shellRaw]]) {
  if (![".js", ".css", ".html", ".json"].includes(extname(name))) continue;
  const t = text(b);
  for (const [re, why] of [
    [/WebAssembly\s*\.\s*(instantiate|compile|Module)/, "WebAssembly"],
    [/\.wasm\b/, ".wasm reference"],
    [/wasm-unsafe-eval/, "wasm-unsafe-eval"],
    [/libav-[0-9][^"'`\s]*\.js/, "libav worker/module file"],
    [/<script(?![^>]*\bsrc=)[^>]*>/i, "inline script"],
    [/\bstyle\s*=\s*"/i, name.endsWith(".html") ? "inline style attribute" : null],
  ])
    if (why && re.test(t)) fail(`${why} in ${name}`);
}

// 5. Closure over the bundler graph, parsed (review R5); the parsers come from the verified pin.
const closure = checkClosure({ bundle, files: flat, shell: text(shellRaw), ...pinnedParsers(createRequire(join(opt("--pin-root"), "package.json"))) });
if (closure.errors.length) fail(`graph not closed:\n  ${closure.errors.join("\n  ")}`);
if (!/\/call\/assets\/__MJOLNIR_BUILD_ID__\/index\.js/.test(text(shellRaw))) fail("shell does not load index.js from the versioned base");
if (!/<link[^>]+href="\/call\/assets\/__MJOLNIR_BUILD_ID__\/style\.css"/.test(text(shellRaw))) fail("shell does not load style.css from the versioned base");

// 6. Package pins and notices from the module graph.
const pinRoot = opt("--pin-root");
const pkgs = new Map();
for (const id of modules) {
  if (id.startsWith("\0")) continue;
  const nm = id.lastIndexOf(`${sep}node_modules${sep}`);
  let dir;
  if (nm >= 0) {
    const after = id.slice(nm + 14).split(sep);
    dir = id.slice(0, nm + 14) + (after[0].startsWith("@") ? `${after[0]}${sep}${after[1]}` : after[0]);
  } else if (id.startsWith(join(pinRoot, "js") + sep)) dir = join(pinRoot, "js", id.slice(join(pinRoot, "js").length + 1).split(sep)[0]);
  else if (id.startsWith(join(here, "..") + sep)) continue; // this AGPL client
  else fail(`module outside pin and client: ${id}`);
  if (pkgs.has(dir)) continue;
  const meta = JSON.parse(readFileSync(join(dir, "package.json"), "utf8"));
  const lic = readdirSync(dir).filter((f) => /^(LICEN[CS]E|COPYING|NOTICE)/i.test(f)).sort();
  pkgs.set(dir, { name: meta.name, version: meta.version ?? "workspace", license: meta.license ?? "UNKNOWN", files: lic.map((f) => join(dir, f)) });
}
const packages = [...pkgs.values()].sort((a, b) => (a.name < b.name ? -1 : 1));
let notices = `Mjolnir protected call page. Copyright World Tree Network Foundation.\nLicensed AGPL-3.0-or-later; source: https://github.com/WorldTreeNetwork/mjolnir (clients/call-crypto).\ncall/b58.ts adapts native/mjolnir_room/src/room.js (MIT).\n\nBundled third-party packages (pinned moq ${opt("--pin")}, bun.lock sha256 ${opt("--lock-sha")}):\n`;
for (const p of packages) notices += `  ${p.name}@${p.version} (${p.license})\n`;
const moqLicenses = ["LICENSE-MIT", "LICENSE-APACHE"].map((f) => join(pinRoot, f));
for (const p of packages) {
  const lfiles = p.files.length ? p.files : p.name.startsWith("@moq/") ? moqLicenses : [];
  if (!lfiles.length) fail(`no licence text for ${p.name}`);
  for (const f of lfiles) notices += `\n==== ${p.name}: ${f.split(sep).pop()} ====\n${readFileSync(f, "utf8")}`;
}
flat.set("NOTICES.txt", Buffer.from(notices));

// 7. Content-derived build id (over the placeholder form), then substitute.
const idInput = [...flat].sort(([a], [b]) => (a < b ? -1 : 1)).map(([n, b]) => `${n}\0${sha256(b)}\n`).join("") + `index.html\0${sha256(shellRaw)}\n`;
const buildId = sha256(idInput).slice(0, 20);
const base = `/call/assets/${buildId}/`;
const sub = (b, name) => ([".js", ".css", ".html", ".json"].includes(extname(name)) ? Buffer.from(text(b).replaceAll(PLACEHOLDER, base)) : b);

// 8. Write the final directory atomically (stage, then rename).
const stage = `${final}.stage-${process.pid}`;
rmSync(stage, { recursive: true, force: true });
mkdirSync(join(stage, "assets", buildId), { recursive: true });
const shell = sub(shellRaw, "index.html");
writeFileSync(join(stage, "index.html"), shell);
const headersBytes = readFileSync(join(here, "security-headers.json"));
validateHeaders(JSON.parse(headersBytes.toString("utf8")));
writeFileSync(join(stage, "security-headers.json"), headersBytes);
const role = (n) => (n === "index.js" ? "entry" : n === "NOTICES.txt" ? "notice" : n.endsWith(".css") ? "css" : /worklet|worker/.test(n) ? "worklet" : "chunk");
const assets = [];
for (const [name, b] of [...flat].sort(([a], [c]) => (a < c ? -1 : 1))) {
  const out = sub(b, name);
  if (text(out).includes("__MJOLNIR_BUILD_ID__")) fail(`placeholder left in ${name}`);
  writeFileSync(join(stage, "assets", buildId, name), out);
  assets.push({ name, sha256: sha256(out), size: out.length, type: TYPES[extname(name)], role: role(name) });
}
const manifest = {
  schema: MANIFEST_SCHEMA,
  build_id: buildId,
  shell: { sha256: sha256(shell), size: shell.length },
  headers: { sha256: sha256(headersBytes), size: headersBytes.length },
  assets,
  graph: { moq_pin: opt("--pin"), bun_lock_sha256: opt("--lock-sha"), sources_sha256: opt("--sources-sha"), packages: packages.map(({ name, version, license }) => ({ name, version, license })) },
  boundary: { webcodecs_only: true, libav: "excluded", worklet_blob: "refused" },
};
writeFileSync(join(stage, "manifest.json"), JSON.stringify(manifest, null, 1) + "\n");
loadPage(stage); // the same verifier the acceptance server uses
if (existsSync(final)) rmSync(final, { recursive: true });
mkdirSync(dirname(final), { recursive: true });
renameSync(stage, final);
console.log(`finalize: build ${buildId}, ${assets.length} assets, ${packages.length} packages -> ${final}`);
