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
//   * `new URL(<literal>.js|.css|.wasm, …)` only for the declared HOSTED files;
//   * strings naming the versioned base, and Vite's `__vite__mapDeps` table, name emitted files;
//   * any other string literal shaped like a module URL fails;
//   * CSS: no @import; url() only `data:` or an emitted file;
//   * shell: allowlisted tags; `src`/`href` only under the versioned base naming emitted files.
// This is a proof over the forms this bundle can contain, not a general JS sandbox: it does not
// claim to see URLs assembled at run time by non-loading APIs (fetch of relay certificates, etc.).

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
    const lit = (n) => {
      if (n?.type === "Literal" && typeof n.value === "string") return n.value;
      if (n?.type === "TemplateLiteral" && n.expressions.length === 0) return n.quasis[0].value.cooked;
      return undefined;
    };
    const propName = (n) => (n?.type === "MemberExpression" && !n.computed ? n.property.name : n?.type === "MemberExpression" && n.computed ? lit(n.property) : undefined);
    const nameOf = (n) => (n?.type === "Identifier" ? n.name : propName(n));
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
          if (c === "Worker") sites.Worker.push(name);
          else if (c === "SharedWorker") err(`${name}: SharedWorker refused`);
          else if (c === "URL") {
            const v = lit(n.arguments[0]);
            if (v !== undefined && MODULE_SUFFIX.test(v)) {
              consume(n.arguments[0]);
              if (!(v in HOSTED)) err(`${name}: new URL("${v}") names no declared hosted file`);
              else if (!has(name, [HOSTED[v]])) err(`${name}: hosted ${v} referenced outside the chunk holding ${HOSTED[v]}`);
              else edge(name, v);
            }
          }
          break;
        }
        case "CallExpression": {
          const c = nameOf(n.callee);
          if (n.callee.type === "MemberExpression" && c === "addModule") sites.addModule.push(name);
          if (c === "importScripts") err(`${name}: importScripts refused`);
          if (c === "createElement" && /^(script|iframe|frame|object|embed)$/i.test(lit(n.arguments[0]) ?? "")) err(`${name}: createElement("${lit(n.arguments[0])}") refused`);
          break;
        }
        case "MemberExpression":
          if (propName(n) === "serviceWorker") err(`${name}: serviceWorker refused`);
          break;
        case "Identifier":
          if ((n.name === "serviceWorker" || n.name === "importScripts") && parent?.type !== "MemberExpression") err(`${name}: ${n.name} refused`);
          break;
        case "VariableDeclarator":
          if (n.id?.name === "__vite__mapDeps") {
            const walk = (x) => {
              if (!x || typeof x !== "object") return;
              if (x.type === "ArrayExpression")
                for (const el of x.elements) {
                  const v = lit(el);
                  if (v === undefined) continue;
                  consume(el);
                  if (!files.has(v)) err(`${name}: __vite__mapDeps names a file not emitted: ${v}`);
                  else edge(name, v);
                }
              for (const k in x) if (k !== "type" && x[k] && typeof x[k] === "object") walk(x[k]);
            };
            walk(n.init);
          }
          break;
      }
      for (const k in n) {
        if (k === "type" || k === "start" || k === "end") continue;
        const v = n[k];
        if (Array.isArray(v)) for (const x of v) visit(x, n);
        else if (v && typeof v === "object") visit(v, n);
      }
    };
    visit(ast, null);
    // Remaining string literals: the versioned base must name an emitted file; nothing else may
    // look like a module URL.
    const strings = (n) => {
      if (!n || typeof n !== "object") return;
      if (!consumed.has(n)) {
        const v = n.type === "Literal" && typeof n.value === "string" ? n.value : n.type === "TemplateElement" ? n.value.cooked : undefined;
        if (v !== undefined) {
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
  for (const [kind, want] of Object.entries(SITE_COUNTS))
    if (sites[kind].length !== want) err(`${kind} sites: ${sites[kind].length}, pinned ${want} (${sites[kind].join(", ")})`);
  for (const c of sites.Worker) if (!has(c, WORKER_SITES)) err(`${c}: new Worker outside the chunk holding ${WORKER_SITES[0]}`);
  for (const c of sites.addModule) if (!has(c, WORKLET_SITES)) err(`${c}: addModule outside the chunks holding ${WORKLET_SITES.join(" / ")}`);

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
