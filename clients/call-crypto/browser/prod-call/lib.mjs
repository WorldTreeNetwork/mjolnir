// SPDX-License-Identifier: AGPL-3.0-or-later
// Shared by the prod-call drivers written for the second repair (mute-retry.mjs, playback.mjs,
// sender-lines.mjs, gate-overlap.mjs). Test-only. Acts as a client: browsers on this Mac and
// `mj relay token`.
//
// Secrets: tokens, the invite link, the room and the people's labels stay in this process and in
// the pages. Everything printed or saved goes through redact(), and finish() refuses to write a
// file in which a known secret survived.
import { execFile } from "node:child_process";
import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";

export const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
export const PAGE = process.env.PAGE ?? "https://call.worldtree.network/call";
const MJ = process.env.MJ ?? "mj";

export async function until(fn, ok, ms, every = 200) {
  const end = Date.now() + ms;
  let v;
  do {
    v = await fn();
    if (ok(v)) return v;
    await sleep(every);
  } while (Date.now() < end);
  return v;
}
export const attr = (page, sel, a) => page.locator(sel).first().getAttribute(a, { timeout: 2000 }).catch(() => null);
export const textOf = (page, sel) => page.locator(sel).first().textContent({ timeout: 2000 }).catch(() => null);

/** One driver run: its record, its browsers and its secrets. */
export async function run(name, outDir, meta = {}) {
  const { chromium, firefox } = await import(`${process.env.PW}/index.mjs`);
  mkdirSync(outDir, { recursive: true });
  const secrets = new Map();
  const redact = (x) => {
    let t = String(x);
    for (const [s, r] of [...secrets].sort((a, b) => b[0].length - a[0].length)) t = t.replaceAll(s, r);
    return t
      .replace(/ey[J][A-Za-z0-9_-]+(\.[A-Za-z0-9_-]+)*/g, "[TOKEN]")
      .replace(/([#&?](?:k|t|jwt|token)=)[^&\s"'<>)]+/g, "$1[SECRET]")
      .replace(/\/call#[^\s"'<>)]+/g, "/call#[SECRET]");
  };
  const out = { startedAt: new Date().toISOString(), page: PAGE, ...meta, people: {}, steps: [], console: [] };
  const t0 = Date.now();
  const step = (title, detail) => {
    const s = { at: Date.now() - t0, name: title, detail: detail === undefined ? undefined : JSON.parse(redact(JSON.stringify(detail))) };
    out.steps.push(s);
    console.log(`+${(s.at / 1000).toFixed(1)}s ${title} ${s.detail === undefined ? "" : JSON.stringify(s.detail)}`);
  };
  const browsers = [];
  /** A page in a fresh browser. `scripts` run before any page script. Console lines starting `call: ` are kept. */
  async function open(who, kind, scripts = [], opts = {}) {
    const b =
      kind === "brave"
        ? await chromium.launch({ executablePath: "/Applications/Brave Browser.app/Contents/MacOS/Brave Browser", headless: true, args: ["--use-fake-device-for-media-stream", "--use-fake-ui-for-media-stream", ...(opts.args ?? [])] })
        : await firefox.launch({ channel: "moz-firefox", headless: true, firefoxUserPrefs: { "media.navigator.streams.fake": true, "media.navigator.permission.disabled": true, "media.volume_scale": "0.0", ...(opts.prefs ?? {}) } });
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
    page.on("pageerror", (e) => out.console.push({ at: Date.now() - t0, who, text: redact(`pageerror: ${e?.name}: ${e?.message}`), count: 1 }));
    out.people[who] = { engine: kind, version: b.version() };
    return page;
  }
  async function mint(command, prefix) {
    const m = /^mj relay token ([A-Za-z0-9_-]{1,64}) ((host|guest)-[A-Za-z0-9_-]{1,64}) --json$/.exec(String(command).trim());
    if (!m || m[3] !== prefix) throw new Error("the page shows an unexpected command");
    secrets.set(m[1], "[ROOM]");
    secrets.set(m[2], `[${prefix.toUpperCase()}]`);
    let r;
    // The network on this machine drops now and then: one more try before giving up.
    for (let i = 0; i < 2; i++) {
      r = await new Promise((resolve) => execFile(MJ, ["relay", "token", m[1], m[2], "--json"], { timeout: 60000 }, (err, stdout) => resolve({ ok: !err, stdout })));
      if (r.ok) break;
      await sleep(2000);
    }
    if (!r.ok) throw new Error("mj relay token failed");
    const j = JSON.parse(r.stdout);
    secrets.set(j.token, "[TOKEN]");
    if (typeof j.root === "string") secrets.set(j.root.split("/")[1], "[OWNER]");
    return r.stdout;
  }
  /** The owner's steps up to (not including) Join. Returns the invite link when `invite`. */
  async function ownerReady(page, { invite = true } = {}) {
    await page.goto(PAGE);
    await page.waitForSelector("#start-call", { timeout: 20000 });
    await page.click("#start-call");
    await page.fill("#owner-mint-paste", await mint(await page.textContent("#owner-mint-cmd"), "host"));
    await page.click("#owner-mint-accept");
    if (!invite) {
      await page.waitForSelector("#join", { timeout: 20000 });
      return undefined;
    }
    await page.fill("#guest-mint-paste", await mint(await page.textContent("#guest-mint-cmd"), "guest"));
    await page.click("#guest-invite-make");
    const link = await page.inputValue("#guest-invite-out");
    if (!link.includes("#")) throw new Error("no invite link");
    secrets.set(link.slice(link.indexOf("#") + 1), "[INVITE]");
    const k = /[#&]k=([^&]+)/.exec(link)?.[1];
    if (k) secrets.set(k, "[KEY]");
    return link;
  }
  async function guestJoin(page, link) {
    await page.goto(link);
    await until(() => attr(page, "#app", "data-state"), (s) => s === "guest_ready", 20000);
    await page.click("#join");
    return until(() => attr(page, "#app", "data-state"), (s) => s === "connected", 30000);
  }
  const checks = {};
  let failed;
  return {
    out,
    checks,
    step,
    redact,
    open,
    mint,
    ownerReady,
    guestJoin,
    fail(e) {
      failed = redact(e?.stack ?? e);
      step("DRIVER ERROR", failed);
    },
    async close() {
      for (const b of browsers) await b.close().catch(() => {});
    },
    /** Writes `<name>.json` and returns whether every check held. */
    finish(file) {
      out.checks = checks;
      out.pass = !failed && Object.keys(checks).length > 0 && Object.values(checks).every(Boolean);
      out.error = failed;
      const text = redact(JSON.stringify(out, null, 1));
      for (const s of secrets.keys()) if (text.includes(s)) throw new Error("refusing to write: a secret survived redaction");
      writeFileSync(join(outDir, file ?? `${name}.json`), text + "\n");
      console.log(JSON.stringify({ name, ...meta, pass: out.pass, failedChecks: Object.entries(checks).filter(([, v]) => !v).map(([k]) => k), checks }));
      return out.pass;
    },
  };
}

// ---------- what a page under test is made to do, and what is counted ----------
/**
 * How a page's WebTransport sessions open, and what is counted about them. `refuse`: this many
 * constructions throw, as for a blocked address. `hold`: every session's `ready` waits for
 * release() (all of them: the pinned library opens a second one after 500 ms).
 *
 * A construction is not a join: the pinned library (net/src/connection/connect.ts) opens a second
 * session when the first is still opening after 500 ms, sets up MoQ on the winner only and closes
 * the loser. So three things are counted apart:
 *   dials    constructions begun while no other was still opening: one per dial of the page;
 *   hedges   constructions begun while another was still opening: the library's race;
 *   ready    sessions that were established; open() is how many of those are not closed now.
 */
export const DIAL = (refuse, hold) => `(() => {
  const N = WebTransport;
  let open;
  const gate = ${hold} ? new Promise((r) => (open = r)) : Promise.resolve();
  const D = (globalThis[Symbol.for("mjolnir.dials")] = { refused: 0, constructed: 0, dials: 0, hedges: 0, ready: 0, opening: 0, sessions: [], left: ${refuse},
    release() { open?.(); }, open() { return this.sessions.filter((s) => s.ready && !s.closed).length; } });
  globalThis.WebTransport = new Proxy(N, { construct(t, args, nt) {
    if (D.opening > 0) D.hedges++; else D.dials++;
    if (D.left > 0) { D.left--; D.refused++; throw new DOMException("refused by the test", "NetworkError"); }
    D.constructed++;
    const wt = Reflect.construct(t, args, nt);
    const s = { ready: false, closed: false };
    D.sessions.push(s);
    D.opening++;
    const ready = gate.then(() => wt.ready);
    ready.then(() => { s.ready = true; D.ready++; D.opening--; }, () => { D.opening--; });
    wt.closed.then(() => (s.closed = true), () => (s.closed = true));
    return new Proxy(wt, { get(o, k) { if (k === "ready") return ready; const v = o[k]; return typeof v === "function" ? v.bind(o) : v; } });
  } });
})();`;
// Every request for a device, and every track the page was given.
export const DEVICES = `(() => {
  const V = (globalThis[Symbol.for("mjolnir.devices")] = { asked: { video: 0, audio: 0, screen: 0 }, tracks: [],
    live() { const n = { video: 0, audio: 0 }; for (const t of this.tracks) if (t.readyState === "live") n[t.kind]++; return n; } });
  const md = navigator.mediaDevices;
  if (!md) return;
  const gum = md.getUserMedia.bind(md);
  md.getUserMedia = async (c) => {
    if (c && c.video) V.asked.video++;
    if (c && c.audio) V.asked.audio++;
    const s = await gum(c);
    V.tracks.push(...s.getTracks());
    return s;
  };
})();`;

