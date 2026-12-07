// SPDX-License-Identifier: AGPL-3.0-or-later
// Closed-graph proof for the call page (C3 server/build review R5).
//
// The served set must be exactly what the bundler's own graph reaches from the shell, plus the
// pinned hosted worker/worklet files, and every loading form in the emitted JS/CSS/HTML must be a
// recognized, literal edge of that graph. Text is PARSED, never pattern-scanned: JS with the pinned
// acorn, CSS with the pinned lightningcss dependency analysis, and the shell against a strict
// tag/attribute allowlist. Anything unrecognized fails:
//   * static import/export specifiers: literal `./<name>.js` in that chunk's bundler `imports`;
//   * import(): a literal `./<name>.js` (string or expression-free template) in that chunk's
//     bundler `dynamicImports`; computed, absolute, bare or cross-origin specifiers fail;
//   * `new Worker(` and `.addModule(` only at the pinned sites (1 Worker in the chunk holding
//     publish/src/video/processor.ts; 2 addModule in chunks holding publish/src/audio/capture.ts
//     or watch/src/audio/decoder.ts); SharedWorker, importScripts, serviceWorker fail;
//   * hosted loaders are CONSTANT (C3 F4 normalization, hosted-loaders.mjs; proposal 2026-12-06,
//     amended b45f5ce2): each hosted H has exactly one top-level declarator
//     `F = async () => "<PLACEHOLDER>H"` (string or expression-free template; no parameters, no
//     block), in the chunk holding H's pinned source module, declared once and never reassigned.
//     Any other string naming a hosted file (a reintroduced `new URL("H", …)`, a second loader, a
//     different base) fails, as does a `?worklet-blob` / `\0mjolnir-call:no-worklet-blob` module
//     in the bundler graph;
//   * each site binds a constant loader by an EXACT emitted-form grammar (no dataflow):
//       - `new Worker(await F(x))`: callee the unshadowed identifier Worker, one argument, no options;
//       - `await X.audioWorklet.addModule(await F(x))`: the direct form, one argument, no options;
//       - `F(x).then(async u => (await X.audioWorklet.addModule(u), !0))`: an ordinary async arrow
//         with one plain identifier parameter whose expression body is exactly that awaited call of
//         the parameter followed by the pinned `!0`, the sole argument of a plain `.then` on `F(x)`.
//     Calls and members are plain (non-optional, non-computed), X is an identifier, F is lexically
//     unshadowed at the site, `x` is one non-spread argument (still evaluated, but unread by a
//     parameterless loader). Every other shape (blocks, defaults/destructuring, loops, generators,
//     nested callbacks, extra handlers, wrong callback position, options) fails. Each hosted file
//     is loaded at exactly one site of its own kind, in the chunk holding its pinned source module;
//   * strings naming the versioned base, and Vite's `__vite__mapDeps` table, name emitted files;
//   * any other string literal shaped like a module URL, and any `new URL(<module>.js|.css|.wasm,
//     …)`, fails;
//   * CSS: no @import; url() only `data:` or an emitted file;
//   * shell: allowlisted tags; `src`/`href` only under the versioned base naming emitted files.
// Ignored loader arguments still evaluate; the targets are constant when the unchanged loading
// path executes. The root-relative targets resolve against the document, which has no <base>
// (shell allowlist) under `base-uri 'none'`. This is a proof over the forms this bundle can
// contain, not a general JS sandbox: it does not claim to see URLs assembled at run time by
// non-loading APIs (fetch of relay certificates, etc.).

export const PLACEHOLDER = "/call/assets/__MJOLNIR_BUILD_ID__/";

/** The pinned worklet plugin's hosted files (explicit metadata, not discovered). */
export const HOSTED = Object.freeze({
  "capture-worker.js": "/publish/src/video/processor.ts",
  "capture-worklet.js": "/publish/src/audio/capture.ts",
  "render-worklet.js": "/watch/src/audio/decoder.ts",
});
const WORKER_SITES = ["/publish/src/video/processor.ts"];
const WORKLET_SITES = ["/publish/src/audio/capture.ts", "/watch/src/audio/decoder.ts"];
export const SITE_COUNTS = Object.freeze({ Worker: 1, addModule: 2 });

