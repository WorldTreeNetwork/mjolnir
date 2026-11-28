// Three Brave processes against the in-process roster gateway.
// Playwright is loaded from /tmp/roster-pw. Product page sources are not modified.
import { createRequire } from "node:module";
import { execFileSync } from "node:child_process";
import { writeFileSync, readFileSync, mkdtempSync } from "node:fs";
import { tmpdir } from "node:os";
import { join as pathJoin } from "node:path";

const require = createRequire("/tmp/roster-pw/package.json");
const { chromium } = require("playwright");

const env = process.env;
const brave = "/Applications/Brave Browser.app/Contents/MacOS/Brave Browser";
const y4m = env.Y4M;
const wav = env.WAV;
const reportPath = env.REPORT;
const pageOrigin = env.PAGE_ORIGIN;

function url(token, self, peer, root) {
  const q = new URLSearchParams();
  q.set("t", token);
  q.set("root", root);
  q.set("kind", "open");
  q.set("self", self);
  q.set("retry", "1000");
  q.set("mintRoot", root);
  if (peer) q.append("peer", peer);
  return `${pageOrigin}/page/room.html#${q}`;
}

const args = [
  "--use-fake-ui-for-media-stream",
  "--use-fake-device-for-media-stream",
  `--use-file-for-fake-video-capture=${y4m}`,
  `--use-file-for-fake-audio-capture=${wav}`,
  "--autoplay-policy=no-user-gesture-required",
  "--no-first-run",
  "--no-default-browser-check",
];

async function launch(name) {
  const browser = await chromium.launch({
    executablePath: brave,
    headless: true,
    // Playwright's headless default mutes audio output. That also stalls
    // delivery of the received WebRTC audio track, so the recorder sees no bytes.
    ignoreDefaultArgs: ["--mute-audio"],
    args,
  });
  const page = await browser.newPage();
  await page.addInitScript(() => {
    const Orig = window.RTCPeerConnection;
    const pcs = [];
    window.__pcs = pcs;
    function Wrapped(config) {
      const pc = new Orig(config);
      pcs.push(pc);
      return pc;
    }
    Wrapped.prototype = Orig.prototype;
    window.RTCPeerConnection = Wrapped;
    const origFetch = window.fetch.bind(window);
    window.__rosterStarts = 0;
    window.fetch = (input, init) => {
      const url = typeof input === "string" ? input : (input && input.url) || "";
      if (String(url).includes("/roster")) {
        window.__rosterStarts += 1;
        const ctrl = new AbortController();
        const prior = init && init.signal;
        if (prior) prior.addEventListener("abort", () => ctrl.abort());
        init = Object.assign({}, init, { signal: ctrl.signal });
        window.__abortRoster = () => ctrl.abort();
      }
      return origFetch(input, init);
    };
  });
  page.on("pageerror", (err) => console.log(`PAGEERROR ${name} ${err.message}`));
  return { name, browser, page };
}

async function join(slot, token, self, peer, root) {
  await slot.page.goto(url(token, self, peer, root), { waitUntil: "domcontentloaded" });
  await slot.page.click("#join");
}

async function tiles(page) {
  return page.evaluate(() =>
    [...document.querySelectorAll("#peers .tile")].map((node) => ({
      path: node.dataset.path,
      caption: node.querySelector("p")?.textContent || "",
      width: node.querySelector("video")?.videoWidth || 0,
    })),
  );
}

async function waitTile(page, path, budgetMs) {
  const start = Date.now();
  while (Date.now() - start < budgetMs) {
    const found = (await tiles(page)).find((tile) => tile.path === path && tile.width > 0);
    if (found) return found;
    await page.waitForTimeout(250);
  }
  return null;
}

