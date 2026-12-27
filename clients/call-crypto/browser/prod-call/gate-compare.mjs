// SPDX-License-Identifier: AGPL-3.0-or-later
// What the encoder gate changes in a real browser, question by question (review 2026-12-27, finding 8).
//
// A blank local page, no call and no relay. In each browser:
//   1. every question is put to the browser's own `VideoEncoder.isConfigSupported`;
//   2. the page's gate is installed (the repo's page/encoder-gate.ts, types stripped, nothing else);
//   3. the same questions are put to the installed class;
//   4. an encoder is built from the installed class for each accepted candidate, configured the way
//      Hang configures a live encoder, and fed real frames; what the browser's own `configure`
//      received is recorded, and whether chunks came out.
// The output says, per question, whether the answer and the whole returned config are the same,
// and lists every difference. Nothing here is a secret; no network beyond localhost.
//
// What is required (review of the repair, P2), or the driver exits non-zero:
//   * a question that is not exactly one of Hang's probes gets the browser's own answer, value for
//     value, and no throwaway encoder is built for it;
//   * for one of Hang's probes the only difference allowed is `supported: true -> false` where the
//     gate recorded a refusal; the returned config is the browser's, value for value;
//   * every accepted candidate, built the way Hang builds a live encoder (a shallow copy of its
//     probe), gives ten chunks from ten frames with no error, and the browser's own `configure`
//     received the latency mode the gate accepted.
//
//   PW=<dir of playwright-core> node gate-compare.mjs <brave|firefox> [...]
import { createServer } from "node:http";
import { readFileSync } from "node:fs";
import { stripTypeScriptTypes } from "node:module";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const { chromium, firefox } = await import(`${process.env.PW}/index.mjs`);
const root = join(dirname(fileURLToPath(import.meta.url)), "../..");
const MODULES = ["/call/codec-policy.ts", "/call/encode-probe.ts", "/page/encoder-gate.ts"];

const server = createServer((req, res) => {
  const path = new URL(req.url, "http://x").pathname;
  if (path === "/") return void res.writeHead(200, { "content-type": "text/html" }).end("<!doctype html><title>gate compare</title>");
  if (!MODULES.includes(path)) return void res.writeHead(404).end();
  res.writeHead(200, { "content-type": "text/javascript" }).end(stripTypeScriptTypes(readFileSync(join(root, path), "utf8")));
});
await new Promise((r) => server.listen(0, "127.0.0.1", r));
const origin = `http://127.0.0.1:${server.address().port}`;

