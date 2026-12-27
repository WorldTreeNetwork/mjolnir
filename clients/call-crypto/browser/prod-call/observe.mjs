// SPDX-License-Identifier: AGPL-3.0-or-later
// Code the prod-call driver runs INSIDE the call page. Test-only. It adds observation wraps and
// changes no page byte. It records counts and levels; never a URL query, a payload or a key.

/** Installed before any page script. State is kept under Symbol.for("mjolnir.prodcall"). */
export const OBSERVE = `(() => {
  const rec = { csp: [], streams: {}, transports: [], taps: [], decoders: {}, sampleAt: 0 };
  Object.defineProperty(globalThis, Symbol.for("mjolnir.prodcall"), { value: rec });
  addEventListener("securitypolicyviolation", (e) => rec.csp.push({ directive: String(e.violatedDirective), blocked: String(e.blockedURI).split(/[?#]/)[0] }));

  // moq-lite control streams this page opens, by type: the first byte written on each one
  // (js/net/src/lite/stream.ts at the pin). FETCH is what the subscription review asked to watch.
  const NAMES = ["Session", "Announce", "Subscribe", "Fetch", "Probe", "Goaway", "Track", "Auth", "Tracks", "Datagrams"];
  const fresh = new WeakSet(); // writables of bidirectional streams with nothing written yet
  if (globalThis.WebTransport) {
    const create = WebTransport.prototype.createBidirectionalStream;
    WebTransport.prototype.createBidirectionalStream = async function (...a) {
      const s = await create.apply(this, a);
      fresh.add(s.writable);
      return s;
    };
    const getWriter = WritableStream.prototype.getWriter;
    WritableStream.prototype.getWriter = function (...a) {
      const w = getWriter.apply(this, a);
      if (fresh.delete(this)) {
        const write = w.write;
        w.write = function (chunk) {
          delete w.write;
          const b = chunk && chunk.byteLength ? (chunk instanceof ArrayBuffer ? new Uint8Array(chunk)[0] : chunk[0]) : undefined;
          const n = NAMES[b] ?? "type " + b;
          rec.streams[n] = (rec.streams[n] ?? 0) + 1;
          return write.call(w, chunk);
        };
      }
      return w;
    };
    globalThis.WebTransport = new Proxy(WebTransport, { construct(t, args, nt) {
      const wt = Reflect.construct(t, args, nt);
      const r = { origin: new URL(args[0]).origin, state: "connecting", closed: null };
      rec.transports.push(r);
      wt.ready.then(() => { r.state = "ready"; }, (e) => { r.state = "failed: " + (e && e.name); });
      wt.closed.then((i) => { r.closed = { code: i && i.closeCode }; }, (e) => { r.closed = { error: String(e && e.name) }; });
      return wt;
    } });
  }

  // Everything the page sends to the speakers, measured just before the destination node. Only the
  // remote player connects to a destination; the page never plays its own microphone.
  const connect = AudioNode.prototype.connect;
  const taps = new WeakMap();
  AudioNode.prototype.connect = function (dest, ...rest) {
    const r = connect.call(this, dest, ...rest);
    if (dest instanceof AudioDestinationNode) {
      let t = taps.get(this);
      if (!t) {
        const an = new AnalyserNode(this.context, { fftSize: 8192, smoothingTimeConstant: 0 });
        t = { an, ctx: this.context, windows: 0, frozen: 0, loud: 0, maxRms: 0, peakHz: 0 };
        taps.set(this, t);
        rec.taps.push(t);
        const pcm = new Float32Array(an.fftSize);
        const spec = new Float32Array(an.frequencyBinCount);
        let clock = -1;
        let mark = [];
        setInterval(() => {
          an.getFloatTimeDomainData(pcm);
          t.windows++;
          // An analyser whose graph was closed or disconnected returns its last buffer for ever.
          // Count a window as heard only if the audio clock and the samples both moved.
          const now = [pcm[0], pcm[1000], pcm[4000], pcm[8191]];
          const still = t.ctx.state !== "running" || t.ctx.currentTime === clock || (now.some((v) => v !== 0) && now.every((v, i) => v === mark[i]));
          clock = t.ctx.currentTime;
          mark = now;
          if (still) return void t.frozen++;
          let sum = 0;
          for (const v of pcm) sum += v * v;
          const rms = Math.sqrt(sum / pcm.length);
          if (rms > 0.002) t.loud++;
          if (rms > t.maxRms) {
            t.maxRms = rms;
            an.getFloatFrequencyData(spec);
            let best = 1;
            for (let i = 2; i < spec.length; i++) if (spec[i] > spec[best]) best = i;
            t.peakHz = (best * t.ctx.sampleRate) / an.fftSize;
          }
        }, 100);
      }
      connect.call(this, t.an);
    }
    return r;
  };

  // Output and errors of the browser's own codecs, where the page runs them on the main thread, and
  // each distinct video encoder configuration.
  for (const name of ["VideoDecoder", "AudioDecoder", "VideoEncoder", "AudioEncoder"]) {
    const D = globalThis[name];
    if (!D) continue;
    const r = (rec.decoders[name] = { made: 0, outputs: 0, errors: [] });
    globalThis[name] = new Proxy(D, { construct(t, args, nt) {
      r.made++;
      const init = args[0];
      return Reflect.construct(t, [{ output: (...a) => { r.outputs++; return init.output(...a); }, error: (e) => { r.errors.push(String(e && e.name + ": " + e.message)); return init.error(e); } }], nt);
    } });
    if (name !== "VideoEncoder") continue;
    r.configs = [];
    const configure = D.prototype.configure;
    D.prototype.configure = function (c) {
      const k = [c.codec, c.width + "x" + c.height, c.latencyMode, c.bitrateMode, c.hardwareAcceleration].join(" ");
      if (!r.configs.includes(k)) r.configs.push(k);
      return configure.call(this, c);
    };
  }
})();`;

