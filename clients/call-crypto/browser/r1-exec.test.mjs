// SPDX-License-Identifier: AGPL-3.0-or-later
// Runs the real R1 driver and verdict (r1-exec.mjs, r1-verdict.mjs), unmodified, against a MODEL
// browser (r1-model/playwright.mjs) and a fake gateway. It shows that the driver completes every
// case, that its page code and proxy work, and that injected faults end in a failure of the right
// cell. It is not browser evidence: whether real engines behave like the model is what R1 measures.
//   node --test browser/r1-exec.test.mjs        (needs openssl)
import { test, before, after } from "node:test";
import assert from "node:assert/strict";
import crypto from "node:crypto";
import fs from "node:fs";
import https from "node:https";
import os from "node:os";
import path from "node:path";
import { execFile, execFileSync } from "node:child_process";
import { expectedCsp, matrix, BROWSERS } from "./r1-checks.mjs";

const here = import.meta.dirname;
const BUILD = "6f148e2777fde335c73b";
const sha = (b) => crypto.createHash("sha256").update(b).digest("hex");
let T, server, port;

before(async () => {
  T = fs.mkdtempSync(path.join(os.tmpdir(), "c3-r1-model."));
  const p = (...x) => path.join(T, ...x);
  for (const d of ["bin", "relay", "pw/node_modules/playwright", "page"]) fs.mkdirSync(p(d), { recursive: true });
  execFileSync("openssl", ["req", "-x509", "-newkey", "ec", "-pkeyopt", "ec_paramgen_curve:P-256", "-nodes", "-days", "2", "-subj", "/CN=call.example.test", "-addext", "subjectAltName=DNS:call.example.test", "-keyout", p("key.pem"), "-out", p("cert.pem")], { stdio: "ignore" });
  fs.copyFileSync(path.join(here, "r1-model/playwright.mjs"), p("pw/node_modules/playwright/index.mjs"));
  fs.writeFileSync(p("bin/certutil"), "#!/bin/sh\nexit 0\n", { mode: 0o755 });
  const claims = Buffer.from(JSON.stringify({ root: "t/OWNER/ROOM" })).toString("base64url");
  fs.writeFileSync(p("bin/harness"), `#!/bin/sh\necho "eyJhIjoxfQ.${claims}.TOKENSECRET"\n`, { mode: 0o755 });
  fs.writeFileSync(p("relay/relay.txt"), "127.0.0.1:4443\n");
  fs.copyFileSync(p("cert.pem"), p("relay/relay.pem"));

  const headers = fs.readFileSync(path.join(here, "../page/security-headers.json"));
  fs.writeFileSync(p("page/security-headers.json"), headers);
  const files = { "index.js": "entry", "capture-worker.js": "worklet", "capture-worklet.js": "worklet", "render-worklet.js": "worklet" };
  const assets = Object.entries(files).map(([name, role]) => ({ name, role, sha256: sha(`// ${name}`) }));
  fs.writeFileSync(p("page/manifest.json"), JSON.stringify({ build_id: BUILD, headers: { sha256: sha(headers) }, assets }));
  const csp = expectedCsp(JSON.parse(headers), ["https://relay.example.test:4443"]);
  server = https.createServer({ cert: fs.readFileSync(p("cert.pem")), key: fs.readFileSync(p("key.pem")) }, (req, res) => {
    const name = req.url.startsWith(`/call/assets/${BUILD}/`) ? req.url.split("/").at(-1) : null;
    res.setHeader("content-security-policy", csp);
    if (req.url === "/call") res.writeHead(200, { "content-type": "text/html" }).end(`<script type="module" src="/call/assets/${BUILD}/index.js"></script>`);
    else if (name in files) res.writeHead(200, { "content-type": "text/javascript; charset=utf-8" }).end(`// ${name}`);
    else res.writeHead(404, { "content-type": "text/plain" }).end("not found");
  });
  // The driver's proxy takes the next port, so find a free pair.
  for (;;) {
    await new Promise((r) => server.listen(0, "127.0.0.1", r));
    port = server.address().port;
    const next = https.createServer();
    const free = await new Promise((r) => next.once("error", () => r(false)).listen(port + 1, "127.0.0.1", () => next.close(() => r(true))));
    if (free) break;
    await new Promise((r) => server.close(r));
  }
});
after(() => {
  server?.closeAllConnections();
  server?.close();
  if (T) fs.rmSync(T, { recursive: true, force: true });
});

const node = (args, env) => new Promise((resolve) => execFile(process.execPath, args, { env: { ...process.env, ...env }, maxBuffer: 1 << 26 }, (e, stdout, stderr) => resolve({ rc: e ? (e.code ?? 99) : 0, stdout, stderr })));
let runs = 0;
async function drive(browser, env = {}) {
  const dir = path.join(T, `run-${++runs}`);
  fs.mkdirSync(dir);
  const out = path.join(dir, `r1-${browser}.json`);
  const r = await node(["--import", path.join(here, "r1-model/fast-clock.mjs"), path.join(here, "r1-exec.mjs")], {
    PATH: `${T}/bin:${process.env.PATH}`, R1_BROWSER: browser, R1_ORIGIN: `https://call.example.test:${port}`, R1_PAGE_CA: `${T}/cert.pem`, R1_PAGE_CERT: `${T}/cert.pem`, R1_PAGE_KEY: `${T}/key.pem`,
    R1_RELAY_DIR: `${T}/relay`, R1_RELAY_KIND: "public", R1_RELAY_HOST: "relay.example.test", R1_HARNESS: `${T}/bin/harness`, R1_PW: `${T}/pw`, R1_WORK: dir, R1_OUT: out, R1_MANIFEST: `${T}/page/manifest.json`, R1_AUDIO: "null-sink", R1_MODEL_BUILD: BUILD, ...env,
  });
  const text = fs.existsSync(out) ? fs.readFileSync(out, "utf8") : "null";
  return { ...r, dir, text, json: JSON.parse(text) };
}
const verdict = (dir, mode, browsers) => node([path.join(here, "r1-verdict.mjs"), mode, browsers, "0", dir]);
const cell = (r, id) => r.json.results.filter((x) => x.cell === id);

