// SPDX-License-Identifier: AGPL-3.0-or-later
// A working encoder keeps its latency mode whatever another publisher's questions come to (review
// 2026-12-27 of the repair, P1 "Another publisher can still change a working encoder").
//
// A blank local page, no call and no relay, like gate-compare.mjs: the repo's gate sources with the
// types stripped, the browser's real encoders, frames from a canvas. In each browser, twice:
//   1. a camera publisher asks about Baseline H.264 at 640x480, 30 frames per second, and builds a
//      live encoder at 320x240 the way Hang does (a shallow copy of the probe);          batch 1
//   2. a second publisher asks about the same size at 15 frames per second. In the "refused" run
//      the browser's own answer to every 15 fps question is forced to `supported: false`; in the
//      "control" run it is left alone;
//   3. the camera's encoder gets a new bitrate at 320x240;                                batch 2
//   4. the same encoder is resized back to 640x480;                                       batch 3
//   5. a fresh encoder is built from the camera's probe.                                  batch 4
// Expected in both runs: ten chunks from every batch, no encoder error, and the browser's own
// `configure` received the same latency mode in all four. The forced refusal shows the consequence
// of a conflicting result; it does not show that a browser refuses such a share by itself.
//
//   PW=<dir of playwright-core> node gate-overlap.mjs <brave|firefox> [out dir]
import { createServer } from "node:http";
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { stripTypeScriptTypes } from "node:module";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const { chromium, firefox } = await import(`${process.env.PW}/index.mjs`);
const root = join(dirname(fileURLToPath(import.meta.url)), "../..");
const MODULES = ["/call/codec-policy.ts", "/call/encode-probe.ts", "/page/encoder-gate.ts"];
const [kind, outDir] = process.argv.slice(2);
if (kind !== "brave" && kind !== "firefox") throw new Error("usage: gate-overlap.mjs <brave|firefox> [out dir]");

const server = createServer((req, res) => {
  const path = new URL(req.url, "http://x").pathname;
  if (path === "/") return void res.writeHead(200, { "content-type": "text/html" }).end("<!doctype html><title>gate overlap</title>");
  if (!MODULES.includes(path)) return void res.writeHead(404).end();
  res.writeHead(200, { "content-type": "text/javascript" }).end(stripTypeScriptTypes(readFileSync(join(root, path), "utf8")));
});
await new Promise((r) => server.listen(0, "127.0.0.1", r));
const origin = `http://127.0.0.1:${server.address().port}`;

/** Runs in the page. `refuse`: the browser's own answer to every 15 fps question is false. */
async function overlap(refuse) {
  const BASELINE = "avc1.42E01E";
  const probe = (framerate) => ({ codec: BASELINE, width: 640, height: 480, framerate, bitrate: 1_500_000, bitrateMode: "constant", latencyMode: "realtime", hardwareAcceleration: "prefer-software", avc: { format: "annexb" } });
  const Native = VideoEncoder;
  const own = Native.isConfigSupported.bind(Native);
  Native.isConfigSupported = (c) => (refuse && c?.framerate === 15 ? Promise.resolve({ supported: false, config: c }) : own(c));
  const seen = [];
  const configure = Native.prototype.configure;
  Native.prototype.configure = function (c) {
    seen.push({ size: `${c?.width}x${c?.height}`, framerate: c?.framerate ?? null, latencyMode: c?.latencyMode ?? null, bitrate: c?.bitrate ?? null });
    return configure.call(this, c);
  };
  const { installEncoderGate } = await import("/page/encoder-gate.ts");
  const gate = installEncoderGate();
  const decisions = [];
  gate.onDecision((d) => decisions.push({ framerate: d.probe.framerate, accepted: d.accepted ?? null, verified: d.verified, refusal: d.refusal ?? null, realtime: d.realtime ?? null, quality: d.quality ?? null }));
  const Gated = VideoEncoder;

  const feed = async (e, width, height) => {
    const canvas = new OffscreenCanvas(width, height);
    const g = canvas.getContext("2d");
    for (let i = 0; i < 10; i++) {
      g.fillStyle = `rgb(${(i * 40) % 255}, 80, 160)`;
      g.fillRect(0, 0, width, height);
      g.fillStyle = "white";
      g.fillRect(i * 20, i * 10, 60, 60);
      const f = new VideoFrame(canvas, { timestamp: Math.round(performance.now() * 1000) });
      if (e.state === "configured") e.encode(f, { keyFrame: i === 0 });
      f.close();
      await new Promise((r) => setTimeout(r, 33));
    }
  };
  /** One encoder and what came out of it; `run` configures it as Hang would and feeds ten frames. */
  const encoder = () => {
    const x = { chunks: 0, error: null };
    const e = new Gated({ output: () => x.chunks++, error: (err) => (x.error = err?.name ?? "error") });
    return {
      async run(name, config) {
        const from = x.chunks;
        const at = seen.length;
        let error = null;
        try {
          if (e.state === "closed") throw new DOMException("the encoder is closed", "InvalidStateError");
          e.configure(config);
          await feed(e, config.width, config.height);
          if (e.state === "configured") await Promise.race([e.flush(), new Promise((r) => setTimeout(r, 4000))]);
        } catch (err) {
          error = err?.name ?? "error";
        }
        return { batch: name, chunks: x.chunks - from, error: x.error ?? error, state: e.state, nativeConfigureSaw: seen[at] ?? null };
      },
      close: () => e.state !== "closed" && e.close(),
    };
  };

  const batches = [];
  // The camera: its own publishing record, its question, its live encoder.
  const cameraRecord = gate.begin();
  const camera = probe(30);
  const cameraAnswer = (await Gated.isConfigSupported(camera)).supported;
  const live = encoder();
  batches.push(await live.run("1: camera live at 320x240", { ...camera, width: 320, height: 240, bitrate: 400_000 }));
  // A second publisher, while the camera's record is open: the same size at 15 frames per second.
  const otherRecord = gate.begin();
  const otherAnswer = (await Gated.isConfigSupported(probe(15))).supported;
  batches.push(await live.run("2: camera, new bitrate at 320x240", { ...camera, width: 320, height: 240, bitrate: 300_000 }));
  batches.push(await live.run("3: camera, resized back to 640x480", { ...camera }));
  live.close();
  const fresh = encoder();
  batches.push(await fresh.run("4: a fresh encoder from the camera's probe", { ...camera }));
  fresh.close();
  otherRecord.end();
  cameraRecord.end();
  Native.prototype.configure = configure;
  return { userAgent: navigator.userAgent, cameraAnswer, otherAnswer, decisions, batches };
}

