// SPDX-License-Identifier: AGPL-3.0-or-later
// What the SENDER is told when the browser cannot encode H.264 for the call (mjolnir-rurh.5.2).
// One person joins alone; the browser's encoder is replaced, before the page loads, by one that
// fails in a chosen way. Acts only as a client, like drive.mjs: a browser on this Mac and
// `mj relay token`. A session lasts a few seconds (the `silent` case: about 15 s).
//
//   PW=<dir of playwright-core> MJ=<mj binary with `relay token`> PAGE=<call page URL> \
//     node no-video.mjs <brave|firefox> <refused|errors|empty|noframe|silent> [...more cases]
//
//   refused  isConfigSupported answers supported:false for every H.264 config
//            -> video_codec_unsupported: the one case the browser itself says no
//   errors   isConfigSupported answers true; every H.264 encoder then reports an EncodingError
//            -> video_encoder_error, never video_codec_unsupported
//   empty    isConfigSupported answers true; an H.264 encoder's flush completes with no chunk
//            -> never video_codec_unsupported (review 2026-12-27, finding 2)
//   noframe  the gate's synthetic test picture cannot be allocated (VideoFrame from a buffer throws)
//            -> never video_codec_unsupported; the gate makes no claim (the same finding)
//   silent   isConfigSupported answers true; an H.264 encoder never puts out a chunk and never errors
//            -> video_unavailable after the 10 s rule, never video_codec_unsupported
//
// Secrets: the token goes from `mj` into the page's text box and nowhere else. Prints one JSON line
// per case with codes and booleans only.
import { execFile } from "node:child_process";

const { chromium, firefox } = await import(`${process.env.PW}/index.mjs`);
const [kind, ...cases] = process.argv.slice(2);
const PAGE = process.env.PAGE ?? "https://call.worldtree.network/call";
const MJ = process.env.MJ ?? "mj";
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

const STUBS = {
  refused: `(() => { const o = VideoEncoder.isConfigSupported.bind(VideoEncoder); VideoEncoder.isConfigSupported = async (c) => (String(c.codec).startsWith("avc1") ? { supported: false, config: c } : o(c)); })();`,
  // The error is reported asynchronously and flush rejects, as Firefox 161 does for realtime H.264.
  errors: `(() => { const N = VideoEncoder; globalThis.VideoEncoder = class extends N {
    constructor(init) { super(init); this.__init = init; }
    configure(c) { if (!String(c.codec).startsWith("avc1")) return super.configure(c); this.__bad = true; queueMicrotask(() => this.__init.error(new DOMException("The given encoding is not supported.", "EncodingError"))); }
    encode(f, o) { if (!this.__bad) return super.encode(f, o); }
    flush() { return this.__bad ? Promise.reject(new DOMException("The given encoding is not supported.", "EncodingError")) : super.flush(); }
    get state() { return this.__bad ? "configured" : super.state; }
  }; })();`,
  empty: `(() => { const N = VideoEncoder; globalThis.VideoEncoder = class extends N {
    configure(c) { if (!String(c.codec).startsWith("avc1")) return super.configure(c); this.__bad = true; }
    encode(f, o) { if (!this.__bad) return super.encode(f, o); }
    flush() { return this.__bad ? Promise.resolve() : super.flush(); }
    get state() { return this.__bad ? "configured" : super.state; }
  }; })();`,
  // Only a frame built from raw bytes fails, as an allocation failure would: frames from a camera or a canvas still work.
  noframe: `(() => { const N = VideoFrame; globalThis.VideoFrame = new Proxy(N, { construct(t, args, nt) {
    if (ArrayBuffer.isView(args[0]) || args[0] instanceof ArrayBuffer) throw new RangeError("Array buffer allocation failed");
    return Reflect.construct(t, args, nt);
  } }); })();`,
  silent: `(() => { const N = VideoEncoder; globalThis.VideoEncoder = class extends N {
    configure(c) { if (!String(c.codec).startsWith("avc1")) return super.configure(c); this.__bad = true; }
    encode(f, o) { if (!this.__bad) return super.encode(f, o); }
    flush() { return this.__bad ? new Promise(() => {}) : super.flush(); }
    get state() { return this.__bad ? "configured" : super.state; }
  }; })();`,
};

async function mint(command) {
  const m = /^mj relay token ([A-Za-z0-9_-]{1,64}) (host-[A-Za-z0-9_-]{1,64}) --json$/.exec(command.trim());
  if (!m) throw new Error("the page shows an unexpected command");
  const r = await new Promise((resolve) => execFile(MJ, ["relay", "token", m[1], m[2], "--json"], { timeout: 60000 }, (err, stdout) => resolve({ ok: !err, stdout })));
  if (!r.ok) throw new Error("mj relay token failed");
  return r.stdout;
}

