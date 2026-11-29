// Mac source-cadence probe for mjolnir-rurh.15.3.1.
// Seven isolated Brave processes. Not the shared profile. Not a Framework viewer.
// Each page paints a frame counter, generates a 440 Hz tone, and sends one
// 1280x720 video encoding across a loopback PeerConnection. Sender fps is
// measured from framesSent. The fixture header is not the measurement.
import { createRequire } from "node:module";
import { execFileSync } from "node:child_process";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

const require = createRequire("/tmp/roster-pw/package.json");
const { chromium } = require("playwright");
const brave = "/Applications/Brave Browser.app/Contents/MacOS/Brave Browser";
const names = ["p1", "p2", "p3", "p4", "p5", "p6", "p7"];
const root = mkdtempSync(join(tmpdir(), "eight-pc-src-"));
const reportPath = process.env.REPORT || join(root, "source-ready.json");

const pageSource = `<!doctype html><title>source</title><canvas id=c width=1280 height=720></canvas><script>
const canvas = document.querySelector("#c");
const ctx = canvas.getContext("2d", { alpha: false });
const audioCtx = new AudioContext();
const osc = audioCtx.createOscillator();
const gain = audioCtx.createGain();
const dest = audioCtx.createMediaStreamDestination();
osc.frequency.value = 440;
gain.gain.value = 0.2;
osc.connect(gain); gain.connect(dest); osc.start();
const analyser = audioCtx.createAnalyser();
analyser.fftSize = 2048;
gain.connect(analyser);
let painted = 0;
function paint(now) {
  painted += 1;
  ctx.fillStyle = "rgb(" + (painted % 255) + ",40,80)";
  ctx.fillRect(0, 0, 1280, 720);
  ctx.fillStyle = "#fff";
  ctx.font = "64px sans-serif";
  ctx.fillText(String(painted), 40, 120);
  ctx.fillText(String(Math.round(now)), 40, 220);
  requestAnimationFrame(paint);
}
requestAnimationFrame(paint);
const stream = canvas.captureStream(30);
stream.addTrack(dest.stream.getAudioTracks()[0]);
const left = new RTCPeerConnection();
const right = new RTCPeerConnection();
window.__pcs = [left, right];
left.onicecandidate = (e) => { if (e.candidate) right.addIceCandidate(e.candidate); };
right.onicecandidate = (e) => { if (e.candidate) left.addIceCandidate(e.candidate); };
for (const track of stream.getTracks()) left.addTrack(track, stream);
const sender = left.getSenders().find((s) => s.track && s.track.kind === "video");
const params = sender.getParameters();
params.encodings = [{ maxBitrate: 2000000, scaleResolutionDownBy: 1 }];
params.degradationPreference = "maintain-resolution";
window.__ready = sender.setParameters(params).then(async () => {
  const offer = await left.createOffer();
  await left.setLocalDescription(offer);
  await right.setRemoteDescription(offer);
  const answer = await right.createAnswer();
  await right.setLocalDescription(answer);
  await left.setRemoteDescription(answer);
  await audioCtx.resume();
});
window.__marker = () => painted;
window.__tone = () => {
  const bins = new Float32Array(analyser.frequencyBinCount);
  analyser.getFloatFrequencyData(bins);
  let peak = -Infinity, at = 0;
  for (let i = 0; i < bins.length; i += 1) if (bins[i] > peak) { peak = bins[i]; at = i; }
  return { hz: Math.round(at * audioCtx.sampleRate / analyser.fftSize), db: peak };
};
</script>`;

function hostSample() {
  const load = execFileSync("sysctl", ["-n", "vm.loadavg"], { encoding: "utf8" }).trim();
  const mem = execFileSync("memory_pressure", [], { encoding: "utf8" });
  const free = (mem.match(/free percentage: +(\d+)/) || [])[1] || "";
  return { at: Date.now(), load, memFreePct: free };
}

