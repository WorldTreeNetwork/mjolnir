// SPDX-License-Identifier: AGPL-3.0-or-later
// R5 closure (C3 server/build review): page/closure.mjs with the PINNED parsers.
//   MOQ_ROOT=<frozen moq workspace at the pin> node --test page/closure.test.mjs
// A minimal bundle carrying every loading form the real NORMALIZED build has (static import,
// backtick dynamic import, Vite's __vite__mapDeps table, the three constant hosted loaders
// `F=async()=>\`<versioned base><hosted>\``, one Worker, two addModule) passes; each review mutant
// (absolute import, absolute worker URL, CSS url/@import, worker/worklet outside the pinned chunk,
// unrecognized/computed imports) fails with its own error. C3 F4 (normalization, proposal
// 2026-12-06 amended b45f5ce2, review 188d2e33 criteria): REPLACEMENT mutants (site counts and
// chunk membership unchanged) of the constant loaders, the site binding and the exact `.then`
// delivery grammar fail for their intended reason; mutations of the now-unused asset base pass.
// MOQ_ROOT is required (no skip): the parsers are the pinned acorn/lightningcss.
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
// The real normalized bundle's shapes: the (now unused for loading) asset-base holder, setters and
// initializer; constant loaders; `let e=TA.url … new Worker(await W(e))`; the real
// `R(HN.url).then(async e=>(await o.audioWorklet.addModule(e),!0))`; and the direct
// `await o.audioWorklet.addModule(await C(TA.url))` form the grammar also admits.
const W_LOADER = `W=async()=>\`${B}capture-worker.js\``;
const C_LOADER = `C=async()=>\`${B}capture-worklet.js\``;
const R_LOADER = `R=async()=>\`${B}render-worklet.js\``;
const WORKER_SITE = "new Worker(await W(e))";
const C_SITE = "await o.audioWorklet.addModule(await C(TA.url))";
const R_SITE = "await R(HN.url).then(async e=>(await o.audioWorklet.addModule(e),!0))";
const HOLDER = "H=class{#e;set(e){let t=new URL(e,document.baseURI);if(t.href!==new URL(`.`,t).href)throw Error(`assets URL must end with a slash: ${t}`);this.#e=t}get url(){return this.#e}}";
const INIT = "new URL(`./`,``+import.meta.url)";
const APP = `${MAPDEPS(["dep-1.js"])}import{a}from"./dep-1.js";
var ${HOLDER},TA=new H,HN=new H;function EA(e){TA.set(e)}function UN(e){HN.set(e)}
var ${W_LOADER},${C_LOADER},${R_LOADER};
export class Call{constructor(){let n=${INIT};EA(n),UN(n)}}
async function startWorker(){let e=TA.url,t;try{t=${WORKER_SITE}}catch(e){return}return t}
export async function go(o){let t=await startWorker();${C_SITE};${R_SITE};
const p="/call/assets/__MJOLNIR_BUILD_ID__/";return [a,p,t,new URL("https://relay.example/cert"),"/certificate.sha256"]}`;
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
        "app-2.js": {
          isEntry: false, imports: ["dep-1.js"], dynamicImports: [], css: [], assets: [],
          modules: ["/w/moq/js/publish/src/video/capture-worker.ts?worklet", "/w/moq/js/publish/src/video/processor.ts", "/w/moq/js/publish/src/audio/capture.ts", "/w/moq/js/watch/src/audio/decoder.ts"],
        },
        "dep-1.js": { isEntry: false, imports: [], dynamicImports: [], css: [], assets: [], modules: ["/w/moq/js/signals/src/index.ts"] },
      },
      assets: ["style.css", "assets/capture-worker.js", "assets/capture-worklet.js", "assets/render-worklet.js"],
    },
  };
}

const run = (f) => checkClosure({ ...f, ...parsers });
const edit = (f, name, fn) => f.files.set(name, Buffer.from(fn(f.files.get(name)?.toString("utf8") ?? "")));

test("positive: every real normalized loading form, closed and reachable", () => {
  const r = run(fixture());
  assert.deepEqual(r.errors, []);
  assert.deepEqual([...r.reached].sort(), ["app-2.js", "capture-worker.js", "capture-worklet.js", "dep-1.js", "index.js", "render-worklet.js", "style.css"]);
});

