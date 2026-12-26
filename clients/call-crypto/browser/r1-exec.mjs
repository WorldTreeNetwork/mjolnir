// SPDX-License-Identifier: AGPL-3.0-or-later
// add-call-e2ee C3 runtime packet R1 (proposal-2026-12-07-c3-runtime-packet.md §3): Worker and
// AudioWorklet EXECUTION of the staged call page under the served policy.
//
// Started by scripts/c3/r1-browser-exec.sh inside its loopback-only namespace. The page comes from
// the real gateway TLS listener → unix socket → CallIngress (the R3 stack, held up). The relay is
// the disposable C2 harness. Media is SYNTHETIC (fake devices). One browser per invocation.
//
// This file only drives and collects. Every pass/fail predicate and the coverage matrix are pure
// functions in r1-checks.mjs (tested by r1-checks.test.mjs); code that runs in the page is in
// r1-page.mjs. r1-exec.test.mjs runs this driver against a model browser.
//
// Env: R1_BROWSER (chromium|firefox), R1_ORIGIN (https://call.example.test:<port>), R1_PAGE_CA
//      (PEM of the private CA that signed the gateway leaf), R1_RELAY_DIR (relay.txt, relay.pem,
//      private.json from `harness relay`), R1_HARNESS, R1_PW (dir with node_modules/playwright),
//      R1_WORK (disposable dir for profiles), R1_OUT (result JSON), CHROMIUM_BIN,
//      R1_PAGE_CERT / R1_PAGE_KEY (the gateway leaf, for the negative proxy), R1_MANIFEST (the
//      staged manifest.json; security-headers.json is read beside it).
//      R1_MODE  acceptance (default): a required cell that is missing, unreadable, timed out or not
//               exercised FAILS, and only a normal relay connection counts.
//               diagnostic: such a cell is listed, not failed, and any relay trust is usable. The
//               result is never a gate result.
//      R1_CASE  gate (default) | no-audio: the Firefox observation without an audio server. Always
//               diagnostic; it fills no cell.
//
// Trust is reported as two fields and never folded together:
//   page   normal: the private CA is a trust anchor in the disposable profile. DNS is mapped to
//          127.0.0.1 (resolver rule / localDomains); that changes name resolution, not trust.
//   relay  normal first, no flags. What "normal" rests on is R1_RELAY_KIND, reported as relayAnchor:
//            leaf    the harness's self-signed leaf is a trusted peer in the same profile
//            ca      a second run-local CA is a trust anchor; the relay serves a leaf it signed
//            public  nothing is imported: the relay serves a chain from a public CA
//          R1_RELAY_HOST is mapped to 127.0.0.1 the same way as the page host.
//          Fallbacks, tried only if normal fails to connect, and labelled:
//            chromium BYPASS = --ignore-certificate-errors-spki-list=<run key> + developer mode
//            firefox  PREF   = network.http.http3.disable_when_third_party_roots_found=false
//          They keep the rest of the run informative. The relay cell fails with either.
//
// Execution is observed by test-only hooks installed with addInitScript before any page script
// (observation: instrumented-realm). They change no served byte or header. A fetch, a 200 or a
// matching hash is recorded as DELIVERY only and never counted as execution. A second pass runs
// with no hooks and must satisfy the DOM contract on its own.
//
// Negatives use a test-only TLS proxy started by this driver in front of the real gateway. It
// serves the same leaf on the next port and forwards every request to the gateway with verified
// TLS and the real authority, altering only the response for one exact path per case. The product
// server is not edited. (Playwright cannot see or intercept AudioWorklet module requests, so
// interception in the browser would never fire.) A control case runs the unaltered proxy.
//
// PROBE:capture-worker cases are forced: the harness, not the page, constructs the hosted worker
// from a page under the served policy. They show that the hosted worker runs in that engine under
// that policy, and nothing about whether the page selects it.
import fs from "node:fs";
import path from "node:path";
import https from "node:https";
import crypto from "node:crypto";
import { execFileSync } from "node:child_process";
import * as C from "./r1-checks.mjs";
import { HOOKS, CONTEXT_HOOK, readHooksInPage, readContextsInPage, probeCaptureWorker } from "./r1-page.mjs";

const need = (k) => process.env[k] || (console.error(`R1: ${k} is required`), process.exit(2));
const oneOf = (k, dflt, allowed) => {
  const v = process.env[k] || dflt;
  return allowed.includes(v) ? v : (console.error(`R1: ${k} must be one of ${allowed.join(", ")}`), process.exit(2));
};
const KIND = oneOf("R1_BROWSER", "", C.BROWSERS);
const CASE = oneOf("R1_CASE", "gate", ["gate", "no-audio"]);
const MODE = CASE === "gate" ? oneOf("R1_MODE", "acceptance", C.MODES) : "diagnostic";
const ORIGIN = need("R1_ORIGIN");
const PAGE_CA = need("R1_PAGE_CA");
const RELAY_DIR = need("R1_RELAY_DIR");
const HARNESS = need("R1_HARNESS");
const WORK = need("R1_WORK");
const OUT = need("R1_OUT");
const MANIFEST_PATH = need("R1_MANIFEST");
const MANIFEST = JSON.parse(fs.readFileSync(MANIFEST_PATH, "utf8"));
const origin = new URL(ORIGIN);
const PROXY_PORT = Number(origin.port) + 1;
const PROXY = `https://${origin.hostname}:${PROXY_PORT}`;
const pw = await import(`${need("R1_PW")}/node_modules/playwright/index.mjs`);
const RELAY_KIND = process.env.R1_RELAY_KIND || "leaf";
const RELAY_HOST = process.env.R1_RELAY_HOST || "localhost";
const RELAY_ANCHOR = { leaf: "self-signed harness leaf trusted as a peer in the disposable profile", ca: "run-local relay CA trusted in the disposable profile; leaf signed by it", public: "public CA chain; nothing imported for the relay" }[RELAY_KIND] ?? (console.error(`R1: unknown R1_RELAY_KIND ${RELAY_KIND}`), process.exit(2));
const relayPem = process.env.R1_RELAY_LEAF || `${RELAY_DIR}/relay.pem`;
const relayAddr = fs.readFileSync(`${RELAY_DIR}/relay.txt`, "utf8").trim().replace("127.0.0.1", RELAY_HOST);
const RELAY_ORIGIN = `https://${relayAddr}`;
const spki = crypto.createHash("sha256")
  .update(new crypto.X509Certificate(fs.readFileSync(relayPem)).publicKey.export({ type: "spki", format: "der" }))
  .digest("base64");
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const sha256 = (b) => crypto.createHash("sha256").update(b).digest("hex");

