// Late-join the pinned <moq-watch> after a Chromium WHIP publish.
// Env: P, EDGE, PAGES, WATCH, CHROMIUM_BIN
import { createRequire } from "node:module";
const { chromium } = createRequire("/tmp/mjolnir-hang-pw/package.json")("playwright");
import fs from "node:fs";

const P = process.env.P;
const EDGE = process.env.EDGE || "http://127.0.0.1:8088";
const PAGES = process.env.PAGES || "http://127.0.0.1:18124";
const WATCH = process.env.WATCH || "http://127.0.0.1:18125";
const out = (o) => console.log(JSON.stringify(o));
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const tok = fs.readFileSync(`${P}/alice.tok`, "utf8").trim();
const relay = fs.readFileSync(`${P}/relay.txt`, "utf8").trim();
const port = relay.split(":").pop();
const relayHost = process.env.RELAY_HOST || "127.0.0.1";
const watchUrl = `http://${relayHost}:${port}/?jwt=${encodeURIComponent(tok)}`;

const browsers = [];
function launch(who) {
  const args = [
    "--autoplay-policy=no-user-gesture-required",
    "--use-fake-ui-for-media-stream",
    "--use-fake-device-for-media-stream",
  ];
  if (who) {
    args.push(`--use-file-for-fake-video-capture=${P}/${who}.y4m`);
    args.push(`--use-file-for-fake-audio-capture=${P}/${who}.wav`);
  }
  return chromium.launch({
    headless: true,
    executablePath: process.env.CHROMIUM_BIN,
    args,
  });
}

async function publish(codec) {
  const br = await launch("alice");
  browsers.push(br);
  const ctx = await br.newContext({ permissions: ["camera", "microphone"] });
  const page = await ctx.newPage();
  page.on("pageerror", (e) => console.error("pub pageerror", String(e)));
  page.on("console", (m) => {
    if (process.env.VERBOSE) console.error("pub", m.text());
  });
  const root = process.env.ROOT;
  await page.goto(`${PAGES}/rtc.html?edge=${encodeURIComponent(EDGE)}&room=${process.env.ROOM || "cam"}#t=${tok}`);
  await page.waitForFunction(() => window.ready);
  await page.evaluate((expected) => {
    const orig = window.fetch.bind(window);
    window.fetch = (url, opts = {}) => {
      const headers = new Headers(opts.headers || {});
      if (String(url).includes("/whip/") || String(url).includes("/whep/") || String(url).includes("/admit")) {
        headers.set("x-mjolnir-root", expected);
      }
      return orig(url, { ...opts, headers });
    };
  }, root);
  const r = await page.evaluate(
    ([b, vc, token]) => window.publish(b, vc, token).catch((e) => ({ error: String(e.message || e) })),
    ["alice/cam", codec, tok],
  );
  return { page, br, result: r };
}

async function watch() {
  const br = await launch(null);
  browsers.push(br);
  const page = await br.newPage();
  page.on("pageerror", (e) => console.error("watch pageerror", String(e)));
  page.on("console", (m) => console.error("watch", m.type(), m.text()));
  const href = `${WATCH}/?url=${encodeURIComponent(watchUrl)}&name=${encodeURIComponent("alice/cam")}`;
  await page.goto(href);
  await page.waitForFunction(() => typeof window.sample === "function");
  await page.mouse.click(20, 20);
  await page.waitForFunction(() => (window.sample().videoFrames || 0) > 10, null, { timeout: 8000 }).catch(() => {});
  await page.evaluate(() => {
    const ctxs = [];
    const p = document.querySelector("moq-watch");
    const c = p?.audio?.out?.context?.peek?.();
    if (c && c.state === "suspended") ctxs.push(c.resume());
    return Promise.all(ctxs);
  });
  return page;
}

async function samples(page, n, gap) {
  const rows = [];
  for (let i = 0; i < n; i++) {
    if (i) await sleep(gap);
    rows.push(await page.evaluate(() => window.sample()));
  }
  return rows;
}

function moved(a, b) {
  if (!a?.picture || !b?.picture) return false;
  const d = (x, y) => x.some((v, i) => Math.abs(v - y[i]) > 8);
  return d(a.picture.left, b.picture.left) || d(a.picture.right, b.picture.right);
}

const codec = process.argv[2] || "VP8";
try {
  const pub = await publish(codec);
  out({ step: "publish", codec, browser: process.env.BROWSER_NAME || "chromium", ...pub.result });
  if (pub.result.error) process.exitCode = 2;
  else {
    await sleep(2500);
    const page = await watch();
    const first = await samples(page, 2, 1500);
    out({ step: "late-join", codec, samples: first, moved: moved(first[0], first[1]) });
    const shifted = await pub.page.evaluate(async () => {
      const pc = window.pcs["pub:alice/cam"];
      const sender = pc?.getSenders?.().find((s) => s.track && s.track.kind === "video");
      if (!sender?.track?.applyConstraints) return { error: "no video track" };
      try {
        await sender.track.applyConstraints({ width: 640, height: 360, frameRate: 30 });
        return { settings: sender.track.getSettings() };
      } catch (e) {
        return { error: String(e.message || e), settings: sender.track.getSettings() };
      }
    });
    await sleep(3000);
    const after = await page.evaluate(() => window.sample());
    out({ step: "catalog", codec, shifted, after });
  }
} catch (e) {
  out({ step: "error", codec, error: String(e.stack || e) });
  process.exitCode = 1;
} finally {
  for (const b of browsers) await b.close().catch(() => {});
}
