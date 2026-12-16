// SPDX-License-Identifier: AGPL-3.0-or-later
// add-call-e2ee C3 runtime packet R1 (proposal-2026-12-07-c3-runtime-packet.md §3): Worker and
// AudioWorklet EXECUTION of the staged call page under the served policy.
//
// Started by scripts/c3/r1-browser-exec.sh inside its loopback-only namespace. The page comes from
// the real gateway TLS listener → unix socket → CallIngress (the R3 stack, held up). The relay is
// the disposable C2 harness. Media is SYNTHETIC (fake devices). One browser per invocation.
//
// Env: R1_BROWSER (chromium|firefox), R1_ORIGIN (https://call.example.test:<port>), R1_PAGE_CA
//      (PEM of the private CA that signed the gateway leaf), R1_RELAY_DIR (relay.txt, relay.pem,
//      private.json from `harness relay`), R1_HARNESS, R1_PW (dir with node_modules/playwright),
//      R1_WORK (disposable dir for profiles), R1_OUT (result JSON), CHROMIUM_BIN,
//      R1_PAGE_CERT / R1_PAGE_KEY (the gateway leaf, for the negative proxy), R1_MANIFEST (the
//      staged manifest.json, for the delivery comparison).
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
//
// Execution is observed by test-only hooks installed with addInitScript before any page script
// (observation: instrumented-realm). They change no served byte or header. A fetch, a 200 or a
// matching hash is recorded as DELIVERY only and never counted as execution. A second pass runs
// with no hooks and records the DOM contract alone; the two must agree.
//
// Negatives use a test-only TLS proxy started by this driver in front of the real gateway. It
// serves the same leaf on the next port and forwards every request to the gateway with verified
// TLS and the real authority, altering exactly one response per case. The product server is not
// edited. (Playwright cannot see or intercept AudioWorklet module requests, so interception in the
// browser would never fire.) A control case runs the unaltered proxy and must behave like the
// direct path. A negative whose request never reached the proxy is reported as not exercised.
import fs from "node:fs";
import https from "node:https";
import crypto from "node:crypto";
import { execFileSync } from "node:child_process";

const need = (k) => process.env[k] || (console.error(`R1: ${k} is required`), process.exit(2));
const KIND = need("R1_BROWSER");
const ORIGIN = need("R1_ORIGIN");
const PAGE_CA = need("R1_PAGE_CA");
const RELAY_DIR = need("R1_RELAY_DIR");
const HARNESS = need("R1_HARNESS");
const WORK = need("R1_WORK");
const OUT = need("R1_OUT");
const MANIFEST = JSON.parse(fs.readFileSync(need("R1_MANIFEST"), "utf8"));
const PROXY_PORT = Number(new URL(ORIGIN).port) + 1;
const PROXY = `https://${new URL(ORIGIN).hostname}:${PROXY_PORT}`;
const pw = await import(`${need("R1_PW")}/node_modules/playwright/index.mjs`);
const origin = new URL(ORIGIN);
const RELAY_KIND = process.env.R1_RELAY_KIND || "leaf";
const RELAY_HOST = process.env.R1_RELAY_HOST || "localhost";
const RELAY_ANCHOR = { leaf: "self-signed harness leaf trusted as a peer in the disposable profile", ca: "run-local relay CA trusted in the disposable profile; leaf signed by it", public: "public CA chain; nothing imported for the relay" }[RELAY_KIND] ?? (console.error(`R1: unknown R1_RELAY_KIND ${RELAY_KIND}`), process.exit(2));
const relayPem = process.env.R1_RELAY_LEAF || `${RELAY_DIR}/relay.pem`;
const relayAddr = fs.readFileSync(`${RELAY_DIR}/relay.txt`, "utf8").trim();
const spki = crypto.createHash("sha256")
  .update(new crypto.X509Certificate(fs.readFileSync(relayPem)).publicKey.export({ type: "spki", format: "der" }))
  .digest("base64");
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const HOSTED = ["capture-worker.js", "capture-worklet.js", "render-worklet.js"];

const results = [];
const secrets = new Set();
const redact = (t) => { for (const s of secrets) t = t.replaceAll(s, "[SECRET]"); return t; };
const record = (pass, name, ok, detail = {}) => {
  results.push({ pass, name, ok, ...detail });
  console.log(redact(`${ok === true ? "PASS" : ok === false ? "FAIL" : "NOTE"} [${pass}] ${name} ${JSON.stringify(detail).slice(0, 400)}`));
};