const DIRECT = C.hostedTargets(ORIGIN, MANIFEST);
const PROXIED = C.hostedTargets(PROXY, MANIFEST);
const FILES = C.EXPECTED_FILES[KIND];
const WORKER = "capture-worker.js";
// The policy the staged page prescribes, from the file the manifest pins.
const headerBytes = fs.readFileSync(path.join(path.dirname(MANIFEST_PATH), "security-headers.json"));
if (sha256(headerBytes) !== MANIFEST.headers?.sha256) { console.error("R1: security-headers.json does not match the manifest"); process.exit(2); }
const EXPECTED_CSP = C.expectedCsp(JSON.parse(headerBytes.toString("utf8")), [RELAY_ORIGIN]);

// ── records ──────────────────────────────────────────────────────────────────────────────────
const results = [];
const secrets = new Set();
const redact = (t) => { for (const s of secrets) t = t.replaceAll(s, "[SECRET]"); return t; };
const LEVELS = C.matrix();
function record(phase, cell, name, { ok, problems = [], ...detail }) {
  results.push({ pass: phase, cell, name, ok, problems, ...detail });
  const required = cell && LEVELS[cell]?.[KIND] === "required";
  const label = ok === true ? "PASS" : ok === false || (required && MODE === "acceptance") ? "FAIL" : cell && !required ? "OPEN" : "NOTE";
  console.log(redact(`${label} [${cell ?? phase}] ${name} ${JSON.stringify(problems.length ? { problems } : detail).slice(0, 600)}`));
}
const note = (phase, name, detail = {}) => record(phase, null, name, { ok: null, ...detail });

const out = {
  packet: "C3 R1", mode: MODE, case: CASE, browser: KIND, build: MANIFEST.build_id, origin: ORIGIN, relay: relayAddr,
  observation: "instrumented-realm", media: "synthetic (fake devices)",
  audioOutput: process.env.R1_AUDIO === "null-sink" ? "private PipeWire null sink inside the run" : "none reachable",
  negatives: "test-only TLS proxy in front of the real gateway; only the response for one exact path altered per case",
  probe: "PROBE cases construct the hosted worker from the harness; they do not show that the page selects it",
  limits: C.LIMITS,
  trust: { page: "normal: private CA trusted in the disposable profile; DNS mapped to 127.0.0.1", relay: null, relayAnchor: RELAY_ANCHOR, attempts: [] },
  cases: [],
};
let version = null;
function flush() {
  out.version = version;
  out.results = results;
  if (CASE === "gate") out.summary = C.summarize(KIND, MODE, results);
  fs.writeFileSync(OUT, redact(JSON.stringify(out, null, 1)));
}

// ── gateway and proxy ────────────────────────────────────────────────────────────────────────
function mintJson(room, label, seconds = 900) {
  const token = execFileSync(HARNESS, ["mint", RELAY_DIR, room, label, String(seconds)], { encoding: "utf8" }).trim();
  secrets.add(token);
  const owner = JSON.parse(Buffer.from(token.split(".")[1], "base64url")).root.split("/")[1];
  return JSON.stringify({ token, expires: Math.floor(Date.now() / 1000) + seconds, root: `t/${owner}/${room}`, publish: `${label}/**`, subscribe: "**", relay_host: "evil.example.test:443", kind: "protected" });
}

// A verified request to the real gateway from node (private CA, SNI and Host as a browser sends them).
function realGet(p) {
  return new Promise((resolve, reject) => {
    const req = https.request({ host: "127.0.0.1", port: origin.port, path: p, method: "GET", servername: origin.hostname, ca: fs.readFileSync(PAGE_CA), headers: { host: origin.host }, timeout: 5000 }, (res) => {
      const chunks = [];
      res.on("data", (c) => chunks.push(c));
      res.on("end", () => resolve({ status: res.statusCode, headers: res.headers, body: Buffer.concat(chunks) }));
      res.on("error", reject);
    });
    req.on("timeout", () => req.destroy(new Error("timeout")));
    req.on("error", reject);
    req.end();
  });
}
const facts = (r) => ({ status: r.status, type: r.headers["content-type"] ?? null, sha256: sha256(r.body) });
const fetchHosted = async (t) => ({ url: `${ORIGIN}${t.path}`, ...facts(await realGet(t.path)) });

