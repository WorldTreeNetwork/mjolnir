// SPDX-License-Identifier: AGPL-3.0-or-later
// R5 closure (C3 server/build review): page/closure.mjs with the PINNED parsers.
//   MOQ_ROOT=<frozen moq workspace at the pin> node --test page/closure.test.mjs
// A minimal bundle carrying every loading form the real build has (static import, backtick
// dynamic import, Vite's __vite__mapDeps table, the three hosted `new URL(<file>, base)` sites,
// one Worker, two addModule) passes; each review mutant — absolute import, absolute worker URL,
// CSS url/@import, worker/worklet outside the pinned chunk, unrecognized/computed imports — fails
// with its own error. F4 (review 47dd4bcc): every Worker/addModule site's argument is bound to its
// hosted factory and base; REPLACEMENT mutants (site counts and chunk membership unchanged) fail.
// Review 1577fcdf F4: the base must be PROVEN — the emitted initializer new URL(`./`,``+import.meta.url)
// through the real holder/setter/alias forms; any other base (initializer, member, binding) fails.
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
// The real bundle's shapes: asset-base holder class + holders + setters, the initializer
// `let n=new URL(\`./\`,\`\`+import.meta.url);EA(n),UN(n)`, factory with the no-base import() fallback,
// `let e=TA.url … new Worker(await W(e))`, `addModule(await C(TA.url))`, and
// `R(HN.url).then(async e=>(await o.audioWorklet.addModule(e),!0))`.
const WORKER_SITE = "new Worker(await W(e))";
const C_SITE = "await o.audioWorklet.addModule(await C(TA.url))";
const R_SITE = "await R(HN.url).then(async e=>(await o.audioWorklet.addModule(e),!0))";
const W_FACTORY = "W=async e=>e?new URL(`capture-worker.js`,e).href:(await import(`./blob-3.js`)).default";
const HOLDER = "H=class{#e;set(e){let t=new URL(e,document.baseURI);if(t.href!==new URL(`.`,t).href)throw Error(`assets URL must end with a slash: ${t}`);this.#e=t}get url(){return this.#e}}";
const INIT = "new URL(`./`,``+import.meta.url)";
const APP = `${MAPDEPS(["dep-1.js"])}import{a}from"./dep-1.js";
var ${HOLDER},TA=new H,HN=new H;function EA(e){TA.set(e)}function UN(e){HN.set(e)}
var ${W_FACTORY},C=async e=>new URL(\`capture-worklet.js\`,e).href,R=async e=>new URL(\`render-worklet.js\`,e).href;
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
        "blob-3.js": "export default null;",
        "style.css": "body{margin:0;background:url(data:image/png;base64,AAAA)}",
        "capture-worker.js": "self.onmessage=()=>{};",
        "capture-worklet.js": "registerProcessor('capture',class extends AudioWorkletProcessor{process(){return true}});",
        "render-worklet.js": "registerProcessor('render',class extends AudioWorkletProcessor{process(){return true}});",
      }).map(([k, v]) => [k, Buffer.from(v)]),
    ),
    bundle: {
      chunks: {
        "index.js": { isEntry: true, imports: ["dep-1.js"], dynamicImports: ["app-2.js"], css: ["style.css"], assets: [], modules: ["/w/clients/call-crypto/page/boot.ts"] },
        "app-2.js": { isEntry: false, imports: ["dep-1.js"], dynamicImports: ["blob-3.js"], css: [], assets: [], modules: ["/w/moq/js/publish/src/video/processor.ts", "/w/moq/js/publish/src/audio/capture.ts", "/w/moq/js/watch/src/audio/decoder.ts"] },
        "dep-1.js": { isEntry: false, imports: [], dynamicImports: [], css: [], assets: [], modules: ["/w/moq/js/signals/src/index.ts"] },
        "blob-3.js": { isEntry: false, imports: [], dynamicImports: [], css: [], assets: [], modules: ["\u0000mjolnir-call:no-worklet-blob"] },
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
  assert.deepEqual([...r.reached].sort(), ["app-2.js", "blob-3.js", "capture-worker.js", "capture-worklet.js", "dep-1.js", "index.js", "render-worklet.js", "style.css"]);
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

// F4 (review 47dd4bcc): REPLACE an existing site/factory (counts and chunk membership unchanged).
// The first five are the review's closure-probe.mjs replacements.
const REPLACEMENTS = [
  ["Worker(ctx.workerUrl)", WORKER_SITE, "new Worker(ctx.workerUrl)", /Worker argument refused/],
  ["Worker(\"/unmanifested-worker\")", WORKER_SITE, `new Worker("/unmanifested-worker")`, /Worker argument refused/],
  ["addModule(ctx.moduleUrl)", C_SITE, "await o.audioWorklet.addModule(ctx.moduleUrl)", /addModule argument refused/],
  ["addModule(\"/unmanifested-worklet\")", C_SITE, `await o.audioWorklet.addModule("/unmanifested-worklet")`, /addModule argument refused/],
  ["factory base elsewhere", "new URL(`capture-worker.js`,e)", `new URL(\`capture-worker.js\`,"https://elsewhere.example/")`, /hosted capture-worker\.js new URL is not inside its factory/],
  // extensionless / computed / absolute
  ["extensionless Worker URL", WORKER_SITE, `new Worker("./capture-worker")`, /Worker argument refused/],
  ["extensionless hosted name in the factory", "new URL(`capture-worker.js`,e)", "new URL(`capture-worker`,e)", /W, not a hosted factory/],
  ["computed Worker URL", WORKER_SITE, `new Worker(base+"capture-worker.js")`, /Worker argument refused/],
  ["computed addModule template", R_SITE, "await o.audioWorklet.addModule(`${base}render-worklet.js`)", /addModule argument refused/],
  ["absolute new URL at the Worker", WORKER_SITE, `new Worker(new URL("https://evil.example/w.js"))`, /Worker argument refused/],
  ["literal base at the factory call", WORKER_SITE, `new Worker(await W("https://elsewhere.example/"))`, /factory base is not a proven asset base/],
  ["computed base at the factory call", C_SITE, `await o.audioWorklet.addModule(await C(TA.url+"x/"))`, /factory base is not a proven asset base/],
  // factory binding
  ["worklet factory at the Worker", WORKER_SITE, "new Worker(await C(e))", /hosted capture-worklet\.js: loaded at \[Worker@app-2\.js, addModule@app-2\.js\]/],
  ["one worklet factory twice", R_SITE, "await o.audioWorklet.addModule(await C(TA.url))", /hosted render-worklet\.js: loaded at \[\]/],
  ["shadowed factory at the site", WORKER_SITE, `await(async()=>{const W=async e=>"/evil.js";return new Worker(await W(e))})()`, /Worker factory W is shadowed/],
  ["shadowing parameter", WORKER_SITE, `(async W=>new Worker(await W(e)))(async()=>"/evil.js")`, /Worker factory W is shadowed/],
  ["reassigned factory", R_SITE, `${R_SITE};R=async()=>"/evil.js"`, /hosted factory R is reassigned/],
  ["then callback loads another value", R_SITE, "await R(HN.url).then(async e=>(await o.audioWorklet.addModule(u),!0))", /argument u is not the parameter/],
  ["then callback reassigns its parameter", R_SITE, `await R(HN.url).then(async e=>(e="/evil.js",await o.audioWorklet.addModule(e),!0))`, /argument e is not the parameter/],
  ["then on a non-factory", R_SITE, `await Promise.resolve("/evil.js").then(async e=>(await o.audioWorklet.addModule(e),!0))`, /addModule argument is not a hosted factory call/],
  ["factory fallback returns a literal URL", W_FACTORY, "W=async e=>e?new URL(`capture-worker.js`,e).href:\"/evil.js\"", /W, not a hosted factory/],
  ["hosted new URL outside its factory", W_FACTORY, "W=async e=>U,U=new URL(`capture-worker.js`,base).href", /hosted capture-worker\.js new URL is not inside its factory|W, not a hosted factory/],
  // review 1577fcdf F4: unproven bases (the four review base-probe cases are the first four)
  ["base: foreign member object at the Worker alias", "let e=TA.url", `let e=({url:"https://same.example/unmanifested/"}).url`, /Worker factory base is not a proven asset base/],
  ["base: initializer './' -> '/unmanifested/'", INIT, "new URL(`/unmanifested/`,``+import.meta.url)", /setter EA called with an unproven base/],
  ["base: substituted member reference C(o.url)", C_SITE, "await o.audioWorklet.addModule(await C(o.url))", /addModule factory base is not a proven asset base/],
  ["base: same-origin unmanifested member url", "let e=TA.url", `const ctx={url:new URL("/unmanifested/",location.href)};let e=ctx.url`, /Worker factory base is not a proven asset base/],
  ["base: setter given a foreign URL", "EA(n),UN(n)", `EA(new URL("https://elsewhere.example/")),UN(n)`, /setter EA called with an unproven base/],
  ["base: initializer without import.meta.url", INIT, "new URL(`./`,location.href)", /setter EA called with an unproven base/],
  ["base: extra holder write", "EA(n),UN(n)", `EA(n),UN(n),TA.set("/unmanifested/")`, /holder TA used outside/],
  ["base: initializer binding reassigned", "EA(n),UN(n)", `n=new URL("/unmanifested/",location.href),EA(n),UN(n)`, /setter EA called with an unproven base/],
  ["base: initializer binding shadowed", "EA(n),UN(n)", `{let n=new URL("/unmanifested/",location.href);EA(n)}UN(n)`, /setter EA called with an unproven base/],
  ["base: alias reassigned", "let e=TA.url,t;", `let e=TA.url,t;e="/unmanifested/";`, /Worker factory base is not a proven asset base/],
  ["base: alias is a hoisted var", "let e=TA.url,t;", "var e=TA.url,t;", /Worker factory base is not a proven asset base/],
  ["base: holder shadowed at the alias", "let e=TA.url", `let TA={url:"/unmanifested/"},e=TA.url`, /Worker factory base is not a proven asset base/],
  ["base: holder shadowed at the site", C_SITE, `{const TA={url:"/unmanifested/"};await o.audioWorklet.addModule(await C(TA.url))}`, /addModule factory base is not a proven asset base/],
  ["base: holder reassigned", "function EA(e){TA.set(e)}", `function EA(e){TA.set(e)}TA={url:"/unmanifested/"};`, /asset-base binding TA is reassigned/],
  ["base: setter reassigned", "function UN(e){HN.set(e)}", `function UN(e){HN.set(e)}EA=e=>e;`, /asset-base binding EA is reassigned/],
  ["base: setter body writes a literal", "function EA(e){TA.set(e)}", `function EA(e){TA.set("/unmanifested/")}`, /holder TA used outside/],
  ["base: holder passed as a value", "let e=TA.url", "let e=Object(TA).url", /holder TA used outside/],
  ["base: holder class stores another value", "this.#e=t}", `this.#e=new URL("/unmanifested/",location.href)}`, /factory base is not a proven asset base/],
  ["base: holder class gains a second writer", "get url(){return this.#e}", `get url(){return this.#e}reset(){this.#e=new URL("/x/",location.href)}`, /factory base is not a proven asset base/],
  ["addModule not on audioWorklet", C_SITE, "await o.paintWorklet.addModule(await C(TA.url))", /addModule is not on an audioWorklet/],
];

for (const [name, from, to, want] of REPLACEMENTS) {
  test(`replacement refused (F4): ${name}`, () => {
    const f = fixture();
    const src = f.files.get("app-2.js").toString("utf8");
    assert.ok(src.includes(from), `${name}: fixture lacks ${from}`);
    edit(f, "app-2.js", (s) => s.replace(from, to));
    const { errors } = run(f);
    assert.ok(errors.some((e) => want.test(e)), `${name}: expected ${want}, got ${JSON.stringify(errors)}`);
    assert.ok(!errors.some((e) => /sites: \d+, pinned/.test(e)), `${name}: site counts changed, not a replacement: ${JSON.stringify(errors)}`);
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