const b =
  kind === "brave"
    ? await chromium.launch({ executablePath: "/Applications/Brave Browser.app/Contents/MacOS/Brave Browser", headless: true })
    : await firefox.launch({ channel: "moz-firefox", headless: true });
const out = { name: "gate-overlap", engine: kind, version: b.version(), runs: {}, checks: {} };
try {
  for (const [name, refuse] of [["control", false], ["refused", true]]) {
    // A new page each time: the gate is installed once per page.
    const page = await (await b.newContext()).newPage();
    const lines = [];
    page.on("console", (m) => /^call: /.test(m.text()) && lines.push(m.text()));
    await page.goto(origin);
    out.runs[name] = { ...(await page.evaluate(overlap, refuse)), consoleLines: lines };
    await page.close();
  }
  const { control, refused } = out.runs;
  const modes = (r) => [...new Set(r.batches.map((x) => x.nativeConfigureSaw?.latencyMode ?? "none"))];
  const c = out.checks;
  c.cameraAcceptedInBothRuns = control.cameraAnswer === true && refused.cameraAnswer === true;
  c.theOtherQuestionWasRefusedOnlyWhenForced = control.otherAnswer === true && refused.otherAnswer === false;
  c.controlTenChunksInEveryBatch = control.batches.every((x) => x.chunks === 10 && x.error === null);
  c.refusedTenChunksInEveryBatch = refused.batches.every((x) => x.chunks === 10 && x.error === null);
  c.oneLatencyModeInTheControlRun = modes(control).length === 1 && modes(control)[0] !== "none";
  c.theSameLatencyModeAfterTheRefusal = modes(refused).length === 1 && modes(refused)[0] === modes(control)[0];
  out.latencyModes = { control: modes(control), refused: modes(refused) };
} catch (e) {
  out.error = String(e?.message ?? e).slice(0, 400);
} finally {
  await b.close().catch(() => {});
  server.close();
}
out.failedChecks = Object.entries(out.checks).filter(([, v]) => v !== true).map(([k]) => k);
out.pass = !out.error && out.failedChecks.length === 0 && Object.keys(out.checks).length > 0;
if (outDir) {
  mkdirSync(outDir, { recursive: true });
  writeFileSync(join(outDir, `gate-overlap-${kind}.json`), JSON.stringify(out, null, 1));
}
console.log(JSON.stringify({ engine: kind, version: out.version, pass: out.pass, failedChecks: out.failedChecks, latencyModes: out.latencyModes, batches: Object.fromEntries(Object.entries(out.runs).map(([k, r]) => [k, r.batches.map((x) => `${x.chunks}${x.error ? ` ${x.error}` : ""} ${x.nativeConfigureSaw?.latencyMode ?? "-"}`)])), error: out.error }));
process.exit(out.pass ? 0 : 1);
