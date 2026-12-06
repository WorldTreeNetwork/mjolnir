// Diagnostic only (mjolnir-rurh.9.10 I2): which WebCodecs video encoders does each browser offer?
const url = process.argv[2];
const runs = [
  ["firefox", process.env.FF_PW, { executablePath: process.env.FF_BIN }],
  ["chromium", process.env.PW, { executablePath: "/usr/bin/chromium" }],
];
for (const [type, pw, opts] of runs) {
  const m = await import(`${pw}/node_modules/playwright/index.mjs`);
  const b = await m[type].launch(opts);
  const p = await b.newPage();
  await p.goto(url);
  const r = await p.evaluate(async () => {
    const out = { VideoEncoder: typeof VideoEncoder, AudioEncoder: typeof AudioEncoder, MediaStreamTrackProcessor: typeof MediaStreamTrackProcessor };
    for (const codec of ["avc1.42e01f", "avc1.640028", "vp8", "vp09.00.10.08", "av01.0.04M.08"]) {
      try {
        out[codec] = (await VideoEncoder.isConfigSupported({ codec, width: 640, height: 360, bitrate: 1e6, framerate: 30 })).supported;
      } catch (e) {
        out[codec] = `throws ${e}`;
      }
    }
    try { out.opus = (await AudioEncoder.isConfigSupported({ codec: "opus", sampleRate: 48000, numberOfChannels: 1 })).supported; } catch (e) { out.opus = `throws ${e}`; }
    return out;
  });
  console.log(JSON.stringify({ browser: type, version: b.version(), ...r }));
  await b.close();
}
