// Self-check of diag.mjs capture (not an I2 run): a spawn-error-shaped console.error with a nested
// cause, an unhandled rejection, and a real VideoEncoder probe/configure/encode in the page.
// Usage: node diag-smoke.mjs <url>   env: FF_PW, FF_BIN, PW
import { DIAG_INIT, collect, redact } from "./diag.mjs";
const url = process.argv[2];
let ok = true;
for (const [type, pw, exe] of [["firefox", process.env.FF_PW, process.env.FF_BIN], ["chromium", process.env.PW, "/usr/bin/chromium"]]) {
  const m = await import(`${pw}/node_modules/playwright/index.mjs`);
  const b = await m[type].launch({ executablePath: exe });
  const ctx = await b.newContext();
  await ctx.addInitScript(DIAG_INIT);
  const p = await ctx.newPage();
  await p.goto(url);
  await p.evaluate(async () => {
    const inner = new TypeError("inner SECRETTOKEN123 cause");
    console.error("spawn error", new Error("no supported codec", { cause: inner }));
    Promise.reject(new RangeError("unhandled one"));
    const c = { codec: "avc1.42E01E", width: 320, height: 180, bitrate: 500000, framerate: 30, avc: { format: "annexb" } };
    await VideoEncoder.isConfigSupported(c);
    const e = new VideoEncoder({ output: () => {}, error: () => {} });
    e.configure(c);
    const canvas = new OffscreenCanvas(320, 180);
    canvas.getContext("2d").fillRect(0, 0, 10, 10);
    const f = new VideoFrame(canvas, { timestamp: 0 });
    e.encode(f, { keyFrame: true });
    f.close();
    await e.flush();
    await new Promise((r) => setTimeout(r, 200));
  });
  const d = redact(await collect(p), ["SECRETTOKEN123"]);
  const spawn = d.console.find((x) => x.args[0] === "spawn error");
  const checks = {
    spawnMessage: spawn?.args[1]?.message === "no supported codec",
    spawnStack: (spawn?.args[1]?.stack ?? "").length > 0,
    causeChain: spawn?.args[1]?.cause?.errorName === "TypeError" && spawn.args[1].cause.message === "inner [REDACTED] cause",
    rejection: d.console.some((x) => x.level === "unhandledrejection" && x.args[0]?.message === "unhandled one"),
    probe: d.webcodecs.probes.some((x) => x.kind === "VideoEncoder" && x.config.codec === "avc1.42E01E" && x.supported === true),
    configure: d.webcodecs.configures.length === 1,
    encodeOutput: d.webcodecs.encoders[0]?.encodes === 1 && d.webcodecs.encoders[0]?.outputs.key === 1,
    redacted: !JSON.stringify(d).includes("SECRETTOKEN123"),
  };
  const pass = Object.values(checks).every(Boolean);
  ok &&= pass;
  console.log("DIAG-SMOKE " + JSON.stringify({ browser: type, version: b.version(), pass, checks, decoderConfig: d.webcodecs.encoders[0]?.decoderConfig }));
  await b.close();
}
process.exit(ok ? 0 : 1);