/** Runs in the page: one sample of its public state plus the counters above. Audio windows restart. */
export function sampleInPage() {
  const rec = globalThis[Symbol.for("mjolnir.prodcall")];
  const q = (s) => document.querySelector(s);
  const codeOf = (s) => q(s)?.dataset.code ?? null;
  const canvas = [...document.querySelectorAll("#stage canvas")].map((c) => {
    // Mean absolute difference per byte from the previous sample's 32x32 thumbnail: picture movement.
    const small = document.createElement("canvas");
    small.width = small.height = 32;
    const g = small.getContext("2d", { willReadFrequently: true });
    if (!c.width || !c.height) return { width: c.width, height: c.height, delta: null };
    g.drawImage(c, 0, 0, 32, 32);
    const px = g.getImageData(0, 0, 32, 32).data;
    const prev = c.__prev;
    c.__prev = px;
    let d = 0;
    if (prev) for (let i = 0; i < px.length; i++) d += Math.abs(px[i] - prev[i]);
    return { width: c.width, height: c.height, delta: prev ? Number((d / px.length).toFixed(2)) : null };
  });
  const audio = rec.taps.map((t) => {
    const r = { context: t.ctx.state, currentTime: Number(t.ctx.currentTime.toFixed(1)), windows: t.windows, frozenWindows: t.frozen, loudWindows: t.loud, maxRms: Number(t.maxRms.toFixed(4)), peakHz: Math.round(t.peakHz) };
    t.windows = t.frozen = t.loud = t.maxRms = t.peakHz = 0;
    return r;
  });
  return {
    state: q("#app")?.dataset.state ?? null,
    status: q("#status")?.textContent ?? null,
    video: { code: codeOf("#video-state"), codec: q("#video-state")?.dataset.codec ?? null, text: q("#video-state")?.textContent ?? null },
    microphone: codeOf("#audio-state"),
    audioReceive: codeOf("#audio-receive-state"),
    // `frames`: encoded frames the decoder accepted (input, not pictures). `paints`: samples in which
    // the page saw a newly painted picture on the tile, the evidence its "Video playing." rests on.
    peers: [...document.querySelectorAll("#peers li")].map((l) => ({ codec: l.dataset.codec, frames: Number(l.dataset.frames), paints: Number(l.dataset.paints ?? NaN), visible: l.dataset.visible ?? null, rendition: l.dataset.rendition ?? null, trackState: l.dataset.trackState ?? null })),
    peerStates: [...document.querySelectorAll("#peer-states li")].map((l) => l.dataset.states),
    // What the page tells this viewer about each remote person (mjolnir-rurh.5.3).
    peerVideo: [...document.querySelectorAll("#peer-states li")].map((l) => l.dataset.video ?? null),
    peerTracks: [...document.querySelectorAll("#peer-states li")].map((l) => l.dataset.tracks ?? null),
    tiles: [...document.querySelectorAll("#stage figure")].map((f) => ({ video: f.dataset.video ?? null, captionHasText: (f.querySelector("figcaption")?.textContent ?? "").includes(" — ") })),
    canvas,
    audio,
    decoders: JSON.parse(JSON.stringify(rec.decoders)),
    streams: { ...rec.streams },
    transports: JSON.parse(JSON.stringify(rec.transports)),
    csp: JSON.parse(JSON.stringify(rec.csp)),
  };
}

/**
 * Runs in the driver, on a console line that has already been redacted: every number becomes `#`.
 * One exception (mjolnir-rurh.9.2.2): on a `fetch error` line, the key of the refused group keeps
 * its last five digits and nothing more. Audio group keys are microseconds, 20 ms apart, so
 * `…20000` or `…40000` is a real audio group, and `…19999` or `…39999` a key that never existed.
 */
export function maskNumbers(line) {
  const plain = (d) => (/^(404|06)$/.test(d) ? d : "#");
  if (!line.startsWith("fetch error:")) return line.replace(/\b\d+(ms)?\b/g, plain);
  return line.replace(/\b(group[= ])(\d+)\b|\b\d+(?:ms)?\b/g, (all, name, key) => (name ? `${name}…${key.slice(-5)}` : plain(all)));
}