async function one(name) {
  const dir = join(root, name);
  const context = await chromium.launchPersistentContext(dir, {
    executablePath: brave,
    headless: true,
    viewport: { width: 1280, height: 720 },
    args: [
      "--no-first-run",
      "--no-default-browser-check",
      "--autoplay-policy=no-user-gesture-required",
      "--use-fake-ui-for-media-stream",
    ],
  });
  const page = context.pages()[0] || await context.newPage();
  await page.setContent(pageSource);
  await page.waitForFunction(() => window.__ready);
  await page.evaluate(() => window.__ready);
  const samples = [];
  const started = Date.now();
  let lastSent = null;
  while (Date.now() - started < 20000) {
    const snap = await page.evaluate(async () => {
      const left = window.__pcs[0];
      const right = window.__pcs[1];
      const stats = await left.getStats();
      const codecs = new Map();
      stats.forEach((report) => { if (report.type === "codec") codecs.set(report.id, report.mimeType || ""); });
      let out = null;
      stats.forEach((report) => {
        if (report.type === "outbound-rtp" && report.kind === "video") {
          out = {
            codec: codecs.get(report.codecId) || "",
            framesSent: report.framesSent || 0,
            framesEncoded: report.framesEncoded || 0,
            frameWidth: report.frameWidth || 0,
            frameHeight: report.frameHeight || 0,
            bytesSent: report.bytesSent || 0,
            packetsSent: report.packetsSent || 0,
            retransmittedPacketsSent: report.retransmittedPacketsSent || 0,
            nackCount: report.nackCount || 0,
            pliCount: report.pliCount || 0,
            qualityLimitationReason: report.qualityLimitationReason || "",
            totalEncodeTime: report.totalEncodeTime || 0,
            targetBitrate: report.targetBitrate || 0,
            timestamp: report.timestamp,
          };
        }
      });
      const inboundStats = await right.getStats();
      let inn = null;
      inboundStats.forEach((report) => {
        if (report.type === "inbound-rtp" && report.kind === "video") {
          inn = {
            framesDecoded: report.framesDecoded || 0,
            freezeCount: report.freezeCount || 0,
            framesDropped: report.framesDropped || 0,
            packetsLost: report.packetsLost || 0,
            nackCount: report.nackCount || 0,
            pliCount: report.pliCount || 0,
            jitter: report.jitter || 0,
            jitterBufferDelay: report.jitterBufferDelay || 0,
            totalDecodeTime: report.totalDecodeTime || 0,
            frameWidth: report.frameWidth || 0,
            frameHeight: report.frameHeight || 0,
          };
        }
      });
      return { at: Date.now(), painted: window.__marker(), tone: window.__tone(), out, inn };
    });
    if (lastSent != null && snap.out && samples.length) {
      const prev = samples[samples.length - 1];
      const dt = (snap.at - prev.at) / 1000;
      snap.senderFps = dt > 0 ? (snap.out.framesSent - lastSent) / dt : 0;
    }
    lastSent = snap.out ? snap.out.framesSent : lastSent;
    samples.push(snap);
    await page.waitForTimeout(1000);
  }
  return { name, dir, context, samples };
}

function attachCpu(publishers) {
  let ps = "";
  try {
    ps = execFileSync("ps", ["-ax", "-o", "pid=,pcpu=,rss=,command="], { encoding: "utf8" });
  } catch { ps = ""; }
  for (const pub of publishers) {
    const rows = ps.split("\n").filter((line) => line.includes(pub.dir)).map((line) => line.trim().slice(0, 160));
    pub.cpu = rows.join(" | ");
    pub.pid = (rows[0] || "").match(/^(\d+)/)?.[1] || null;
  }
}

async function closeAll(publishers) {
  for (const pub of publishers) {
    await pub.context.close().catch(() => {});
    rmSync(pub.dir, { recursive: true, force: true });
    delete pub.context;
    delete pub.dir;
  }
}

const concurrent = process.env.CONCURRENT === "1";
const report = {
  started: Date.now(),
  mode: concurrent ? "concurrent" : "sequential",
  host0: hostSample(),
  publishers: [],
  fail: [],
};
try {
  if (concurrent) {
    const open = await Promise.all(names.map((name) => one(name)));
    report.during = hostSample();
    attachCpu(open);
    report.publishers = open;
  } else {
    for (const name of names) {
      const pub = await one(name);
      attachCpu([pub]);
      await closeAll([pub]);
      report.publishers.push(pub);
    }
  }
} catch (err) {
  report.fail.push(String(err && err.stack || err));
}
report.ended = Date.now();
report.host1 = hostSample();
for (const pub of report.publishers) {
  const outs = pub.samples.map((s) => s.out).filter(Boolean);
  if (outs.length < 2) { report.fail.push(`${pub.name} no sender stats`); continue; }
  const dt = (pub.samples.at(-1).at - pub.samples[0].at) / 1000;
  const fps = (outs.at(-1).framesSent - outs[0].framesSent) / dt;
  pub.measuredFps = Math.round(fps * 10) / 10;
  pub.width = outs.at(-1).frameWidth;
  pub.height = outs.at(-1).frameHeight;
  pub.quality = [...new Set(outs.map((o) => o.qualityLimitationReason))];
  pub.painted = pub.samples.at(-1).painted - pub.samples[0].painted;
  pub.tone = pub.samples.at(-1).tone;
  if (pub.width !== 1280 || pub.height !== 720) report.fail.push(`${pub.name} ${pub.width}x${pub.height}`);
  if (fps < 27) report.fail.push(`${pub.name} sender fps ${pub.measuredFps}`);
  if (pub.tone.hz < 400 || pub.tone.hz > 480) report.fail.push(`${pub.name} tone ${pub.tone.hz}`);
}
if (concurrent) await closeAll(report.publishers);
writeFileSync(reportPath, JSON.stringify(report));
console.log(report.mode);
console.log(report.publishers.map((p) => `${p.name} fps=${p.measuredFps} ${p.width}x${p.height} tone=${p.tone && p.tone.hz} q=${(p.quality || []).join(",")}`).join("\n"));
rmSync(root, { recursive: true, force: true });
if (report.fail.length) {
  console.error(report.fail.join("\n"));
  process.exit(2);
}
console.log("SOURCE_READY");