function mintJson(room, label, seconds = 900) {
  const token = execFileSync(HARNESS, ["mint", RELAY_DIR, room, label, String(seconds)], { encoding: "utf8" }).trim();
  secrets.add(token);
  const owner = JSON.parse(Buffer.from(token.split(".")[1], "base64url")).root.split("/")[1];
  return JSON.stringify({ token, expires: Math.floor(Date.now() / 1000) + seconds, root: `t/${owner}/${room}`, publish: `${label}/**`, subscribe: "**", relay_host: "evil.example.test:443", kind: "protected" });
}

// A verified request to the real gateway from node (private CA, SNI and Host as a browser sends them).
function realGet(path) {
  return new Promise((resolve, reject) => {
    const req = https.request({ host: "127.0.0.1", port: origin.port, path, method: "GET", servername: origin.hostname, ca: fs.readFileSync(PAGE_CA), headers: { host: origin.host }, timeout: 5000 }, (res) => {
      const chunks = [];
      res.on("data", (c) => chunks.push(c));
      res.on("end", () => resolve({ status: res.statusCode, headers: res.headers, body: Buffer.concat(chunks) }));
    });
    req.on("timeout", () => req.destroy(new Error("timeout")));
    req.on("error", reject);
    req.end();
  });
}

const strip = (h) => Object.fromEntries(Object.entries(h).filter(([k]) => !["content-length", "content-encoding", "transfer-encoding", "connection"].includes(k)));
// Test-only proxy: same leaf, next port; `alter(path, upstream)` returns a replacement or null.
function startProxy(alter) {
  const seen = [];
  let hits = 0;
  const srv = https.createServer({ cert: fs.readFileSync(need("R1_PAGE_CERT")), key: fs.readFileSync(need("R1_PAGE_KEY")) }, async (req, res) => {
    seen.push(req.url);
    try {
      const up = await realGet(req.url);
      const alt = alter(req.url, up);
      if (alt) hits++;
      const r = alt ?? up;
      res.writeHead(r.status, strip(r.headers));
      res.end(r.body);
    } catch { res.writeHead(502); res.end(); }
  });
  return new Promise((resolve, reject) => {
    srv.on("error", reject);
    srv.listen(PROXY_PORT, "127.0.0.1", () => resolve({ seen, hits: () => hits, close: () => new Promise((r) => { srv.closeAllConnections(); srv.close(r); }) }));
  });
}

const HOOKS = `(() => {
  const rec = { addModule: [], nodes: [], workers: [], csp: [] };
  Object.defineProperty(globalThis, Symbol.for("mjolnir.r1"), { value: rec });
  const short = (e) => String(e && e.name ? e.name + ": " + e.message : e).slice(0, 200);
  addEventListener("securitypolicyviolation", (e) => rec.csp.push({ directive: e.violatedDirective, blocked: String(e.blockedURI).slice(0, 200) }));
  if (globalThis.AudioWorklet) {
    const orig = AudioWorklet.prototype.addModule;
    AudioWorklet.prototype.addModule = function (url, ...rest) {
      const r = { url: String(url), state: "pending" };
      rec.addModule.push(r);
      const p = orig.call(this, url, ...rest);
      p.then(() => { r.state = "resolved"; }, (e) => { r.state = "rejected"; r.error = short(e); });
      return p;
    };
  }
  if (globalThis.AudioWorkletNode) {
    globalThis.AudioWorkletNode = new Proxy(AudioWorkletNode, { construct(t, args, nt) {
      const r = { name: String(args[1]), ok: false, messages: 0 };
      rec.nodes.push(r);
      try {
        const n = Reflect.construct(t, args, nt);
        r.ok = true;
        n.port.addEventListener("message", () => { r.messages++; }); // no port.start(): the page starts it
        return n;
      } catch (e) { r.error = short(e); throw e; }
    } });
  }
  if (globalThis.Worker) {
    globalThis.Worker = new Proxy(Worker, { construct(t, args, nt) {
      const r = { url: String(args[0]), ok: false, types: {}, errors: 0 };
      rec.workers.push(r);
      try {
        const w = Reflect.construct(t, args, nt);
        r.ok = true;
        w.addEventListener("message", (e) => {
          const k = e.data && typeof e.data === "object" && typeof e.data.type === "string" ? e.data.type : "other";
          r.types[k] = (r.types[k] || 0) + 1;
          if (k === "ready") r.supported = e.data.supported === true;
        });
        w.addEventListener("error", () => { r.errors++; });
        return w;
      } catch (e) { r.error = short(e); throw e; }
    } });
  }
})();`;
const readHooks = (page) => page.evaluate(() => { const r = globalThis[Symbol.for("mjolnir.r1")]; return r ? JSON.parse(JSON.stringify(r)) : null; }).catch(() => null);

