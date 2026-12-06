// SPDX-License-Identifier: AGPL-3.0-or-later
// R5 closure (C3 server/build review): page/closure.mjs with the PINNED parsers.
//   MOQ_ROOT=<frozen moq workspace at the pin> node --test page/closure.test.mjs
// A minimal bundle carrying every loading form the real build has (static import, backtick
// dynamic import, Vite's __vite__mapDeps table, the three hosted `new URL(<file>, base)` sites,
// one Worker, two addModule) passes; each review mutant — absolute import, absolute worker URL,
// CSS url/@import, worker/worklet outside the pinned chunk, unrecognized/computed imports — fails
// with its own error. MOQ_ROOT is required (no skip): the parsers are the pinned acorn/lightningcss.
import { test } from "node:test";
import assert from "node:assert/strict";
import { createRequire } from "node:module";
import { join } from "node:path";
import { PLACEHOLDER as B, checkClosure, pinnedParsers } from "./closure.mjs";

const root = process.env.MOQ_ROOT;
if (!root) throw new Error("MOQ_ROOT (frozen moq workspace) is required: the parsers are the pinned ones");
const parsers = pinnedParsers(createRequire(join(root, "package.json")));

const SHELL = `<!doctype html>
<html lang="en"><head><meta charset="utf-8" /><meta name="referrer" content="no-referrer" />
<title>Protected call</title>
<script type="module" crossorigin src="${B}index.js"></script>
<link rel="stylesheet" crossorigin href="${B}style.css">
</head><body><main id="app" aria-live="polite"><noscript>JS</noscript></main></body></html>`;

const MAPDEPS = (xs) => `const __vite__mapDeps=(i,m=__vite__mapDeps,d=(m.f||(m.f=${JSON.stringify(xs)})))=>i.map(i=>d[i]);`;
const APP = `${MAPDEPS(["dep-1.js"])}import{a}from"./dep-1.js";
const base=new URL("./",import.meta.url);
var W=async e=>new URL(\`capture-worker.js\`,e).href,C=async e=>new URL(\`capture-worklet.js\`,e).href,R=async e=>new URL(\`render-worklet.js\`,e).href;
export async function go(ctx){new Worker(await W(base));await ctx.audioWorklet.addModule(await C(base));await ctx.audioWorklet.addModule(await R(base));
const p="/call/assets/__MJOLNIR_BUILD_ID__/";return [a,p,new URL("https://relay.example/cert"),"/certificate.sha256"]}`;
const INDEX = `${MAPDEPS(["app-2.js", "dep-1.js"])}import{a}from"./dep-1.js";export const load=()=>import(\`./app-2.js\`);export{a};`;

function fixture() {
  return {
    shell: SHELL,
    files: new Map(
      Object.entries({
        "index.js": INDEX,
        "app-2.js": APP,
        "dep-1.js": "export const a=1;",
        "style.css": "body{margin:0;background:url(data:image/png;base64,AAAA)}",
        "capture-worker.js": "self.onmessage=()=>{};",
        "capture-worklet.js": "registerProcessor('capture',class extends AudioWorkletProcessor{process(){return true}});",
        "render-worklet.js": "registerProcessor('render',class extends AudioWorkletProcessor{process(){return true}});",
      }).map(([k, v]) => [k, Buffer.from(v)]),
    ),
    bundle: {
      chunks: {
        "index.js": { isEntry: true, imports: ["dep-1.js"], dynamicImports: ["app-2.js"], css: ["style.css"], assets: [], modules: ["/w/clients/call-crypto/page/boot.ts"] },
        "app-2.js": { isEntry: false, imports: ["dep-1.js"], dynamicImports: [], css: [], assets: [], modules: ["/w/moq/js/publish/src/video/processor.ts", "/w/moq/js/publish/src/audio/capture.ts", "/w/moq/js/watch/src/audio/decoder.ts"] },
        "dep-1.js": { isEntry: false, imports: [], dynamicImports: [], css: [], assets: [], modules: ["/w/moq/js/signals/src/index.ts"] },
      },
      assets: ["style.css", "assets/capture-worker.js", "assets/capture-worklet.js", "assets/render-worklet.js"],
    },
  };
}

const run = (f) => checkClosure({ ...f, ...parsers });
const edit = (f, name, fn) => f.files.set(name, Buffer.from(fn(f.files.get(name)?.toString("utf8") ?? "")));

test("positive: every real loading form, closed and reachable", () => {
  const r = run(fixture());
  assert.deepEqual(r.errors, []);
  assert.deepEqual([...r.reached].sort(), ["app-2.js", "capture-worker.js", "capture-worklet.js", "dep-1.js", "index.js", "render-worklet.js", "style.css"]);
});

