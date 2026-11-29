// Framework viewer half of .15.3.1. Does not start unless FRAMEWORK_SLOT=released.
// One Chromium, 8 PeerConnections, same page and 1280x720 cap as the failing run.
// Publishers are not launched here. They run on the other host.
import { createRequire } from "node:module";
import { execFileSync } from "node:child_process";
import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";

if (process.env.FRAMEWORK_SLOT !== "released") {
  console.error("Framework slot is not released. Refusing to launch the viewer.");
  process.exit(3);
}

const require = createRequire(process.env.PW_PACKAGE || "/tmp/kf-pw/package.json");
const { chromium } = require("playwright");
const env = process.env;
const publishers = ["p1", "p2", "p3", "p4", "p5", "p6", "p7"];
const peers = publishers.map((name) => `${name}/cam`);
const seconds = Number(env.SECONDS || "20");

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

function hostNow() {
  const load = execFileSync("cat", ["/proc/loadavg"], { encoding: "utf8" }).trim();
  const ps = execFileSync("ps", ["-eo", "pid,pcpu,rss,comm"], { encoding: "utf8" });
  const rows = ps.split("\n").filter((line) => /chromium|mjolnir-edge|mjolnir-relay|brave/i.test(line));
  return { at: Date.now(), load, processes: rows };
}

function readToken(name) {
  const dir = env.TOKEN_DIR;
  return {
    token: readFileSync(join(dir, `${name}.tok`), "utf8").trim(),
    root: readFileSync(join(dir, `${name}.meta`), "utf8").trim(),
  };
}