function certutil(db, args) { execFileSync("certutil", ["-d", `sql:${db}`, ...args], { stdio: ["ignore", "pipe", "pipe"] }); }
function nssdb(db) {
  fs.mkdirSync(db, { recursive: true });
  certutil(db, ["-N", "--empty-password"]);
  certutil(db, ["-A", "-t", "C,,", "-n", "r1-page-ca", "-i", PAGE_CA]);
  if (RELAY_KIND === "leaf") certutil(db, ["-A", "-t", "P,,", "-n", "r1-relay", "-i", relayPem]);
  if (RELAY_KIND === "ca") certutil(db, ["-A", "-t", "C,,", "-n", "r1-relay-ca", "-i", need("R1_RELAY_CA")]);
}

let launches = 0;
let version = null;
async function launch(relayTrust, { hooks, base = ORIGIN }) {
  const home = `${WORK}/${KIND}-${++launches}`;
  fs.mkdirSync(home, { recursive: true });
  let ctx;
  if (KIND === "chromium") {
    // Chromium reads the user NSS database; which of the two paths depends on the version.
    nssdb(`${home}/.pki/nssdb`);
    nssdb(`${home}/.local/share/pki/nssdb`);
    const args = ["--use-fake-device-for-media-stream", "--use-fake-ui-for-media-stream", "--autoplay-policy=no-user-gesture-required", `--host-resolver-rules=MAP ${origin.hostname} 127.0.0.1, MAP ${RELAY_HOST} 127.0.0.1`];
    if (relayTrust === "BYPASS") args.push(`--ignore-certificate-errors-spki-list=${spki}`, "--webtransport-developer-mode");
    ctx = await pw.chromium.launchPersistentContext(`${home}/profile`, { executablePath: process.env.CHROMIUM_BIN || "/usr/bin/chromium", headless: true, args, permissions: ["camera", "microphone"], env: { ...process.env, HOME: home } });
  } else {
    nssdb(`${home}/profile`);
    // DNS and API prefs only, none of them trust: the call host maps to loopback; IPv6 is off
    // because Firefox may resolve `localhost` to ::1 and the relay binds 127.0.0.1 only.
    const prefs = { "network.dns.localDomains": [...new Set([origin.hostname, RELAY_HOST])].join(","), "network.dns.disableIPv6": true, "network.webtransport.enabled": true, "network.webtransport.datagrams.enabled": true, "media.navigator.streams.fake": true, "media.navigator.permission.disabled": true, "media.autoplay.default": 0, "media.autoplay.blocking_policy": 0 };
    if (relayTrust === "PREF") prefs["network.http.http3.disable_when_third_party_roots_found"] = false;
    ctx = await pw.firefox.launchPersistentContext(`${home}/profile`, { headless: true, firefoxUserPrefs: prefs, env: { ...process.env, HOME: home } });
  }
  version = ctx.browser()?.version() ?? version;
  if (hooks) await ctx.addInitScript(HOOKS);
  const log = { requests: [], responses: [], console: [], audioNodes: {}, cspIssues: [] };
  const open = async (who) => {
    const page = await ctx.newPage();
    page.on("request", (r) => log.requests.push({ who, url: r.url(), type: r.resourceType() }));
    page.on("response", (r) => log.responses.push({ who, url: r.url(), status: r.status(), type: r.headers()["content-type"] ?? null }));
    page.on("console", (m) => { if (/error|warn/i.test(m.type())) log.console.push({ who, type: m.type(), text: redact(m.text()).slice(0, 300) }); });
    page.on("pageerror", (e) => log.console.push({ who, type: "pageerror", text: redact(String(e)).slice(0, 300) }));
    if (KIND === "chromium") {
      // Outside the page realm: the engine's own report of audio node creation.
      const cdp = await ctx.newCDPSession(page);
      cdp.on("WebAudio.audioNodeCreated", (e) => { const k = `${who}:${e.node.nodeType}`; log.audioNodes[k] = (log.audioNodes[k] || 0) + 1; });
      await cdp.send("WebAudio.enable");
      // Engine-side policy reports. Chromium raises no securitypolicyviolation event in the page and
      // prints nothing to its console when a worklet module is refused; it files an Audits issue.
      cdp.on("Audits.issueAdded", (e) => { const d = e.issue?.details?.contentSecurityPolicyIssueDetails; if (d) log.cspIssues.push({ who, directive: d.violatedDirective, blocked: (d.blockedURL ?? "").split("?")[0], kind: d.contentSecurityPolicyViolationType }); });
      await cdp.send("Audits.enable");
    }
    return page;
  };
  return { ctx, open, log, base };
}

