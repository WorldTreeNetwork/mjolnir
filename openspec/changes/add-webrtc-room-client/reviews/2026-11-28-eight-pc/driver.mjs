// One scored Chromium holds 1 WHIP + 7 WHEP. Publisher processes only publish.
// Product sources are not modified. Shared Brave is not used.
import { createRequire } from "node:module";
import { writeFileSync } from "node:fs";

const require = createRequire("/tmp/kf-pw/package.json");
const { chromium } = require("playwright");

const env = process.env;
const publishers = ["p1", "p2", "p3", "p4", "p5", "p6", "p7"];
const peers = publishers.map((name) => `${name}/cam`);
const reportPath = env.REPORT;

const hook = `(() => {
  const pcs = [];
  const Orig = RTCPeerConnection;
  function Wrapped(...args) {
    const pc = new Orig(...args);
    pcs.push(pc);
    return pc;
  }
  Wrapped.prototype = Orig.prototype;
  if (Orig.generateCertificate) Wrapped.generateCertificate = Orig.generateCertificate.bind(Orig);
  window.RTCPeerConnection = Wrapped;
  window.__pcs = pcs;
  window.__cap = { encodings: null, error: null };
  const add = Orig.prototype.addTrack;
  Orig.prototype.addTrack = function(track, ...rest) {
    const sender = add.call(this, track, ...rest);
    if (track && track.kind === "video") window.__arm(sender);
    return sender;
  };
  window.__arm = (sender) => {
    try {
      const params = sender.getParameters();
      const encodings = params.encodings && params.encodings.length ? params.encodings : [{}];
      window.__cap.encodings = encodings.length;
      if (encodings.length === 1) {
        encodings[0].maxBitrate = 2000000;
        encodings[0].scaleResolutionDownBy = 1;
        params.degradationPreference = "maintain-resolution";
        params.encodings = encodings;
        sender.setParameters(params).catch((err) => { window.__cap.error = String(err); });
      }
    } catch (err) {
      window.__cap.error = String(err);
    }
  };
  const gum = navigator.mediaDevices.getUserMedia.bind(navigator.mediaDevices);
  navigator.mediaDevices.getUserMedia = (constraints) => gum({
    audio: !constraints || constraints.audio !== false,
    video: { width: { exact: 1280 }, height: { exact: 720 }, frameRate: { exact: 30 } },
  });
})();`;

function url(token, self, peerList, root) {
  const q = new URLSearchParams();
  q.set("t", token);
  q.set("root", root);
  q.set("kind", "open");
  q.set("self", self);
  q.set("retry", "1000");
  q.set("mintRoot", root);
  for (const peer of peerList) q.append("peer", peer);
  return `${env.PAGE_ORIGIN}/page/room.html#${q}`;
}

function launch(name) {
  return chromium.launch({
    executablePath: "/usr/bin/chromium",
    headless: true,
    args: [
      "--use-fake-ui-for-media-stream",
      "--use-fake-device-for-media-stream",
      `--use-file-for-fake-video-capture=${env.Y4M}`,
      `--use-file-for-fake-audio-capture=${env.WAV}`,
      "--autoplay-policy=no-user-gesture-required",
      "--no-first-run",
      "--no-default-browser-check",
    ],
  });
}

async function join(name, token, self, peerList, root) {
  const browser = await launch(name);
  const page = await browser.newPage();
  await page.addInitScript(hook);
  await page.goto(url(token, self, peerList, root));
  await page.click("#join");
  await page.waitForFunction(() => {
    const text = document.querySelector("#status")?.textContent || "";
    return text === "In the room." || text.includes("could not") || text.includes("not valid") || text.includes("cannot publish");
  }, null, { timeout: 45000 });
  const status = await page.locator("#status").innerText();
  return { browser, page, status };
}

async function sample(page) {
  return page.evaluate(async () => {
    const rows = [];
    for (const pc of window.__pcs || []) {
      const stats = await pc.getStats();
      stats.forEach((report) => {
        if (report.type !== "inbound-rtp" && report.type !== "outbound-rtp") return;
        rows.push({
          type: report.type,
          kind: report.kind,
          state: pc.connectionState,
          frameWidth: report.frameWidth || 0,
          frameHeight: report.frameHeight || 0,
          framesDecoded: report.framesDecoded || 0,
          framesSent: report.framesSent || 0,
          freezeCount: report.freezeCount || 0,
          bytesReceived: report.bytesReceived || 0,
          bytesSent: report.bytesSent || 0,
          totalAudioEnergy: report.totalAudioEnergy || 0,
          qualityLimitationReason: report.qualityLimitationReason || "",
        });
      });
    }
    const tiles = [...document.querySelectorAll("#peers .tile")].map((node) => ({
      path: node.dataset.path,
      caption: node.querySelector("p")?.textContent || "",
      width: node.querySelector("video")?.videoWidth || 0,
      height: node.querySelector("video")?.videoHeight || 0,
    }));
    return {
      pcs: (window.__pcs || []).length,
      open: (window.__pcs || []).filter((pc) => pc.connectionState !== "closed").length,
      states: (window.__pcs || []).map((pc) => pc.connectionState),
      cap: window.__cap,
      status: document.querySelector("#status")?.textContent || "",
      tiles,
      rows,
    };
  });
}