/** Runs in the page. */
async function compare() {
  const CANDIDATES = ["avc1.640028", "avc1.4D401F", "avc1.42E01E"];
  const probe = (codec, hardwareAcceleration, width = 640, height = 480) => ({ codec, width, height, framerate: 30, bitrate: 1_500_000, bitrateMode: "constant", latencyMode: "realtime", hardwareAcceleration, avc: { format: "annexb" } });
  const questions = [];
  for (const [w, h] of [[640, 480], [1280, 720]]) for (const hw of ["prefer-hardware", "prefer-software"]) for (const c of CANDIDATES) questions.push([`hang ${c} ${hw} ${w}x${h}`, probe(c, hw, w, h)]);
  questions.push(["hang probe with an unknown member", { ...probe(CANDIDATES[2], "prefer-software"), unknownMember: 1 }]);
  for (const c of CANDIDATES) questions.push([`hang quantizer ${c} prefer-software`, { ...probe(c, "prefer-software"), bitrateMode: "quantizer" }]);
  questions.push(["quantizer with an unknown member", { ...probe(CANDIDATES[2], "prefer-software"), bitrateMode: "quantizer", unknownMember: 1 }]);
  // Not Hang's probes: the gate must hand these to the browser untouched.
  questions.push(["avc1 quality mode", { ...probe(CANDIDATES[2], "prefer-software"), latencyMode: "quality" }]);
  questions.push(["avc1 avc format", { ...probe(CANDIDATES[2], "prefer-software"), avc: { format: "avc" } }]);
  questions.push(["avc1 variable bitrate", { ...probe(CANDIDATES[2], "prefer-software"), bitrateMode: "variable" }]);
  questions.push(["avc1 other profile string", { ...probe("avc1.64001F", "prefer-software") }]);
  questions.push(["avc1 minimal", { codec: CANDIDATES[2], width: 640, height: 480 }]);
  questions.push(["avc1 minimal with an unknown member", { codec: CANDIDATES[2], width: 640, height: 480, unknownMember: 1 }]);
  questions.push(["vp8", { codec: "vp8", width: 640, height: 480, framerate: 30, bitrate: 1_000_000, latencyMode: "realtime" }]);
  questions.push(["vp9", { codec: "vp09.00.10.08", width: 640, height: 480, framerate: 30, bitrate: 1_000_000, latencyMode: "realtime" }]);
  questions.push(["av1", { codec: "av01.0.04M.08", width: 640, height: 480, framerate: 30, bitrate: 1_000_000, latencyMode: "realtime" }]);
  questions.push(["unknown codec", { codec: "bogus", width: 640, height: 480 }]);
  questions.push(["invalid: no codec", { width: 640, height: 480 }]);

  const ask = async (Class, q) => {
    const t0 = performance.now();
    try {
      const r = await Class.isConfigSupported(q);
      const c = r?.config;
      // Every member, in a fixed order, undefined shown as such: the whole normalized value.
      const whole = (v) => (v && typeof v === "object" ? `{${Object.keys(v).sort().map((k) => `${k}:${whole(v[k])}`).join(",")}}` : String(v));
      return {
        supported: r?.supported,
        keys: c && typeof c === "object" ? Object.keys(c).sort().join(",") : String(c),
        config: whole(c),
        latencyMode: c?.latencyMode ?? null,
        bitrateMode: c?.bitrateMode ?? null,
        sameObject: c === q,
        ms: Math.round(performance.now() - t0),
      };
    } catch (e) {
      return { threw: e?.name ?? "error", ms: Math.round(performance.now() - t0) };
    }
  };

  const Native = VideoEncoder;
  const native = [];
  for (const [name, q] of questions) native.push([name, await ask(Native, q)]);

  // What reaches the browser's own configure from now on.
  const seen = [];
  const configure = Native.prototype.configure;
  Native.prototype.configure = function (c) {
    seen.push({ codec: c?.codec, size: `${c?.width}x${c?.height}`, latencyMode: c?.latencyMode ?? null, bitrateMode: c?.bitrateMode ?? null, hw: c?.hardwareAcceleration ?? null });
    return configure.call(this, c);
  };

  const { installEncoderGate } = await import("/page/encoder-gate.ts");
  const gate = installEncoderGate();
  const decisions = [];
  // The probe objects themselves, in the order of `decisions`: a live config is a copy of its probe.
  const asked = [];
  gate.onDecision((d) => {
    asked.push(d.probe);
    decisions.push({ codec: d.probe.codec, hw: d.probe.hardwareAcceleration, size: `${d.probe.width}x${d.probe.height}`, accepted: d.accepted ?? null, verified: d.verified, refusal: d.refusal ?? null, realtime: d.realtime ?? null, quality: d.quality ?? null, evidence: d.evidence });
  });
  const Gated = VideoEncoder;
  const gated = [];
  const t0 = performance.now();
  for (const [name, q] of questions) {
    const before = seen.length;
    const a = await ask(Gated, q);
    gated.push([name, { ...a, throwawayEncoders: seen.length - before }]);
  }
  const allMs = Math.round(performance.now() - t0);
  const throwaway = seen.length;

  // A live encoder, as Hang builds one for an accepted candidate: the probe's config at a smaller
  // size and another bitrate. Frames come from a canvas, as a camera's would not be available here.
  const live = [];
  const frames = async (width, height, n) => {
    const canvas = new OffscreenCanvas(width, height);
    const g = canvas.getContext("2d");
    const out = [];
    for (let i = 0; i < n; i++) {
      g.fillStyle = `rgb(${(i * 40) % 255}, 80, 160)`;
      g.fillRect(0, 0, width, height);
      g.fillStyle = "white";
      g.fillRect(i * 20, i * 10, 60, 60);
      out.push(new VideoFrame(canvas, { timestamp: Math.round((i * 1_000_000) / 30) }));
    }
    return out;
  };
  const encode = async (Class, config) => {
    let chunks = 0;
    let error = null;
    const before = seen.length;
    const e = new Class({ output: () => chunks++, error: (x) => (error = x?.name ?? "error") });
    try {
      e.configure(config);
      const fs = await frames(config.width, config.height, 10);
      for (const [i, f] of fs.entries()) {
        if (e.state === "configured") e.encode(f, { keyFrame: i === 0 });
        f.close();
        await new Promise((r) => setTimeout(r, 33));
      }
      if (e.state === "configured") await Promise.race([e.flush(), new Promise((r) => setTimeout(r, 4000))]).catch((x) => (error ??= x?.name ?? "flush"));
    } catch (x) {
      error ??= x?.name ?? "error";
    } finally {
      if (e.state !== "closed") e.close();
    }
    return { chunks, error, nativeConfigureSaw: seen[before] ?? null };
  };
  for (const [i, d] of decisions.entries()) {
    if (!d.accepted || d.size !== "640x480") continue;
    // As Hang derives it (pinned encoder.ts:822): a shallow copy of the probe, smaller, another bitrate.
    const config = { ...asked[i], width: 320, height: 240, bitrate: 400_000 };
    live.push({ candidate: `${d.codec} ${d.hw}`, gateAccepted: d.accepted, throughGate: await encode(Gated, config), withoutGate: await encode(Native, config) });
  }
  Native.prototype.configure = configure;
  return { userAgent: navigator.userAgent, native, gated, decisions, allMs, throwaway, live, installedIsSubclass: Object.getPrototypeOf(Gated) === Native };
}