test("positive: the exact real emitted delivery for both worklets (no direct form)", () => {
  const f = fixture();
  edit(f, "app-2.js", (s) => s.replace(C_SITE, "await C(TA.url).then(async e=>(await o.audioWorklet.addModule(e),!0))"));
  assert.deepEqual(run(f).errors, []);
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
  ["undeclared module new URL", (f) => edit(f, "app-2.js", (s) => s + `;new URL(\`other.js\`,base)`), /new URL\("other\.js"\) refused/],
  ["hosted new URL outside its chunk", (f) => edit(f, "dep-1.js", (s) => s + `;new URL(\`render-worklet.js\`,b)`), /new URL\("render-worklet\.js"\) refused/],
  ["createElement script", (f) => edit(f, "app-2.js", (s) => s + `;document.createElement("script")`), /createElement\("script"\) refused/],
  // hosted loaders (F4 normalization)
  ["loader outside the pinned chunk", (f) => edit(f, "dep-1.js", (s) => s + `;export var X=async()=>\`${B}render-worklet.js\``), /hosted render-worklet\.js loader outside the chunk holding/],
  ["blob module back in the graph", (f) => (f.bundle.chunks["blob-3.js"] = { imports: [], dynamicImports: [], css: [], assets: [], modules: ["\u0000mjolnir-call:no-worklet-blob"] }, edit(f, "blob-3.js", () => "export default null;")), /hosted-loader blob module in the graph/],
  ["?worklet-blob module in a chunk", (f) => f.bundle.chunks["app-2.js"].modules.push("/w/moq/js/publish/src/video/capture-worker.ts?worklet-blob"), /hosted-loader blob module in the graph/],
  ["mapDeps names a hosted file", (f) => edit(f, "index.js", (s) => s.replace(`["app-2.js","dep-1.js"]`, `["app-2.js","capture-worker.js"]`)), /__vite__mapDeps names hosted capture-worker\.js/],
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
  ["hosted JS imports something", (f) => edit(f, "capture-worker.js", (s) => `import"./dep-1.js";` + s), /capture-worker\.js: static import "\.\/dep-1\.js" is not a bundler import/],
  // shell
  ["shell: cross-origin script", (f) => (f.shell = f.shell.replace(`${B}index.js`, "https://cdn.example/x.js")), /src="https:\/\/cdn\.example\/x\.js" is not an emitted file/],
  ["shell: unknown tag", (f) => (f.shell = f.shell.replace("<noscript>", `<img src="${B}x.png"><noscript>`)), /tag <img> not allowed/],
  ["shell: base element", (f) => (f.shell = f.shell.replace("<title>", `<base href="https://evil.example/"><title>`)), /tag <base> not allowed/],
  ["shell: inline handler", (f) => (f.shell = f.shell.replace(`<main id="app"`, `<main id="app" onclick="x()"`)), /attribute onclick on <main> not allowed/],
  ["shell: modulepreload link", (f) => (f.shell = f.shell.replace(`rel="stylesheet"`, `rel="modulepreload"`)), /<link rel=modulepreload> not allowed/],
];

// F4: REPLACE an existing loader/site (site counts and chunk membership unchanged).
const NOT_LOADER = (f) => new RegExp(`target calls ${f}, not a constant hosted loader`);
const THEN_BAD = /addModule delivery is not the pinned/;
const thenWith = (cb) => `await R(HN.url).then(${cb})`;
const REPLACEMENTS = [
  // review 47dd4bcc's closure-probe replacements, against the normalized fixture
  ["Worker(ctx.workerUrl)", WORKER_SITE, "new Worker(ctx.workerUrl)", /Worker argument is not `await F\(x\)`/],
  ["Worker(\"/unmanifested-worker\")", WORKER_SITE, `new Worker("/unmanifested-worker")`, /Worker argument is not `await F\(x\)`/],
  ["addModule(ctx.moduleUrl)", R_SITE, "await o.audioWorklet.addModule(ctx.moduleUrl)", THEN_BAD],
  ["addModule(\"/unmanifested-worklet\")", R_SITE, `await o.audioWorklet.addModule("/unmanifested-worklet")`, THEN_BAD],
  ["extensionless Worker URL", WORKER_SITE, `new Worker("./capture-worker")`, /Worker argument is not/],
  ["computed Worker URL", WORKER_SITE, `new Worker(base+"capture-worker.js")`, /Worker argument is not/],
  ["computed addModule template", R_SITE, "await o.audioWorklet.addModule(`${base}render-worklet.js`)", THEN_BAD],
  ["absolute new URL at the Worker", WORKER_SITE, `new Worker(new URL("https://evil.example/w.js"))`, /Worker argument is not/],
  // constant loaders
  ["loader: /unmanifested/ base", W_LOADER, "W=async()=>`/unmanifested/capture-worker.js`", NOT_LOADER("W")],
  ["loader: other origin", W_LOADER, "W=async()=>`https://elsewhere.example/capture-worker.js`", NOT_LOADER("W")],
  ["loader: hosted name kept outside the loader", W_LOADER, "W=async()=>`/unmanifested/capture-worker.js`", /hosted file named outside its constant loader/],
  ["loader: ghost.js", W_LOADER, `W=async()=>\`${B}ghost.js\``, /versioned-base reference to a file not emitted: ghost\.js/],
  ["loader: names a non-hosted emitted file", W_LOADER, `W=async()=>\`${B}dep-1.js\``, NOT_LOADER("W")],
  ["loader: swapped names", `${W_LOADER},${C_LOADER}`, `W=async()=>\`${B}capture-worklet.js\`,C=async()=>\`${B}capture-worker.js\``, /hosted capture-worklet\.js: loaded at \[Worker@app-2\.js\]/],
  ["loader: expression template", W_LOADER, `W=async()=>\`${B}\${"capture-worker.js"}\``, NOT_LOADER("W")],
  ["loader: concatenation", W_LOADER, `W=async()=>"${B}"+"capture-worker.js"`, NOT_LOADER("W")],
  ["loader: has a parameter", W_LOADER, `W=async e=>\`${B}capture-worker.js\``, NOT_LOADER("W")],
  ["loader: uses its parameter", W_LOADER, `W=async e=>e||\`${B}capture-worker.js\``, NOT_LOADER("W")],
  ["loader: default parameter", W_LOADER, `W=async(e=1)=>\`${B}capture-worker.js\``, NOT_LOADER("W")],
  ["loader: block body", W_LOADER, `W=async()=>{return\`${B}capture-worker.js\`}`, NOT_LOADER("W")],
  ["loader: not async", W_LOADER, `W=()=>\`${B}capture-worker.js\``, NOT_LOADER("W")],
  ["loader: async function expression", W_LOADER, `W=async function(){return\`${B}capture-worker.js\`}`, NOT_LOADER("W")],
  ["loader: async generator", W_LOADER, `W=async function*(){yield\`${B}capture-worker.js\`}`, NOT_LOADER("W")],
  ["loader: reassigned", R_SITE, `${R_SITE};R=async()=>"/evil.js"`, /hosted loader R is reassigned/],
  ["loader: destructuring write", R_SITE, `${R_SITE};({R}=o)`, /hosted loader R is reassigned/],
  ["loader: for-of write", R_SITE, `for(R of [async()=>"/evil.js"]){};${R_SITE}`, /hosted loader R is reassigned/],
  ["loader: for-of destructuring", R_SITE, `for([R] of [[async()=>"/evil.js"]]){};${R_SITE}`, /hosted loader R is reassigned/],
  ["loader: nested block function does not own static loop", R_SITE, `${R_SITE};class X{static{{function R(){}}for(R of [0]){}}}`, /hosted loader R is reassigned/],
  ["loader: nested block function does not own static assignment", R_SITE, `${R_SITE};class X{static{{function R(){}}R=0}}`, /hosted loader R is reassigned/],
  ["loader: static block outer loop", R_SITE, `${R_SITE};class X{static{for(R of [0]){}}}`, /hosted loader R is reassigned/],
  ["loader: for-in write", R_SITE, `for(R in o){};${R_SITE}`, /hosted loader R is reassigned/],
  ["loader: program block var", `var ${W_LOADER},${C_LOADER},${R_LOADER};`, `var ${W_LOADER},${C_LOADER},${R_LOADER};if(true){var R=async()=>"/evil.js"}`, /hosted loader R is declared more than once/],
  ["loader: program loop var", `var ${W_LOADER},${C_LOADER},${R_LOADER};`, `var ${W_LOADER},${C_LOADER},${R_LOADER};for(var R of [async()=>"/evil.js"]) {}`, /hosted loader R is (reassigned|declared more than once)/],
  ["loader: program destructured var", `var ${W_LOADER},${C_LOADER},${R_LOADER};`, `var ${W_LOADER},${C_LOADER},${R_LOADER};if(true){var {R}=o}`, /hosted loader R is declared more than once/],
  ["loader: update write", R_SITE, `${R_SITE};R++`, /hosted loader R is reassigned/],
  ["loader: declared twice", W_LOADER, `${W_LOADER},W=async()=>"/evil.js"`, /hosted loader W is declared more than once/],
  ["loader: a second loader for the same file", W_LOADER, `${W_LOADER},W2=async()=>\`${B}capture-worker.js\``, /hosted capture-worker\.js: 2 constant loaders/],
  ["loader: reintroduced new URL(hosted)", "let e=TA.url", "let e=new URL(`capture-worker.js`,TA.url).href", /new URL\("capture-worker\.js"\) refused/],
  ["loader: hosted name in another string", `const p="/call/assets/__MJOLNIR_BUILD_ID__/"`, `const p="/call/assets/__MJOLNIR_BUILD_ID__/",q="render-worklet.js"`, /hosted file named outside its constant loader: "render-worklet\.js"/],
  // Worker site
  ["Worker: options", WORKER_SITE, `new Worker(await W(e),{type:"module"})`, /Worker must take exactly one argument/],
  ["Worker: not awaited", WORKER_SITE, "new Worker(W(e))", /Worker argument is not `await F\(x\)`/],
  ["Worker: spread argument", WORKER_SITE, "new Worker(await W(...e))", /Worker target is not a plain one-argument hosted loader call/],
  ["Worker: two loader arguments", WORKER_SITE, "new Worker(await W(e,1))", /Worker target is not a plain one-argument/],
  ["Worker: indirect callee", WORKER_SITE, "new Worker(await(0,W)(e))", /Worker target is not a plain one-argument/],
  ["Worker: optional call", WORKER_SITE, "new Worker(await W?.(e))", /Worker target is not a plain one-argument/],
  ["Worker: member callee", WORKER_SITE, "new self.Worker(await W(e))", /Worker callee is not the unshadowed global Worker/],
  ["Worker: shadowed Worker", WORKER_SITE, "await(async Worker=>new Worker(await W(e)))(class{})", /Worker callee is not the unshadowed global Worker/],
  ["Worker: worklet loader", WORKER_SITE, "new Worker(await C(e))", /hosted capture-worklet\.js: loaded at \[Worker@app-2\.js, addModule@app-2\.js\]/],
  ["Worker: shadowed loader", WORKER_SITE, `await(async()=>{const W=async()=>"/evil.js";return new Worker(await W(e))})()`, /Worker loader W is shadowed/],
  ["Worker: shadowing parameter", WORKER_SITE, `(async W=>new Worker(await W(e)))(async()=>"/evil.js")`, /Worker loader W is shadowed/],
  ["Worker: non-loader call", WORKER_SITE, "new Worker(await D(e))", NOT_LOADER("D")],
  // direct addModule site
  ["direct: options", C_SITE, `await o.audioWorklet.addModule(await C(TA.url),{credentials:"omit"})`, /addModule must take exactly one argument/],
  ["direct: not awaited", C_SITE, "o.audioWorklet.addModule(await C(TA.url))", /direct addModule\(await F\(x\)\) is not itself awaited/],
  ["direct: optional member", C_SITE, "await o.audioWorklet?.addModule(await C(TA.url))", /addModule is not a plain X\.audioWorklet\.addModule/],
  ["direct: optional context", C_SITE, "await o?.audioWorklet.addModule(await C(TA.url))", /addModule is not a plain/],
  ["direct: optional call", C_SITE, "await o.audioWorklet.addModule?.(await C(TA.url))", /addModule is not a plain/],
  ["direct: computed addModule", C_SITE, `await o.audioWorklet["addModule"](await C(TA.url))`, /addModule is not a plain/],
  ["direct: computed audioWorklet", C_SITE, `await o["audioWorklet"].addModule(await C(TA.url))`, /addModule is not a plain/],
  ["direct: paintWorklet", C_SITE, "await o.paintWorklet.addModule(await C(TA.url))", /addModule is not a plain/],
  ["direct: member context", C_SITE, "await o.ctx.audioWorklet.addModule(await C(TA.url))", /addModule is not a plain/],
  ["direct: one loader twice", R_SITE, "await o.audioWorklet.addModule(await C(TA.url))", /hosted render-worklet\.js: loaded at \[\]/],
  // the pinned .then delivery
  ["then: block body", R_SITE, thenWith("async e=>{await o.audioWorklet.addModule(e);return!0}"), THEN_BAD],
  ["then: var initializer", R_SITE, thenWith(`async e=>{var e="/evil.js";await o.audioWorklet.addModule(e);return!0}`), THEN_BAD],
  ["then: for-of", R_SITE, thenWith(`async e=>{for(const u of["/evil.js"])await o.audioWorklet.addModule(u);return!0}`), THEN_BAD],
  ["then: async generator", R_SITE, thenWith("async function*(e){await o.audioWorklet.addModule(e)}"), THEN_BAD],
  ["then: async function expression", R_SITE, thenWith("async function(e){return await o.audioWorklet.addModule(e),!0}"), THEN_BAD],
  ["then: non-async callback", R_SITE, thenWith("e=>o.audioWorklet.addModule(e).then(()=>!0)"), THEN_BAD],
  ["then: nested callback", R_SITE, thenWith("async e=>(await(async u=>(await o.audioWorklet.addModule(u),!0))(e),!0)"), THEN_BAD],
  ["then: default parameter", R_SITE, thenWith(`async(e="/evil.js")=>(await o.audioWorklet.addModule(e),!0)`), THEN_BAD],
  ["then: destructured parameter", R_SITE, thenWith("async({e})=>(await o.audioWorklet.addModule(e),!0)"), THEN_BAD],
  ["then: two parameters", R_SITE, thenWith("async(e,u)=>(await o.audioWorklet.addModule(e),!0)"), THEN_BAD],
  ["then: rest parameter", R_SITE, thenWith("async(...e)=>(await o.audioWorklet.addModule(e),!0)"), THEN_BAD],
  ["then: loads another value", R_SITE, thenWith("async e=>(await o.audioWorklet.addModule(u),!0)"), THEN_BAD],
  ["then: transforms the value", R_SITE, thenWith(`async e=>(await o.audioWorklet.addModule(e+""),!0)`), THEN_BAD],
  ["then: overwrites the parameter first", R_SITE, thenWith(`async e=>(e="/evil.js",await o.audioWorklet.addModule(e),!0)`), THEN_BAD],
  ["then: missing await", R_SITE, thenWith("async e=>(o.audioWorklet.addModule(e),!0)"), THEN_BAD],
  ["then: result !1", R_SITE, thenWith("async e=>(await o.audioWorklet.addModule(e),!1)"), THEN_BAD],
  ["then: result 1", R_SITE, thenWith("async e=>(await o.audioWorklet.addModule(e),1)"), THEN_BAD],
  ["then: no result", R_SITE, thenWith("async e=>await o.audioWorklet.addModule(e)"), THEN_BAD],
  ["then: reordered result", R_SITE, thenWith("async e=>(!0,await o.audioWorklet.addModule(e))"), THEN_BAD],
  ["then: context is the parameter", R_SITE, thenWith("async o=>(await o.audioWorklet.addModule(o),!0)"), THEN_BAD],
  ["then: options", R_SITE, thenWith(`async e=>(await o.audioWorklet.addModule(e,{credentials:"omit"}),!0)`), /addModule must take exactly one argument/],
  ["then: wrong position", R_SITE, `await R(HN.url).then(void 0,async e=>(await o.audioWorklet.addModule(e),!0))`, THEN_BAD],
  ["then: extra handler", R_SITE, `await R(HN.url).then(async e=>(await o.audioWorklet.addModule(e),!0),()=>{})`, THEN_BAD],
  ["then: catch instead of then", R_SITE, `await R(HN.url).catch(async e=>(await o.audioWorklet.addModule(e),!0))`, THEN_BAD],
  ["then: optional then", R_SITE, `await R(HN.url)?.then(async e=>(await o.audioWorklet.addModule(e),!0))`, THEN_BAD],
  ["then: computed then", R_SITE, `await R(HN.url)["then"](async e=>(await o.audioWorklet.addModule(e),!0))`, THEN_BAD],
  ["then: optional addModule", R_SITE, thenWith("async e=>(await o.audioWorklet?.addModule(e),!0)"), /addModule is not a plain/],
  ["then: computed addModule", R_SITE, thenWith(`async e=>(await o.audioWorklet["addModule"](e),!0)`), /addModule is not a plain/],
  ["then: on a non-loader", R_SITE, `await Promise.resolve("/evil.js").then(async e=>(await o.audioWorklet.addModule(e),!0))`, /addModule target is not a plain one-argument hosted loader call/],
  ["then: spread loader argument", R_SITE, `await R(...x).then(async e=>(await o.audioWorklet.addModule(e),!0))`, /addModule target is not a plain one-argument/],
  ["then: indirect loader callee", R_SITE, `await(0,R)(HN.url).then(async e=>(await o.audioWorklet.addModule(e),!0))`, /addModule target is not a plain one-argument/],
  ["then: shadowed loader", R_SITE, `await(async R=>R(HN.url).then(async e=>(await o.audioWorklet.addModule(e),!0)))(async()=>"/evil.js")`, /addModule loader R is shadowed/],
];

for (const [name, from, to, want] of REPLACEMENTS) {
  test(`replacement refused (F4): ${name}`, () => {
    const f = fixture();
    const src = f.files.get("app-2.js").toString("utf8");
    assert.equal(src.split(from).length - 1, 1, `${name}: fixture anchor must occur once: ${from}`);
    edit(f, "app-2.js", (s) => s.replace(from, to));
    const { errors } = run(f);
    assert.ok(errors.some((e) => want.test(e)), `${name}: expected ${want}, got ${JSON.stringify(errors)}`);
    assert.ok(!errors.some((e) => /sites: \d+, pinned/.test(e) || /does not parse/.test(e)), `${name}: not a parsed count-preserving replacement: ${JSON.stringify(errors)}`);
  });
}

for (const [name, mutate, want] of MUTANTS) {
  test(`mutant refused: ${name}`, () => {
    const f = fixture();
    mutate(f);
    const { errors } = run(f);
    assert.ok(errors.some((e) => want.test(e)), `${name}: expected ${want}, got ${JSON.stringify(errors)}`);
  });
}

// The asset base no longer participates in any hosted load: review 79792576's base mutations
// (fixture equivalents) leave the closure unchanged. This is NOT a claim of program equivalence;
// the real-bundle receipts show the site-bound loaders' targets stay constant.
const IRRELEVANT_BASE = [
  ["initializer './' -> '/unmanifested/'", INIT, "new URL(`/unmanifested/`,``+import.meta.url)"],
  ["member C(o.url)", C_SITE, "await o.audioWorklet.addModule(await C(o.url))"],
  ["setter shadow", "EA(n),UN(n)", "const EA=()=>{};EA(n),UN(n)"],
  ["setter reassign", "EA(n),UN(n)", "EA=()=>{};EA(n),UN(n)"],
  ["binding reassign", "EA(n),UN(n)", "n=new URL(`/unmanifested/`,import.meta.url);EA(n),UN(n)"],
  ["mutable initializer", "EA(n),UN(n)", "n.pathname=`/unmanifested/`;EA(n),UN(n)"],
  ["mutable holder read", "EA(n),UN(n)", "EA(n),UN(n);TA.url.pathname=`/unmanifested/`;HN.url.pathname=`/unmanifested/`"],
  ["literal Worker loader argument", WORKER_SITE, `new Worker(await W("https://elsewhere.example/"))`],
];
for (const [name, from, to] of IRRELEVANT_BASE) {
  test(`irrelevant base mutation passes (constant loaders): ${name}`, () => {
    const f = fixture();
    assert.equal(f.files.get("app-2.js").toString("utf8").split(from).length - 1, 1, name);
    edit(f, "app-2.js", (s) => s.replace(from, to));
    assert.deepEqual(run(f).errors, []);
  });
}

// These declarations own a different binding; they must not be confused with the loader.
for (const suffix of [
  ';function unrelated(){var R=0;for(R of [1]){}}',
  ';{let R;for(R of [1]){}}',
  ';for(let R of [1]){}',
  ';class Unrelated{static{var R=0;}}',
  ';class Unrelated{static{for(var R of [0]){}}}',
  ';class Unrelated{static{for(var {R} of [{R:0}]){}}}',
  ';class Unrelated{static{for(var R in {a:0}){}}}',
  ';class Unrelated{static{for(R of [0]){};if(false){var R}}}',
]) {
  test(`unrelated lexical binding: ${suffix}`, () => {
    const f=fixture();
    edit(f,"app-2.js",s=>s+suffix);
    assert.deepEqual(run(f).errors,[]);
  });
}
