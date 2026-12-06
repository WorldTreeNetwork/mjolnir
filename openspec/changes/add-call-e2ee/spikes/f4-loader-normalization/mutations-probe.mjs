// SPDX-License-Identifier: AGPL-3.0-or-later
// PROTOTYPE EVIDENCE ONLY (not product acceptance, not the proposed closure check).
//
//   MOQ_ROOT=<pinned moq workspace> node mutations-probe.mjs <normalized-raw-dir> <current-raw-dir>
//
// Applies review 79792576's real-probe.py mutations (exact one-occurrence replacements) to the
// app chunk of a NORMALIZED raw build and, for contrast, of the CURRENT raw build. For every
// Worker/addModule site it parses (pinned acorn) the factory the site calls and reports what that
// factory's body can return:
//   normalized: `async () => "<versioned base><hosted>"` -> a constant, independent of any base;
//   current:    `async e => e ? new URL("<hosted>", e).href : …` -> depends on the runtime base.
import fs from "node:fs";
import path from "node:path";
import { createRequire } from "node:module";

const [normDir, curDir] = process.argv.slice(2);
const acorn = createRequire(path.join(process.env.MOQ_ROOT, "package.json"))("acorn");
const app = (d) => path.join(d, fs.readdirSync(d).find((n) => /^app-.*\.js$/.test(n)));

const CASES = [
  ["control", null, null],
  ["initializer", "new URL(`./`,``+import.meta.url)", "new URL(`/unmanifested/`,``+import.meta.url)"],
  ["member", "AA(TA.url)", "AA(o.url)"],
  ["setter-shadow", "constructor(e,t){let n=new URL(`./`,``+import.meta.url);", "constructor(e,t){const EA=()=>{};let n=new URL(`./`,``+import.meta.url);"],
  ["setter-reassign", "EA(n),UN(n);", "EA=()=>{};EA(n),UN(n);"],
  ["binding-reassign", "EA(n),UN(n);", "n=new URL(`/unmanifested/`,import.meta.url);EA(n),UN(n);"],
  ["mutable-initializer", "EA(n),UN(n);", "n.pathname=`/unmanifested/`;EA(n),UN(n);"],
  ["mutable-holder-read", "EA(n),UN(n);", "EA(n),UN(n);TA.url.pathname=`/unmanifested/`;HN.url.pathname=`/unmanifested/`;"],
  ["guard-side-effect", "if(t.href!==new URL(`.`,t).href)", "if((t.pathname=`/unmanifested/`,false))"],
  ["generator-setter", ";set(e){let t=new URL(e,document.baseURI);", ";*set(e){let t=new URL(e,document.baseURI);"],
];

const walk = (n, f, parent) => {
  if (!n || typeof n.type !== "string") return;
  f(n, parent);
  for (const k in n) {
    if (k === "type" || k === "start" || k === "end") continue;
    const v = n[k];
    if (Array.isArray(v)) v.forEach((x) => walk(x, f, n));
    else if (v && typeof v === "object") walk(v, f, n);
  }
};
const strOf = (n) => (n?.type === "Literal" && typeof n.value === "string" ? n.value : n?.type === "TemplateLiteral" && n.expressions.length === 0 ? n.quasis[0].value.cooked : undefined);

function analyze(src) {
  const ast = acorn.parse(src, { ecmaVersion: "latest", sourceType: "module" });
  const top = new Map();
  for (const st of ast.body) if (st.type === "VariableDeclaration") for (const d of st.declarations) if (d.id.type === "Identifier") top.set(d.id.name, d.init);
  const describe = (fname) => {
    const fn = top.get(fname);
    if (!fn) return `${fname}: no top-level factory`;
    if ((fn.type === "ArrowFunctionExpression" || fn.type === "FunctionExpression") && fn.params.length === 0 && strOf(fn.body) !== undefined)
      return `${fname} = constant ${JSON.stringify(strOf(fn.body))}`;
    return `${fname} = base-dependent (${fn.params.length} param; body ${fn.body.type})`;
  };
  const out = [];
  walk(ast, (n) => {
    let callee, kind;
    if (n.type === "NewExpression" && n.callee.name === "Worker") (kind = "Worker"), (callee = n.arguments[0]?.argument?.callee?.name);
    if (n.type === "CallExpression" && n.callee.type === "MemberExpression" && n.callee.property.name === "addModule") kind = "addModule";
    if (kind === "addModule") {
      // `F(base).then(async e => (await o.audioWorklet.addModule(e), !0))`: find F by the enclosing .then.
      callee = undefined;
    }
    if (kind) out.push({ kind, callee, start: n.start });
  });
  // Resolve addModule factories by the `.then` callers (both real sites use that form).
  const thens = [];
  walk(ast, (n) => {
    if (n.type === "CallExpression" && n.callee.type === "MemberExpression" && n.callee.property.name === "then" && n.callee.object.type === "CallExpression" && n.callee.object.callee.type === "Identifier") {
      const arg = n.arguments[0];
      if (arg && arg.start <= Infinity) thens.push({ f: n.callee.object.callee.name, start: arg.start, end: arg.end });
    }
  });
  return out.map((s) => {
    const f = s.kind === "Worker" ? s.callee : thens.find((t) => t.start <= s.start && s.start < t.end)?.f;
    return `${s.kind} -> ${f ? describe(f) : "unresolved"}`;
  });
}

for (const [label, from, to] of CASES) {
  console.log(`\nCASE ${label}${from ? `: ${JSON.stringify(from)} -> ${JSON.stringify(to)}` : ""}`);
  for (const [which, dir] of [["normalized", normDir], ["current", curDir]]) {
    let src = fs.readFileSync(app(dir), "utf8");
    if (from) {
      const n = src.split(from).length - 1;
      if (n !== 1) {
        console.log(`  ${which}: anchor occurs ${n} times, not applied`);
        continue;
      }
      src = src.replace(from, to);
    }
    for (const line of analyze(src)) console.log(`  ${which}: ${line}`);
  }
}