const strip = (h) => Object.fromEntries(Object.entries(h).filter(([k]) => !["content-length", "content-encoding", "transfer-encoding", "connection"].includes(k)));
/**
 * Test-only proxy: same leaf, next port. `alter(path, upstream)` returns { response, policyApplied? }
 * or null. `seen` records every request with its exact path and what the gateway really answered.
 */
function startProxy(alter) {
  const seen = [];
  const srv = https.createServer({ cert: fs.readFileSync(need("R1_PAGE_CERT")), key: fs.readFileSync(need("R1_PAGE_KEY")) }, async (req, res) => {
    const rec = { path: req.url, dest: req.headers["sec-fetch-dest"] ?? null, status: null, altered: false, upstream: null };
    seen.push(rec);
    try {
      const up = await realGet(req.url);
      rec.upstream = facts(up);
      const alt = alter(req.url, up);
      const r = alt?.response ?? up;
      rec.altered = Boolean(alt);
      if (alt?.policyApplied) rec.policyApplied = true;
      rec.status = r.status;
      if (req.url === "/call") rec.csp = r.headers["content-security-policy"] ?? null;
      res.writeHead(r.status, strip(r.headers));
      res.end(r.body);
    } catch (e) {
      rec.error = String(e.message ?? e).slice(0, 120);
      rec.status = 502;
      res.writeHead(502);
      res.end();
    }
  });
  return new Promise((resolve, reject) => {
    srv.on("error", reject);
    srv.listen(PROXY_PORT, "127.0.0.1", () => resolve({ seen, close: () => new Promise((r) => { srv.closeAllConnections(); srv.close(r); }) }));
  });
}
// Alterations. Each acts only on its exact path, and only on the answer the gateway should have given.
const good = (t, up) => up.status === 200 && sha256(up.body) === t.sha256;
const answer404 = (t) => (p, up) => (p === t.path && good(t, up) ? { response: { status: 404, headers: { "content-type": "text/plain" }, body: "not found" } } : null);
const wrongType = (t) => (p, up) => (p === t.path && good(t, up) ? { response: { ...up, headers: { ...up.headers, "content-type": "text/plain" } } } : null);
const narrow = (from, to) => (p, up) => {
  const csp = up.headers["content-security-policy"];
  if (p !== "/call" || up.status !== 200 || csp !== EXPECTED_CSP || csp.split(from).length !== 2) return null;
  return { policyApplied: true, response: { ...up, headers: { ...up.headers, "content-security-policy": csp.replace(from, to) } } };
};
// script-src governs AudioWorklet modules, so removing 'self' would stop the page itself. The page's
// own chunks stay allowed by exact URL and the hosted files are left out, except those in `keep`.
const scriptsExcept = (keep = []) => `script-src ${MANIFEST.assets.filter((a) => /^(chunk|entry)$/.test(a.role) || keep.includes(a.name)).map((a) => `${PROXY}/call/assets/${MANIFEST.build_id}/${a.name}`).join(" ")}`;

// ── browser ──────────────────────────────────────────────────────────────────────────────────
function certutil(db, args) { execFileSync("certutil", ["-d", `sql:${db}`, ...args], { stdio: ["ignore", "pipe", "pipe"] }); }
function nssdb(db) {
  fs.mkdirSync(db, { recursive: true });
  certutil(db, ["-N", "--empty-password"]);
  certutil(db, ["-A", "-t", "C,,", "-n", "r1-page-ca", "-i", PAGE_CA]);
  if (RELAY_KIND === "leaf") certutil(db, ["-A", "-t", "P,,", "-n", "r1-relay", "-i", relayPem]);
  if (RELAY_KIND === "ca") certutil(db, ["-A", "-t", "C,,", "-n", "r1-relay-ca", "-i", need("R1_RELAY_CA")]);
}

