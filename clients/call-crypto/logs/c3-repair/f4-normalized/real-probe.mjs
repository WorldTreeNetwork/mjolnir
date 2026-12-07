// SPDX-License-Identifier: AGPL-3.0-or-later
// C3 F4 normalization receipts: real normalized bundle mutants + actual target observations.
//
//   node real-probe.mjs <raw-dir> <work-dir> <out-log-dir> <group> \
//        --repo <repo> --moq-root <pinned moq workspace> --sources-sha <sha> [--case <label>]
//
// <raw-dir> is a retained RAW Vite build of the call page (before finalize). For each case of
// <group> this copies it, applies one exact one-occurrence replacement to the app chunk, writes the
// diff (split on `;`), runs the product finalize.mjs (which runs page/closure.mjs) and, when that
// succeeds, check-page.py --require, and appends the raw rc of each.
//
// TARGET OBSERVATION (independent of closure.mjs): the mutated app chunk is parsed with the pinned
// acorn; for every `new Worker(` / `.addModule(` site the delivering expression (the NewExpression,
// or the `.then(…)` call around an addModule callback, or the awaited direct call) is EXECUTED in a
// node:vm context, its source text unchanged, with recording `Worker` / `audioWorklet.addModule`
// stubs. The loader the site calls is the program's own top-level declarator, evaluated from its
// source text. Every other free identifier is bound to each of several unrelated values (undefined,
// a foreign string, a foreign `{url}`, a foreign URL object), so the observation shows whether the
// URL actually delivered depends on them. This executes the extracted site + loader only, not the
// whole program; shadowing and reassignment negatives are refused statically before it matters.
import fs from "node:fs";
import path from "node:path";
import vm from "node:vm";
import { createRequire } from "node:module";
import { spawnSync } from "node:child_process";

const argv = process.argv.slice(2);
const opt = (k) => {
  const i = argv.indexOf(k);
  return i < 0 ? undefined : argv[i + 1];
};
const [RAW, WORK, OUT, GROUP] = argv;
const REPO = opt("--repo"), MOQ = opt("--moq-root"), SRC_SHA = opt("--sources-sha"), ONLY = opt("--case");
if (!RAW || !WORK || !OUT || !GROUP || !REPO || !MOQ || !SRC_SHA) throw new Error("usage: see header");
const PIN = "4a6f522483168ace392718d68b58a402533c897d";
const LOCK = "57106f14f04da60cf3627bb753d30139db54db11774751dad2a3caf44854c131";
const acorn = createRequire(path.join(MOQ, "package.json"))("acorn");
const PH = "`/call/assets/__MJOLNIR_BUILD_ID__/";

const SCRUB = [[REPO, "<repo>"], [path.dirname(path.dirname(MOQ)), "<scratch>"], [process.env.HOME ?? "\0", "<home>"], ["/private/tmp", "<tmp>"], ["/var/folders", "<tmp>"]];
const scrub = (s) => SCRUB.reduce((a, [k, v]) => a.split(k).join(v), String(s));