const REL = /^\.\/([A-Za-z0-9_][A-Za-z0-9._-]*\.js)$/;
const MODULE_URL = /^(?:\/|\.\.?\/|[A-Za-z][A-Za-z0-9+.-]*:|\/\/)[^\s]*\.(?:m?js|css|wasm)(?:[?#][^\s]*)?$/;
const MODULE_SUFFIX = /\.(?:m?js|css|wasm)(?:[?#].*)?$/;
const BLOB_MODULE = /\?worklet-blob$|^\0mjolnir-call:no-worklet-blob$/;
const TAGS = new Set(["html", "head", "meta", "title", "script", "link", "body", "main", "noscript"]);
const ATTRS = {
  html: ["lang"],
  meta: ["charset", "name", "content"],
  script: ["type", "crossorigin", "src"],
  link: ["rel", "crossorigin", "href"],
  main: ["id", "aria-live"],
};

/** The flattened served name of a raw Vite output path (finalize serves one flat directory). */
export const flatName = (n) => (n.startsWith("assets/") && n.split("/").length === 2 ? n.slice(7) : n);

const FUNCS = new Set(["ArrowFunctionExpression", "FunctionExpression", "FunctionDeclaration"]);

/** Identifiers bound by a parameter / declaration pattern. */
function patternNames(p, out = []) {
  if (!p) return out;
  if (p.type === "Identifier") out.push(p.name);
  else if (p.type === "AssignmentPattern") patternNames(p.left, out);
  else if (p.type === "RestElement") patternNames(p.argument, out);
  else if (p.type === "ArrayPattern") p.elements.forEach((e) => patternNames(e, out));
  else if (p.type === "ObjectPattern") p.properties.forEach((q) => patternNames(q.type === "RestElement" ? q : q.value, out));
  return out;
}

/** `var` (and nested function declaration) names of a function body, not crossing nested functions. */
function varNames(body, out = []) {
  const walk = (n) => {
    if (!n || typeof n.type !== "string") return;
    if (n.type === "VariableDeclaration" && n.kind === "var") n.declarations.forEach((d) => patternNames(d.id, out));
    if (n.type === "FunctionDeclaration") return void (n.id && out.push(n.id.name));
    if (FUNCS.has(n.type) || n.type === "ClassExpression" || n.type === "ClassDeclaration") return;
    for (const k in n) {
      if (k === "type" || k === "start" || k === "end") continue;
      const v = n[k];
      if (Array.isArray(v)) v.forEach(walk);
      else if (v && typeof v === "object") walk(v);
    }
  };
  walk(body);
  return out;
}

const lexical = (stmts) =>
  stmts.flatMap((st) => {
    const d = st?.type === "ExportNamedDeclaration" ? st.declaration : st;
    if (d?.type === "VariableDeclaration" && d.kind !== "var") return d.declarations.flatMap((x) => patternNames(x.id));
    if ((d?.type === "FunctionDeclaration" || d?.type === "ClassDeclaration") && d.id) return [d.id.name];
    return [];
  });

/** Does any scope in `ancestors` (outermost first; the Program is skipped) bind `name`? */
function shadowed(name, ancestors) {
  for (const a of ancestors) {
    if (a.type === "Program") continue;
    if (FUNCS.has(a.type)) {
      if (a.params.flatMap((p) => patternNames(p)).includes(name)) return true;
      if (a.type === "FunctionExpression" && a.id?.name === name) return true;
      if (varNames(a.body).includes(name)) return true;
    } else if (a.type === "BlockStatement" || a.type === "StaticBlock") {
      if (lexical(a.body).includes(name)) return true;
      // Static blocks, unlike ordinary blocks, own their hoisted var bindings.
      if (a.type === "StaticBlock" && varNames(a).includes(name)) return true;
    } else if (a.type === "SwitchStatement") {
      if (lexical(a.cases.flatMap((c) => c.consequent)).includes(name)) return true;
    } else if (a.type === "CatchClause") {
      if (patternNames(a.param).includes(name)) return true;
    } else if (a.type === "ForStatement" || a.type === "ForInStatement" || a.type === "ForOfStatement") {
      const d = a.type === "ForStatement" ? a.init : a.left;
      if (d?.type === "VariableDeclaration" && d.kind !== "var" && d.declarations.flatMap((x) => patternNames(x.id)).includes(name)) return true;
    } else if (a.type === "ClassExpression" || a.type === "ClassDeclaration") {
      if (a.id?.name === name && a.type === "ClassExpression") return true;
    }
  }
  return false;
}

const lit = (n) => (n?.type === "Literal" && typeof n.value === "string" ? n.value : n?.type === "TemplateLiteral" && n.expressions.length === 0 ? n.quasis[0].value.cooked : undefined);
const plainMember = (n, prop) => n?.type === "MemberExpression" && !n.computed && !n.optional && n.property.type === "Identifier" && n.property.name === prop;

/** The constant hosted loader: `async () => "<PLACEHOLDER>H"`, returning H or undefined. */
function constantLoader(fn) {
  if (fn?.type !== "ArrowFunctionExpression" || !fn.async || fn.generator || fn.params.length !== 0 || !fn.expression) return undefined;
  const v = lit(fn.body);
  if (v === undefined || !v.startsWith(PLACEHOLDER)) return undefined;
  const h = v.slice(PLACEHOLDER.length);
  return Object.hasOwn(HOSTED, h) ? h : undefined;
}

/** Does this string name a hosted file anywhere in it? */
const namesHosted = (v) => Object.keys(HOSTED).some((h) => v.includes(h));

/**
 * @param {object} a
 * @param {{chunks: Record<string, any>, assets: string[]}} a.bundle  bundle.json from vite.config.ts
 * @param {Map<string, Buffer>} a.files   every served file but the shell, by flat name
 * @param {string} a.shell                the shell (index.html), placeholder form
 * @param {(src: string) => any} a.parseJs           ESTree program (pinned acorn, module)
 * @param {(name: string, src: string) => {type: string, url: string}[]} a.cssDeps  (pinned lightningcss)
 * @returns {{errors: string[], reached: Set<string>}}
 */
export function checkClosure({ bundle, files, shell, parseJs, cssDeps }) {
  const errors = [];
  const err = (m) => errors.push(m);
  const edges = new Map(); // name -> Set(name)
  const edge = (from, to) => (edges.get(from) ?? edges.set(from, new Set()).get(from)).add(to);

  // 1. The bundler's graph names exactly the served files.
  const chunks = new Map();
  for (const [raw, c] of Object.entries(bundle.chunks ?? {})) {
    const fl = (xs) => (xs ?? []).map(flatName);
    chunks.set(flatName(raw), { ...c, imports: fl(c.imports), dynamicImports: fl(c.dynamicImports), css: fl(c.css), assets: fl(c.assets), modules: (c.modules ?? []).map((m) => m.split("\\").join("/")) });
  }
  const assets = new Set((bundle.assets ?? []).map(flatName));
  const graphNames = new Set([...chunks.keys(), ...assets]);
  for (const n of files.keys()) if (!graphNames.has(n)) err(`served file not in the bundler graph: ${n}`);
  for (const n of graphNames) if (!files.has(n)) err(`bundler graph names a file not emitted: ${n}`);
  for (const [n, c] of chunks)
    for (const t of [...c.imports, ...c.dynamicImports, ...c.css, ...c.assets]) {
      if (!files.has(t)) err(`${n}: graph edge to missing ${t}`);
      edge(n, t);
    }
  for (const [n, c] of chunks) for (const m of c.modules) if (BLOB_MODULE.test(m)) err(`${n}: hosted-loader blob module in the graph: ${JSON.stringify(m)}`);
  for (const h of Object.keys(HOSTED)) if (!assets.has(h)) err(`hosted file not emitted as an asset: ${h}`);
  for (const a of assets) if (a.endsWith(".js") && !(a in HOSTED)) err(`undeclared hosted script: ${a}`);
  const has = (chunk, sites) => (chunks.get(chunk)?.modules ?? []).some((m) => sites.some((s) => m.endsWith(s)));

  // 2. Shell: allowlisted tags; src/href only under the versioned base naming emitted files.
  const roots = new Set();
  for (const m of shell.matchAll(/<(\/?)([A-Za-z][A-Za-z0-9-]*)((?:[^>"']|"[^"]*"|'[^']*')*)>/g)) {
    const [, close, tagRaw, rest] = m;
    const tag = tagRaw.toLowerCase();
    if (!TAGS.has(tag)) {
      err(`shell: tag <${tag}> not allowed`);
      continue;
    }
    if (close) continue;
    const attrs = new Map();
    for (const a of rest.replace(/\/\s*$/, "").matchAll(/([^\s"'=<>`]+)(?:\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s"'=<>`]+)))?/g)) attrs.set(a[1].toLowerCase(), a[2] ?? a[3] ?? a[4] ?? "");
    for (const [k, v] of attrs) {
      if (!(ATTRS[tag] ?? []).includes(k)) {
        err(`shell: attribute ${k} on <${tag}> not allowed`);
        continue;
      }
      if (k === "src" || k === "href") {
        const name = v.startsWith(PLACEHOLDER) ? v.slice(PLACEHOLDER.length) : null;
        if (!name || !files.has(name)) err(`shell: ${k}="${v}" is not an emitted file under the versioned base`);
        else roots.add(name);
      }
    }
    if (tag === "script" && (attrs.get("type") !== "module" || !attrs.has("src"))) err("shell: only <script type=module src=…> is allowed");
    if (tag === "link" && attrs.get("rel") !== "stylesheet") err(`shell: <link rel=${attrs.get("rel")}> not allowed`);
  }

  // 3. JS: every loading form is a recognized literal graph edge.
  const sites = { Worker: [], addModule: [] };
  const loads = new Map(Object.keys(HOSTED).map((h) => [h, []])); // hosted -> ["Worker@chunk", …]
  const loaderCount = new Map(Object.keys(HOSTED).map((h) => [h, 0]));
  for (const [name, bytes] of files) {
    if (!name.endsWith(".js")) continue;
    let ast;
    try {
      ast = parseJs(bytes.toString("utf8"));
    } catch (e) {
      err(`${name}: does not parse: ${e.message}`);
      continue;
    }
    const meta = chunks.get(name) ?? { imports: [], dynamicImports: [] }; // hosted: no imports at all
    const consumed = new Set();
    const consume = (n) => (consumed.add(n), n?.type === "TemplateLiteral" && n.quasis.forEach((q) => consumed.add(q)));
    const propName = (n) => (n?.type === "MemberExpression" && !n.computed ? n.property.name : n?.type === "MemberExpression" && n.computed ? lit(n.property) : undefined);
    const nameOf = (n) => (n?.type === "Identifier" ? n.name : propName(n));

    // Constant hosted loaders: top-level declarators of the exact shape, each consumed as an edge.
    const loaders = new Map(); // name -> hosted file
    const topNames = new Map();
    const loaderDeclarations = new Set();
    for (const st of ast.body) {
      const d = st.type === "ExportNamedDeclaration" ? st.declaration : st;
      const names = d?.type === "VariableDeclaration" ? d.declarations.flatMap((x) => patternNames(x.id)) : d?.id ? [d.id.name] : [];
      for (const nm of names) topNames.set(nm, (topNames.get(nm) ?? 0) + 1);
      if (d?.type !== "VariableDeclaration") continue;
      for (const x of d.declarations) {
        const h = x.id.type === "Identifier" ? constantLoader(x.init) : undefined;
        if (!h) continue;
        consume(x.init.body);
        loaders.set(x.id.name, h);
        loaderDeclarations.add(x);
        loaderCount.set(h, loaderCount.get(h) + 1);
        if (!has(name, [HOSTED[h]])) err(`${name}: hosted ${h} loader outside the chunk holding ${HOSTED[h]}`);
        else edge(name, h);
      }
    }
    for (const [f] of loaders) if (topNames.get(f) !== 1) err(`${name}: hosted loader ${f} is declared more than once`);

    // `F(x)`: a plain call of an unshadowed constant loader with one non-spread argument.
    const stack = [];
    const loaderCall = (c, ancestors, kind) => {
      if (c?.type !== "CallExpression" || c.optional || c.callee.type !== "Identifier" || c.arguments.length !== 1 || c.arguments[0].type === "SpreadElement")
        return void err(`${name}: ${kind} target is not a plain one-argument hosted loader call`);
      const f = c.callee.name;
      if (!loaders.has(f)) return void err(`${name}: ${kind} target calls ${f}, not a constant hosted loader of this chunk`);
      if (shadowed(f, ancestors)) return void err(`${name}: ${kind} loader ${f} is shadowed at the site`);
      return loaders.get(f);
    };
    const inChain = (i) => stack[i]?.type === "ChainExpression";
    // `new Worker(await F(x))`.
    const workerSite = (n) => {
      if (n.callee.type !== "Identifier" || shadowed("Worker", stack)) return void err(`${name}: Worker callee is not the unshadowed global Worker`);
      if (n.arguments.length !== 1) return void err(`${name}: Worker must take exactly one argument (no options)`);
      const a = n.arguments[0];
      if (a.type !== "AwaitExpression") return void err(`${name}: Worker argument is not \`await F(x)\``);
      return loaderCall(a.argument, stack, "Worker");
    };
    // `await X.audioWorklet.addModule(await F(x))` or the pinned `.then` callback.
    const addModuleSite = (n) => {
      const L = stack.length;
      const c = n.callee;
      if (n.optional || !plainMember(c, "addModule") || !plainMember(c.object, "audioWorklet") || c.object.object.type !== "Identifier" || inChain(L - 1))
        return void err(`${name}: addModule is not a plain X.audioWorklet.addModule(…) call`);
      if (n.arguments.length !== 1) return void err(`${name}: addModule must take exactly one argument (no options)`);
      const a = n.arguments[0];
      const awaited = stack[L - 1]?.type === "AwaitExpression" && stack[L - 1].argument === n;
      if (a.type === "AwaitExpression") {
        if (!awaited) return void err(`${name}: direct addModule(await F(x)) is not itself awaited`);
        return loaderCall(a.argument, stack, "addModule");
      }
      // F(x).then(async u => (await X.audioWorklet.addModule(u), !0))
      const seq = stack[L - 2], fn = stack[L - 3], then = stack[L - 4];
      const bad = (why) => void err(`${name}: addModule delivery is not the pinned \`F(x).then(async u => (await X.audioWorklet.addModule(u), !0))\` (${why})`);
      if (a.type !== "Identifier") return bad("argument");
      if (!awaited) return bad("addModule not awaited");
      if (seq?.type !== "SequenceExpression" || seq.expressions.length !== 2 || seq.expressions[0] !== stack[L - 1]) return bad("await/result shape");
      const r = seq.expressions[1];
      if (r.type !== "UnaryExpression" || r.operator !== "!" || r.argument.type !== "Literal" || r.argument.value !== 0) return bad("result is not !0");
      if (fn?.type !== "ArrowFunctionExpression" || !fn.async || fn.generator || !fn.expression || fn.body !== seq) return bad("callback is not an expression-bodied async arrow");
      if (fn.params.length !== 1 || fn.params[0].type !== "Identifier" || fn.params[0].name !== a.name) return bad("callback parameter");
      if (c.object.object.name === a.name) return bad("audio context is the parameter");
      if (then?.type !== "CallExpression" || then.optional || then.arguments.length !== 1 || then.arguments[0] !== fn || !plainMember(then.callee, "then") || inChain(L - 5))
        return bad("not the sole argument of a plain .then");
      return loaderCall(then.callee.object, stack.slice(0, L - 4), "addModule");
    };

    const visit = (n, parent) => {
      if (!n || typeof n.type !== "string") return;
      switch (n.type) {
        case "ImportDeclaration":
        case "ExportNamedDeclaration":
        case "ExportAllDeclaration":
          if (n.source) {
            consume(n.source);
            const t = REL.exec(n.source.value ?? "")?.[1];
            if (!t || !meta.imports.includes(t)) err(`${name}: static import "${n.source.value}" is not a bundler import of this chunk`);
          }
          break;
        case "ImportExpression": {
          const v = lit(n.source);
          if (v === undefined) err(`${name}: computed import() refused`);
          else {
            consume(n.source);
            const t = REL.exec(v)?.[1];
            if (!t || !meta.dynamicImports.includes(t)) err(`${name}: import("${v}") is not a bundler dynamic import of this chunk`);
          }
          break;
        }
        case "NewExpression": {
          const c = nameOf(n.callee);
          if (c === "Worker") {
            sites.Worker.push(name);
            const h = workerSite(n);
            if (h) loads.get(h).push(`Worker@${name}`);
          } else if (c === "SharedWorker") err(`${name}: SharedWorker refused`);
          else if (c === "URL") {
            const v = lit(n.arguments[0]);
            if (v !== undefined && (MODULE_SUFFIX.test(v) || namesHosted(v))) {
              consume(n.arguments[0]);
              err(`${name}: new URL("${v}") refused (hosted files load only through their constant loader)`);
            }
          }
          break;
        }
        case "CallExpression": {
          const c = nameOf(n.callee);
          if (n.callee.type === "MemberExpression" && c === "addModule") {
            sites.addModule.push(name);
            const h = addModuleSite(n);
            if (h) loads.get(h).push(`addModule@${name}`);
          }
          if (c === "importScripts") err(`${name}: importScripts refused`);
          if (c === "createElement" && /^(script|iframe|frame|object|embed)$/i.test(lit(n.arguments[0]) ?? "")) err(`${name}: createElement("${lit(n.arguments[0])}") refused`);
          break;
        }
        case "MemberExpression":
          if (propName(n) === "serviceWorker") err(`${name}: serviceWorker refused`);
          break;
        case "ForInStatement":
        case "ForOfStatement": {
          const targets = n.left.type === "VariableDeclaration"
            ? n.left.declarations.flatMap((d) => patternNames(d.id))
            : patternNames(n.left);
          for (const v of targets)
            if (loaders.has(v) && !shadowed(v, [...stack, n])) err(`${name}: hosted loader ${v} is reassigned`);
          break;
        }
        case "AssignmentExpression":
        case "UpdateExpression":
          for (const v of n.type === "UpdateExpression" ? [n.argument.name] : patternNames(n.left))
            if (loaders.has(v) && !shadowed(v, stack)) err(`${name}: hosted loader ${v} is reassigned`);
          break;
        case "Identifier":
          if ((n.name === "serviceWorker" || n.name === "importScripts") && parent?.type !== "MemberExpression") err(`${name}: ${n.name} refused`);
          break;
        case "VariableDeclarator":
          // A var beneath program-level control flow still binds the program variable.
          // Functions and class static blocks own their vars; block lexical declarations do not.
          if (parent?.type === "VariableDeclaration" && parent.kind === "var"
              && !stack.some((a) => FUNCS.has(a.type) || a.type === "StaticBlock")
              && !loaderDeclarations.has(n)) {
            for (const v of patternNames(n.id))
              if (loaders.has(v)) err(`${name}: hosted loader ${v} is declared more than once`);
          }
          if (n.id?.name === "__vite__mapDeps") {
            const walk = (x) => {
              if (!x || typeof x !== "object") return;
              if (x.type === "ArrayExpression")
                for (const el of x.elements) {
                  const v = lit(el);
                  if (v === undefined) continue;
                  consume(el);
                  if (!files.has(v)) err(`${name}: __vite__mapDeps names a file not emitted: ${v}`);
                  else if (v in HOSTED) err(`${name}: __vite__mapDeps names hosted ${v}`);
                  else edge(name, v);
                }
              for (const k in x) if (k !== "type" && x[k] && typeof x[k] === "object") walk(x[k]);
            };
            walk(n.init);
          }
          break;
      }
      stack.push(n);
      for (const k in n) {
        if (k === "type" || k === "start" || k === "end") continue;
        const v = n[k];
        if (Array.isArray(v)) for (const x of v) visit(x, n);
        else if (v && typeof v === "object") visit(v, n);
      }
      stack.pop();
    };
    visit(ast, null);
    // Remaining string literals: no hosted name outside its constant loader; the versioned base
    // must name an emitted file; nothing else may look like a module URL.
    const strings = (n) => {
      if (!n || typeof n !== "object") return;
      if (!consumed.has(n)) {
        const v = n.type === "Literal" && typeof n.value === "string" ? n.value : n.type === "TemplateElement" ? n.value.cooked : undefined;
        if (v !== undefined) {
          if (namesHosted(v)) err(`${name}: hosted file named outside its constant loader: ${JSON.stringify(v)}`);
          for (const m of v.matchAll(/\/call\/assets\/__MJOLNIR_BUILD_ID__\/([^"'`\s)?#]*)/g)) {
            if (m[1] === "") continue; // the base itself (Vite's preload helper prefixes deps)
            if (!files.has(m[1])) err(`${name}: versioned-base reference to a file not emitted: ${m[1]}`);
            else edge(name, m[1]);
          }
          if (!v.includes(PLACEHOLDER) && MODULE_URL.test(v)) err(`${name}: unrecognized module URL literal "${v}"`);
        }
      }
      for (const k in n) if (k !== "type" && n[k] && typeof n[k] === "object") (Array.isArray(n[k]) ? n[k].forEach(strings) : strings(n[k]));
    };
    strings(ast);
  }
  for (const [h, n] of loaderCount) if (n !== 1) err(`hosted ${h}: ${n} constant loaders, pinned exactly one`);
  for (const [kind, want] of Object.entries(SITE_COUNTS))
    if (sites[kind].length !== want) err(`${kind} sites: ${sites[kind].length}, pinned ${want} (${sites[kind].join(", ")})`);
  for (const c of sites.Worker) if (!has(c, WORKER_SITES)) err(`${c}: new Worker outside the chunk holding ${WORKER_SITES[0]}`);
  for (const c of sites.addModule) if (!has(c, WORKLET_SITES)) err(`${c}: addModule outside the chunks holding ${WORKLET_SITES.join(" / ")}`);
  // Each hosted file is loaded at exactly one bound site of its own kind.
  for (const [h, at] of loads) {
    const kind = WORKER_SITES.includes(HOSTED[h]) ? "Worker" : "addModule";
    if (at.length !== 1 || !at[0].startsWith(`${kind}@`)) err(`hosted ${h}: loaded at [${at.join(", ")}], pinned exactly one ${kind} site`);
  }

  // 4. CSS: no @import; url() only data: or an emitted file.
  for (const [name, bytes] of files) {
    if (!name.endsWith(".css")) continue;
    let deps;
    try {
      deps = cssDeps(name, bytes.toString("utf8"));
    } catch (e) {
      err(`${name}: does not parse: ${e.message}`);
      continue;
    }
    for (const d of deps) {
      if (d.type === "import") err(`${name}: @import "${d.url}" refused`);
      else if (d.type === "url") {
        if (/^data:/i.test(d.url)) continue;
        const t = d.url.startsWith(PLACEHOLDER) ? d.url.slice(PLACEHOLDER.length) : (/^(?:\.\/)?([A-Za-z0-9_][A-Za-z0-9._-]*)$/.exec(d.url)?.[1] ?? null);
        if (!t || !files.has(t)) err(`${name}: url("${d.url}") is not data: or an emitted file`);
        else edge(name, t);
      } else err(`${name}: unrecognized CSS dependency ${d.type} "${d.url}"`);
    }
  }

  // 5. Closure: the shell's roots reach every served file.
  const reached = new Set();
  const queue = [...roots];
  while (queue.length) {
    const n = queue.shift();
    if (reached.has(n)) continue;
    reached.add(n);
    for (const t of edges.get(n) ?? []) queue.push(t);
  }
  for (const n of files.keys()) if (!reached.has(n)) err(`not reachable from the shell: ${n}`);
  return { errors, reached };
}

/** Parsers from the VERIFIED pinned workspace (no new dependency; both are in bun.lock). */
export function pinnedParsers(require) {
  const acorn = require("acorn");
  const { transform } = require("lightningcss");
  return {
    parseJs: (src) => acorn.parse(src, { ecmaVersion: "latest", sourceType: "module" }),
    cssDeps: (filename, src) => transform({ filename, code: Buffer.from(src), analyzeDependencies: true, minify: false }).dependencies ?? [],
  };
}