let launches = 0;
async function launch(relayTrust, { hooks, base = ORIGIN, scripts = [] }) {
  const home = `${WORK}/${KIND}-${CASE === "gate" ? "" : `${CASE}-`}${++launches}`;
  fs.mkdirSync(home, { recursive: true });
  let ctx;
  if (KIND === "chromium") {
    // Chromium reads the user NSS database; which of the two paths depends on the version.
    nssdb(`${home}/.pki/nssdb`);
    nssdb(`${home}/.local/share/pki/nssdb`);
    const args = ["--use-fake-device-for-media-stream", "--use-fake-ui-for-media-stream", "--autoplay-policy=no-user-gesture-required", `--host-resolver-rules=MAP ${origin.hostname} 127.0.0.1, MAP ${RELAY_HOST} 127.0.0.1`];
    if (relayTrust === "BYPASS") args.push(`--ignore-certificate-errors-spki-list=${spki}`, "--webtransport-developer-mode");
    out.executable = process.env.CHROMIUM_BIN || "/usr/bin/chromium";
    ctx = await pw.chromium.launchPersistentContext(`${home}/profile`, { executablePath: out.executable, headless: true, args, permissions: ["camera", "microphone"], env: { ...process.env, HOME: home } });
  } else {
    nssdb(`${home}/profile`);
    // DNS and API prefs only, none of them trust: the call host maps to loopback; IPv6 is off
    // because Firefox may resolve `localhost` to ::1 and the relay binds 127.0.0.1 only.
    const prefs = { "network.dns.localDomains": [...new Set([origin.hostname, RELAY_HOST])].join(","), "network.dns.disableIPv6": true, "network.webtransport.enabled": true, "network.webtransport.datagrams.enabled": true, "media.navigator.streams.fake": true, "media.navigator.permission.disabled": true, "media.autoplay.default": 0, "media.autoplay.blocking_policy": 0 };
    if (relayTrust === "PREF") prefs["network.http.http3.disable_when_third_party_roots_found"] = false;
    out.executable = pw.firefox.executablePath?.() ?? null;
    ctx = await pw.firefox.launchPersistentContext(`${home}/profile`, { headless: true, firefoxUserPrefs: prefs, env: { ...process.env, HOME: home } });
  }
  version = ctx.browser()?.version() ?? version;
  if (hooks) await ctx.addInitScript(HOOKS);
  for (const s of scripts) await ctx.addInitScript(s);
  // `console` keeps every CSP message and the first 200 others; `consoleCounts` counts them all.
  const log = { requests: [], responses: [], console: [], consoleCounts: {}, audioNodes: {}, cspIssues: [], csp: {} };
  const say = (who, type, text) => {
    log.consoleCounts[who] = (log.consoleCounts[who] ?? 0) + 1;
    const csp = C.isCspConsole(text); // on the whole text, before it is cut
    if (csp || log.console.filter((c) => !c.csp).length < 200) log.console.push({ who, type, csp, text: redact(text).slice(0, 500) });
  };
  const open = async (who) => {
    const page = await ctx.newPage();
    page.on("request", (r) => log.requests.push({ who, url: r.url(), type: r.resourceType() }));
    page.on("response", (r) => log.responses.push({ who, url: r.url(), status: r.status() }));
    page.on("console", (m) => say(who, m.type(), m.text()));
    page.on("pageerror", (e) => say(who, "pageerror", String(e)));
    if (KIND === "chromium") {
      // Outside the page realm: the engine's own report of audio node creation.
      const cdp = await ctx.newCDPSession(page);
      cdp.on("WebAudio.audioNodeCreated", (e) => { const k = `${who}:${e.node.nodeType}`; log.audioNodes[k] = (log.audioNodes[k] || 0) + 1; });
      await cdp.send("WebAudio.enable");
      // Diagnostic only: this has never been seen to fire for a refused worklet module.
      cdp.on("Audits.issueAdded", (e) => { const d = e.issue?.details?.contentSecurityPolicyIssueDetails; if (d) log.cspIssues.push({ who, directive: d.violatedDirective, blocked: (d.blockedURL ?? "").split("?")[0], kind: d.contentSecurityPolicyViolationType }); });
      await cdp.send("Audits.enable");
    }
    return page;
  };
  return { ctx, open, log, base };
}

// ── reads and waits: each says whether it was read and whether it timed out ──────────────────
const attr = (page, sel, a) => page.locator(sel).first().getAttribute(a, { timeout: 2000 }).catch(() => null);
async function waitAttr(page, sel, a, pred, ms) {
  const end = Date.now() + ms;
  let value = null;
  do {
    value = await attr(page, sel, a);
    if (value !== null && pred(value)) return { value, timedOut: false };
    await sleep(250);
  } while (Date.now() < end);
  return { value, timedOut: true };
}
/** A page's hook record: present, absent, or an error. A failed evaluation is never "absent". */
async function readHooks(page) {
  let timer;
  try {
    const r = await Promise.race([page.evaluate(readHooksInPage), new Promise((_, no) => { timer = setTimeout(() => no(new Error("evaluation took over 10 s")), 10000); })]);
    if (typeof r?.present !== "boolean") return { status: "error", error: "evaluation returned nothing usable" };
    return r.present ? { status: "present", page: r.page, hooks: r.hooks } : { status: "absent", page: r.page };
  } catch (e) {
    return { status: "error", error: redact(String(e?.message ?? e)).slice(0, 200) };
  } finally {
    clearTimeout(timer);
  }
}
async function waitHooks(page, pred, ms) {
  const end = Date.now() + ms;
  do {
    const read = await readHooks(page);
    if (read.status === "present" && pred(read.hooks)) return { timedOut: false };
    await sleep(500);
  } while (Date.now() < end);
  return { timedOut: true };
}
const settledCode = (v) => !/_idle$|_starting$/.test(v);
const is = (w, v) => w?.timedOut === false && w.value === v;
/** Waits out the observation window; returns the time that really passed. */
async function observe() {
  const t0 = Date.now();
  await sleep(C.LIMITS.observeMs + 100);
  return Date.now() - t0;
}
/** Everything a predicate may need from one page, read now. */
const sample = async (who, page, settled) => ({
  who, settled, read: await readHooks(page), state: await attr(page, "#app", "data-state"),
  video: await attr(page, "#video-state", "data-code"), audio: await attr(page, "#audio-state", "data-code"),
  receive: await attr(page, "#audio-receive-state", "data-code"),
});
const samples = (run, settled = {}) => Promise.all(Object.entries(run.pages).map(([who, page]) => sample(who, page, settled[who])));