let failed = false;
for (const kind of process.argv.slice(2)) {
  const b =
    kind === "brave"
      ? await chromium.launch({ executablePath: "/Applications/Brave Browser.app/Contents/MacOS/Brave Browser", headless: true })
      : await firefox.launch({ channel: "moz-firefox", headless: true });
  try {
    const page = await (await b.newContext()).newPage();
    const lines = [];
    page.on("console", (m) => /^call: /.test(m.text()) && lines.push(m.text()));
    await page.goto(origin);
    const r = await page.evaluate(compare);
    const differences = [];
    for (const [i, [name, n]] of r.native.entries()) {
      const g = r.gated[i][1];
      const d = [];
      if (n.threw !== g.threw) d.push(`threw ${n.threw ?? "no"} -> ${g.threw ?? "no"}`);
      if (n.supported !== g.supported) d.push(`supported ${n.supported} -> ${g.supported}`);
      if (n.keys !== g.keys) d.push(`config keys [${n.keys}] -> [${g.keys}]`);
      else if (n.config !== g.config) d.push(`config ${n.config} -> ${g.config}`);
      if (n.latencyMode !== g.latencyMode) d.push(`config.latencyMode ${n.latencyMode} -> ${g.latencyMode}`);
      if (n.bitrateMode !== g.bitrateMode) d.push(`config.bitrateMode ${n.bitrateMode} -> ${g.bitrateMode}`);
      if (n.sameObject !== g.sameObject) d.push(`returns the asked object ${n.sameObject} -> ${g.sameObject}`);
      if (d.length) differences.push({ question: name, differences: d });
    }
    // What is allowed to differ, and what the live encoders must do.
    const hang = (name) => /^hang avc1\.[0-9A-F]{6} prefer-(hardware|software) \d+x\d+$/.test(name);
    const refusedByGate = (name) => r.decisions.some((x) => name === `hang ${x.codec} ${x.hw} ${x.size}` && x.refusal !== null);
    const unexpected = differences.filter((x) => !(hang(x.question) && refusedByGate(x.question) && x.differences.length === 1 && x.differences[0] === "supported true -> false"));
    const strayEncoders = r.gated.filter(([name, g]) => !hang(name) && g.throwawayEncoders > 0).map(([name]) => name);
    const liveWrong = r.live.filter((x) => !(x.throughGate.chunks === 10 && x.throughGate.error === null && x.throughGate.nativeConfigureSaw?.latencyMode === x.gateAccepted)).map((x) => x.candidate);
    const checks = {
      installedIsSubclass: r.installedIsSubclass === true,
      noUnexpectedDifference: unexpected.length === 0,
      noEncoderForOtherQuestions: strayEncoders.length === 0,
      someCandidateAccepted: r.live.length > 0,
      everyAcceptedCandidateEncodesUnderItsMode: liveWrong.length === 0,
    };
    if (!Object.values(checks).every(Boolean)) failed = true;
    const out = {
      engine: kind,
      version: b.version(),
      questions: r.native.length,
      pass: Object.values(checks).every(Boolean),
      checks,
      unexpected,
      strayEncoders,
      liveWrong,
      installedIsSubclass: r.installedIsSubclass,
      differences,
      gateTotalMs: r.allMs,
      throwawayEncoders: r.throwaway,
      perQuestion: r.gated.filter(([, g]) => g.throwawayEncoders > 0 || g.ms > 50).map(([name, g]) => ({ question: name, ms: g.ms, throwawayEncoders: g.throwawayEncoders })),
      decisions: r.decisions,
      live: r.live,
      consoleLines: lines.length,
    };
    console.log(JSON.stringify(out, null, 1));
  } catch (e) {
    failed = true;
    console.log(JSON.stringify({ engine: kind, error: String(e?.message ?? e).slice(0, 400) }));
  } finally {
    await b.close().catch(() => {});
  }
}
server.close();
process.exit(failed ? 1 : 0);
