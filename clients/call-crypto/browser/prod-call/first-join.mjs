// SPDX-License-Identifier: AGPL-3.0-or-later
// Reconnect after a first join that never connected (bead mjolnir-hqdn; review 2026-12-27, finding 4).
// One person, one short call, synthetic media. Acts only as a client, like drive.mjs.
//
//   PW=<dir of playwright-core> MJ=<mj binary with `relay token`> PAGE=<call page URL> \
//     node first-join.mjs <brave|firefox> <out dir>
//
// The browser's first FAIL (default 1) WebTransport sessions are refused before anything is sent:
// the constructor throws, as it does for a blocked address. Expected: the page says there is no
// connection and names the Reconnect button; nothing else dials on its own; pressing Reconnect
// dials again and the call connects, with the person's own camera published. Before the fix the
// button did nothing in this state and Leave was the only way out.
//
// Secrets: the token stays in this process and in the page. Everything that is printed or saved
// goes through redact().
import { execFile } from "node:child_process";
import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";

const { chromium, firefox } = await import(`${process.env.PW}/index.mjs`);
const [kind, outDir] = process.argv.slice(2);
if (!["brave", "firefox"].includes(kind) || !outDir) throw new Error("usage: first-join.mjs <brave|firefox> <out dir>");
const PAGE = process.env.PAGE ?? "https://call.worldtree.network/call";
const MJ = process.env.MJ ?? "mj";
const FAIL = Number(process.env.FAIL ?? 1);
mkdirSync(outDir, { recursive: true });
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