const MUTANTS = [
  // review R5's own probe
  ["absolute import()", (f) => edit(f, "app-2.js", (s) => s + `;import("/unmanifested.js")`), /import\("\/unmanifested\.js"\) is not a bundler dynamic import/],
  ["absolute Worker URL", (f) => edit(f, "app-2.js", (s) => s + `;new Worker("/missing-worker.js")`), /Worker sites: 2, pinned 1|unrecognized module URL literal "\/missing-worker\.js"/],
  ["CSS url()", (f) => edit(f, "style.css", (s) => s + `body{background:url("/missing.png")}`), /url\("\/missing\.png"\) is not data: or an emitted file/],
  ["CSS @import", (f) => edit(f, "style.css", (s) => `@import "x.css";` + s), /@import "x\.css" refused/],
  // workers / worklets
  ["Worker outside the pinned chunk", (f) => edit(f, "dep-1.js", (s) => s + `new Worker("x")`), /dep-1\.js: new Worker outside/],
  ["third addModule", (f) => edit(f, "app-2.js", (s) => s + `;ctx.audioWorklet.addModule("y")`), /addModule sites: 3, pinned 2/],
  ["addModule outside the pinned chunks", (f) => edit(f, "dep-1.js", (s) => s + `;x.audioWorklet.addModule("y")`), /dep-1\.js: addModule outside/],
  ["SharedWorker", (f) => edit(f, "app-2.js", (s) => s + `;new SharedWorker(u)`), /SharedWorker refused/],
  ["importScripts", (f) => edit(f, "capture-worker.js", (s) => s + `importScripts(u)`), /importScripts refused/],
  ["serviceWorker.register", (f) => edit(f, "app-2.js", (s) => s + `;navigator.serviceWorker.register(u)`), /serviceWorker refused/],
  ["computed serviceWorker", (f) => edit(f, "app-2.js", (s) => s + `;navigator["serviceWorker"].register(u)`), /serviceWorker refused/],
  ["undeclared hosted URL", (f) => edit(f, "app-2.js", (s) => s + `;new URL(\`other.js\`,base)`), /new URL\("other\.js"\) names no declared hosted file/],
  ["hosted URL outside its chunk", (f) => edit(f, "dep-1.js", (s) => s + `;new URL(\`render-worklet.js\`,b)`), /hosted render-worklet\.js referenced outside/],
  ["createElement script", (f) => edit(f, "app-2.js", (s) => s + `;document.createElement("script")`), /createElement\("script"\) refused/],
  // unrecognized imports
  ["computed import()", (f) => edit(f, "app-2.js", (s) => s + `;import(u)`), /computed import\(\) refused/],
  ["template import() with an expression", (f) => edit(f, "app-2.js", (s) => s + ";import(`./${u}.js`)"), /computed import\(\) refused/],
  ["bare static import", (f) => edit(f, "app-2.js", (s) => `import"lodash";` + s), /static import "lodash" is not a bundler import/],
  ["cross-origin static import", (f) => edit(f, "app-2.js", (s) => `import"https://cdn.example/x.js";` + s), /static import "https:\/\/cdn\.example\/x\.js"/],
  ["re-export from an unlisted chunk", (f) => edit(f, "dep-1.js", (s) => s + `export*from"./app-2.js";`), /static import "\.\/app-2\.js" is not a bundler import of this chunk/],
  ["dynamic import of a static-only edge", (f) => edit(f, "index.js", (s) => s + ";import(`./dep-1.js`)"), /import\("\.\/dep-1\.js"\) is not a bundler dynamic import/],
  ["module URL literal", (f) => edit(f, "app-2.js", (s) => s + `;const u="https://cdn.example/lib.mjs"`), /unrecognized module URL literal "https:\/\/cdn\.example\/lib\.mjs"/],
  ["versioned-base reference to a missing file", (f) => edit(f, "app-2.js", (s) => s + `;const g="/call/assets/__MJOLNIR_BUILD_ID__/ghost.js"`), /versioned-base reference to a file not emitted: ghost\.js/],
  ["mapDeps names a missing file", (f) => edit(f, "index.js", (s) => s.replace(`["app-2.js","dep-1.js"]`, `["app-2.js","ghost.js"]`)), /__vite__mapDeps names a file not emitted: ghost\.js/],
  ["unparseable JS", (f) => edit(f, "dep-1.js", () => "export const = ;"), /dep-1\.js: does not parse/],
  // graph / closure
  ["orphan file in graph and tree", (f) => (edit(f, "orphan-9.js", () => "export{}"), f.bundle.chunks["orphan-9.js"] = { imports: [], dynamicImports: [], css: [], assets: [], modules: [] }), /not reachable from the shell: orphan-9\.js/],
  ["served file not in the graph", (f) => edit(f, "extra.js", () => "export{}"), /served file not in the bundler graph: extra\.js/],
  ["graph names an unemitted file", (f) => f.bundle.assets.push("gone.css"), /bundler graph names a file not emitted: gone\.css/],
  ["undeclared hosted script asset", (f) => (f.bundle.assets.push("assets/sneaky-worker.js"), edit(f, "sneaky-worker.js", () => "")), /undeclared hosted script: sneaky-worker\.js/],
  // shell
  ["shell: cross-origin script", (f) => (f.shell = f.shell.replace(`${B}index.js`, "https://cdn.example/x.js")), /src="https:\/\/cdn\.example\/x\.js" is not an emitted file/],
  ["shell: unknown tag", (f) => (f.shell = f.shell.replace("<noscript>", `<img src="${B}x.png"><noscript>`)), /tag <img> not allowed/],
  ["shell: inline handler", (f) => (f.shell = f.shell.replace(`<main id="app"`, `<main id="app" onclick="x()"`)), /attribute onclick on <main> not allowed/],
  ["shell: modulepreload link", (f) => (f.shell = f.shell.replace(`rel="stylesheet"`, `rel="modulepreload"`)), /<link rel=modulepreload> not allowed/],
];

for (const [name, mutate, want] of MUTANTS) {
  test(`mutant refused: ${name}`, () => {
    const f = fixture();
    mutate(f);
    const { errors } = run(f);
    assert.ok(errors.some((e) => want.test(e)), `${name}: expected ${want}, got ${JSON.stringify(errors)}`);
  });
}