// ── the call, as a user drives it ────────────────────────────────────────────────────────────
const waitState = (page, pred, ms) => waitAttr(page, "#app", "data-state", pred, ms);
async function load(b, who, page, url) {
  const resp = await page.goto(url);
  b.log.csp[who] = resp?.headers?.()?.["content-security-policy"] ?? null;
}
const join = async (page) => {
  await page.click("#join");
  return waitState(page, (v) => v === "connected" || v === "reconnect_failed", 25000);
};
const party = async (page, state) => ({
  state,
  video: await waitAttr(page, "#video-state", "data-code", settledCode, 25000),
  audio: await waitAttr(page, "#audio-state", "data-code", settledCode, 15000),
  codec: await attr(page, "#video-state", "data-codec"),
});
/** The owner opens the page, takes a room, admits itself and joins. */
async function solo(b, { media = true } = {}) {
  const host = await b.open("host");
  const run = { pages: { host }, dom: { loaded: null, ownerReady: null, host: null } };
  await load(b, "host", host, `${b.base}/call`);
  run.dom.loaded = await waitState(host, (v) => v === "invite_needed", 15000);
  if (!is(run.dom.loaded, "invite_needed")) return run;
  await host.click("#start-call");
  const [, , , room, label] = (await host.textContent("#owner-mint-cmd")).trim().split(/\s+/);
  await host.fill("#owner-mint-paste", mintJson(room, label));
  await host.click("#owner-mint-accept");
  run.dom.ownerReady = await waitState(host, (v) => v === "owner_ready", 5000);
  if (!is(run.dom.ownerReady, "owner_ready")) return run;
  Object.assign(run, { room, label });
  if (media === "defer") return run;
  const state = await join(host);
  run.dom.host = is(state, "connected") && media ? await party(host, state) : { state };
  return run;
}
/** Two parties through the relay. `dom` is what the pages show, with no reference to the hooks. */
async function twoParty(b, { frames = true } = {}) {
  const run = await solo(b, { media: "defer" });
  run.dom.guestReady = null;
  run.dom.guest = null;
  if (!run.room) return run;
  const { host } = run.pages;
  const guestLabel = (await host.textContent("#guest-mint-cmd")).trim().split(/\s+/)[4];
  await host.fill("#guest-mint-paste", mintJson(run.room, guestLabel));
  await host.click("#guest-invite-make");
  const invite = await host.inputValue("#guest-invite-out");
  const k = /[#&]k=([A-Za-z0-9_-]{43})/.exec(invite)?.[1];
  if (k) secrets.add(k);
  const hostState = await join(host);
  if (!is(hostState, "connected")) { run.dom.host = { state: hostState }; return run; }
  run.dom.host = await party(host, hostState);
  const guest = (run.pages.guest = await b.open("guest"));
  await load(b, "guest", guest, invite);
  run.dom.guestReady = await waitState(guest, (v) => v === "guest_ready", 10000);
  const guestState = await join(guest);
  run.dom.guest = is(guestState, "connected") ? await party(guest, guestState) : { state: guestState };
  if (frames) {
    const views = { guest: [guest, run.label], host: [host, guestLabel] };
    const counter = (w) => [views[w][0], `#peers li[data-label="${views[w][1]}"]`, "data-frames"];
    run.frames = {};
    for (const w of Object.keys(views)) run.frames[w] = { first: await waitAttr(...counter(w), (v) => Number(v) > C.LIMITS.minFrames, 40000) };
    const t0 = Date.now();
    await sleep(C.LIMITS.growMs + 100);
    const ms = Date.now() - t0;
    for (const w of Object.keys(views)) {
      const s = await waitAttr(...counter(w), () => true, 3000); // the list is redrawn twice a second
      Object.assign(run.frames[w], { second: s.timedOut ? null : s.value, ms });
    }
  }
  return run;
}
const ran = (files) => (h) => files.every((f) => { const proc = C.HOSTED[f].processor; return proc ? h.nodes.some((n) => n.name === proc && n.ok && n.messages > 0) : h.workers.some((w) => w.types.ready >= 1); });
const pick = (list, who) => list.find((x) => x.who === who) ?? { who };

// ── cases ────────────────────────────────────────────────────────────────────────────────────
/** Runs one case, closes what it opened, and fails its required cells if it threw before them. */
async function runCase(name, prefixes, fn) {
  const t0 = Date.now();
  const closers = [];
  const scope = {
    proxy: async (alter) => { const p = await startProxy(alter); closers.push(p.close); return p; },
    launch: async (...a) => { const b = await launch(...a); closers.push(() => b.ctx.close()); return b; },
  };
  try {
    await fn(scope);
  } catch (e) {
    const error = redact(String(e?.stack ?? e)).slice(0, 600);
    const cells = Object.keys(LEVELS).filter((c) => LEVELS[c][KIND] === "required" && prefixes.some((p) => c.startsWith(p)) && !results.some((r) => r.cell === c));
    for (const c of cells) record(name, c, "the case threw before this cell was decided", { ok: false, problems: [error] });
    if (!cells.length) record(name, null, `${name}: the case threw`, { ok: false, problems: [error] });
  } finally {
    for (const close of closers.reverse()) await close().catch((e) => note(name, "cleanup failed", { error: String(e).slice(0, 200) }));
    out.cases.push({ name, ms: Date.now() - t0 });
    flush();
  }
}

let relayTrust = null;
let instrumented = null;
const refusals = []; // CSP console messages of the cases that cause a refusal
const observedStates = { "capture-worklet": {}, "render-worklet": {} };

async function positive({ launch: start }) {
  const P = "P1";
  let b = null;
  let r = null;
  let last = null;
  for (const mode of ["normal", KIND === "chromium" ? "BYPASS" : "PREF"]) {
    b = await start(mode, { hooks: true });
    r = await twoParty(b);
    last = r.dom.host?.state ?? null;
    out.trust.attempts.push({ relay: mode, pageLoaded: is(r.dom.loaded, "invite_needed"), hostState: last, console: b.log.console.filter((c) => /error|warn/i.test(c.type)).slice(0, 8) });
    if (!is(r.dom.loaded, "invite_needed")) break; // page trust failed: no relay fallback can help
    if (is(last, "connected")) { relayTrust = mode; break; }
    await b.ctx.close();
  }
  out.trust.relay = relayTrust ?? "failed";
  record(P, "P1:page-trust", "the staged shell loads over the gateway's TLS with the private CA as anchor", C.checkPageTrust(r.dom.loaded));
  record(P, "P1:relay-trust", `the owner connects with normal relay trust (${RELAY_KIND})`, { ...C.checkRelayTrust({ relay: relayTrust, hostState: last }), attempts: out.trust.attempts.map((a) => `${a.relay}:${a.hostState?.value ?? null}`) });
  if (relayTrust === null) return;
  instrumented = r.dom;
  record(P, "P1:capture-live", "capture is live on both sides", { ...C.checkCapture(r.dom), dom: r.dom });
  record(P, "P1:ingress-frames", "each side's INGRESS frame counter keeps growing (accepted frames, not decoded ones)", C.checkIngress(r.frames));
  for (const page of Object.values(r.pages)) await waitHooks(page, ran(FILES), 20000); // the predicates decide
  const observedMs = await observe();
  const pages = await samples(r);
  for (const who of C.PAGES) {
    const page = pick(pages, who);
    record(P, `P1:${who}:hooks`, `${who}: every hook installed and readable`, C.checkHooks(page));
    record(P, `P1:${who}:urls`, `${who}: every module and worker load is an exact hosted URL, and all of ${FILES.length} are loaded`, { ...C.checkUrls(page, DIRECT, FILES), observedMs });
    for (const file of ["capture-worklet.js", "render-worklet.js"]) {
      const proc = C.HOSTED[file].processor;
      record(P, `P1:${who}:${proc}-module`, `${who}: addModule(${file}) resolved (module fetched and evaluated)`, C.checkModule(page, file, DIRECT));
      record(P, `P1:${who}:${proc}-node`, `${who}: AudioWorkletNode("${proc}") constructed (registerProcessor ran)`, C.checkNode(page, proc));
      record(P, `P1:${who}:${proc}-process`, `${who}: "${proc}" processor posted from process() (audio thread ran it)`, C.checkProcess(page, proc));
    }
    record(P, `P1:${who}:worker-ready`, `${who}: the capture worker the page constructed posted ready (its top-level code ran)`, C.checkWorkerReady(page, DIRECT));
    record(P, `P1:${who}:worker-frames`, `${who}: the page's capture worker posted frames`, C.checkWorkerFrames(page, DIRECT));
    record(P, `P1:${who}:csp-events`, `${who}: zero CSP violation events`, C.checkCspEvents(page));
    if (KIND === "chromium") record(P, `P1:${who}:engine-nodes`, `${who}: engine (CDP WebAudio) saw AudioWorklet nodes`, C.checkEngineNodes(who, b.log.audioNodes[`${who}:AudioWorklet`]));
  }
  record(P, "P1:console-csp", "no CSP message on any console", C.checkConsole({ messages: b.log.console, counts: b.log.consoleCounts }));
  if (KIND === "chromium") note(P, "diagnostic: CDP Audits CSP issues; its sensitivity to refused worklets is undemonstrated", { issues: b.log.cspIssues.slice(0, 4) });
  const shell = await realGet("/call");
  record(P, "P1:served-csp", "the unaltered shell's CSP is exactly what the staged security-headers.json prescribes", C.checkServedCsp({ served: shell.headers["content-security-policy"], expected: EXPECTED_CSP, browser: b.log.csp }));
  const delivered = Object.fromEntries(await Promise.all(FILES.map(async (f) => [f, await fetchHosted(DIRECT[f]).catch((e) => ({ error: String(e) }))])));
  record(P, "P1:delivery", "DELIVERY only (not execution): every hosted URL the pages loaded answers 200 text/javascript with the manifest's bytes", C.checkDelivery({ pages: C.PAGES.map((w) => pick(pages, w)), files: FILES, targets: DIRECT, delivered }));
  // Firefox reports the WebTransport session itself as a request; Chromium does not. It goes to the
  // one policy relay and is counted apart. Query strings (the token) are never recorded.
  record(P, "P1:destinations", "every OBSERVED request went to the page's own files or the policy relay (worklet module requests are not observable here)", C.checkDestinations({ requests: b.log.requests, origin: ORIGIN, relayOrigin: RELAY_ORIGIN, manifest: MANIFEST }));
  note(P, "observation: error responses seen by the page", { responses: [...new Set(b.log.responses.filter((q) => q.status >= 400).map((q) => `${q.status} ${new URL(q.url).pathname}`))] });
}

async function uninstrumented({ launch: start }) {
  const b = await start(relayTrust, { hooks: false });
  const r = await twoParty(b);
  const pages = await samples(r);
  for (const who of C.PAGES) record("P2", `P2:${who}:uninstrumented`, `${who}: the hook object is absent from the evaluated call page`, C.checkAbsent(pick(pages, who), `${ORIGIN}/call`));
  record("P2", "P2:contract", "the DOM contract holds without hooks, and equals the instrumented pass", { ...C.checkAgreement(instrumented, r.dom), instrumented, uninstrumented: r.dom });
  record("P2", "P2:ingress-frames", "each side's INGRESS frame counter keeps growing without hooks", C.checkIngress(r.frames));
  record("P2", "P2:render-attached", "remote audio attachment: the DOM has no signal for it", { ok: null, availabilityOnly: Object.fromEntries(pages.map((p) => [p.who, p.receive])) });
  if (KIND === "chromium") note("P2", "engine (CDP WebAudio) node counts without hooks; it does not name processors", { nodes: b.log.audioNodes });
}

async function control({ launch: start, proxy }) {
  const px = await proxy(() => null);
  const b = await start(relayTrust, { hooks: true, base: PROXY });
  const r = await twoParty(b);
  for (const page of Object.values(r.pages)) await waitHooks(page, ran(FILES), 20000);
  await observe();
  const pages = await samples(r);
  const contract = C.checkContract(r.dom);
  const ingress = C.checkIngress(r.frames);
  const problems = [...contract.problems, ...ingress.problems];
  record("N:control", "N:control:contract", "through the unaltered proxy the call behaves as on the direct path", { ok: !problems.length, problems, dom: r.dom, frames: ingress.frames });
  record("N:control", "N:control:requests", "the exact module requests and the served policy crossed the unaltered proxy", C.checkControlRequests({ seen: px.seen, files: FILES, targets: PROXIED, manifest: MANIFEST, expected: EXPECTED_CSP }));
  for (const who of C.PAGES) record("N:control", `N:control:${who}:execution`, `${who}: every hosted file ran under the allowed policy`, C.checkExecution(pick(pages, who), FILES, PROXIED));
}

/** A hosted file the page must fail closed without. Two parties for render, which needs a peer. */
const negative = ({ cell, name, file, kind, directive, alter }) => async ({ launch: start, proxy }) => {
  const target = PROXIED[file];
  const px = await proxy(alter);
  const b = await start(relayTrust, { hooks: true, base: PROXY });
  const two = file === "render-worklet.js";
  const r = two ? await twoParty(b, { frames: false }) : await solo(b, { media: !target.processor });
  // The terminal state: the page's own video code for the worker, the settled promise for a worklet.
  const settled = {};
  for (const [who, page] of Object.entries(r.pages)) {
    if (!target.processor) settled[who] = r.dom[who]?.video ?? { timedOut: true };
    else settled[who] = await waitHooks(page, (h) => {
      const mine = h.addModule.filter((a) => C.resolveAttempt(a) === target.url);
      return mine.length > 0 && mine.every((a) => a.state !== "pending") && (!two || ran(["capture-worklet.js"])(h));
    }, 30000);
  }
  const observedMs = await observe();
  const pages = await samples(r, settled);
  record(cell, cell, name, C.checkNegative({ file, kind, directive, targets: PROXIED, manifest: MANIFEST, expectPages: two ? C.PAGES : ["host"], pages, seen: px.seen, observedMs }));
  if (target.processor) observedStates[file.replace(".js", "")][kind === "csp" ? "refused" : kind] = Object.fromEntries(pages.map((p) => [p.who, { state: p.state, audio: p.audio, receive: p.receive }]));
  if (kind === "csp") {
    // Whether the engine also REPORTS a refused worklet module is an observation, not a requirement.
    const messages = b.log.console.filter((c) => c.csp);
    note(cell, "observation: how this engine reports the refusal", { events: pages.flatMap((p) => p.read.hooks?.csp ?? []).slice(0, 3), console: messages.slice(0, 2).map((c) => c.text), engineIssues: b.log.cspIssues.slice(0, 2) });
    refusals.push(...messages);
  }
};

/** FORCED: the harness constructs the hosted worker from a loaded call page, as pinned moq does. */
const probe = (cell, name, { kind, directive, alter } = {}) => async ({ launch: start, proxy }) => {
  const targets = alter ? PROXIED : DIRECT;
  const px = alter ? await proxy(alter) : null;
  const b = await start(relayTrust ?? "normal", { hooks: true, base: alter ? PROXY : ORIGIN });
  const page = await b.open("host");
  await load(b, "host", page, `${b.base}/call`);
  const loaded = await waitState(page, (v) => v === "invite_needed", 15000);
  if (!is(loaded, "invite_needed")) return record(cell, cell, name, { ok: false, problems: C.waitProblems("page state", loaded, "invite_needed") });
  const p = await page.evaluate(probeCaptureWorker, { path: targets[WORKER].path, readyMs: 10000, frameMs: 5000, pulls: 5 });
  const observedMs = await observe();
  const s = await sample("host", page, { timedOut: p.first?.type === "timeout" });
  if (!alter) {
    record(cell, cell, name, C.checkProbeReady({ page: s, targets, probe: p, observedMs }));
    record(cell, "PROBE:capture-worker:frames", "FORCED: the hosted capture worker delivered camera frames", C.checkProbeFrames({ probe: p }));
    const d = await fetchHosted(DIRECT[WORKER]);
    const problems = C.deliveryProblems(DIRECT[WORKER], d);
    record(cell, "PROBE:capture-worker:delivery", "DELIVERY only: the hosted worker answers 200 text/javascript with the manifest's bytes", { ok: !problems.length, problems, delivered: d });
    return;
  }
  record(cell, cell, name, { ...C.checkNegative({ file: WORKER, kind, directive, targets, manifest: MANIFEST, expectPages: ["host"], pages: [s], seen: px.seen, observedMs, forced: true }), forced: true, probe: p });
  if (kind === "csp") refusals.push(...b.log.console.filter((c) => c.csp));
};

async function gate() {
  await runCase("P1", ["P1:"], positive);
  if (relayTrust !== null) {
    await runCase("P2", ["P2:"], uninstrumented);
    await runCase("N:control", ["N:control:"], control);
    for (const file of Object.keys(C.HOSTED)) {
      const what = C.HOSTED[file].processor ? `addModule rejects with its error and no "${C.HOSTED[file].processor}" node is constructed` : "the page's worker reports an error, never posts ready, and video fails";
      for (const kind of ["404", "wrong-type"]) {
        const cell = `N:${file}:${kind}`;
        await runCase(cell, [cell], negative({ cell, file, kind, alter: (kind === "404" ? answer404 : wrongType)(PROXIED[file]), name: `${what}; no other URL is tried` }));
      }
    }
    const csp = [
      ["N:csp:worker-src-none", WORKER, "worker-src", narrow("worker-src 'self'", "worker-src 'none'"), "a worker-src violation names the exact worker URL; it is never requested and never posts ready"],
      ["N:csp:script-src-excludes-capture", "capture-worklet.js", "script-src", narrow("script-src 'self'", scriptsExcept()), "addModule(capture) rejects and the module is never requested from the server"],
      ["N:csp:script-src-excludes-render", "render-worklet.js", "script-src", narrow("script-src 'self'", scriptsExcept(["capture-worklet.js"])), "with capture allowed and running on both sides, addModule(render) rejects and is never requested"],
    ];
    for (const [cell, file, directive, alter, name] of csp) await runCase(cell, [cell], negative({ cell, file, kind: "csp", directive, alter, name }));
    // Not a check: packet §3.3 asks for the page's error code, and the page has none for these.
    for (const w of Object.keys(observedStates)) record("N:page-error", `N:page-error:${w}`, `the page shows no error code when the ${w} fails to load`, { ok: null, observed: observedStates[w] });
  }
  const W = "PROBE:capture-worker";
  await runCase(W, [`${W}:ready`, `${W}:delivery`], probe(`${W}:ready`, "FORCED: the hosted capture worker runs under the served policy and posts ready (does not show that the page selects it)"));
  await runCase(`${W}:404`, [`${W}:404`], probe(`${W}:404`, "FORCED: a 404 worker reports an error and never posts ready", { kind: "404", alter: answer404(PROXIED[WORKER]) }));
  await runCase(`${W}:wrong-type`, [`${W}:wrong-type`], probe(`${W}:wrong-type`, "FORCED: a text/plain worker reports an error and never posts ready", { kind: "wrong-type", alter: wrongType(PROXIED[WORKER]) }));
  await runCase(`${W}:worker-src-none`, [`${W}:worker-src-none`], probe(`${W}:worker-src-none`, "FORCED: under worker-src 'none' a violation names the exact worker URL and it is never requested", { kind: "csp", directive: "worker-src", alter: narrow("worker-src 'self'", "worker-src 'none'") }));
  record("N:csp", "N:csp:console-sensitivity", "a refusal this run caused is found by the console matcher that P1 relies on", C.checkConsoleSensitivity({ messages: refusals, base: PROXY }));
}

/**
 * Observation, never a cell: what Firefox does with no audio server. Records every AudioContext's
 * state, the page's audio code over a minute, and whether the page ever names a failure.
 */
async function noAudio({ launch: start }) {
  const b = await start("normal", { hooks: true, scripts: [CONTEXT_HOOK] });
  const r = await solo(b, { media: false });
  const { host } = r.pages;
  const timeline = [];
  const t0 = Date.now();
  while (Date.now() - t0 < 60000) {
    const now = { audio: await attr(host, "#audio-state", "data-code"), video: await attr(host, "#video-state", "data-code"), contexts: await host.evaluate(readContextsInPage).then((c) => c?.map((x) => x.state) ?? null, () => "unreadable") };
    if (JSON.stringify(timeline.at(-1)?.now) !== JSON.stringify(now)) timeline.push({ ms: Date.now() - t0, now });
    await sleep(1000);
  }
  const failure = timeline.find((t) => /^audio_/.test(t.now.audio ?? "") && !["audio_idle", "audio_live", "audio_disabled"].includes(t.now.audio));
  out.noAudio = { dom: r.dom, watchedMs: Date.now() - t0, timeline, reachedFailureCode: failure ? { ms: failure.ms, code: failure.now.audio } : null, contexts: await host.evaluate(readContextsInPage).catch(() => "unreadable"), hooks: await readHooks(host) };
  note("no-audio", failure ? "the page reached an audio failure code" : "the page reached no audio failure code while watched", { reachedFailureCode: out.noAudio.reachedFailureCode, last: timeline.at(-1) });
}

if (CASE === "no-audio") {
  await runCase("no-audio", [], noAudio);
  console.log(`OBSERVATION ${KIND} ${version} no audio server: diagnostic only, fills no cell`);
  process.exit(0);
}
try {
  await gate();
  record("driver", "driver:completed", "every case was started", { ok: true });
} catch (e) {
  record("driver", "driver:completed", "completed without exception", { ok: false, problems: [redact(String(e?.stack ?? e)).slice(0, 600)] });
}
flush();
const s = out.summary;
console.log(`SUMMARY ${KIND} ${version} mode=${MODE} relay-trust=${out.trust.relay} required=${s.requiredPassed}/${s.required} fail=${s.fail.length} unmet=${s.unmet.length} note=${s.notes} OPEN=${s.open.length} (not passed): ${s.open.join(" ") || "none"}`);
for (const c of s.fail) console.log(`FAILED ${KIND}/${c}`);
process.exit(s.fail.length ? 1 : 0);