const secrets = new Map();
function redact(x) {
  let t = String(x);
  for (const [s, r] of [...secrets].sort((a, b) => b[0].length - a[0].length)) t = t.replaceAll(s, r);
  return t
    .replace(/ey[J][A-Za-z0-9_-]+(\.[A-Za-z0-9_-]+)*/g, "[TOKEN]")
    .replace(/([#&?](?:k|t|jwt|token)=)[^&\s"'<>)]+/g, "$1[SECRET]")
    .replace(/\/call#[^\s"'<>)]+/g, "/call#[SECRET]");
}
const out = { startedAt: new Date().toISOString(), page: PAGE, failedDials: FAIL, person: { engine: kind }, steps: [], console: [] };
const t0 = Date.now();
const step = (name, detail) => {
  const s = { at: Date.now() - t0, name, detail: detail === undefined ? undefined : JSON.parse(redact(JSON.stringify(detail))) };
  out.steps.push(s);
  console.log(`+${(s.at / 1000).toFixed(1)}s ${name} ${s.detail === undefined ? "" : JSON.stringify(s.detail)}`);
};

// The first FAIL sessions never open.
const REFUSE = `(() => {
  const N = WebTransport;
  const D = (globalThis[Symbol.for("mjolnir.dials")] = { refused: 0, opened: 0, left: ${FAIL} });
  globalThis.WebTransport = new Proxy(N, { construct(t, args, nt) {
    if (D.left > 0) { D.left--; D.refused++; throw new DOMException("refused by the test", "NetworkError"); }
    D.opened++;
    return Reflect.construct(t, args, nt);
  } });
})();`;

const browsers = [];
async function open(who, kind, scripts) {
  const b =
    kind === "brave"
      ? await chromium.launch({ executablePath: "/Applications/Brave Browser.app/Contents/MacOS/Brave Browser", headless: true, args: ["--use-fake-device-for-media-stream", "--use-fake-ui-for-media-stream"] })
      : await firefox.launch({ channel: "moz-firefox", headless: true, firefoxUserPrefs: { "media.navigator.streams.fake": true, "media.navigator.permission.disabled": true, "media.volume_scale": "0.0" } });
  browsers.push(b);
  const ctx = await b.newContext({ viewport: { width: 1000, height: 1500 }, ...(kind === "brave" ? { permissions: ["camera", "microphone"] } : {}) });
  for (const s of scripts) await ctx.addInitScript(s);
  const page = await ctx.newPage();
  page.on("console", (m) => {
    if (!/^call: /.test(m.text())) return;
    const text = redact(m.text());
    const seen = out.console.find((l) => l.who === who && l.text === text);
    if (seen) seen.count++;
    else out.console.push({ at: Date.now() - t0, who, text, count: 1 });
  });
  out[who].version = b.version();
  return page;
}
const attr = (page, sel, a) => page.locator(sel).first().getAttribute(a, { timeout: 2000 }).catch(() => null);
async function until(fn, ok, ms, every = 200) {
  const end = Date.now() + ms;
  let v;
  do {
    v = await fn();
    if (ok(v)) return v;
    await sleep(every);
  } while (Date.now() < end);
  return v;
}
async function mint(command, prefix) {
  const m = /^mj relay token ([A-Za-z0-9_-]{1,64}) ((host|guest)-[A-Za-z0-9_-]{1,64}) --json$/.exec(command.trim());
  if (!m || m[3] !== prefix) throw new Error("the page shows an unexpected command");
  secrets.set(m[1], "[ROOM]");
  secrets.set(m[2], `[${prefix.toUpperCase()}]`);
  const r = await new Promise((resolve) => execFile(MJ, ["relay", "token", m[1], m[2], "--json"], { timeout: 60000 }, (err, stdout) => resolve({ ok: !err, stdout })));
  if (!r.ok) throw new Error("mj relay token failed");
  const j = JSON.parse(r.stdout);
  secrets.set(j.token, "[TOKEN]");
  if (typeof j.root === "string") secrets.set(j.root.split("/")[1], "[OWNER]");
  return r.stdout;
}

const dials = (page) => page.evaluate(() => { const d = globalThis[Symbol.for("mjolnir.dials")]; return { refused: d.refused, opened: d.opened }; });
const says = async (page) => ({ state: await attr(page, "#app", "data-state"), status: await attr(page, "#status", "data-code"), text: await page.locator("#status").first().textContent({ timeout: 2000 }).catch(() => null), video: await attr(page, "#video-state", "data-code"), ...(await dials(page)) });

let failed;
const checks = {};
try {
  const page = await open("person", kind, [REFUSE]);
  await page.goto(PAGE);
  await page.waitForSelector("#start-call", { timeout: 20000 });
  await page.click("#start-call");
  await page.fill("#owner-mint-paste", await mint(await page.textContent("#owner-mint-cmd"), "host"));
  await page.click("#owner-mint-accept");
  await page.waitForSelector("#join", { timeout: 20000 });
  await page.click("#join");
  const first = await until(() => says(page), (x) => x.status === "reconnect_failed", 30000);
  step("first join", first);
  checks.saidNoConnection = first.status === "reconnect_failed" && /Reconnect/.test(first.text ?? "");
  checks.firstDialRefused = first.refused === FAIL && first.opened === 0;
  checks.reconnectOffered = await page.locator("#reconnect").isVisible();
  checks.leaveOffered = await page.locator("#leave").isVisible();
  // Nothing dials on its own while the person has not pressed anything.
  await sleep(4000);
  const idle = await says(page);
  step("4 s later, nothing pressed", idle);
  checks.noDialOnItsOwn = idle.refused === FAIL && idle.opened === 0 && idle.status === "reconnect_failed";
  for (let i = 1; i < FAIL; i++) {
    await page.click("#reconnect");
    await sleep(1500);
  }
  await page.click("#reconnect");
  const pressed = Date.now();
  const second = await until(() => says(page), (x) => x.state === "connected" && x.video === "video_live", 30000);
  step("after Reconnect", { ...second, msToConnected: Date.now() - pressed });
  checks.dialedAgain = second.opened >= 1;
  checks.connected = second.state === "connected";
  checks.publishing = second.video === "video_live";
  await sleep(3000);
  const later = await says(page);
  step("3 s later", later);
  checks.stayedConnected = later.state === "connected" && later.opened === second.opened;
  await page.click("#leave").catch(() => {});
} catch (e) {
  failed = redact(e?.stack ?? e);
  step("DRIVER ERROR", failed);
} finally {
  for (const b of browsers) await b.close().catch(() => {});
}
out.checks = checks;
out.pass = !failed && Object.keys(checks).length > 0 && Object.values(checks).every(Boolean);
out.error = failed;
const text = redact(JSON.stringify(out, null, 1));
for (const s of secrets.keys()) if (text.includes(s)) throw new Error("refusing to write: a secret survived redaction");
writeFileSync(join(outDir, `first-join-${kind}.json`), text + "\n");
console.log(JSON.stringify({ person: kind, pass: out.pass, checks }));
process.exit(out.pass ? 0 : 1);