test("a well-behaved model satisfies every required cell in both browsers; the open cells stay open", async () => {
  const dir = path.join(T, "both");
  fs.mkdirSync(dir);
  for (const browser of BROWSERS) {
    const r = await drive(browser);
    assert.equal(r.rc, 0, r.stdout + r.stderr);
    assert.equal(r.json.summary.requiredPassed, r.json.summary.required);
    const open = Object.entries(matrix()).filter(([c, l]) => l[browser] !== "required" && !(browser === "chromium" && ["PROBE:capture-worker:frames", "N:csp:console-sensitivity"].includes(c))).map(([c]) => c);
    assert.deepEqual(r.json.summary.open, open);
    assert.doesNotMatch(r.text + r.stdout, /TOKENSECRET|K{43}/); // the token and the invite key
    assert.match(r.stdout, /SUMMARY .* mode=acceptance .*OPEN=\d+ \(not passed\): \S/);
    fs.copyFileSync(path.join(r.dir, `r1-${browser}.json`), path.join(dir, `r1-${browser}.json`));
    if (browser === "chromium") {
      const one = await verdict(r.dir, "acceptance", "chromium");
      assert.equal(one.rc, 4);
      assert.match(one.stdout, /INCOMPLETE .*not run: firefox/);
    }
  }
  const v = await verdict(dir, "acceptance", "chromium firefox");
  assert.equal(v.rc, 0, v.stdout);
  assert.match(v.stdout.trim().split("\n").at(-1), /REQUIRED CELLS PASS .*OPEN=/);
  assert.equal((await verdict(path.join(T, "nowhere"), "acceptance", "chromium firefox")).rc, 1);
});

const FAULTS = [
  ["firefox", "guest-unreadable", ["P1:guest:hooks", "P2:guest:uninstrumented", "N:control:guest:execution", "N:render-worklet.js:404"], /Execution context was destroyed/],
  ["chromium", "fallback-render", ["N:render-worklet.js:404", "N:render-worklet.js:wrong-type", "N:csp:script-src-excludes-render"], /unexpected/],
  ["chromium", "fallback-capture", ["N:capture-worklet.js:404", "N:csp:script-src-excludes-capture"], /unexpected/],
  ["chromium", "stalled-frames", ["P1:ingress-frames", "P2:ingress-frames", "N:control:contract"], /wanted \+/],
  ["firefox", "worker-mute", ["P1:host:worker-ready", "PROBE:capture-worker:ready"], /ready/],
  ["firefox", "silent-render", ["P1:host:render-process", "N:control:host:execution"], /posted nothing/],
  ["chromium", "no-transfer", ["PROBE:capture-worker:frames"], /DataCloneError/],
  ["chromium", "relay-needs-flag", ["P1:relay-trust"], /wanted normal/],
];
for (const [browser, fault, cells, why] of FAULTS)
  test(`fault ${fault} (${browser}) fails the run in the right cells`, async () => {
    const r = await drive(browser, { R1_MODEL_FAULT: fault });
    assert.equal(r.rc, 1, r.stdout + r.stderr);
    for (const c of cells) {
      assert.ok(r.json.summary.fail.includes(c), `${c} did not fail: ${r.json.summary.fail}`);
      assert.match(cell(r, c).flatMap((x) => x.problems).join("\n"), why, c);
    }
    if (fault === "relay-needs-flag") assert.deepEqual(r.json.summary.fail, cells); // the rest still ran, labelled
  });

test("diagnostic mode tolerates what acceptance fails, and never prints an acceptance result", async () => {
  const r = await drive("firefox", { R1_MODE: "diagnostic", R1_AUDIO: "none" });
  assert.equal(r.json.mode, "diagnostic");
  const v = await verdict(r.dir, "diagnostic", "firefox");
  assert.match(v.stdout, /DIAGNOSTIC \(not a gate result\)/);
  assert.doesNotMatch(v.stdout + r.stdout, /ACCEPTANCE RUN|CELLS PASS|mode=acceptance/);
  // The same file is refused as acceptance evidence.
  const a = await verdict(r.dir, "acceptance", "firefox");
  assert.equal(a.rc, 1);
  assert.match(a.stdout, /result is from diagnostic mode/);
});

test("the no-audio case records states over time and fills no cell", async () => {
  const r = await drive("firefox", { R1_CASE: "no-audio", R1_AUDIO: "none" });
  assert.equal(r.rc, 0, r.stdout + r.stderr);
  assert.equal(r.json.mode, "diagnostic");
  assert.equal(r.json.summary, undefined);
  assert.ok(r.json.results.every((x) => x.cell === null && x.ok === null));
  assert.equal(r.json.noAudio.reachedFailureCode, null);
  assert.deepEqual(r.json.noAudio.timeline.at(-1).now.contexts, ["suspended"]);
  assert.ok(r.json.noAudio.watchedMs >= 60000);
});