// ----- cases: [label, from, to, expectation] (expectation is documentation, the rc is recorded) -----
const W = "new Worker(await $M(e))";
const AA_SITE = "AA(TA.url).then(async e=>(await o.audioWorklet.addModule(e),!0))";
const BP_SITE = "BP(HN.url).then(async e=>(await o.audioWorklet.addModule(e),!0))";
const BP_THEN = (cb) => `BP(HN.url).then(${cb})`;
const BP_LOADER = `BP=async()=>${PH}render-worklet.js\``;
const M_LOADER = `$M=async()=>${PH}capture-worker.js\``;
const GROUPS = {
  control: [["N0-control", null, null, "finalize 0, check-page 0, targets constant"]],
  // review 79792576 real-probe.py base cases (verbatim anchors) + 47dd4bcc F6: the base is unused.
  base: [
    ["B1-initializer", "new URL(`./`,``+import.meta.url)", "new URL(`/unmanifested/`,``+import.meta.url)"],
    ["B2-member", "AA(TA.url)", "AA(o.url)"],
    ["B3-setter-shadow", "constructor(e,t){let n=new URL(`./`,``+import.meta.url);", "constructor(e,t){const EA=()=>{};let n=new URL(`./`,``+import.meta.url);"],
    ["B4-setter-reassign", "EA(n),UN(n);", "EA=()=>{};EA(n),UN(n);"],
    ["B5-binding-reassign", "EA(n),UN(n);", "n=new URL(`/unmanifested/`,import.meta.url);EA(n),UN(n);"],
    ["B6-mutable-initializer", "EA(n),UN(n);", "n.pathname=`/unmanifested/`;EA(n),UN(n);"],
    ["B7-mutable-holder-read", "EA(n),UN(n);", "EA(n),UN(n);TA.url.pathname=`/unmanifested/`;HN.url.pathname=`/unmanifested/`;"],
    ["B8-guard-side-effect", "if(t.href!==new URL(`.`,t).href)", "if((t.pathname=`/unmanifested/`,false))"],
    ["B9-generator-setter", ";set(e){let t=new URL(e,document.baseURI);", ";*set(e){let t=new URL(e,document.baseURI);"],
    ["B10-literal-base-at-call (prev F6)", W, `new Worker(await $M("https://elsewhere.example/"))`],
  ].map((c) => [...c, "finalize 0, check-page 0, targets constant"]),
  // count-preserving site / loader / callback negatives on the real anchors
  negative: [
    // review 47dd4bcc F1-F8 replacements, normalized anchors
    ["F1-worker-computed", W, "new Worker(e.workerUrl)"],
    ["F2-worker-absolute-extensionless", W, `new Worker("/unmanifested-worker")`],
    ["F3-worklet-computed", AA_SITE, "Promise.resolve(TA.url).then(async e=>(await o.audioWorklet.addModule(e.moduleUrl),!0))"],
    ["F4-worklet-absolute-extensionless", BP_SITE, `Promise.resolve().then(async e=>(await o.audioWorklet.addModule("/unmanifested-worklet"),!0))`],
    ["F5-loader-base-elsewhere", M_LOADER, "$M=async()=>`https://elsewhere.example/capture-worker.js`"],
    ["F7-swapped-worklet-loader", BP_SITE, "AA(HN.url).then(async e=>(await o.audioWorklet.addModule(e),!0))"],
    ["F8-extensionless-hosted", BP_LOADER, `BP=async()=>${PH}render-worklet\``],
    // constant-loader rule
    ["L1-loader-uses-parameter", BP_LOADER, `BP=async e=>e||${PH}render-worklet.js\``],
    ["L2-loader-block-body", BP_LOADER, `BP=async()=>{return${PH}render-worklet.js\`}`],
    ["L3-loader-not-async", BP_LOADER, `BP=()=>${PH}render-worklet.js\``],
    ["L4-loader-unmanifested", BP_LOADER, "BP=async()=>`/unmanifested/render-worklet.js`"],
    ["L5-reintroduced-new-URL", BP_LOADER, "BP=async e=>new URL(`render-worklet.js`,e).href"],
    ["L6-loader-reassigned", "e.spawn(async()=>{if(!await e.race(BP(HN.url)", `e.spawn(async()=>{BP=async()=>"/evil.js";if(!await e.race(BP(HN.url)`],
    ["L7-loader-shadowed", "e.spawn(async()=>{if(!await e.race(BP(HN.url)", `e.spawn(async()=>{const BP=async()=>"/evil.js";if(!await e.race(BP(HN.url)`],
    ["L8-expression-template", BP_LOADER, `BP=async()=>${PH}\${"render-worklet.js"}\``],
    // Worker site
    ["W1-worker-options", W, `new Worker(await $M(e),{type:"module"})`],
    ["W2-worker-not-awaited", W, "new Worker($M(e))"],
    // the pinned .then delivery
    ["C1-var-initializer", BP_SITE, BP_THEN(`async e=>{var e="/evil.js";await o.audioWorklet.addModule(e);return!0}`)],
    ["C2-for-of", BP_SITE, BP_THEN(`async e=>{for(const u of["/evil.js"])await o.audioWorklet.addModule(u);return!0}`)],
    ["C3-async-generator", BP_SITE, BP_THEN("async function*(e){await o.audioWorklet.addModule(e)}")],
    ["C4-nested-callback", BP_SITE, BP_THEN(`async e=>(await(async u=>(await o.audioWorklet.addModule(u),!0))("/evil.js"),!0)`)],
    ["C5-overwrite-parameter", BP_SITE, BP_THEN(`async e=>(e="/evil.js",await o.audioWorklet.addModule(e),!0)`)],
    ["C6-wrong-position", BP_SITE, `BP(HN.url).then(void 0,async e=>(await o.audioWorklet.addModule(e),!0))`],
    ["C7-extra-handler", BP_SITE, `BP(HN.url).then(async e=>(await o.audioWorklet.addModule(e),!0),async()=>!0)`],
    ["C8-optional-then", BP_SITE, `BP(HN.url)?.then(async e=>(await o.audioWorklet.addModule(e),!0))`],
    ["C9-computed-then", BP_SITE, `BP(HN.url)["then"](async e=>(await o.audioWorklet.addModule(e),!0))`],
    ["C10-addModule-options", BP_SITE, BP_THEN(`async e=>(await o.audioWorklet.addModule(e,{credentials:"include"}),!0)`)],
    ["C11-result-not-true", BP_SITE, BP_THEN("async e=>(await o.audioWorklet.addModule(e),!1)")],
    ["C12-optional-addModule", BP_SITE, BP_THEN("async e=>(await o.audioWorklet?.addModule(e),!0)")],
    ["C13-default-parameter", BP_SITE, BP_THEN(`async(e="/evil.js")=>(await o.audioWorklet.addModule(e),!0)`)],
  ].map((c) => [...c, "finalize 1 for the intended reason"]),
};