async function sample(page, path) {
  return page.evaluate(async (path) => {
    const video = document.querySelector(`[data-path="${CSS.escape(path)}"] video`);
    if (!video || !video.videoWidth) return { error: "no-video" };
    const canvas = document.createElement("canvas");
    canvas.width = video.videoWidth;
    canvas.height = video.videoHeight;
    const g = canvas.getContext("2d", { willReadFrequently: true });
    g.drawImage(video, 0, 0);
    const left = [...g.getImageData(8, 8, 1, 1).data];
    const right = [...g.getImageData(canvas.width - 8, 8, 1, 1).data];
    const tracks = [...video.srcObject.getTracks()].map((track) => ({
      kind: track.kind,
      muted: track.muted,
      enabled: track.enabled,
      readyState: track.readyState,
    }));
    const audioTracks = video.srcObject.getAudioTracks();
    if (audioTracks.length === 0) {
      return { width: video.videoWidth, height: video.videoHeight, left, right, peak: 0, rms: 0, tracks, audio: "no-audio-track" };
    }
    // Headless Brave keeps the Web Audio render quantum silent, including
    // AnalyserNode, while the MediaStream itself still carries samples.
    // Record the received track and decode it.
    const sink = new AudioContext();
    await sink.resume();
    const pull = sink.createMediaStreamSource(new MediaStream(audioTracks));
    pull.connect(sink.destination);
    video.volume = 1;
    await new Promise((resolve) => setTimeout(resolve, 400));
    let recError = "";
    const played = video.srcObject;
    const mime = MediaRecorder.isTypeSupported("video/webm;codecs=vp8,opus") ? "video/webm;codecs=vp8,opus" : "";
    const rec = mime ? new MediaRecorder(played, { mimeType: mime }) : new MediaRecorder(played);
    rec.onerror = (event) => { recError = String(event.error || event); };
    const parts = [];
    rec.ondataavailable = (event) => { if (event.data && event.data.size) parts.push(event.data); };
    rec.start(200);
    await new Promise((resolve) => setTimeout(resolve, 900));
    rec.stop();
    await new Promise((resolve) => setTimeout(resolve, 300));
    const blob = new Blob(parts, { type: rec.mimeType });
    const bytes = new Uint8Array(await blob.arrayBuffer());
    let binary = "";
    const step = 0x8000;
    for (let i = 0; i < bytes.length; i += step) {
      binary += String.fromCharCode(...bytes.subarray(i, i + step));
    }
    return {
      width: video.videoWidth,
      height: video.videoHeight,
      left,
      right,
      tracks,
      mime: blob.type,
      bytes: bytes.length,
      elementMuted: video.muted,
      playedTracks: [...played.getTracks()].map((track) => track.kind),
      recState: rec.state,
      recError,
      audioBase64: btoa(binary),
      rtp: await (async () => {
        const rows = [];
        for (const pc of window.__pcs || []) {
          const stats = await pc.getStats();
          stats.forEach((row) => {
            if (row.type === "inbound-rtp" && row.kind === "audio") {
              rows.push({
                packets: row.packetsReceived,
                bytes: row.bytesReceived,
                level: row.audioLevel,
                energy: row.totalAudioEnergy,
                seconds: row.totalSamplesDuration,
                discarded: row.packetsDiscarded,
                lost: row.packetsLost,
              });
            }
          });
        }
        return rows;
      })(),
    };
  }, path);
}

function toneOf(audioBase64) {
  const dir = mkdtempSync(pathJoin(tmpdir(), "roster-tone-"));
  const webm = pathJoin(dir, "clip.webm");
  const pcm = pathJoin(dir, "clip.f32");
  writeFileSync(webm, Buffer.from(audioBase64, "base64"));
  execFileSync("ffmpeg", ["-hide_banner", "-loglevel", "error", "-y", "-i", webm, "-f", "f32le", "-ac", "1", "-ar", "48000", pcm], { stdio: "pipe" });
  const raw = readFileSync(pcm);
  const data = new Float32Array(raw.buffer, raw.byteOffset, Math.floor(raw.byteLength / 4));
  const rate = 48000;
  const N = 2048;
  if (data.length < N) return { peak: 0, rms: 0, samples: data.length };
  let total = 0;
  for (const sample of data) total += sample * sample;
  const rms = Math.sqrt(total / data.length);
  let off = 0;
  let loud = 0;
  for (let start = 0; start + N <= data.length; start += N) {
    let window = 0;
    for (let n = 0; n < N; n += 1) window += data[start + n] * data[start + n];
    if (window > loud) { loud = window; off = start; }
  }
  let peak = 0;
  let best = 0;
  for (let f = 360; f <= 520; f += 2) {
    const w = (2 * Math.PI * f) / rate;
    let re = 0;
    let im = 0;
    for (let n = 0; n < N; n += 1) {
      const s = data[off + n];
      re += s * Math.cos(w * n);
      im -= s * Math.sin(w * n);
    }
    const mag = re * re + im * im;
    if (mag > best) { best = mag; peak = f; }
  }
  return { peak, rms, samples: data.length };
}

async function pcStates(page) {
  return page.evaluate(() =>
    (window.__pcs || []).map((pc) => ({ state: pc.connectionState, signaling: pc.signalingState })),
  );
}

const report = { steps: [], limits: [] };
function step(name, detail) {
  report.steps.push({ name, detail });
  console.log(`STEP ${name} ${JSON.stringify(detail)}`);
}