const attr = (page, sel, a) => page.locator(sel).first().getAttribute(a, { timeout: 2000 }).catch(() => null);
async function waitAttr(page, sel, a, pred, ms) {
  const end = Date.now() + ms;
  let v = null;
  while (Date.now() < end) {
    v = await attr(page, sel, a);
    if (v !== null && pred(v)) return v;
    await sleep(250);
  }
  return v;
}
async function waitHooks(page, pred, ms) {
  const end = Date.now() + ms;
  let h = null;
  while (Date.now() < end) {
    h = await readHooks(page);
    if (h && pred(h)) return h;
    await sleep(500);
  }
  return h;
}
const settled = (v) => v !== null && !/_idle$|_starting$/.test(v);
const state = (page) => attr(page, "#app", "data-state");

// Owner opens the page, takes a room, admits itself. Returns the room and its label.
async function owner(page, base) {
  await page.goto(`${base}/call`);
  const loaded = await waitAttr(page, "#app", "data-state", (v) => v === "invite_needed", 15000);
  if (loaded !== "invite_needed") return { loaded };
  await page.click("#start-call");
  const [, , , room, label] = (await page.textContent("#owner-mint-cmd")).trim().split(/\s+/);
  await page.fill("#owner-mint-paste", mintJson(room, label));
  await page.click("#owner-mint-accept");
  await waitAttr(page, "#app", "data-state", (v) => v === "owner_ready", 5000);
  return { loaded, room, label };
}
const join = async (page) => {
  await page.click("#join");
  return waitAttr(page, "#app", "data-state", (v) => v === "connected" || v === "reconnect_failed", 25000);
};
async function media(page) {
  const video = await waitAttr(page, "#video-state", "data-code", settled, 25000);
  const audio = await waitAttr(page, "#audio-state", "data-code", settled, 15000);
  return { video, audio, codec: await attr(page, "#video-state", "data-codec") };
}