let failed = false;
for (const name of cases) {
  if (!STUBS[name]) throw new Error(`unknown case ${name}`);
  const b =
    kind === "brave"
      ? await chromium.launch({ executablePath: "/Applications/Brave Browser.app/Contents/MacOS/Brave Browser", headless: true, args: ["--use-fake-device-for-media-stream", "--use-fake-ui-for-media-stream"] })
      : await firefox.launch({ channel: "moz-firefox", headless: true, firefoxUserPrefs: { "media.navigator.streams.fake": true, "media.navigator.permission.disabled": true, "media.volume_scale": "0.0" } });
  const out = { engine: kind, version: b.version(), case: name };
  try {
    const ctx = await b.newContext(kind === "brave" ? { permissions: ["camera", "microphone"] } : {});
    await ctx.addInitScript(STUBS[name]);
    const page = await ctx.newPage();
    const lines = [];
    page.on("console", (m) => /^call: /.test(m.text()) && lines.push(m.text().replace(/\d+x\d+/g, "WxH")));
    await page.goto(PAGE);
    await page.click("#start-call");
    await page.fill("#owner-mint-paste", await mint(await page.textContent("#owner-mint-cmd")));
    await page.click("#owner-mint-accept");
    await page.click("#join");
    const t0 = Date.now();
    const read = async () => ({ code: await page.getAttribute("#video-state", "data-code"), text: await page.textContent("#video-state"), audio: await page.getAttribute("#audio-state", "data-code"), status: await page.getAttribute("#status", "data-code") });
    // The first settled state, then what it says a little later (a late codec verdict replaces a timeout).
    let s = await read();
    const seen = [];
    // Watched for the whole time, whatever is shown first: a diagnosis that arrives late is seen too.
    const until = name === "refused" ? 25000 : 17000;
    while (Date.now() - t0 < until) {
      s = await read();
      if (seen.at(-1)?.code !== s.code) seen.push({ code: s.code, atMs: Date.now() - t0 });
      if (name === "refused" && s.code === "video_codec_unsupported") break;
      await sleep(200);
    }
    // The microphone starts on its own; give it its time, so "audio still live" is a real check.
    for (const end = Date.now() + 10000; Date.now() < end && s.audio === "audio_idle"; await sleep(200)) s = await read();
    out.videoStates = seen;
    out.final = { video: s.code, audio: s.audio, status: s.status };
    out.saysCannotBeSent = /cannot be sent from this browser/.test(s.text ?? "");
    out.saysTenSeconds = /10 seconds/.test(s.text ?? "");
    out.consoleLines = { refusedCandidates: lines.filter((l) => /candidate refused/.test(l)).length, kinds: [...new Set(lines.map((l) => /refused, (\w+) /.exec(l)?.[1]).filter(Boolean))], outcomes: [...new Set(lines.map((l) => /realtime=\w+ quality=\w+/.exec(l)?.[0]).filter(Boolean))] };
    out.saysEncoderError = /encoder reported an error/.test(s.text ?? "");
    out.saysNotBeingSent = /not being sent/.test(s.text ?? "");
    out.everSaidUnsupported = seen.some((x) => x.code === "video_codec_unsupported");
    out.consoleLines.untested = lines.filter((l) => /could not be tested/.test(l)).length;
    const want = {
      refused: () => s.code === "video_codec_unsupported" && out.saysCannotBeSent,
      errors: () => s.code === "video_encoder_error" && out.saysEncoderError && !out.everSaidUnsupported,
      // Hang itself reports "no supported codec" once every candidate was refused: an encoder error.
      empty: () => (s.code === "video_encoder_error" || s.code === "video_unavailable") && out.saysNotBeingSent && !out.everSaidUnsupported,
      // No claim by the gate: whatever Hang's own probe then finds, it is not "unsupported".
      noframe: () => ["video_live", "video_encoder_error", "video_unavailable"].includes(s.code) && !out.everSaidUnsupported && out.consoleLines.untested > 0,
      silent: () => s.code === "video_unavailable" && out.saysTenSeconds && !out.everSaidUnsupported,
    }[name]();
    out.pass = want && s.audio === "audio_live" && s.status === "connected";
    await page.click("#leave");
  } catch (e) {
    out.error = String(e?.message ?? e).slice(0, 200);
    out.pass = false;
  } finally {
    await b.close().catch(() => {});
  }
  failed ||= !out.pass;
  console.log(JSON.stringify(out));
}
process.exit(failed ? 1 : 0);
