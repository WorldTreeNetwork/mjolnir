// SPDX-License-Identifier: AGPL-3.0-or-later
// What a browser's H.264 encoder really does in each latency mode (mjolnir-rurh.5.2). No relay, no
// call page, no network: one blank local page and the browser's own VideoEncoder.
//
//   PW=<dir of playwright-core> node encode-latency.mjs <brave|firefox> [...more]
//
// For each configuration: 90 frames are given to the encoder one frame interval apart (30 per
// second) with no flush until the end, as a camera would. Printed, one JSON line each:
//   supported   what VideoEncoder.isConfigSupported answered
//   out         chunks put out; beforeFlush: how many of them without being asked
//   p50, p95    milliseconds from encode() to the chunk for the same timestamp
//   maxHeld     most frames given and not yet put out at any moment
//   reordered   a chunk came out with a timestamp not after the one before it
//   errs        the encoder's own error names
// Synthetic frames from a canvas. Numbers from one machine say nothing about another.
import http from "node:http";

const { chromium, firefox } = await import(`${process.env.PW}/index.mjs`);
const BRAVE = process.env.BRAVE ?? "/Applications/Brave Browser.app/Contents/MacOS/Brave Browser";

/** Runs in the page. */
const inPage = async (list) => {
  const paced = async (config, n = 90) => {
    const sent = new Map();
    const lat = [];
    const errs = [];
    let out = 0;
    let maxHeld = 0;
    let reordered = false;
    let last;
    const supported = await VideoEncoder.isConfigSupported(config).then(
      (s) => s.supported === true,
      (e) => `rejected ${e.name}`,
    );
    const enc = new VideoEncoder({
      output: (c) => {
        const t = sent.get(c.timestamp);
        if (t !== undefined) lat.push(performance.now() - t);
        out++;
        if (last !== undefined && c.timestamp <= last) reordered = true;
        last = c.timestamp;
      },
      error: (e) => errs.push(e.name),
    });
    try {
      enc.configure(config);
    } catch (e) {
      return { supported, error: `configure ${e.name}` };
    }
    const canvas = new OffscreenCanvas(config.width, config.height);
    const g = canvas.getContext("2d");
    for (let i = 0; i < n && enc.state === "configured"; i++) {
      g.fillStyle = `hsl(${(i * 7) % 360} 70% 50%)`;
      g.fillRect(0, 0, config.width, config.height);
      g.fillStyle = "#fff";
      g.fillRect((i * 9) % config.width, 40, 80, 80);
      const timestamp = Math.round((i * 1e6) / 30);
      const frame = new VideoFrame(canvas, { timestamp });
      sent.set(timestamp, performance.now());
      try {
        enc.encode(frame, { keyFrame: i === 0 });
      } catch (e) {
        errs.push(`encode ${e.name}`);
      }
      frame.close();
      maxHeld = Math.max(maxHeld, i + 1 - out);
      await new Promise((r) => setTimeout(r, 1000 / 30));
    }
    const beforeFlush = out;
    if (enc.state === "configured") await enc.flush().catch((e) => errs.push(`flush ${e.name}`));
    if (enc.state !== "closed") enc.close();
    lat.sort((a, b) => a - b);
    const q = (p) => (lat.length ? Math.round(lat[Math.min(lat.length - 1, Math.floor(p * lat.length))]) : null);
    return { supported, out, beforeFlush, p50: q(0.5), p95: q(0.95), maxHeld, reordered, errs: [...new Set(errs)] };
  };
  const results = [];
  for (const c of list) results.push({ config: `${c.codec} ${c.hardwareAcceleration} ${c.latencyMode} ${c.width}x${c.height}`, ...(await paced(c)) });
  return results;
};

const config = (codec, latencyMode, width = 640, height = 480, bitrate = 1_500_000, hardwareAcceleration = "prefer-hardware") => ({
  codec,
  width,
  height,
  framerate: 30,
  bitrate,
  bitrateMode: "constant",
  latencyMode,
  hardwareAcceleration,
  avc: { format: "annexb" },
});
const list = [];
for (const codec of ["avc1.640028", "avc1.4D401F", "avc1.42E01E"]) for (const mode of ["realtime", "quality"]) list.push(config(codec, mode));
list.push(config("avc1.42E01E", "quality", 640, 480, 1_500_000, "prefer-software"));
list.push(config("avc1.42E01E", "quality", 1280, 720, 4_000_000));
list.push(config("avc1.42E01E", "quality", 1920, 1080, 6_000_000));
list.push(config("avc1.640028", "quality", 1280, 720, 4_000_000));

const server = http.createServer((_, res) => res.writeHead(200, { "content-type": "text/html" }).end("<!doctype html><title>encode latency</title>")).listen(0, "127.0.0.1");
await new Promise((r) => server.once("listening", r));
for (const kind of process.argv.slice(2)) {
  const browser = kind === "brave" ? await chromium.launch({ executablePath: BRAVE, headless: true }) : await firefox.launch({ channel: "moz-firefox", headless: true });
  const page = await browser.newPage();
  await page.goto(`http://localhost:${server.address().port}/`);
  for (const r of await page.evaluate(inPage, list)) console.log(JSON.stringify({ engine: kind, version: browser.version(), ...r }));
  await browser.close();
}
server.close();