// Two parties through the relay. Returns what the DOM shows, with no reference to the hooks.
async function twoParty(b) {
  const host = await b.open("host");
  const o = await owner(host, b.base);
  if (o.loaded !== "invite_needed") return { host, loaded: o.loaded };
  const guestLabel = (await host.textContent("#guest-mint-cmd")).trim().split(/\s+/)[4];
  await host.fill("#guest-mint-paste", mintJson(o.room, guestLabel));
  await host.click("#guest-invite-make");
  const invite = await host.inputValue("#guest-invite-out");
  const k = /[#&]k=([A-Za-z0-9_-]{43})/.exec(invite)?.[1];
  if (k) secrets.add(k);
  const hostState = await join(host);
  if (hostState !== "connected") return { host, loaded: o.loaded, hostState };
  const hostMedia = await media(host);
  const guest = await b.open("guest");
  await guest.goto(invite);
  await waitAttr(guest, "#app", "data-state", (v) => v === "guest_ready", 10000);
  const guestState = await join(guest);
  const guestMedia = guestState === "connected" ? await media(guest) : null;
  const need = (v) => Number(v) > 10;
  const guestSees = Number(await waitAttr(guest, `#peers li[data-label="${o.label}"]`, "data-frames", need, 40000));
  const hostSees = Number(await waitAttr(host, `#peers li[data-label="${guestLabel}"]`, "data-frames", need, 40000));
  return { host, guest, loaded: o.loaded, hostState, guestState, hostMedia, guestMedia, guestSees, hostSees };
}
const dom = (r) => ({ loaded: r.loaded, hostState: r.hostState ?? null, guestState: r.guestState ?? null, hostMedia: r.hostMedia ?? null, guestMedia: r.guestMedia ?? null, guestSees: r.guestSees ?? null, hostSees: r.hostSees ?? null });
const hostedUrl = (h) => h.endsWith(".js") && HOSTED.find((n) => new URL(h, ORIGIN).pathname.endsWith(`/${n}`));
const find = (list, name) => (list ?? []).filter((x) => hostedUrl(x.url) === name);

const out = { packet: "C3 R1", browser: KIND, origin: ORIGIN, relay: relayAddr.replace("127.0.0.1", RELAY_HOST), observation: "instrumented-realm", media: "synthetic (fake devices)", audioOutput: process.env.R1_AUDIO === "null-sink" ? "private PipeWire null sink inside the run" : "none reachable", negatives: "test-only TLS proxy in front of the real gateway; one altered response per case", trust: { page: "normal: private CA trusted in the disposable profile; DNS mapped to 127.0.0.1", relay: null, relayAnchor: RELAY_ANCHOR, attempts: [] } };

try {
  // ── P1: instrumented, normal relay trust first ──────────────────────────────────────────
  let b = null;
  let r = null;
  let relayTrust = null;
  for (const mode of ["normal", KIND === "chromium" ? "BYPASS" : "PREF"]) {
    b = await launch(mode, { hooks: true });
    r = await twoParty(b);
    const connected = r.hostState === "connected";
    out.trust.attempts.push({ relay: mode, pageLoaded: r.loaded === "invite_needed", hostState: r.hostState ?? null, console: b.log.console.slice(0, 8) });
    if (r.loaded !== "invite_needed") break; // page trust failed: no relay fallback can help
    if (connected) { relayTrust = mode; break; }
    await b.ctx.close();
    b = null;
  }
  out.trust.relay = relayTrust ?? "failed";
  const P = "P1";
  record(P, "page trust: the staged shell loads over the gateway's TLS with the private CA as anchor", r.loaded === "invite_needed", { state: r.loaded });
  record(P, `relay trust: owner connects (${out.trust.relay}; ${RELAY_KIND})`, relayTrust !== null, { attempts: out.trust.attempts.map((a) => `${a.relay}:${a.hostState}`) });
  if (relayTrust !== null && b) {
    record(P, "DOM: both parties connected and both decode the other's video", r.guestState === "connected" && r.guestSees > 10 && r.hostSees > 10, dom(r));
    record(P, "DOM: capture is live on both sides", r.hostMedia?.video === "video_live" && r.hostMedia?.audio === "audio_live" && r.guestMedia?.video === "video_live" && r.guestMedia?.audio === "audio_live", { host: r.hostMedia, guest: r.guestMedia });
    for (const [who, page] of [["host", r.host], ["guest", r.guest]]) {
      if (!page) continue;
      const done = (h) => ["capture", "render"].every((n) => h.nodes.some((x) => x.name === n && x.ok && x.messages > 0));
      const h = await waitHooks(page, done, 20000);
      if (!h) { record(P, `${who}: hooks readable`, false); continue; }
      for (const [file, proc] of [["capture-worklet.js", "capture"], ["render-worklet.js", "render"]]) {
        const mods = find(h.addModule, file);
        record(P, `${who}: addModule(${file}) resolved (module fetched and evaluated)`, mods.length > 0 && mods.every((m) => m.state === "resolved"), { calls: mods.map((m) => m.state) });
        const nodes = h.nodes.filter((x) => x.name === proc);
        record(P, `${who}: AudioWorkletNode("${proc}") constructed (registerProcessor ran)`, nodes.length > 0 && nodes.every((x) => x.ok), { nodes: nodes.length, errors: nodes.map((x) => x.error).filter(Boolean) });
        record(P, `${who}: "${proc}" processor posted from process() (audio thread ran it)`, nodes.some((x) => x.messages > 0), { messages: nodes.map((x) => x.messages) });
      }
      const ws = find(h.workers, "capture-worker.js");
      const other = h.workers.filter((w) => !hostedUrl(w.url)).map((w) => w.url.slice(0, 40));
      if (ws.length === 0) record(P, `${who}: capture worker not constructed by this engine`, null, { otherWorkers: other });
      else {
        record(P, `${who}: capture worker posted ready (its top-level code ran)`, ws.every((w) => w.ok && w.types.ready >= 1), { workers: ws.map((w) => ({ types: w.types, supported: w.supported ?? null, errors: w.errors })) });
        const sup = ws.filter((w) => w.supported);
        if (sup.length) record(P, `${who}: capture worker posted frames (its capture loop ran)`, sup.some((w) => (w.types.frame ?? 0) > 0), { frames: sup.map((w) => w.types.frame ?? 0) });
        else record(P, `${who}: capture worker reports no MediaStreamTrackProcessor; no frame loop expected`, null);
      }
      record(P, `${who}: no worker from a non-hosted URL`, other.length === 0, { other });
      record(P, `${who}: zero CSP violations`, h.csp.length === 0, { csp: h.csp.slice(0, 4) });
      if (KIND === "chromium") record(P, `${who}: engine (CDP WebAudio) saw AudioWorklet nodes`, (b.log.audioNodes[`${who}:AudioWorklet`] ?? 0) >= 2, { nodes: Object.fromEntries(Object.entries(b.log.audioNodes).filter(([k]) => k.startsWith(who))) });
      else record(P, `${who}: no engine-side corroboration in Firefox (realm hooks only)`, null);
    }
    const cspConsole = b.log.console.filter((c) => /content security policy|csp/i.test(c.text));
    record(P, "no CSP message on any console", cspConsole.length === 0, { sample: cspConsole.slice(0, 3) });
    // The page-side signals above are blind to a refused worklet module in Chromium (see the
    // script-src negative), so the engine's own issue list is the check that covers worklets there.
    if (KIND === "chromium") record(P, "engine (CDP Audits) filed no CSP issue", b.log.cspIssues.length === 0, { issues: b.log.cspIssues.slice(0, 4) });
    // DELIVERY, from node with verified TLS, for the URLs the page itself asked for. Not execution.
    const hooked = await readHooks(r.host);
    const urls = Object.fromEntries(HOSTED.map((n) => [n, [...(hooked?.addModule ?? []), ...(hooked?.workers ?? [])].find((x) => hostedUrl(x.url) === n)?.url ?? null]));
    const delivered = [];
    for (const n of HOSTED) {
      if (!urls[n]) { delivered.push({ name: n, requested: false }); continue; }
      const g = await realGet(new URL(urls[n], ORIGIN).pathname);
      const want = MANIFEST.assets.find((a) => a.name === n)?.sha256;
      delivered.push({ name: n, requested: true, path: new URL(urls[n], ORIGIN).pathname, status: g.status, type: g.headers["content-type"] ?? null, sha256_matches_manifest: crypto.createHash("sha256").update(g.body).digest("hex") === want });
    }
    record(P, "DELIVERY only (not execution): the hosted URLs the page used answer 200 text/javascript with the manifest's bytes", delivered.filter((d) => d.requested).length >= 2 && delivered.every((d) => !d.requested || (d.status === 200 && /^text\/javascript/.test(d.type ?? "") && d.sha256_matches_manifest)), { delivered });
    const notFound = b.log.responses.filter((q) => q.status >= 400).map((q) => `${q.status} ${new URL(q.url).pathname}`);
    record(P, "observation: error responses seen by the page", null, { responses: [...new Set(notFound)] });
    // Firefox reports the WebTransport session itself as a request; Chromium does not. It goes to
    // the one policy relay and is counted apart. Query strings (the token) are never recorded.
    const relayOrigin = `https://${relayAddr.replace("127.0.0.1", RELAY_HOST)}/`;
    const off = b.log.requests.filter((q) => !q.url.startsWith(`${ORIGIN}/`) && !q.url.startsWith("blob:") && !q.url.startsWith("data:"));
    const foreign = off.filter((q) => !q.url.startsWith(relayOrigin));
    record(P, "every request went to the call origin or the policy relay", foreign.length === 0, { foreign: foreign.slice(0, 3).map((q) => q.url.split("?")[0].slice(0, 80)), relaySessions: off.length - foreign.length });
    const p1 = dom(r);
    await b.ctx.close();

    // ── P2: no hooks; DOM contract only; must agree with P1 ───────────────────────────────
    const b2 = await launch(relayTrust, { hooks: false });
    const r2 = await twoParty(b2);
    const p2 = dom(r2);
    const absent = r2.host ? await readHooks(r2.host) : "no page";
    record("P2", "uninstrumented control: the hook object is absent", absent === null);
    const key = (d) => JSON.stringify([d.loaded, d.hostState, d.guestState, d.hostMedia?.video, d.hostMedia?.audio, d.guestMedia?.video, d.guestMedia?.audio, d.guestSees > 10, d.hostSees > 10]);
    record("P2", "uninstrumented DOM contract agrees with the instrumented pass", key(p1) === key(p2), { instrumented: p1, uninstrumented: p2 });
    await b2.ctx.close();

    // ── Negatives: one launch each, through the test-only proxy ─────────────────────────────
    const solo = async (nb) => {
      const host = await nb.open("host");
      const o = await owner(host, nb.base);
      const hostState = o.loaded === "invite_needed" ? await join(host) : null;
      return { host, loaded: o.loaded, hostState, hostMedia: hostState === "connected" ? await media(host) : null };
    };
    {
      const N = "N:control";
      const px = await startProxy(() => null);
      const nb = await launch(relayTrust, { hooks: true, base: PROXY });
      const nr = await twoParty(nb);
      const h = nr.host ? await waitHooks(nr.host, (x) => ["capture", "render"].every((n) => x.nodes.some((y) => y.name === n && y.ok && y.messages > 0)), 20000) : null;
      const ok = (h?.nodes ?? []).filter((x) => x.ok && x.messages > 0).map((x) => x.name).sort().join();
      record(N, "positive control: through the unaltered proxy the call and both worklets behave as on the direct path", nr.guestSees > 10 && nr.hostSees > 10 && ok === "capture,render" && px.hits() === 0, { dom: dom(nr), nodes: ok, proxied: px.seen.length });
      await nb.ctx.close();
      await px.close();
    }
    for (const file of HOSTED) {
      for (const kind of ["404", "wrong-type"]) {
        const N = `N:${file}:${kind}`;
        const px = await startProxy((path, up) => !path.endsWith(`/${file}`) ? null : kind === "404" ? { status: 404, headers: { "content-type": "text/plain" }, body: "not found" } : { ...up, headers: { ...up.headers, "content-type": "text/plain" } });
        const nb = await launch(relayTrust, { hooks: true, base: PROXY });
        const nr = file === "render-worklet.js" ? await twoParty(nb) : await solo(nb);
        await sleep(3000);
        const h = nr.host ? await readHooks(nr.host) : null;
        // "No other URL is tried": nothing else that names this file, and no module or worker from elsewhere.
        const stem = file.replace(".js", "");
        const tried = [...px.seen.filter((u) => u.includes(stem) && !u.endsWith(`/${file}`)), ...[...(h?.addModule ?? []), ...(h?.workers ?? [])].filter((x) => !hostedUrl(x.url)).map((x) => x.url)].map((u) => u.slice(0, 80));
        if (px.hits() === 0) record(N, "not exercised: this engine never requested the file", null, { dom: dom(nr) });
        else if (file === "capture-worker.js") {
          const ws = find(h?.workers, file);
          record(N, "worker never posts ready; video does not go live; no other URL is tried", ws.every((w) => !w.types.ready) && nr.hostMedia?.video !== "video_live" && tried.length === 0, { hits: px.hits(), tried, video: nr.hostMedia?.video ?? null, workers: ws.map((w) => ({ types: w.types, errors: w.errors })), state: await state(nr.host) });
        } else {
          const proc = file.startsWith("capture") ? "capture" : "render";
          const mods = find(h?.addModule, file);
          const nodes = (h?.nodes ?? []).filter((x) => x.name === proc && x.ok);
          record(N, `addModule rejects; no "${proc}" node is constructed; no other URL is tried`, mods.length > 0 && mods.every((m) => m.state === "rejected") && nodes.length === 0 && tried.length === 0, { hits: px.hits(), tried, calls: mods.map((m) => `${m.state}${m.error ? ` (${m.error.slice(0, 80)})` : ""}`), nodes: nodes.length, audio: nr.hostMedia?.audio ?? null, state: await state(nr.host) });
        }
        await nb.ctx.close();
        await px.close();
      }
    }
    {
      const N = "N:csp:worker-src-none";
      let had = false;
      const px = await startProxy((path, up) => {
        if (path !== "/call") return null;
        const csp = String(up.headers["content-security-policy"] ?? "");
        had = csp.includes("worker-src 'self'");
        return { ...up, headers: { ...up.headers, "content-security-policy": csp.replace("worker-src 'self'", "worker-src 'none'") } };
      });
      const nb = await launch(relayTrust, { hooks: true, base: PROXY });
      const nr = await solo(nb);
      await sleep(3000);
      const h = await readHooks(nr.host);
      const ws = find(h?.workers, "capture-worker.js");
      const viol = (h?.csp ?? []).filter((c) => /worker-src/.test(c.directive));
      if (px.hits() === 0 || !had) record(N, "not exercised: the shell was not altered", null, { hits: px.hits(), had });
      else if (ws.length === 0 && viol.length === 0) record(N, "not exercised: this engine constructs no worker (AudioWorklet modules are governed by script-src)", null, { video: nr.hostMedia?.video ?? null, audio: nr.hostMedia?.audio ?? null });
      else record(N, "a worker-src violation is recorded and the worker never posts ready", viol.length >= 1 && ws.every((w) => !w.types.ready), { violations: viol.slice(0, 3), workers: ws.map((w) => ({ types: w.types, errors: w.errors, error: w.error ?? null })), video: nr.hostMedia?.video ?? null });
      await nb.ctx.close();
      await px.close();
    }
    {
      // The worklet counterpart: script-src governs AudioWorklet modules, so removing 'self' there
      // would stop the page itself. Instead the hosted directory alone is excluded by path.
      const N = "N:csp:script-src-excludes-worklets";
      let had = false;
      const px = await startProxy((path, up) => {
        if (path !== "/call") return null;
        const csp = String(up.headers["content-security-policy"] ?? "");
        had = csp.includes("script-src 'self'");
        const allow = MANIFEST.assets.filter((a) => /^(chunk|entry)$/.test(a.role)).map((a) => `${PROXY}/call/assets/${MANIFEST.build_id}/${a.name}`).join(" ");
        return { ...up, headers: { ...up.headers, "content-security-policy": csp.replace("script-src 'self'", `script-src ${allow}`) } };
      });
      const nb = await launch(relayTrust, { hooks: true, base: PROXY });
      const nr = await solo(nb);
      await sleep(3000);
      const h = await readHooks(nr.host);
      const mods = find(h?.addModule, "capture-worklet.js");
      const viol = (h?.csp ?? []).filter((c) => /script-src/.test(c.directive));
      const cons = nb.log.console.filter((c) => /content security policy|script-src/i.test(c.text)).map((c) => c.text.slice(0, 160));
      const issues = nb.log.cspIssues.filter((c) => /script-src/.test(c.directive) && hostedUrl(c.blocked) === "capture-worklet.js");
      if (px.hits() === 0 || !had || nr.loaded !== "invite_needed") record(N, "not exercised: the shell was not altered, or the page did not start under the narrowed policy", null, { hits: px.hits(), had, loaded: nr.loaded });
      else {
        // Refusal = the promise rejects AND the module never reaches the network: the proxy, which
        // sees every request of this run, has none for the file (the control case has one).
        const fetched = px.seen.filter((u) => hostedUrl(u) === "capture-worklet.js");
        record(N, "addModule rejects and the worklet module is never requested from the server", mods.length > 0 && mods.every((m) => m.state === "rejected") && fetched.length === 0, { calls: mods.map((m) => `${m.state}${m.error ? ` (${m.error.slice(0, 80)})` : ""}`), requestsForModule: fetched.length, audio: nr.hostMedia?.audio ?? null });
        // Whether the engine also REPORTS the refusal is an observation, not a requirement of the packet.
        const reported = viol.length + cons.length + issues.length >= 1;
        record(N, reported ? "observation: the refusal is reported" : "observation: this engine reports the refusal nowhere (no violation event, console message or CDP Audits issue)", null, { violationEvents: viol.slice(0, 3), console: cons.slice(0, 2), engineIssues: issues.slice(0, 2) });
      }
      await nb.ctx.close();
      await px.close();
    }
  } else if (b) await b.ctx.close();
} catch (e) {
  record("driver", "completed without exception", false, { error: redact(String(e && e.stack ? e.stack : e)).slice(0, 600) });
}
const failed = results.filter((x) => x.ok === false);
out.version = version;
out.results = results;
out.summary = { pass: results.filter((x) => x.ok === true).length, fail: failed.length, note: results.filter((x) => x.ok === null).length };
fs.writeFileSync(OUT, redact(JSON.stringify(out, null, 1)));
console.log(`SUMMARY ${KIND} ${version} relay-trust=${out.trust.relay} pass=${out.summary.pass} fail=${out.summary.fail} note=${out.summary.note}`);
process.exit(failed.length ? 1 : 0);
