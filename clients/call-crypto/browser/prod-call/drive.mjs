// SPDX-License-Identifier: AGPL-3.0-or-later
// Two-person call against the DEPLOYED call page (docs/runbooks/call-page-rollout.md, Stage 6 step 8).
// Acts only as a client: two browsers on this Mac and `mj relay token`. Synthetic media.
//
//   PW=<dir of playwright-core> MJ=<mj binary with `relay token`> \
//     node drive.mjs <owner: brave|firefox> <guest: brave|firefox> <out dir>
//   Env: PAGE (default https://call.worldtree.network/call), OBSERVE_SECONDS (observation, default 75),
//   MUTE_SECONDS (longest wait for silence after a mute, default 40),
//   BRAVE_FORWARD=1 (Brave reaches the relay through ./udp-forward.mjs on 127.0.0.1; see that file)
//
// Secrets: tokens and the invite link stay in this process and in the two pages. Everything that is
// printed or saved goes through redact(). Screenshots mask every command and text box.
// Writes <out>/<owner>-owner.json and one mid-call screenshot per side.
import { execFile } from "node:child_process";
import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { OBSERVE, sampleInPage } from "./observe.mjs";
import { forward } from "./udp-forward.mjs";

const { chromium, firefox } = await import(`${process.env.PW}/index.mjs`);
const [ownerKind, guestKind, outDir] = process.argv.slice(2);
const PAGE = process.env.PAGE ?? "https://call.worldtree.network/call";
const MJ = process.env.MJ ?? "mj";
const SECONDS = Number(process.env.OBSERVE_SECONDS ?? 75);
const MUTE_SECONDS = Number(process.env.MUTE_SECONDS ?? 40);
const EVERY = 5000;
const FETCH_LIMIT = 50; // new FETCH streams per sample; three samples in a row stop the call
mkdirSync(outDir, { recursive: true });

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const secrets = new Map(); // value -> replacement
function redact(x) {
  let t = String(x);
  for (const [s, r] of [...secrets].sort((a, b) => b[0].length - a[0].length)) t = t.replaceAll(s, r);
  return t
    .replace(/ey[J][A-Za-z0-9_-]+(\.[A-Za-z0-9_-]+)*/g, "[TOKEN]")
    .replace(/([#&?](?:k|t|jwt|token)=)[^&\s"'<>)]+/g, "$1[SECRET]")
    .replace(/\/call#[^\s"'<>)]+/g, "/call#[SECRET]");
}

const out = { startedAt: new Date().toISOString(), page: PAGE, owner: { engine: ownerKind }, guest: { engine: guestKind }, steps: [], samples: [], log: [] };
const t0 = Date.now();
const step = (name, detail) => {
  const s = { at: Date.now() - t0, name, detail: detail === undefined ? undefined : JSON.parse(redact(JSON.stringify(detail))) };
  out.steps.push(s);
  console.log(`+${(s.at / 1000).toFixed(1)}s ${name} ${s.detail === undefined ? "" : JSON.stringify(s.detail)}`);
};

const RELAY = "media-relay.worldtree.network";
const fwd = process.env.BRAVE_FORWARD === "1" ? await forward(RELAY, 443) : undefined;
out.braveForwarder = fwd ? "127.0.0.1 UDP forwarder; LocalNetworkAccessChecks off in the test profile" : null;
const forwardArgs = fwd ? [`--host-resolver-rules=MAP ${RELAY}:443 127.0.0.1:${fwd.port}`, "--disable-features=LocalNetworkAccessChecks,LocalNetworkAccessChecksWebTransport"] : [];

const browsers = [];
/** A new browser process with a new temporary profile per participant, headless, fake media. */
async function open(who, kind) {
  const b =
    kind === "brave"
      ? await chromium.launch({
          executablePath: "/Applications/Brave Browser.app/Contents/MacOS/Brave Browser",
          headless: true,
          args: ["--use-fake-device-for-media-stream", "--use-fake-ui-for-media-stream", ...forwardArgs],
        })
      : await firefox.launch({
          channel: "moz-firefox",
          headless: true,
          // volume_scale: Firefox's fake microphone is a steady tone; keep it off the Mac's speakers.
          firefoxUserPrefs: { "media.navigator.streams.fake": true, "media.navigator.permission.disabled": true, "media.volume_scale": "0.0" },
        });
  browsers.push(b);
  const ctx = await b.newContext({ viewport: { width: 1000, height: 1500 }, ...(kind === "brave" ? { permissions: ["camera", "microphone"] } : {}) });
  await ctx.addInitScript(OBSERVE);
  const page = await ctx.newPage();
  // Repeated lines are counted, not repeated; paths and track names carry no meaning after the call.
  const say = (type, raw) => {
    const text = redact(raw).replace(/(broadcast|track|instance)=\S+/g, "$1=…").replace(/@ \/call\/assets\/\S+\//, "@ ").replace(/mirror\/\S+/g, "mirror/…").replace(/\b\d+(ms)?\b/g, (d) => (/^(404|06)$/.test(d) ? d : "#")).trim().slice(0, 600);
    const at = Date.now() - t0;
    const seen = out.log.find((l) => l.who === who && l.type === type && l.text === text);
    if (seen) (seen.count++, (seen.last = at));
    else out.log.push({ at, last: at, count: 1, who, type, text });
  };
  page.on("console", async (m) => {
    const at = m.location()?.url ? ` @ ${new URL(m.location().url).pathname}` : "";
    const stacks = m.type() === "error" ? await Promise.all(m.args().map((a) => a.evaluate((e) => (e instanceof Error ? `${e.name}: ${e.message} ${e.stack}` : "")).catch(() => ""))) : [];
    say(`console.${m.type()}`, `${m.text()}${at} ${stacks.filter(Boolean).join(" ")}`);
  });
  page.on("pageerror", (e) => say("pageerror", e?.stack ?? e));
  page.on("crash", () => say("crash", "page crashed"));
  page.on("requestfailed", (r) => say("requestfailed", `${r.url()} ${r.failure()?.errorText}`));
  page.on("response", (r) => {
    if (r.status() >= 400) say("http", `${r.status()} ${r.url()}`);
  });
  out[who].version = b.version();
  out[who].userAgent = await page.evaluate("navigator.userAgent");
  return page;
}

const attr = (page, sel, a) => page.locator(sel).first().getAttribute(a, { timeout: 2000 }).catch(() => null);
const appState = (page) => attr(page, "#app", "data-state");
const statusOf = async (page) => ({ state: await appState(page), code: await attr(page, "#status", "data-code"), text: await page.locator("#status").textContent({ timeout: 2000 }).catch(() => null) });
async function until(fn, ok, ms) {
  const end = Date.now() + ms;
  let v;
  do {
    v = await fn();
    if (ok(v)) return v;
    await sleep(200);
  } while (Date.now() < end);
  return v;
}

/** Runs exactly the command the page shows. The token never reaches a file or this process's output. */
async function mint(command, prefix) {
  const m = /^mj relay token ([A-Za-z0-9_-]{1,64}) ((host|guest)-[A-Za-z0-9_-]{1,64}) --json$/.exec(command.trim());
  if (!m || m[3] !== prefix) throw new Error("the page shows an unexpected command");
  secrets.set(m[1], "[ROOM]");
  secrets.set(m[2], `[${prefix.toUpperCase()}]`);
  const r = await new Promise((resolve) => execFile(MJ, ["relay", "token", m[1], m[2], "--json"], { timeout: 60000 }, (err, stdout, stderr) => resolve({ code: err ? (err.code ?? "error") : 0, stdout, stderr })));
  if (r.code !== 0) throw new Error(`mj relay token failed: exit ${r.code}: ${r.stderr}`);
  const j = JSON.parse(r.stdout);
  secrets.set(j.token, "[TOKEN]");
  if (typeof j.root === "string") secrets.set(j.root.split("/")[1], "[OWNER]");
  step(`mint ${prefix}`, { exit: 0, kind: j.kind ?? null, fields: Object.keys(j).sort(), expiresInSeconds: j.expires - Math.floor(Date.now() / 1000), relayHost: j.relay_host ?? null });
  return { json: r.stdout, label: m[2] };
}

const cspCount = (page) => page.evaluate(() => globalThis[Symbol.for("mjolnir.prodcall")].csp.length);
const shot = async (page, name) => {
  // Playwright's own mask and caret options inject a <style>, which this page's CSP reports. Hide
  // the commands and text boxes through the CSSOM instead, which the policy allows.
  // In Firefox the screenshot itself still injects a <style>, whatever options it is given (tried
  // 2026-12-27 with 161.0.1: viewport or full page, caret, animations, scale; Brave injects none).
  // The page's policy blocks and reports it. So the reports are counted around each screenshot,
  // and a report the screenshot made is recorded as the tool's, not the page's.
  const hide = (v) => page.evaluate((v) => document.querySelectorAll("code, textarea").forEach((e) => (e.style.visibility = v)), v);
  const before = await cspCount(page);
  await hide("hidden");
  await page.screenshot({ path: join(outDir, name), fullPage: true, caret: "initial" });
  await hide("");
  await sleep(300);
  step(`screenshot ${name}`, { cspReportsBefore: before, cspReportsMadeByTheScreenshot: (await cspCount(page)) - before });
};

let failed;
try {
  const host = await open("owner", ownerKind);
  await host.goto(PAGE);
  await host.waitForSelector("#start-call", { timeout: 20000 });
  out.assets = await host.evaluate(() => [...document.querySelectorAll("script[src]")].map((s) => new URL(s.src).pathname));
  await host.click("#start-call");
  const hostMint = await mint(await host.textContent("#owner-mint-cmd"), "host");
  await host.fill("#owner-mint-paste", hostMint.json);
  await host.click("#owner-mint-accept");
  step("owner: Use my admission", await until(() => statusOf(host), (s) => s.state === "owner_ready" || s.code !== "owner_setup", 10000));

  const guestMint = await mint(await host.textContent("#guest-mint-cmd"), "guest");
  await host.fill("#guest-mint-paste", guestMint.json);
  await host.click("#guest-invite-make");
  const link = await host.inputValue("#guest-invite-out");
  if (!link.includes("#")) throw new Error(`no invite link: ${JSON.stringify(await statusOf(host))}`);
  secrets.set(link.slice(link.indexOf("#") + 1), "[INVITE]");
  const k = /[#&]k=([^&]+)/.exec(link)?.[1];
  if (k) secrets.set(k, "[KEY]");
  step("owner: Create invite link", { made: true, status: await statusOf(host) });

  await host.click("#join");
  step("owner: Join call", await until(() => statusOf(host), (s) => !["owner_ready", "connecting"].includes(s.state), 30000));

  const guest = await open("guest", guestKind);
  await guest.goto(link);
  step("guest: opened the link", { ...(await until(() => statusOf(guest), (s) => s.state === "guest_ready", 20000)), addressBarCleared: guest.url() === PAGE });
  await guest.click("#join");
  step("guest: Join call", await until(() => statusOf(guest), (s) => !["guest_ready", "connecting"].includes(s.state), 30000));

  const sides = { owner: host, guest };
  const read = async () => Object.fromEntries(await Promise.all(Object.entries(sides).map(async ([w, p]) => [w, await p.evaluate(sampleInPage)])));
  // Media both ways: pictures painted on the tile (not merely frames accepted by the decoder), the
  // page saying so, and audible remote audio, on each side. A build from before `data-paints`
  // (production at 97c932fb) has no painted count: there the frame counter is all there is.
  const painted = (x) => x.peers.some((p) => (Number.isNaN(p.paints) ? p.frames > 0 : p.paints > 0 && x.peerVideo.includes("peer_video_playing")));
  const first = await until(read, (s) => Object.values(s).every((x) => painted(x) && x.audio.some((a) => a.loudWindows > 0)), 30000);
  step("media seen on both sides", Object.fromEntries(Object.entries(first).map(([w, x]) => [w, { painted: painted(x), paints: x.peers.map((p) => p.paints), frames: x.peers.map((p) => p.frames), peerVideo: x.peerVideo, loudWindows: x.audio.map((a) => a.loudWindows) }])));
  if (!Object.values(first).every(painted)) throw new Error("no painted pictures on both sides within 30 s");

  const begin = Date.now();
  let hot = 0;
  let last = first;
  while (Date.now() - begin < SECONDS * 1000) {
    await sleep(EVERY);
    const s = await read();
    out.samples.push({ at: Date.now() - begin, ...s });
    console.log(`  ${((Date.now() - begin) / 1000).toFixed(0)}s ` + Object.entries(s).map(([w, x]) => `${w}: ${x.state} frames=${x.peers.map((p) => p.frames)} paints=${x.peers.map((p) => p.paints)} video=${x.peerVideo} tracks=${x.peerTracks} canvasDelta=${x.canvas.map((c) => c.delta)} rms=${x.audio.map((a) => a.maxRms)} hz=${x.audio.map((a) => a.peakHz)} streams=${JSON.stringify(x.streams)}`).join(" | "));
    const fetches = Math.max(...Object.keys(s).map((w) => (s[w].streams.Fetch ?? 0) - (last[w].streams.Fetch ?? 0)));
    hot = fetches > FETCH_LIMIT ? hot + 1 : 0;
    last = s;
    if (hot >= 3) {
      step("STOPPED: sustained FETCH walk", { newFetchesInLastSample: fetches });
      break;
    }
    if (out.samples.length === Math.ceil((SECONDS * 1000) / EVERY / 2)) {
      await shot(host, `${ownerKind}-owner-1-owner.png`);
      await shot(guest, `${ownerKind}-owner-2-guest.png`);
    }
  }
  step("observation ended", { seconds: Math.round((Date.now() - begin) / 1000), owner: await statusOf(host), guest: await statusOf(guest) });

  // Attribution, after the pass window: muting one side must silence what the other side plays.
  // The trace is one row per second at the listener: level, pitch, and the audio frames its decoder
  // has put out so far (frames that go on arriving mean media is still being sent or still queued).
  for (const [from, to] of [["owner", "guest"], ["guest", "owner"]]) {
    const at = async () => {
      const x = await sides[to].evaluate(sampleInPage);
      return { loud: x.audio.reduce((n, a) => n + a.loudWindows, 0), frozen: x.audio.reduce((n, a) => n + a.frozenWindows, 0), context: x.audio.map((a) => a.context).join(), rms: Math.max(0, ...x.audio.map((a) => a.maxRms)), hz: x.audio.map((a) => a.peakHz).join(), decoded: x.decoders.AudioDecoder?.outputs ?? null };
    };
    await sides[from].click("#toggle-mic");
    const clicked = Date.now();
    const code = await attr(sides[from], "#audio-state", "data-code");
    const trace = [{ ms: 0, ...(await at()) }];
    let lastSound = 0;
    while (Date.now() - clicked < MUTE_SECONDS * 1000 && Date.now() - clicked - lastSound < 8000) {
      await sleep(1000);
      const x = { ms: Date.now() - clicked, ...(await at()) };
      trace.push(x);
      if (x.loud > 0) lastSound = x.ms;
    }
    const silent = Date.now() - clicked - lastSound >= 8000;
    await sides[from].click("#toggle-mic");
    const back = Date.now();
    await at();
    const again = await until(at, (x) => x.loud > 0, 30000);
    out.muteTraces = { ...out.muteTraces, [`${from} muted, heard by ${to}`]: trace };
    const first = trace[1], end = trace.at(-1);
    step(`mute check: ${from} microphone, heard by ${to}`, { pageSaysAfterMute: code, wentSilent: silent, lastSoundMsAfterMute: lastSound, decodedAtClick: trace[0].decoded, decodedAt1s: first?.decoded, decodedAtEnd: end.decoded, soundAgainMsAfterUnmute: again.loud > 0 ? Date.now() - back : null });
  }
  // What a viewer is told when the other person's camera goes off and comes back (mjolnir-rurh.5.3).
  // `data-video` on the person's line: peer_video_playing, peer_video_off, peer_video_waiting, peer_video_stalled.
  for (const [from, to] of [["owner", "guest"], ["guest", "owner"]]) {
    const seen = async () => ({ video: await attr(sides[to], "#peer-states li", "data-video"), line: await sides[to].locator("#peer-states li").first().textContent({ timeout: 2000 }).catch(() => null), tile: await attr(sides[to], "#stage figure", "data-video") });
    const before = await until(seen, (x) => x.video === "peer_video_playing", 15000);
    await sides[from].click("#toggle-camera");
    const clicked = Date.now();
    const off = await until(seen, (x) => x.video === "peer_video_off", 20000);
    const offMs = Date.now() - clicked;
    await sides[from].click("#toggle-camera");
    const back = Date.now();
    const on = await until(seen, (x) => x.video === "peer_video_playing", 30000);
    step(`camera check: ${from} camera off and on, as told to ${to}`, { before: before.video, afterOff: off.video, offMs, tileAfterOff: off.tile, saysNoVideo: /No video/.test(off.line ?? ""), saysPlayingWhileOff: /Video playing/.test(off.line ?? ""), afterOn: on.video, onMs: Date.now() - back });
  }
  out.final = await read();
  await guest.click("#leave");
  step("guest: Leave", await until(() => statusOf(guest), (s) => s.state === "left", 10000));
  await host.click("#leave");
  step("owner: Leave", await until(() => statusOf(host), (s) => s.state === "left", 10000));
} catch (e) {
  failed = redact(e?.stack ?? e);
  step("DRIVER ERROR", failed);
} finally {
  for (const b of browsers) await b.close().catch(() => {});
  if (fwd) (out.forwarderDatagrams = { ...fwd.counts }), fwd.close();
}
out.error = failed;
out.endedAt = new Date().toISOString();
const text = redact(JSON.stringify(out, null, 1));
for (const s of secrets.keys()) if (text.includes(s)) throw new Error("refusing to write: a secret survived redaction");
writeFileSync(join(outDir, `${ownerKind}-owner.json`), text + "\n");
console.log(`log lines: ${out.log.length}`);
for (const l of out.log.slice(0, 60)) console.log(`  +${(l.at / 1000).toFixed(1)}s x${l.count} ${l.who} ${l.type}: ${l.text.slice(0, 200)}`);
process.exit(failed ? 1 : 0);