// ----- target observation -----
const BUILTIN = new Set([...Object.getOwnPropertyNames(vm.runInNewContext("globalThis")), "URL"]);
const VALUES = [
  ["undefined", () => undefined],
  ["foreign-string", () => "https://evil.example/unmanifested/"],
  ["foreign-{url}", () => ({ url: "https://evil.example/unmanifested/" })],
  ["foreign-URL", (ctx) => vm.runInContext('new URL("https://evil.example/unmanifested/")', ctx)],
];
const walk = (n, f, anc = []) => {
  if (!n || typeof n.type !== "string") return;
  f(n, anc);
  for (const k in n) {
    if (k === "type" || k === "start" || k === "end") continue;
    const v = n[k];
    if (Array.isArray(v)) v.forEach((x) => walk(x, f, [...anc, n]));
    else if (v && typeof v === "object") walk(v, f, [...anc, n]);
  }
};
function freeNames(expr) {
  const bound = new Set(), used = new Set();
  const pat = (p) => (p?.type === "Identifier" ? bound.add(p.name) : p && walk(p, (x, a) => x.type === "Identifier" && bound.add(x.name)));
  walk(expr, (n, anc) => {
    if (["ArrowFunctionExpression", "FunctionExpression"].includes(n.type)) n.params.forEach(pat);
    if (n.type === "VariableDeclarator") pat(n.id);
    if (n.type !== "Identifier") return;
    const p = anc[anc.length - 1];
    if (p?.type === "MemberExpression" && p.property === n && !p.computed) return;
    if (p?.type === "Property" && p.key === n && !p.computed && !p.shorthand) return;
    used.add(n.name);
  });
  return [...used].filter((x) => !bound.has(x));
}
async function observe(src) {
  let ast;
  try {
    ast = acorn.parse(src, { ecmaVersion: "latest", sourceType: "module" });
  } catch (e) {
    return [`  observation: does not parse (${e.message})`];
  }
  const top = new Map();
  for (const st of ast.body) {
    const d = st.type === "ExportNamedDeclaration" ? st.declaration : st;
    if (d?.type === "VariableDeclaration") for (const x of d.declarations) if (x.id.type === "Identifier" && x.init) top.set(x.id.name, x.init);
  }
  const sites = [];
  walk(ast, (n, anc) => {
    const isWorker = n.type === "NewExpression" && n.callee.type === "Identifier" && n.callee.name === "Worker";
    const isAdd = n.type === "CallExpression" && n.callee.type === "MemberExpression" && (n.callee.property.name === "addModule" || n.callee.property.value === "addModule");
    if (!isWorker && !isAdd) return;
    let expr = n;
    if (isAdd) {
      // the `.then(…)` call around the callback holding this site, else the awaited direct call
      const fi = anc.findLastIndex((a) => a.type === "ArrowFunctionExpression" || a.type === "FunctionExpression");
      const call = fi > 0 ? anc[fi - 1] : undefined;
      if (call?.type === "CallExpression" && call.arguments.includes(anc[fi]) && call.callee.type === "MemberExpression") expr = anc[fi - 2]?.type === "ChainExpression" ? anc[fi - 2] : call;
      else if (anc[anc.length - 1]?.type === "AwaitExpression") expr = anc[anc.length - 1];
    }
    sites.push({ kind: isWorker ? "Worker" : "addModule", expr });
  });
  const lines = [];
  for (const s of sites) {
    const text = src.slice(s.expr.start, s.expr.end);
    const free = freeNames(s.expr);
    const loaders = free.filter((x) => top.has(x) && ["ArrowFunctionExpression", "FunctionExpression"].includes(top.get(x).type));
    lines.push(`  site ${s.kind}: ${text}`);
    for (const l of loaders) lines.push(`    site-bound top-level loader ${l} = ${src.slice(top.get(l).start, top.get(l).end)}`);
    const seen = new Set();
    for (const [vlabel, mk] of VALUES) {
      const rec = [];
      const ctx = vm.createContext({ URL });
      ctx.__rec = (k, u, extra) => rec.push(`${k}(${JSON.stringify(typeof u === "string" ? u : String(u))}${extra === undefined ? "" : `, ${JSON.stringify(extra)}`})`);
      vm.runInContext("globalThis.Worker=class{constructor(u,o){__rec('Worker',u,o)}};globalThis.__ctx={audioWorklet:{addModule:async(u,o)=>{__rec('addModule',u,o)}}};", ctx);
      const v = mk(ctx);
      for (const name of free) {
        if (name === "Worker" || BUILTIN.has(name)) continue;
        if (loaders.includes(name)) vm.runInContext(`globalThis[${JSON.stringify(name)}]=(${src.slice(top.get(name).start, top.get(name).end)});`, ctx);
        else if (s.kind === "addModule" && name === "o") vm.runInContext("globalThis.o=__ctx;", ctx);
        else ctx[name] = v;
      }
      let result;
      try {
        const r = await vm.runInContext(`(async()=>{const r=await (${text});return r instanceof Object&&!(r instanceof Promise)?Object.prototype.toString.call(r):r})()`, ctx, { timeout: 2000 });
        result = `resolved ${JSON.stringify(r)}`;
      } catch (e) {
        result = `threw ${e?.constructor?.name ?? "error"}: ${e?.message ?? e}`;
      }
      const shown = rec.join(" ") || "no Worker/addModule call";
      seen.add(shown);
      lines.push(`    with free names = ${vlabel}: delivered ${shown}; ${result}`);
    }
    // Verdict: every delivered URL must be exactly a constant versioned hosted target, and no
    // sampled foreign value may reach a load. (Comparing samples with each other alone is not
    // enough: a single successful sample would read as "same".)
    const urls = [...seen].flatMap((x) => [...x.matchAll(/(?:Worker|addModule)\("([^"]*)"/g)].map((m) => m[1]));
    const constant = (u) => /^\/call\/assets\/__MJOLNIR_BUILD_ID__\/(?:capture-worker|capture-worklet|render-worklet)\.js$/.test(u);
    const none = seen.has("no Worker/addModule call");
    const verdict =
      urls.length === 0 ? "NO load for any value"
      : urls.some((u) => u.includes("evil.example") || u === "[object Object]") ? "delivery DEPENDS on the free-name value (a foreign value reached the load)"
      : urls.every(constant) && new Set(urls).size === 1 ? `CONSTANT versioned target ${urls[0]}${none ? " whenever a load happens (other values threw evaluating the ignored argument, before any load)" : " for every value"}`
      : `NOT the constant versioned target: ${[...new Set(urls)].join(", ")}`;
    lines.push(`    => ${verdict}`);
  }
  return lines;
}

// ----- run -----
const cases = GROUPS[GROUP];
if (!cases) throw new Error(`unknown group ${GROUP}`);
fs.mkdirSync(OUT, { recursive: true });
const appName = fs.readdirSync(RAW).find((n) => /^app-.*\.js$/.test(n));
for (const [label, from, to, expect] of cases) {
  if (ONLY && label !== ONLY) continue;
  const file = label.replace(/[^A-Za-z0-9._-]+/g, "-").replace(/-+$/, "");
  const log = [];
  const raw = path.join(WORK, file, "raw"), out = path.join(WORK, file, "out");
  fs.rmSync(path.join(WORK, file), { recursive: true, force: true });
  fs.mkdirSync(path.dirname(raw), { recursive: true });
  fs.cpSync(RAW, raw, { recursive: true });
  const app = path.join(raw, appName);
  const before = fs.readFileSync(app, "utf8");
  let after = before;
  log.push(`CASE ${label}`, `expect: ${expect}`);
  if (from) {
    const n = before.split(from).length - 1;
    log.push(`anchor occurrences: ${n}`);
    if (n !== 1) {
      fs.writeFileSync(path.join(OUT, `${file}.log`), scrub(log.join("\n") + "\nanchor not unique: not applied\nrc=2\n"));
      continue;
    }
    after = before.replace(from, to);
    fs.writeFileSync(app, after);
  }
  const a = path.join(WORK, file, "a"), b = path.join(WORK, file, "b");
  fs.writeFileSync(a, before.split(";").join(";\n"));
  fs.writeFileSync(b, after.split(";").join(";\n"));
  const d = spawnSync("diff", ["-u", "--label", `a/${appName}`, "--label", `b/${appName}`, a, b], { encoding: "utf8" });
  fs.writeFileSync(path.join(OUT, `${file}.diff`), d.stdout);
  const fin = spawnSync("node", [path.join(REPO, "clients/call-crypto/page/finalize.mjs"), raw, out, "--pin", PIN, "--lock-sha", LOCK, "--sources-sha", SRC_SHA, "--pin-root", MOQ], { encoding: "utf8", timeout: 120000 });
  log.push("--- finalize", fin.stdout.trim(), fin.stderr.trim(), `finalize rc=${fin.status}`);
  if (fin.status === 0) {
    const cp = spawnSync("python3", [path.join(REPO, "clients/call-crypto/scripts/check-page.py"), out, "--repo", REPO, "--require"], { encoding: "utf8", timeout: 120000 });
    log.push("--- check-page --require", cp.stdout.trim(), cp.stderr.trim(), `check-page rc=${cp.status}`);
  }
  log.push("--- target observation (extracted site + its top-level loader executed in node:vm)", ...(await observe(after)));
  const finalRc = fin.status;
  fs.writeFileSync(path.join(OUT, `${file}.log`), scrub(log.filter((x) => x !== "").join("\n") + `\nrc=${finalRc}\n`));
  console.log(`${label}: finalize rc=${fin.status}`);
}
