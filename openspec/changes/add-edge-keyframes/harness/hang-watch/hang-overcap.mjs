// Chromium WHIP of the proven fake capture, then a second-token Hang watch.
// Starts the native hog only after two decoded samples move. No new control codec.
import { createRequire } from "node:module";
import { spawn } from "node:child_process";
import fs from "node:fs";
import { readyPair, stillMoving } from "./gate.mjs";

const { chromium } = createRequire(process.env.PW_PKG || "/tmp/mjolnir-hang-pw/package.json")("playwright");
const P = process.env.P;
const EDGE = process.env.EDGE;
const PAGES = process.env.PAGES;
const WATCH = process.env.WATCH;
const out = (o) => console.log(JSON.stringify(o));
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const pubTok = fs.readFileSync(process.env.PUB_TOKEN, "utf8").trim();
const watchTok = fs.readFileSync(process.env.WATCH_TOKEN, "utf8").trim();
if (pubTok === watchTok) {
  out({ step: "error", error: "reader token matches the publisher token" });
  process.exit(2);
}
const relayPort = process.env.RELAY_PORT;
const relayHost = process.env.RELAY_HOST;
const watchUrl = `http://${relayHost}:${relayPort}/?jwt=${encodeURIComponent(watchTok)}`;
const browsers = [];

function launch(who) {
  const args = ["--autoplay-policy=no-user-gesture-required", "--use-fake-ui-for-media-stream", "--use-fake-device-for-media-stream"];
  if (who) {
    args.push(`--use-file-for-fake-video-capture=${P}/${who}.y4m`);
    args.push(`--use-file-for-fake-audio-capture=${P}/${who}.wav`);
  }
  return chromium.launch({ headless: true, executablePath: process.env.CHROMIUM_BIN, args });
}

function sessionId(location) {
  if (!location || String(location).includes("eyJ")) return "";
  const parts = String(location).split("?")[0].split("/").filter(Boolean);
  return parts.at(-1) || "";
}

async function publish() {
  const br = await launch("alice");
  browsers.push(br);
  const page = await (await br.newContext({ permissions: ["camera", "microphone"] })).newPage();
  const root = process.env.ROOT;
  await page.goto(`${PAGES}/rtc.html?edge=${encodeURIComponent(EDGE)}&room=cam#t=${pubTok}`);
  await page.waitForFunction(() => window.ready);
  await page.evaluate((expected) => {
    const orig = window.fetch.bind(window);
    window.fetch = (url, opts = {}) => {
      const headers = new Headers(opts.headers || {});
      if (String(url).includes("/whip/") || String(url).includes("/admit")) headers.set("x-mjolnir-root", expected);
      return orig(url, { ...opts, headers });
    };
  }, root);
  const result = await page.evaluate(
    ([b, token]) => window.publish(b, "VP8", token).catch((e) => ({ error: String(e.message || e) })),
    ["alice/cam", pubTok],
  );
  return { page, result };
}

async function watch() {
  const br = await launch(null);
  browsers.push(br);
  const page = await br.newPage();
  await page.goto(`${WATCH}/?url=${encodeURIComponent(watchUrl)}&name=${encodeURIComponent("alice/cam")}`);
  await page.waitForFunction(() => typeof window.sample === "function");
  await page.mouse.click(20, 20);
  return page;
}

async function sample(page) {
  return page.evaluate(() => window.sample());
}

function countCap(path) {
  const text = fs.existsSync(path) ? fs.readFileSync(path, "utf8") : "";
  return text.split("ingest exceeded its cap plus burst").length - 1;
}

const postcap = process.env.POSTCAP_FILE;
try {
  const pub = await publish();
  const control = sessionId(pub.result.location);
  out({ step: "publish", location: control ? "present" : "absent", error: pub.result.error || null, connectMs: pub.result.connectMs ?? null });
  if (pub.result.error || !control) process.exit(2);
  await sleep(2500);
  const page = await watch();
  let first = await sample(page);
  let second = first;
  let ready = false;
  const readyDeadline = Date.now() + 12000;
  while (Date.now() < readyDeadline) {
    await sleep(1500);
    second = await sample(page);
    if (readyPair(first, second)) { ready = true; break; }
    first = second;
  }
  out({
    step: "ready",
    ready,
    frames: [first.videoFrames, second.videoFrames],
    stamps: [first.painted, second.painted],
    toneHz: [first.toneHz, second.toneHz],
  });
  if (!ready) process.exit(2);
  fs.writeFileSync(postcap, "");
  const child = spawn(process.env.HOG_BIN, [], {
    env: { ...process.env, HANG_CONTROL: "1", CONTROL_SESSION: control, POSTCAP_FILE: postcap },
    stdio: ["ignore", "pipe", "pipe"],
  });
  child.stdout.on("data", (buf) => process.stdout.write(buf));
  child.stderr.on("data", (buf) => process.stderr.write(buf));
  const edgeLog = process.env.EDGE_LOG;
  const deadline = Date.now() + Number(process.env.HOG_WAIT_MS || 70000);
  let caps = 0;
  while (Date.now() < deadline && caps !== 1) {
    caps = countCap(edgeLog);
    if (caps > 1) break;
    await sleep(100);
  }
  const atCap = await sample(page);
  await sleep(2000);
  const later = await sample(page);
  const moved = caps === 1 && readyPair(atCap, later) && stillMoving(atCap, later);
  fs.writeFileSync(postcap, moved ? "ok" : "fail");
  out({ step: "postcap", capLines: caps, frames: [atCap.videoFrames, later.videoFrames], stamps: [atCap.painted, later.painted], moved });
  const code = await new Promise((resolve) => child.once("exit", resolve));
  if (!moved || code !== 0) process.exitCode = 1;
} catch (e) {
  fs.writeFileSync(postcap, "fail");
  out({ step: "error", error: String(e.stack || e) });
  process.exitCode = 1;
} finally {
  for (const b of browsers) await b.close().catch(() => {});
}
