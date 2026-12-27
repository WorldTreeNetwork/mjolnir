// SPDX-License-Identifier: AGPL-3.0-or-later
// What a VIEWER is told when the other person's video does not start, and when it does not decode
// (review 2026-12-27, findings 1 and 5; the review's "minimal browser test for the failure display").
// Two people, one short call, synthetic media. Acts only as a client, like drive.mjs.
//
//   PW=<dir of playwright-core> MJ=<mj binary with `relay token`> PAGE=<call page URL> \
//     node trouble.mjs <viewer: brave|firefox> <sender: brave|firefox> <start|nodecode> <out dir>
//
//   start     The viewer's browser keeps back the relay's reply on the SUBSCRIBE stream of the
//             sender's video track, so its SUBSCRIBE_START is never processed, while the track's
//             TRACK_INFO and its groups arrive as usual on their own streams. That is the state
//             the reader calls `starting`, and gives up on after its wait (`Refused:start`).
//             In moq-lite-06 a subscription opens a TRACK stream and a SUBSCRIBE stream; the
//             first byte the page writes names the kind, and only SUBSCRIBE replies are held.
//             Track names are opaque on the wire, so the video stream is found by order: replies
//             are let go one at a time until the person's list of tracks is read; of the
//             SUBSCRIBE streams opened next, in the order of that list, the one for `video` stays
//             held. The driver then checks on the page that video alone has not started, and
//             stops with no conclusion if that is not so.
//             Expected: no "Video playing." and no trouble for the first wait; then the reader
//             reports `track_failed ... reason=Refused:start next=resubscribe`, one console line,
//             and the person's line says their video is reconnecting. The replacement subscription
//             is held too, for HOLD_SECONDS after the failure: the line must stay, and nothing may
//             be called playing. On release the line must clear, and only after new pictures were
//             painted on the tile (the driver also measures the canvas itself changing).
//   nodecode  The viewer's VideoDecoder decodes and never hands a picture on. Frames are accepted
//             (the old counter grows) and nothing is painted.
//             Expected: never "Video playing."; the painted count stays 0.
//
// Secrets: tokens and the invite link stay in this process and in the two pages. Everything that
// is printed or saved goes through redact().
import { execFile } from "node:child_process";
import { mkdirSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { OBSERVE, sampleInPage } from "./observe.mjs";

const { chromium, firefox } = await import(`${process.env.PW}/index.mjs`);
const [viewerKind, senderKind, mode, outDir] = process.argv.slice(2);
if (!["start", "nodecode"].includes(mode) || !outDir) throw new Error("usage: trouble.mjs <viewer> <sender> <start|nodecode> <out dir>");
const PAGE = process.env.PAGE ?? "https://call.worldtree.network/call";
const MJ = process.env.MJ ?? "mj";
const HOLD_SECONDS = Number(process.env.HOLD_SECONDS ?? 12);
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
const out = { startedAt: new Date().toISOString(), page: PAGE, mode, viewer: { engine: viewerKind }, sender: { engine: senderKind }, steps: [], series: [], console: [] };
const t0 = Date.now();
const step = (name, detail) => {
  const s = { at: Date.now() - t0, name, detail: detail === undefined ? undefined : JSON.parse(redact(JSON.stringify(detail))) };
  out.steps.push(s);
  console.log(`+${(s.at / 1000).toFixed(1)}s ${name} ${s.detail === undefined ? "" : JSON.stringify(s.detail)}`);
};

// The reply side of every SUBSCRIBE stream opened while `armed` is kept back until it is let go.
// In moq-lite-06 the reply to a SUBSCRIBE is SUBSCRIBE_START; TRACK_INFO and the groups travel on
// other streams. The kind of a stream is the first byte written on it (lite/stream.ts `StreamId`).
const HOLD = `(() => {
  const SUBSCRIBE = 2;
  const H = (globalThis[Symbol.for("mjolnir.hold")] = {
    armed: true,
    kinds: {}, // first byte -> how many streams
    gates: [], // one per held stream, in the order their SUBSCRIBE was written; undefined once let go
    get held() { return this.gates.length; },
    pending() { return this.gates.flatMap((g, i) => (g ? [i] : [])); },
    let(i) { const g = this.gates[i]; if (g) { this.gates[i] = undefined; g(); } },
    letOldest() { const i = this.gates.findIndex(Boolean); if (i >= 0) this.let(i); return i; },
    letAllBut(keep) { for (const i of this.pending()) if (i !== keep) this.let(i); },
    open() { this.armed = false; for (const i of this.pending()) this.let(i); },
  });
  const passing = (t) => new Proxy(t, { get(o, k) { const v = o[k]; return typeof v === "function" ? v.bind(o) : v; } });
  const create = WebTransport.prototype.createBidirectionalStream;
  WebTransport.prototype.createBidirectionalStream = async function (...a) {
    const s = await create.apply(this, a);
    let kind;
    let gate;
    let said;
    const known = new Promise((r) => (said = r));
    const first = (chunk) => {
      if (kind !== undefined || !chunk || !chunk.length) return;
      kind = chunk[0];
      H.kinds[kind] = (H.kinds[kind] ?? 0) + 1;
      if (kind === SUBSCRIBE && H.armed) gate = new Promise((r) => H.gates.push(r));
      said();
    };
    const writable = new Proxy(s.writable, { get(o, k) {
      if (k !== "getWriter") { const v = o[k]; return typeof v === "function" ? v.bind(o) : v; }
      return (...x) => {
        const w = o.getWriter(...x);
        return new Proxy(w, { get(wo, wk) {
          if (wk === "write") return (chunk) => (first(chunk), wo.write(chunk));
          const v = wo[wk];
          return typeof v === "function" ? v.bind(wo) : v;
        } });
      };
    } });
    const reader = s.readable.getReader();
    const readable = new ReadableStream({
      async pull(c) {
        await known;
        if (gate) await gate;
        try {
          const { done, value } = await reader.read();
          if (done) c.close();
          else c.enqueue(value);
        } catch (e) {
          c.error(e);
        }
      },
      cancel(r) {
        return reader.cancel(r);
      },
    });
    return new Proxy(s, { get(t, k) { if (k === "readable") return readable; if (k === "writable") return writable; const v = t[k]; return typeof v === "function" ? v.bind(t) : v; } });
  };
})();`;
// Decodes for real and keeps every picture from the page.
const NODECODE = `(() => { const N = VideoDecoder; globalThis.VideoDecoder = new Proxy(N, { construct(t, args, nt) {
  const init = args[0];
  return Reflect.construct(t, [{ output: (f) => f.close(), error: (e) => init.error(e) }], nt);
} }); })();`;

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

/** What the viewer's page says about the sender, plus the driver's own look at the canvas. */
const look = (page) =>
  page.evaluate(() => {
    const held = globalThis[Symbol.for("mjolnir.hold")]?.pending().length ?? null;
    const line = document.querySelector("#peer-states li");
    const row = document.querySelector("#peers li");
    const c = document.querySelector("#stage canvas");
    let delta = null;
    if (c && c.width && c.height) {
      const small = (c.__small ??= Object.assign(document.createElement("canvas"), { width: 32, height: 32 }));
      const g = small.getContext("2d", { willReadFrequently: true });
      g.drawImage(c, 0, 0, 32, 32);
      const px = g.getImageData(0, 0, 32, 32).data;
      if (c.__px) {
        let d = 0;
        for (let i = 0; i < px.length; i++) d += Math.abs(px[i] - c.__px[i]);
        delta = Number((d / px.length).toFixed(2));
      }
      c.__px = px;
    }
    return {
      video: line?.dataset.video ?? null,
      tracks: line?.dataset.tracks ?? null,
      text: line?.textContent ?? null,
      paints: Number(row?.dataset.paints ?? NaN),
      frames: Number(row?.dataset.frames ?? NaN),
      visible: row?.dataset.visible ?? null,
      trackState: row?.dataset.trackState ?? null,
      canvasDelta: delta,
      held,
    };
  });

let failed;
const checks = {};
try {
  const sender = await open("sender", senderKind, [OBSERVE]);
  await sender.goto(PAGE);
  await sender.waitForSelector("#start-call", { timeout: 20000 });
  await sender.click("#start-call");
  await sender.fill("#owner-mint-paste", await mint(await sender.textContent("#owner-mint-cmd"), "host"));
  await sender.click("#owner-mint-accept");
  await sender.fill("#guest-mint-paste", await mint(await sender.textContent("#guest-mint-cmd"), "guest"));
  await sender.click("#guest-invite-make");
  const link = await sender.inputValue("#guest-invite-out");
  if (!link.includes("#")) throw new Error("no invite link");
  secrets.set(link.slice(link.indexOf("#") + 1), "[INVITE]");
  const k = /[#&]k=([^&]+)/.exec(link)?.[1];
  if (k) secrets.set(k, "[KEY]");
  await sender.click("#join");
  await until(() => attr(sender, "#app", "data-state"), (s) => s === "connected", 30000);
  step("sender joined", { state: await attr(sender, "#app", "data-state"), video: await attr(sender, "#video-state", "data-code") });

  const viewer = await open("viewer", viewerKind, [OBSERVE, mode === "start" ? HOLD : NODECODE]);
  await viewer.goto(link);
  await until(() => attr(viewer, "#app", "data-state"), (s) => s === "guest_ready", 20000);
  await viewer.click("#join");
  const joined = Date.now();
  let isolated;
  if (mode === "start") {
    // Every reply is held. Let them go one at a time, oldest first, until the page lists the
    // person's tracks: from then on the held streams are the subscriptions of those tracks.
    const hold = () => viewer.evaluate(() => ({ pending: globalThis[Symbol.for("mjolnir.hold")].pending(), trackState: document.querySelector("#peers li")?.dataset.trackState ?? "" }));
    let h = await hold();
    let letGo = 0;
    for (const end = Date.now() + 40000; Date.now() < end && h.trackState === ""; h = await hold()) {
      if (h.pending.length > 0) letGo += (await viewer.evaluate(() => globalThis[Symbol.for("mjolnir.hold")].letOldest())) >= 0 ? 1 : 0;
      await sleep(60);
    }
    const names = h.trackState.split(" ").filter(Boolean).map((x) => x.split(":")[0]);
    if (!names.includes("video")) throw new Error(`the viewer never listed a video track (${h.trackState})`);
    // The person publishes a camera and a microphone: exactly these three tracks, or the order the
    // held streams are told apart by means something else (review of the repair, P2).
    checks.theThreeExpectedTracks = [...names].sort().join(",") === "audio,catalog.json,video";
    if (!checks.theThreeExpectedTracks) throw new Error(`expected the tracks audio, catalog.json and video, the viewer lists ${names.join(", ")}; nothing is concluded`);
    // One SUBSCRIBE per listed track, written in the order of the list.
    h = await until(hold, (x) => x.pending.length >= names.length, 5000, 50);
    if (h.pending.length !== names.length) throw new Error(`could not tell the subscriptions apart: ${h.pending.length} held SUBSCRIBE streams for ${names.length} tracks`);
    const keep = h.pending[names.indexOf("video")];
    await viewer.evaluate((keep) => globalThis[Symbol.for("mjolnir.hold")].letAllBut(keep), keep);
    const read = async () => Object.fromEntries((await hold()).trackState.split(" ").filter(Boolean).map((x) => x.split(":")));
    const phases = await until(read, (p) => Object.entries(p).every(([n, ph]) => (n === "video" ? ph === "starting" : ph === "reading")), 8000, 100);
    isolated = Object.entries(phases).every(([n, ph]) => (n === "video" ? ph === "starting" : ph === "reading"));
    step("viewer: the video SUBSCRIBE reply is held, the others let go", { repliesLetGoBeforeTheTrackList: letGo, tracks: names, phases, isolated, streamKinds: await viewer.evaluate(() => globalThis[Symbol.for("mjolnir.hold")].kinds) });
    if (!isolated) throw new Error("could not isolate the video subscription; nothing is concluded");
  }
  await until(() => attr(viewer, "#app", "data-state"), (s) => s === "connected", 30000);
  step("viewer joined", { state: await attr(viewer, "#app", "data-state") });
  const record = async (phase) => {
    const x = { at: Date.now() - t0, phase, ...(await look(viewer)) };
    out.series.push(x);
    return x;
  };

  if (mode === "nodecode") {
    // Frames must be seen arriving, or the check proves nothing.
    const arriving = await until(() => record("arriving"), (x) => x.frames > 30, 30000, 500);
    step("viewer: frames accepted by the decoder", { frames: arriving.frames, paints: arriving.paints, says: arriving.video });
    const begin = Date.now();
    while (Date.now() - begin < 15000) {
      await sleep(500);
      await record("watch");
    }
    const watched = out.series.filter((x) => x.phase === "watch");
    const decoded = (await viewer.evaluate(sampleInPage)).decoders.VideoDecoder;
    checks.framesGrew = watched.at(-1).frames > watched[0].frames + 100;
    checks.neverSaidPlaying = out.series.every((x) => x.video !== "peer_video_playing" && !/Video playing/.test(x.text ?? ""));
    // A sample from before the person's row exists has no count at all.
    checks.noPaintCounted = watched.every((x) => x.paints === 0) && out.series.every((x) => !(x.paints > 0));
    checks.canvasNeverChanged = watched.every((x) => x.canvasDelta === null || x.canvasDelta === 0);
    checks.saidWaiting = watched.every((x) => x.video === "peer_video_waiting");
    step("viewer: 15 s with a decoder that hands no picture on", { framesFrom: watched[0].frames, framesTo: watched.at(-1).frames, paints: watched.at(-1).paints, says: [...new Set(watched.map((x) => x.video))], decoderOutputsSwallowed: decoded?.outputs ?? null, tile: await attr(viewer, "#stage figure", "data-video") });
  } else {
    const on = joined;
    // Until the reader gives up on the first subscription (its wait for START, 10 s).
    const trouble = await until(() => record("first wait"), (x) => (x.tracks ?? "") !== "", 40000, 250);
    const failedAt = Date.now();
    const firstWait = out.series.filter((x) => x.phase === "first wait");
    step("viewer: the reader reported the failure", { msAfterJoin: failedAt - on, tracks: trouble.tracks, says: trouble.video, text: trouble.text, trackState: trouble.trackState, streamsHeld: trouble.held });
    checks.troubleShown = trouble.tracks === "video:peer_track_reconnecting";
    checks.troubleTextNamesVideo = /Reconnecting this person's video/.test(trouble.text ?? "");
    checks.firstWaitNeverPlaying = firstWait.every((x) => x.video !== "peer_video_playing");
    checks.failureAfterStartWait = failedAt - on >= 9000;
    checks.firstWaitNoTrouble = firstWait.slice(0, -1).every((x) => (x.tracks ?? "") === "");
    checks.firstWaitSaidWaiting = firstWait.some((x) => x.video === "peer_video_waiting");
    // The person's row is there from the first sample that lists their tracks; from then on a
    // sample without it would read as "no trouble" and prove nothing.
    const hasRow = (x) => typeof x.tracks === "string" && /(^| )video:/.test(x.trackState ?? "");
    checks.firstWaitNothingPainted = firstWait.filter(hasRow).length > 0 && firstWait.filter(hasRow).every((x) => x.paints === 0);
    // The replacement subscription is open and held as well: nothing may clear, nothing may play.
    while (Date.now() - failedAt < HOLD_SECONDS * 1000) {
      await sleep(250);
      await record("held");
    }
    const held = out.series.filter((x) => x.phase === "held");
    checks.heldTroubleNeverCleared = held.every((x) => /(^| )video:peer_track_/.test(x.tracks ?? ""));
    checks.heldNeverPlaying = held.every((x) => x.video !== "peer_video_playing");
    // Nothing at all was painted before the release: zero, not "no more than before".
    checks.heldNoPaint = held.every((x) => x.paints === 0);
    checks.heldRowAlwaysThere = held.every(hasRow);
    step(`viewer: ${HOLD_SECONDS} s with the replacement held`, { tracks: [...new Set(held.map((x) => x.tracks))], says: [...new Set(held.map((x) => x.video))], trackStates: [...new Set(held.map((x) => x.trackState))], paintsFrom: held[0].paints, paintsTo: held.at(-1).paints, streamsHeld: held.at(-1).held });
    const paintsAtRelease = held.at(-1).paints;
    await viewer.evaluate(() => globalThis[Symbol.for("mjolnir.hold")].open());
    const released = Date.now();
    const clear = await until(() => record("released"), (x) => (x.tracks ?? "") === "" && x.video === "peer_video_playing", 40000, 100);
    const after = out.series.filter((x) => x.phase === "released");
    const videoTrouble = (x) => /(^| )video:peer_track_/.test(x.tracks ?? "");
    const firstClear = after.find((x) => !videoTrouble(x));
    checks.cleared = clear.tracks === "" && clear.video === "peer_video_playing" && /(^| )video:reading/.test(clear.trackState ?? "");
    // A row that is gone has no trouble on it either: that is not the trouble ending.
    checks.rowNeverLostAfterRelease = after.every(hasRow);
    checks.clearedWhileTheTrackIsRead = firstClear !== undefined && hasRow(firstClear) && /(^| )video:reading/.test(firstClear.trackState ?? "");
    // Cleared only through painted pictures: at the first sample without video trouble the page had counted new pictures.
    checks.clearedAfterPaints = firstClear !== undefined && firstClear.paints >= paintsAtRelease + 2;
    checks.noClearWithoutPaint = after.every((x) => videoTrouble(x) || x.paints >= paintsAtRelease + 2);
    // Not a check, an observation: whether a sample caught the track reading again with its line
    // still shown. Two pictures can be painted inside one 100 ms sample, and then none does.
    out.observed = { readingWithLineStillShown: after.some((x) => /video:reading/.test(x.trackState ?? "") && videoTrouble(x)) };
    out.clearOrder = after.filter((x, i) => i === 0 || x.tracks !== after[i - 1].tracks || x.video !== after[i - 1].video).map((x) => ({ msAfterRelease: x.at - (released - t0), tracks: x.tracks, says: x.video, paints: x.paints, trackState: x.trackState }));
    checks.canvasChangedAfterRelease = after.some((x) => (x.canvasDelta ?? 0) > 0);
    step("viewer: released, in order", out.clearOrder);
    step("viewer: released", { msToClear: Date.now() - released, paintsAtRelease, paintsAtFirstClear: firstClear?.paints ?? null, says: clear.video, tracks: clear.tracks, trackState: clear.trackState, canvasChanged: checks.canvasChangedAfterRelease });
    // The console: one sanitized line for the failure, naming the track, the reason and what comes next.
    const lines = out.console.filter((l) => l.who === "viewer" && /^call: remote /.test(l.text));
    // Equal lines are stored once with a count: the line must be there once and have been printed once.
    const failure = lines.filter((l) => l.text === "call: remote [HOST] track_failed track=video reason=Refused:start next=resubscribe");
    checks.oneFailureLine = failure.length === 1 && failure[0].count === 1;
    checks.noLinePrintedTwice = lines.every((l) => l.count === 1);
    checks.consoleOnlyKnownShapes = lines.every((l) => /^call: remote \[HOST\] [a-z_]+( track=[A-Za-z0-9._/-]+)? reason=[A-Za-z_:]+( next=[a-z_]+)?( \(no further lines about remote tracks in this call\))?$/.test(l.text));
    step("viewer: console lines about the remote person", lines.map((l) => `${l.text} x${l.count}`));
  }
  await viewer.click("#leave").catch(() => {});
  await sender.click("#leave").catch(() => {});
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
writeFileSync(join(outDir, `trouble-${mode}-${viewerKind}-viewer.json`), text + "\n");
console.log(JSON.stringify({ mode, viewer: viewerKind, sender: senderKind, pass: out.pass, checks }));
process.exit(out.pass ? 0 : 1);
