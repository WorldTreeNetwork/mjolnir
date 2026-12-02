// Driver for the C2 product-bridge browser proof (Playwright, Framework-local Chromium).
// Usage: node drive.mjs <privdir> <mode: product|control> [versions]
// Fallback reason (recorded): the shared preview browser runs on the Mac and cannot reach this
// disposable relay, which binds QUIC/UDP on the Framework's loopback (ssh forwards TCP only).
const { chromium } = await import(`${process.env.PW || "/tmp/mjolnir-hang-pw"}/node_modules/playwright/index.mjs`);
import fs from "node:fs";
import { retiredAfter } from "./events.mjs";
import crypto from "node:crypto";
const [dir, mode = "product", versions = ""] = process.argv.slice(2);
const addr = fs.readFileSync(dir + "/relay.txt", "utf8").trim().replace("127.0.0.1", "localhost");
const tok = (n) => fs.readFileSync(`${dir}/${n}.tok`, "utf8").trim();
const cert = new crypto.X509Certificate(fs.readFileSync(dir + "/relay.pem"));
// WebTransport hash pinning needs a cert valid <= 14 days. The reused prebuilt harness predates
// that fix (its cert is valid 1975..4096), so trust is configured per run with Chromium's test
// developer-mode bypass plus the SPKI flag; this does not prove certificate validation.
// The page omits the hash list for that development-only path.
const days = (Date.parse(cert.validTo) - Date.parse(cert.validFrom)) / 864e5;
const pinnable = days <= 14;
const hash = pinnable ? cert.fingerprint256.replaceAll(":", "").toLowerCase() : "";
const spki = crypto.createHash("sha256").update(cert.publicKey.export({ type: "spki", format: "der" })).digest("base64");
const secret = Buffer.alloc(32, 17);
const reps = [secret.toString("hex"), secret.toString("base64url"), secret.toString("base64"), secret.toString("latin1")];
const exe = process.env.CHROMIUM_BIN || "/usr/bin/chromium";
const browser = await chromium.launch({
  executablePath: exe,
  // The old cert names only DNS:localhost, so dial localhost and pin the resolution to the relay.
  args: ["--autoplay-policy=no-user-gesture-required", "--host-resolver-rules=MAP localhost 127.0.0.1", ...(pinnable ? [] : [`--ignore-certificate-errors-spki-list=${spki}`, "--webtransport-developer-mode"])],
});
// I2: the publisher runs in Firefox (Playwright build matched to the installed firefox-1511).
let firefoxBrowser;
if (mode === "i2") {
  const { firefox } = await import(`${process.env.PWFF}/node_modules/playwright/index.mjs`);
  firefoxBrowser = await firefox.launch({ firefoxUserPrefs: { "media.autoplay.default": 0, "media.autoplay.blocking_policy": 0 } });
}
const out = { mode, versions: versions || "default", browser: browser.version(), trust: pinnable ? "serverCertificateHashes" : `webtransport-developer-mode + spki-flag (cert ${Math.round(days)} days)`, steps: {} };
const requests = [];
const sleep = (n) => new Promise((r) => setTimeout(r, n));
async function open(role, token, extra = {}) {
  const ctx = role === "pub" && firefoxBrowser ? await firefoxBrowser.newContext({ ignoreHTTPSErrors: true }) : await browser.newContext();
  const page = await ctx.newPage();
  page.on("request", (r) => requests.push({ url: r.url(), headers: r.headers(), body: r.postData() }));
  page.on("console", (m) => console.log(`${role}: ${m.text().replaceAll(token, "[TOKEN]")}`.slice(0, 400)));
  page.on("pageerror", (e) => console.log(`${role}: PAGEERROR ${e}`));
  const q = new URLSearchParams({ role, relay: `https://${addr}/`, ...(hash ? { hash } : {}), ...(versions ? { versions } : {}), ...extra });
  const frag = new URLSearchParams({ v: "1", p: "moq-e2ee-01-wip", kid: "1", t: token, ...(role === "tap" ? {} : { k: secret.toString("base64url") }) });
  await page.goto(`http://127.0.0.1:${process.env.PAGE_PORT || 18126}/index.html?${q}#${frag}`);
  await page.waitForFunction(() => window.ready || window.error, null, { timeout: 60000 });
  const err = await page.evaluate(() => window.error);
  if (err) throw Error(`${role}: ${err}`);
  if (await page.evaluate(() => location.hash)) throw Error(`${role}: invite fragment retained`);
  return page;
}
const ev = (page) => page.evaluate(() => JSON.parse(JSON.stringify(window.events, (_, x) => (typeof x === "bigint" ? String(x) : x))));
async function waitPlay(sub, label, frames = 15, timeout = 45000) {
  const end = Date.now() + timeout;
  let m;
  while (Date.now() < end) {
    m = await sub.evaluate(() => window.metrics);
    if (m.uniqueFrames >= frames && m.peak > 0.01 && Math.abs(m.peakHz - 440) < 15) return { ok: true, ...m };
    await sleep(500);
  }
  return { ok: false, ...m, label };
}
const markers = ["E2EE-TEST-DISPLAY-ALICE-57", "DATA-MARKER", "bridge.tracks", "catalog.json", "timescale", "maxAgeMs", '"video"', '"audio"', "displayName"];
function scan(tapData) {
  const hits = {};
  let frames = 0;
  for (const [k, list] of Object.entries(tapData)) {
    if (!Array.isArray(list)) continue;
    for (const b64 of list) {
      frames++;
      const text = Buffer.from(b64, "base64").toString("latin1");
      for (const m of markers) if (text.includes(m)) hits[m] = (hits[m] ?? 0) + 1;
    }
  }
  return { frames, hits };
}
let ok = false;
try {
  const pub = await open("pub", tok("alice"), mode === "control" ? { control: "plaintext" } : mode === "i2" ? { codec: process.env.CODEC || "h264" } : {});
  if (mode === "i2") out.publisherBrowser = `firefox ${firefoxBrowser.version()}`;
  const info = await pub.evaluate(() => window.info);
  out.steps.published = { path: info.path.replace(/[A-Za-z0-9_-]{22}/, "<opaque>"), physicalNamesContainSemantic: Object.values(info.physical).some((p) => ["video", "audio", "catalog", "data", "bridge"].some((s) => p.includes(s))) };
  // The reader joins BEFORE late audio starts (3 s after publish); the tap subscribes after it.
  const sub = mode === "control" ? undefined : await open("sub", tok("bob"));
  const tap = await open("tap", tok("tap"));
  await sleep(4000); // late audio exists before the tap subscribes, so every track is captured
  await tap.evaluate((i) => window.startTap(i), info);
  if (mode === "control") {
    await sleep(6000);
    const t = await tap.evaluate(() => ({ data: window.tapData, errors: window.tapErrors, announced: window.announced }));
    out.steps.controlScan = scan(Object.fromEntries(Object.entries(t.data).filter(([k]) => !k.endsWith(":info"))));
    out.steps.controlInfo = Object.fromEntries(Object.entries(t.data).filter(([k]) => k.endsWith(":info")));
    ok = out.steps.controlScan.hits["E2EE-TEST-DISPLAY-ALICE-57"] > 0 && out.steps.controlScan.hits["DATA-MARKER"] > 0;
  } else {
    if (mode === "i2") {
      out.steps.join = await waitPlay(sub, "i2-join");
      out.steps.emittedCodec = await sub.evaluate(() => window.codecs());
      out.steps.publisherLogs = (await pub.evaluate(() => window.logs)).slice(-5);
      ok = out.steps.join.ok && !!out.steps.emittedCodec;
      throw Object.assign(new Error("i2-done"), { done: true });
    }
    out.steps.session = await sub.evaluate(() => window.logs.filter((l) => l.startsWith("connected")));
    out.steps.join = await waitPlay(sub, "join");
    const e1 = await ev(sub);
    out.steps.lateAudio = { manifestWithoutAudioFirst: e1.find((e) => e.kind === "manifest_applied")?.names.includes("audio") === false, laterWithAudio: e1.some((e) => e.kind === "manifest_applied" && e.names.includes("audio")) };
    out.steps.metadata = { differences: e1.filter((e) => e.kind === "metadata_difference"), dataWindow: await sub.evaluate(() => window.trackWindow("data")) };
    const applied0 = e1.filter((e) => e.kind === "manifest_applied").length;
    await sleep(3000);
    const applied1 = (await ev(sub)).filter((e) => e.kind === "manifest_applied").length;
    out.steps.refresh = { appliedIn3s: applied1 - applied0 };
    // Reconnect: same bridge re-accepts the same epoch through a new relay session.
    await sub.evaluate(() => window.reconnect());
    // Require a real re-acceptance, then NEW frames painted after it (not buffered playback).
    const reEnd = Date.now() + 20000;
    let accepted = [];
    while (Date.now() < reEnd) {
      accepted = (await ev(sub)).filter((e) => e.kind === "accepted").map((e) => e.epoch);
      if (accepted.length >= 2) break;
      await sleep(250);
    }
    await sub.evaluate(() => window.resetMetrics());
    out.steps.reconnect = await waitPlay(sub, "reconnect", 10);
    const e2 = await ev(sub);
    out.steps.reconnect.acceptedEpochs = accepted.length;
    out.steps.reconnect.sameEpoch = accepted.length >= 2 && new Set(accepted).size === 1;
    out.steps.reconnect.eventsSinceJoin = e2.filter((e) => !["manifest_applied", "frame_refused"].includes(e.kind)).map((e) => e.kind + (e.track ? ":" + e.track : "") + (e.action ? ":" + e.action : ""));
    out.steps.reconnect.sessions = await sub.evaluate(() => window.logs.filter((l) => l.startsWith("connected")));
    out.steps.reconnect.trackFailures = e2.filter((e) => e.kind === "track_failed").length;
    // Opaque scan of what a token-only participant received.
    const t = await tap.evaluate(() => ({ data: window.tapData, errors: window.tapErrors, announced: window.announced }));
    out.steps.tap = { ...scan(Object.fromEntries(Object.entries(t.data).filter(([k]) => !k.endsWith(":info")))), info: Object.fromEntries(Object.entries(t.data).filter(([k]) => k.endsWith(":info"))), errors: t.errors, announced: t.announced.map((a) => a.replace(/[A-Za-z0-9_-]{22}/, "<opaque>")) };
    // Retire: the reader sees the instance end and no new frames afterwards.
    const retireOffset = (await ev(sub)).length;
    const retireEpoch = accepted.at(-1);
    out.steps.retire = { settled: await pub.evaluate(() => window.retire()) };
    await sleep(2500);
    const before = (await sub.evaluate(() => window.metrics)).uniqueFrames;
    await sleep(2500);
    const after = (await sub.evaluate(() => window.metrics)).uniqueFrames;
    const e3 = await ev(sub);
    out.steps.retire.instanceEnded = retiredAfter(e3, retireOffset, retireEpoch);
    out.steps.retire.framesAfter = after - before;
    out.steps.retire.pubEvents = (await pub.evaluate(() => window.pubEvents.map((e) => e.kind))).slice(-5);
    out.steps.readerEventKinds = [...new Set(e3.map((e) => e.kind))];
    ok =
      out.steps.join.ok &&
      out.steps.lateAudio.laterWithAudio &&
      out.steps.lateAudio.manifestWithoutAudioFirst &&
      out.steps.refresh.appliedIn3s >= 2 &&
      out.steps.reconnect.ok &&
      out.steps.reconnect.sameEpoch &&
      out.steps.reconnect.acceptedEpochs === 2 &&
      !out.steps.published.physicalNamesContainSemantic &&
      out.steps.tap.frames > 0 &&
      Object.keys(out.steps.tap.hits).length === 0 &&
      out.steps.retire.settled &&
      out.steps.retire.instanceEnded &&
      out.steps.retire.framesAfter === 0;
  }
  const serialized = JSON.stringify(requests);
  out.network = { requests: requests.length, contentKeyLeaks: reps.filter((r) => serialized.includes(r)).length };
  ok = ok && out.network.contentKeyLeaks === 0;
} catch (e) {
  if (!e?.done) out.error = String(e?.stack ?? e);
} finally {
  out.ok = ok;
  console.log("RESULT " + JSON.stringify(out));
  await browser.close();
  await firefoxBrowser?.close();
}
process.exit(ok ? 0 : 1);
