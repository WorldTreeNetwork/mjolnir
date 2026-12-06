// SPDX-License-Identifier: AGPL-3.0-or-later
// C3 phase 2 build/serving acceptance (amendment §2, §4) over a REAL finalized build.
//   CALL_PAGE_DIR=<built dir> node --test page/build.test.mjs      (default: <repo>/priv/call)
// Real-response tests against serve-built.mjs, closure/bundle inspection, and positive controls that
// prove each check fails when its property is broken. Skips (with a reason) when no build exists.
import { test } from "node:test";
import assert from "node:assert/strict";
import { spawn, spawnSync } from "node:child_process";
import { cpSync, existsSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync, appendFileSync, symlinkSync, renameSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { request } from "node:http";
import { loadPage, responseHeaders, sha256, validateHeaders } from "./policy.mjs";

const here = dirname(fileURLToPath(import.meta.url));
const repo = join(here, "..", "..", "..");
const dir = process.env.CALL_PAGE_DIR ?? join(repo, "priv", "call");
const built = existsSync(join(dir, "manifest.json"));
const skip = built ? false : `no build at ${dir}`;
const RELAYS = "https://relay-a.example.test:443 https://relay-b.example.test:4443";

const checkPage = (d) => spawnSync("python3", [join(here, "..", "scripts", "check-page.py"), d, "--repo", repo, "--require"], { encoding: "utf8" });

function copyBuild() {
  const t = mkdtempSync(join(tmpdir(), "call-page-ctl-"));
  cpSync(dir, join(t, "call"), { recursive: true });
  return join(t, "call");
}

function remanifest(d, mutate) {
  const m = JSON.parse(readFileSync(join(d, "manifest.json"), "utf8"));
  mutate(m);
  for (const a of m.assets) {
    const b = readFileSync(join(d, "assets", m.build_id, a.name));
    a.sha256 = sha256(b);
    a.size = b.length;
  }
  writeFileSync(join(d, "manifest.json"), JSON.stringify(m));
}

// ---------- bundle inspection and closure ----------
test("§4: the release check accepts the real build (closed, pinned, current sources)", { skip }, () => {
  const r = checkPage(dir);
  assert.equal(r.status, 0, r.stderr + r.stdout);
});

test("§4: no libav, polyfill, wasm, WebAssembly or blob-worker in any served asset or in the package graph", { skip }, () => {
  const p = loadPage(dir);
  for (const [name, a] of p.assets) {
    const t = a.bytes.toString("utf8");
    assert.doesNotMatch(t, /WebAssembly\s*\.\s*(instantiate|compile|Module)/, name);
    assert.doesNotMatch(t, /\.wasm\b|wasm-unsafe-eval/, name);
    assert.doesNotMatch(t, /createObjectURL\(\s*new Blob/, name);
    assert.doesNotMatch(t, /libav-[0-9][^"'`\s]*\.js|libavjs-webcodecs-polyfill\/dist/, name);
  }
  for (const pkg of p.manifest.graph.packages) assert.doesNotMatch(pkg.name, /libav/, pkg.name);
  assert.equal(p.manifest.boundary.webcodecs_only, true);
  assert.match(readFileSync(join(dir, "assets", p.buildId, "NOTICES.txt"), "utf8"), /AGPL-3.0-or-later/);
});

test("§4/§5: the entry chunk has no static imports; the app is one dynamic import (nothing runs before bootstrap)", { skip }, () => {
  const p = loadPage(dir);
  const boot = p.assets.get("index.js").bytes.toString("utf8");
  assert.doesNotMatch(boot, /(^|[;\n])\s*import\s*[\w{*"'`]/);
  const dyn = [...boot.matchAll(/import\(\s*[`"']\.\/([^`"']+)[`"']\s*\)/g)].map((m) => m[1]);
  assert.equal(dyn.length, 1);
  assert.match(dyn[0], /^app-.*\.js$/);
  assert.doesNotMatch(boot, /WebTransport|getUserMedia|fetch\(|localStorage|indexedDB/);
});

// Positive spot check of the FINAL bytes only. The closure proof is page/closure.mjs, run by finalize.mjs over
// the bundler graph with parsed JS/CSS/HTML (review R5); a regex scan is not an exhaustive proof.
test("§4 spot check: text references in the final bytes resolve to manifested files", { skip }, () => {
  const p = loadPage(dir);
  const refs = new Set();
  for (const [, a] of [...p.assets, ["index.html", { bytes: Buffer.from(p.shell) }]]) {
    const t = a.bytes.toString("utf8");
    for (const m of t.matchAll(new RegExp(`/call/assets/${p.buildId}/([^"'\`\\s)?#]+)`, "g"))) refs.add(m[1]);
    for (const m of t.matchAll(/["'`]\.\/([A-Za-z0-9_.-]+\.(?:js|css))["'`]/g)) refs.add(m[1]);
    for (const m of t.matchAll(/new URL\(\s*["'`]([A-Za-z0-9_.-]+\.js)["'`]\s*,/g)) refs.add(m[1]);
  }
  for (const r of refs) assert.ok(p.assets.has(r), `unresolved ${r}`);
  for (const w of ["capture-worklet.js", "render-worklet.js", "capture-worker.js"]) assert.ok(p.assets.has(w), `hosted ${w}`);
});

// ---------- positive controls: each check must fail when broken ----------
test("control: an unmanifested extra file fails the release check", { skip }, () => {
  const d = copyBuild();
  writeFileSync(join(d, "assets", JSON.parse(readFileSync(join(d, "manifest.json"))).build_id, "extra.js"), "x");
  assert.notEqual(checkPage(d).status, 0);
  rmSync(dirname(d), { recursive: true });
});

test("control: one tampered byte fails the release check and the loader", { skip }, () => {
  const d = copyBuild();
  const m = JSON.parse(readFileSync(join(d, "manifest.json")));
  appendFileSync(join(d, "assets", m.build_id, "index.js"), " ");
  assert.notEqual(checkPage(d).status, 0);
  assert.throws(() => loadPage(d));
  rmSync(dirname(d), { recursive: true });
});

test("control: a symlinked asset fails the release check", { skip }, () => {
  const d = copyBuild();
  const m = JSON.parse(readFileSync(join(d, "manifest.json")));
  const f = join(d, "assets", m.build_id, "style.css");
  renameSync(f, f + ".real");
  symlinkSync(f + ".real", f);
  assert.notEqual(checkPage(d).status, 0);
  rmSync(dirname(d), { recursive: true });
});

test("control: stale sources fail the release check", { skip }, () => {
  const d = copyBuild();
  remanifest(d, (m) => (m.graph.sources_sha256 = "0".repeat(64)));
  const r = checkPage(d);
  assert.notEqual(r.status, 0);
  assert.match(r.stderr + r.stdout, /STALE/);
  rmSync(dirname(d), { recursive: true });
});

test("control: an unsafe header policy is refused", () => {
  const spec = JSON.parse(readFileSync(join(here, "security-headers.json"), "utf8"));
  assert.doesNotThrow(() => validateHeaders(spec));
  for (const bad of ["'unsafe-inline'", "'wasm-unsafe-eval'", "*"]) {
    const s = structuredClone(spec);
    s.common["Content-Security-Policy"] = s.common["Content-Security-Policy"].replace("script-src 'self'", `script-src 'self' ${bad}`);
    assert.throws(() => validateHeaders(s), bad);
  }
});

test("control: finalize refuses a libav/polyfill/wasm graph member and a WebAssembly text", { skip }, () => {
  for (const [modules, file, body] of [
    [["/x/node_modules/@moq/libav/dist/libav.js"], "index.js", "export{}"],
    [["/x/node_modules/@kixelated/libavjs-webcodecs-polyfill/dist/x.js"], "index.js", "export{}"],
    [["/x/a.wasm"], "index.js", "export{}"],
    [[], "index.js", "WebAssembly.instantiate(x)"],
  ]) {
    const t = mkdtempSync(join(tmpdir(), "call-fin-"));
    mkdirp(join(t, "raw"));
    writeFileSync(join(t, "raw", "modules.json"), JSON.stringify(modules));
    writeFileSync(join(t, "raw", "index.html"), `<script type="module" src="/call/assets/__MJOLNIR_BUILD_ID__/index.js"></script><link rel="stylesheet" href="/call/assets/__MJOLNIR_BUILD_ID__/style.css">`);
    writeFileSync(join(t, "raw", file), body);
    writeFileSync(join(t, "raw", "style.css"), "");
    const r = spawnSync("node", [join(here, "finalize.mjs"), join(t, "raw"), join(t, "out"), "--pin", "p", "--lock-sha", "l", "--sources-sha", "s", "--pin-root", t], { encoding: "utf8" });
    assert.notEqual(r.status, 0, `${JSON.stringify(modules)} ${body}`);
    assert.ok(!existsSync(join(t, "out")));
    rmSync(t, { recursive: true });
  }
});
function mkdirp(p) {
  spawnSync("mkdir", ["-p", p]);
}

// ---------- real responses from the built-asset acceptance server ----------
async function withServer(fn) {
  const port = 18900 + Math.floor(Math.random() * 90);
  const srv = spawn("node", [join(here, "serve-built.mjs"), dir, "--port", String(port), "--relays", RELAYS], { stdio: ["ignore", "pipe", "pipe"] });
  await new Promise((res, rej) => {
    srv.stdout.on("data", (d) => String(d).includes("listening") && res());
    srv.on("exit", (c) => rej(new Error(`server exited ${c}`)));
  });
  try {
    await fn(port);
  } finally {
    srv.kill();
  }
}
function get(port, method, path, headers = {}) {
  return new Promise((res, rej) => {
    const r = request({ host: "127.0.0.1", port, method, path, headers }, (resp) => {
      const chunks = [];
      resp.on("data", (c) => chunks.push(c));
      resp.on("end", () => res({ status: resp.statusCode, headers: resp.headers, body: Buffer.concat(chunks).toString("utf8") }));
    });
    r.on("error", rej);
    r.end();
  });
}

test("§2/§4: built-asset server: /call and /call/ serve the same shell, no redirect, exact policy headers", { skip }, async () => {
  const p = loadPage(dir);
  const want = responseHeaders(p.headers, "shell", RELAYS.split(" "));
  await withServer(async (port) => {
    const a = await get(port, "GET", "/call");
    const b = await get(port, "GET", "/call/");
    const h = await get(port, "HEAD", "/call");
    assert.equal(a.status, 200);
    assert.equal(a.body, b.body);
    assert.equal(h.status, 200);
    assert.equal(h.body, "");
    assert.equal(a.headers.location, undefined);
    assert.equal(a.headers["set-cookie"], undefined);
    for (const [k, v] of Object.entries(want)) assert.equal(a.headers[k], v, k);
    assert.match(a.headers["content-security-policy"], /connect-src https:\/\/relay-a\.example\.test:443 https:\/\/relay-b\.example\.test:4443;/);
    assert.match(a.body, /content="https:\/\/relay-a\.example\.test:443 https:\/\/relay-b\.example\.test:4443"/);
  });
});

test("§4: built-asset server: every manifested asset is served with its MIME type and immutable caching", { skip }, async () => {
  const p = loadPage(dir);
  await withServer(async (port) => {
    for (const [name, a] of p.assets) {
      const r = await get(port, "GET", `/call/assets/${p.buildId}/${name}`);
      assert.equal(r.status, 200, name);
      assert.equal(r.headers["content-type"].split(";")[0], a.type, name);
      assert.equal(r.headers["cache-control"], "public, max-age=31536000, immutable");
      assert.equal(sha256(Buffer.from(r.body, "utf8")), sha256(Buffer.from(a.bytes.toString("utf8"), "utf8")), name);
    }
  });
});

test("§2: built-asset server denies other paths, methods, queries, upgrades and encoded variants", { skip }, async () => {
  const p = loadPage(dir);
  await withServer(async (port) => {
    for (const [m, path, h] of [
      ["GET", "/", {}],
      ["GET", "/api/vms", {}],
      ["POST", "/call", {}],
      ["OPTIONS", "/call", {}],
      ["GET", "/call?x=1", {}],
      ["GET", "/call", { upgrade: "websocket", connection: "Upgrade" }],
      ["GET", "/call/%2e%2e/manifest.json", {}],
      ["GET", "/call//x", {}],
      ["GET", `/call/assets/${p.buildId}/../index.html`, {}],
      ["GET", `/call/assets/${p.buildId}/%69ndex.js`, {}],
      ["GET", "/call/manifest.json", {}],
      ["GET", "/call/assets/0000000000000000aaaa/index.js", {}],
      ["GET", "/call\\x", {}],
    ]) {
      const r = await get(port, m, path, h).catch((e) => ({ status: "closed:" + e.code }));
      assert.ok(r.status === 404 || String(r.status).startsWith("closed"), `${m} ${path} -> ${r.status}`);
    }
  });
});