function inboundVideo(sample) {
  return sample.rows.filter((row) => row.type === "inbound-rtp" && row.kind === "video");
}

const report = { publishers: [], samples: [], fail: [] };
const held = [];
try {
  const root = env.ROOT;
  for (const name of publishers) {
    const joined = await join(name, env[`TOK_${name}`], `${name}/cam`, [], root);
    held.push(joined.browser);
    report.publishers.push({ name, status: joined.status });
    if (joined.status !== "In the room.") throw new Error(`publisher ${name} ${joined.status}`);
  }
  const viewer = await join("view", env.TOK_view, "view/cam", peers, root);
  held.push(viewer.browser);
  report.viewerStatus = viewer.status;
  if (viewer.status !== "In the room.") throw new Error(`viewer ${viewer.status}`);
  await viewer.page.waitForFunction(() => (window.__pcs || []).length >= 8, null, { timeout: 30000 });
  const ready = Date.now();
  let primed = null;
  while (Date.now() - ready < 25000) {
    primed = await sample(viewer.page);
    const videos = primed.rows.filter((row) => row.type === "inbound-rtp" && row.kind === "video" && row.framesDecoded >= 30 && row.frameWidth === 1280);
    if (videos.length >= 7) break;
    await viewer.page.waitForTimeout(500);
  }
  report.primed = { pcs: primed.pcs, cap: primed.cap, tiles: primed.tiles, rows: primed.rows.filter((row) => row.kind === "video") };
  const first = primed;
  report.first = { pcs: first.pcs, states: first.states, cap: first.cap, tiles: first.tiles };
  if (first.pcs !== 8) report.fail.push(`pcs ${first.pcs}`);
  if (first.cap && first.cap.encodings > 1) report.fail.push(`simulcast encodings ${first.cap.encodings}`);
  const started = Date.now();
  while (Date.now() - started < 20000) {
    const snap = await sample(viewer.page);
    snap.at = Date.now() - started;
    report.samples.push(snap);
    await viewer.page.waitForTimeout(1000);
  }
  const videos = report.samples.map(inboundVideo);
  for (const [index, rows] of videos.entries()) {
    if (rows.length < 7) report.fail.push(`sample ${index} inbound video ${rows.length}`);
    for (const row of rows) {
      if (row.frameWidth !== 1280 || row.frameHeight !== 720) {
        report.fail.push(`sample ${index} ${row.frameWidth}x${row.frameHeight}`);
      }
    }
  }
  if (videos.length >= 2) {
    for (let i = 0; i < 7; i += 1) {
      const a = videos[0][i];
      const b = videos[videos.length - 1][i];
      if (!a || !b) continue;
      if (b.framesDecoded - a.framesDecoded < 300) report.fail.push(`frames ${i} ${b.framesDecoded - a.framesDecoded}`);
      if (b.freezeCount > a.freezeCount) report.fail.push(`freeze ${i}`);
      if (b.totalAudioEnergy <= a.totalAudioEnergy && b.bytesReceived <= a.bytesReceived) {
        report.fail.push(`audio ${i}`);
      }
    }
  }
  const outbound = report.samples.flatMap((snap) => snap.rows.filter((row) => row.type === "outbound-rtp" && row.kind === "video"));
  if (outbound.some((row) => row.frameWidth && row.frameWidth !== 1280)) report.fail.push("outbound not 720");
  const paths = new Set(report.samples.at(-1).tiles.map((tile) => tile.path));
  for (const peer of peers) if (!paths.has(peer)) report.fail.push(`missing ${peer}`);
  await viewer.page.click("#leave");
  await viewer.page.waitForTimeout(1500);
  report.after = await viewer.page.evaluate(() => window.roomClient.status());
  if (report.after.pcs !== 0) report.fail.push(`teardown pcs ${report.after.pcs}`);
} catch (err) {
  report.fail.push(String(err && err.stack || err));
} finally {
  writeFileSync(reportPath, JSON.stringify(report));
  for (const browser of held) await browser.close().catch(() => {});
}
if (report.fail.length) {
  console.error(report.fail.slice(0, 12).join("\n"));
  process.exit(2);
}
console.log("EIGHT_PC_OK");