const alice = await launch("alice");
const bob = await launch("bob");
const cara = await launch("cara");
try {
  await join(alice, env.ALICE, "alice/cam", "", env.ROOT);
  await join(bob, env.BOB, "bob/cam", "", env.ROOT);
  await join(cara, env.CARA, "cara/cam", "alice/cam", env.ROOT);

  const discovered = await waitTile(cara.page, "bob/cam", 30000);
  const invited = await waitTile(cara.page, "alice/cam", 30000);
  step("tiles", { discovered, invited, all: await tiles(cara.page) });
  if (!discovered || !invited) throw new Error("cara did not see both tiles");

  const sampled = await sample(cara.page, "bob/cam");
  const tone = sampled.audioBase64 ? toneOf(sampled.audioBase64) : { peak: 0, rms: 0, samples: 0 };
  const media = {
    width: sampled.width,
    height: sampled.height,
    left: sampled.left,
    right: sampled.right,
    tracks: sampled.tracks,
    mime: sampled.mime,
    audio: sampled.audio,
    bytes: sampled.bytes || 0,
    elementMuted: sampled.elementMuted,
    playedTracks: sampled.playedTracks,
    recState: sampled.recState,
    recError: sampled.recError || "",
    rtp: sampled.rtp,
    peak: tone.peak,
    rms: tone.rms,
    samples: tone.samples,
  };
  step("discovered-media", media);
  const leftOk = media.left && media.left[0] > 140 && media.left[1] < 120 && media.left[2] > 70;
  const rightOk = media.right && media.right[0] < 90 && media.right[1] > 90 && media.right[2] > 90;
  const audioOk = media.peak > 400 && media.peak < 480 && media.rms > 0.001;
  if (!leftOk || !rightOk || !audioOk) throw new Error(`discovered tile media mismatch ${JSON.stringify(media)}`);

  const beforeAbort = await pcStates(cara.page);
  const startsBefore = await cara.page.evaluate(() => window.__rosterStarts || 0);
  const bobBefore = beforeAbort.length;
  await cara.page.evaluate(() => {
    if (typeof window.__abortRoster !== "function") throw new Error("no active roster abort");
    window.__abortRoster();
  });
  await cara.page.waitForFunction((n) => (window.__rosterStarts || 0) > n, startsBefore, { timeout: 5000 });
  const during = await pcStates(cara.page);
  const invitedTile = (await tiles(cara.page)).find((tile) => tile.path === "alice/cam");
  const inviteStill = Boolean(invitedTile && invitedTile.width > 0);
  step("roster-abort", { beforeAbort, during, startsBefore, inviteStill, invitedTile });
  if (!inviteStill) throw new Error("invited media did not survive the active roster abort");
  const bobBack = await waitTile(cara.page, "bob/cam", 20000);
  const afterReconnect = await pcStates(cara.page);
  const startsAfter = await cara.page.evaluate(() => window.__rosterStarts || 0);
  step("roster-reconnect", { bobBack, startsBefore, startsAfter, bobBefore, afterReconnect, tiles: await tiles(cara.page) });
  if (!bobBack || bobBack.width < 1) throw new Error("discovered peer was not admitted again after the roster abort");
  if (startsAfter <= startsBefore) throw new Error("roster abort did not open a new roster request");

  const pcsBeforeLeave = (await pcStates(cara.page)).length;
  await alice.page.click("#leave");
  let afterLeave = await tiles(cara.page);
  const leaveStart = Date.now();
  while (Date.now() - leaveStart < 8000 && afterLeave.some((tile) => tile.path === "alice/cam" && tile.width > 0)) {
    await cara.page.waitForTimeout(250);
    afterLeave = await tiles(cara.page);
  }
  const pcsAfterLeave = (await pcStates(cara.page)).length;
  step("publisher-leave", { afterLeave, pcsBeforeLeave, pcsAfterLeave });
  if (afterLeave.some((tile) => tile.path === "alice/cam" && tile.width > 0)) {
    throw new Error("alice tile stayed after leave");
  }
  if (pcsAfterLeave > pcsBeforeLeave) {
    throw new Error("leave increased peer connections");
  }

  await cara.page.fill("#renew-token", env.CARA_RENEW);
  const pcsBeforeRenew = (await pcStates(cara.page)).length;
  await cara.page.click("#renew");
  await cara.page.waitForTimeout(1500);
  const pcsAfterRenew = (await pcStates(cara.page)).length;
  step("renew", { pcsBeforeRenew, pcsAfterRenew, status: await cara.page.locator("#status").innerText() });

  const narrow = await launch("narrow");
  await join(narrow, env.NARROW, "narrow/cam", "", env.ROOT);
  await narrow.page.waitForTimeout(4000);
  const narrowTiles = await tiles(narrow.page);
  step("narrow", { narrowTiles });
  if (narrowTiles.some((tile) => tile.path === "alice/cam" || tile.path === "bob/cam")) {
    throw new Error(`narrow grant saw another room member ${JSON.stringify(narrowTiles)}`);
  }
  await narrow.browser.close();

  const foreign = await launch("foreign");
  await join(foreign, env.FOREIGN, "zoe/cam", "", env.OTHER);
  await foreign.page.waitForTimeout(3000);
  const foreignTiles = await tiles(foreign.page);
  const foreignStatus = await foreign.page.locator("#status").innerText();
  step("cross-room", { foreignTiles, foreignStatus });
  if (foreignTiles.some((tile) => tile.path === "alice/cam" || tile.path === "bob/cam")) {
    throw new Error("cross-room page saw the first room");
  }
  await foreign.browser.close();

  const hidden = (await tiles(cara.page)).some((tile) => (tile.path || "").includes(".hidden"));
  step("hidden", { hidden, tiles: await tiles(cara.page) });
  if (hidden) throw new Error("hidden suffix became a tile");

  report.ok = true;
} catch (error) {
  report.ok = false;
  report.error = String(error && error.stack ? error.stack : error);
  console.log(`FAIL ${report.error}`);
} finally {
  writeFileSync(reportPath, JSON.stringify(report, null, 2));
  await alice.browser.close().catch(() => {});
  await bob.browser.close().catch(() => {});
  await cara.browser.close().catch(() => {});
}
process.exit(report.ok ? 0 : 1);