const report = { started: Date.now(), host0: hostNow(), samples: [], fail: [] };
const view = readToken("view");
const browser = await chromium.launch({
  executablePath: env.CHROMIUM || "/usr/bin/chromium",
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
const page = await browser.newPage();
await page.addInitScript(hook);
await page.goto(url(view.token, "view", peers, view.root));
await page.click("#join");
await page.waitForFunction(() => (document.querySelector("#status")?.textContent || "").includes("room") || (document.querySelector("#status")?.textContent || "").includes("could not"), null, { timeout: 45000 });
async function take() {
  const snap = await page.evaluate(async () => {
    const rows = [];
    for (const pc of window.__pcs || []) {
      const stats = await pc.getStats();
      let rtt = null;
      stats.forEach((report) => {
        if (report.type === "candidate-pair" && report.state === "succeeded" && report.currentRoundTripTime != null) {
          rtt = report.currentRoundTripTime;
        }
      });
      stats.forEach((report) => {
        if (report.type !== "inbound-rtp" && report.type !== "outbound-rtp") return;
        rows.push({
          id: report.id,
          type: report.type,
          kind: report.kind,
          ssrc: report.ssrc || 0,
          state: pc.connectionState,
          frameWidth: report.frameWidth || 0,
          frameHeight: report.frameHeight || 0,
          framesDecoded: report.framesDecoded || 0,
          framesSent: report.framesSent || 0,
          framesDropped: report.framesDropped || 0,
          freezeCount: report.freezeCount || 0,
          packetsLost: report.packetsLost || 0,
          nackCount: report.nackCount || 0,
          pliCount: report.pliCount || 0,
          jitter: report.jitter || 0,
          jitterBufferDelay: report.jitterBufferDelay || 0,
          totalDecodeTime: report.totalDecodeTime || 0,
          totalEncodeTime: report.totalEncodeTime || 0,
          packetsReceived: report.packetsReceived || 0,
          bytesReceived: report.bytesReceived || 0,
          bytesSent: report.bytesSent || 0,
          totalAudioEnergy: report.totalAudioEnergy || 0,
          qualityLimitationReason: report.qualityLimitationReason || "",
          timestamp: report.timestamp,
          roundTripTime: rtt,
        });
      });
    }
    const pcs = (window.__pcs || []).filter((pc) => pc.connectionState !== "closed").length;
    return { at: Date.now(), rows, pcs, cap: window.__cap };
  });
  snap.host = hostNow();
  return snap;
}

function inbound(snap, kind) {
  return snap.rows.filter((row) => row.type === "inbound-rtp" && row.kind === kind);
}

const videoSeen = new Map();
const audioSeen = new Map();
report.readiness = [];
let baseline = null;
const readyDeadline = Date.now() + Number(env.READY_MS || "30000");
while (Date.now() < readyDeadline) {
  const snap = await take();
  const videos = inbound(snap, "video");
  const audios = inbound(snap, "audio");
  const videoReady = videos.filter((row) => row.frameWidth === 1280 && row.frameHeight === 720 && row.framesDecoded > (videoSeen.get(row.ssrc) || 0));
  const audioReady = audios.filter((row) => (row.packetsReceived || row.bytesReceived) > (audioSeen.get(row.ssrc) || 0));
  report.readiness.push({
    at: snap.at,
    pcs: snap.pcs,
    video: videos.length,
    video720Progress: videoReady.length,
    audio: audios.length,
    audioProgress: audioReady.length,
  });
  for (const row of videos) videoSeen.set(row.ssrc, row.framesDecoded);
  for (const row of audios) audioSeen.set(row.ssrc, row.packetsReceived || row.bytesReceived);
  if (videoReady.length >= 7 && audioReady.length >= 7) {
    baseline = {
      at: snap.at,
      video: videoReady.map((row) => ({ ssrc: row.ssrc, framesDecoded: row.framesDecoded, freezeCount: row.freezeCount, frameWidth: row.frameWidth, frameHeight: row.frameHeight })),
      audio: audioReady.map((row) => ({ ssrc: row.ssrc, packetsReceived: row.packetsReceived, bytesReceived: row.bytesReceived })),
    };
    break;
  }
  await page.waitForTimeout(500);
}
report.baseline = baseline;
if (!baseline) {
  report.fail.push("readiness: wanted 7 inbound 1280x720 videos with frame progress and 7 inbound audios with RTP progress");
  report.ended = Date.now();
  writeFileSync(env.REPORT, JSON.stringify(report));
  console.error(report.fail.join("\n"));
  await browser.close();
  process.exit(2);
}

const expectedVideo = new Map(baseline.video.map((row) => [row.ssrc, row]));
const expectedAudio = new Set(baseline.audio.map((row) => row.ssrc));
report.counts = [];
for (let i = 0; i < seconds; i += 1) {
  await page.waitForTimeout(1000);
  const snap = await take();
  report.samples.push(snap);
  const videos = inbound(snap, "video");
  const audios = inbound(snap, "audio");
  const present = new Set(videos.map((row) => row.ssrc));
  const previous = i === 0 ? null : report.samples[i - 1];
  const gains = [];
  report.counts.push({
    at: snap.at,
    pcs: snap.pcs,
    video: videos.length,
    audio: audios.length,
    videoSsrcs: videos.map((row) => row.ssrc),
    widths: videos.map((row) => row.frameWidth),
    heights: videos.map((row) => row.frameHeight),
    framesDecoded: videos.map((row) => row.framesDecoded),
    freezeCount: videos.map((row) => row.freezeCount),
    gains,
  });
  for (const [ssrc, base] of expectedVideo) {
    const row = videos.find((item) => item.ssrc === ssrc);
    if (!row) report.fail.push(`sample ${i} missing video ssrc ${ssrc}`);
    else {
      const priorFrames = previous
        ? inbound(previous, "video").find((item) => item.ssrc === ssrc)?.framesDecoded ?? base.framesDecoded
        : base.framesDecoded;
      const gain = row.framesDecoded - priorFrames;
      gains.push(gain);
      if (row.frameWidth !== 1280 || row.frameHeight !== 720) report.fail.push(`sample ${i} ssrc ${ssrc} ${row.frameWidth}x${row.frameHeight}`);
      if (row.framesDecoded < base.framesDecoded) report.fail.push(`sample ${i} ssrc ${ssrc} frames ${row.framesDecoded} below baseline ${base.framesDecoded}`);
      if (gain < 1) report.fail.push(`sample ${i} ssrc ${ssrc} gain ${gain}`);
      if (row.freezeCount < base.freezeCount) report.fail.push(`sample ${i} ssrc ${ssrc} freeze went backwards`);
      if (row.freezeCount > base.freezeCount) report.fail.push(`sample ${i} ssrc ${ssrc} freeze delta ${row.freezeCount - base.freezeCount}`);
    }
  }
  if (videos.length !== expectedVideo.size || present.size !== expectedVideo.size) {
    report.fail.push(`sample ${i} video count ${videos.length} unique ${present.size}`);
  }
  for (const ssrc of expectedAudio) {
    if (!audios.some((row) => row.ssrc === ssrc)) report.fail.push(`sample ${i} missing audio ssrc ${ssrc}`);
  }
}
report.ended = Date.now();
report.host1 = hostNow();
report.end = {
  video: [...expectedVideo.keys()].map((ssrc) => {
    const row = inbound(report.samples.at(-1), "video").find((item) => item.ssrc === ssrc);
    const base = expectedVideo.get(ssrc);
    return row && {
      ssrc,
      framesDecoded: row.framesDecoded,
      frameGain: row.framesDecoded - base.framesDecoded,
      freezeCount: row.freezeCount,
      freezeDelta: row.freezeCount - base.freezeCount,
      frameWidth: row.frameWidth,
      frameHeight: row.frameHeight,
    };
  }),
};
for (const row of report.end.video) {
  if (!row) continue;
  if (row.frameGain < 1) report.fail.push(`ssrc ${row.ssrc} no frame gain after baseline`);
  if (row.freezeDelta !== 0) report.fail.push(`ssrc ${row.ssrc} freeze delta ${row.freezeDelta}`);
}
await browser.close();
writeFileSync(env.REPORT, JSON.stringify(report));
console.log(report.counts.map((row, i) => `${i} video=${row.video} audio=${row.audio} pcs=${row.pcs}`).join("\n"));
console.log(report.end.video.map((row) => `${row.ssrc} gain=${row.frameGain} freeze=${row.freezeDelta} ${row.frameWidth}x${row.frameHeight}`).join("\n"));
if (report.fail.length) {
  console.error([...new Set(report.fail)].slice(0, 30).join("\n"));
  process.exit(2);
}
console.log("WINDOW_OK");
