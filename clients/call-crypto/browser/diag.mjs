// I2 diagnostic capture for the publisher page (mjolnir-rurh.9). Observation only: nothing here
// changes what the page does. Installed with `context.addInitScript(DIAG_INIT)` before page code.
//  - console (every level) and window error / unhandledrejection, as STRUCTURED values: Error
//    name/message/stack and the full `cause` chain (and AggregateError members), deduplicated by
//    a digit-normalized signature with counts (bounded entries; each entry bounded at 64 KiB, so a
//    cause is never cut off by the 400-char console line the driver prints);
//  - WebCodecs calls the page actually makes: VideoEncoder/AudioEncoder isConfigSupported(config)
//    and results, configure(config), encode() input counts, output chunk counts/bytes by type,
//    encoder error callbacks and close(). Configs are codec metadata; no frame data is kept.
// The collector redacts every token/key representation before the result leaves the driver.

export const DIAG_INIT = `(() => {
  const D = (window.__diag = { console: [], dropped: 0, webcodecs: { probes: [], configures: [], encoders: [] } });
  const MAX = 300, ENTRY = 65536;
  const seen = new Map();
  const ser = (v, depth = 0, stack = []) => {
    if (depth > 8) return "[depth]";
    if (v === null || v === undefined || typeof v === "number" || typeof v === "boolean") return v;
    if (typeof v === "bigint") return String(v) + "n";
    if (typeof v === "string") return v;
    if (typeof v === "function") return "[function " + (v.name || "anonymous") + "]";
    if (stack.includes(v)) return "[cycle]";
    const next = [...stack, v];
    if (v instanceof Error || (typeof v === "object" && "message" in v && "stack" in v)) {
      const o = { errorName: v.name, message: String(v.message), stack: String(v.stack ?? "") };
      if ("code" in v) o.code = ser(v.code, depth + 1, next);
      if (v.cause !== undefined) o.cause = ser(v.cause, depth + 1, next);
      if (Array.isArray(v.errors)) o.errors = v.errors.map((e) => ser(e, depth + 1, next));
      return o;
    }
    if (typeof DOMException !== "undefined" && v instanceof DOMException) return { errorName: v.name, message: v.message, stack: String(v.stack ?? "") };
    if (Array.isArray(v)) return v.slice(0, 50).map((x) => ser(x, depth + 1, next));
    try {
      const o = {};
      for (const k of Object.keys(v).slice(0, 50)) o[k] = ser(v[k], depth + 1, next);
      if (!Object.keys(o).length) return "[" + (v.constructor?.name ?? "object") + "]";
      return o;
    } catch (e) {
      return "[unserializable " + String(e) + "]";
    }
  };
  const sig = (level, args) => level + "|" + JSON.stringify(args).replace(/[0-9]+/g, "#").slice(0, 400);
  const add = (level, raw) => {
    let args;
    try { args = raw.map((a) => ser(a)); } catch (e) { args = ["[capture failed " + e + "]"]; }
    let text = JSON.stringify(args);
    if (text.length > ENTRY) { args = [text.slice(0, ENTRY), "[entry truncated at " + ENTRY + " of " + text.length + "]"]; }
    const s = sig(level, args);
    const hit = seen.get(s);
    if (hit) { hit.count++; hit.lastMs = Math.round(performance.now()); return; }
    if (D.console.length >= MAX) { D.dropped++; return; }
    const e = { level, args, count: 1, firstMs: Math.round(performance.now()), lastMs: Math.round(performance.now()) };
    seen.set(s, e);
    D.console.push(e);
  };
  for (const level of ["error", "warn", "info", "log", "debug"]) {
    const orig = console[level].bind(console);
    console[level] = (...a) => { add(level, a); return orig(...a); };
  }
  addEventListener("error", (ev) => add("window.error", [ev.error ?? ev.message, ev.filename + ":" + ev.lineno + ":" + ev.colno]));
  addEventListener("unhandledrejection", (ev) => add("unhandledrejection", [ev.reason]));
  const cfg = (c) => { try { return JSON.parse(JSON.stringify(c ?? null)); } catch { return String(c); } };
  for (const kind of ["VideoEncoder", "AudioEncoder"]) {
    const C = window[kind];
    if (typeof C !== "function") { D.webcodecs[kind] = "absent"; continue; }
    const probe = C.isConfigSupported.bind(C);
    C.isConfigSupported = async (config) => {
      try {
        const r = await probe(config);
        D.webcodecs.probes.push({ kind, config: cfg(config), supported: r.supported, ms: Math.round(performance.now()) });
        return r;
      } catch (e) {
        D.webcodecs.probes.push({ kind, config: cfg(config), threw: ser(e), ms: Math.round(performance.now()) });
        throw e;
      }
    };
    const Wrapped = function (init) {
      const rec = { kind, id: D.webcodecs.encoders.length, createdMs: Math.round(performance.now()), encodes: 0, outputs: { key: 0, delta: 0, other: 0 }, outputBytes: 0, firstOutputMs: null, errors: [], closed: false, configs: [] };
      D.webcodecs.encoders.push(rec);
      const out = init.output, err = init.error;
      const enc = new C({
        output: (chunk, meta) => {
          const t = chunk?.type === "key" ? "key" : chunk?.type === "delta" ? "delta" : "other";
          rec.outputs[t]++;
          rec.outputBytes += chunk?.byteLength ?? 0;
          if (rec.firstOutputMs === null) rec.firstOutputMs = Math.round(performance.now());
          if (meta?.decoderConfig && !rec.decoderConfig) rec.decoderConfig = { codec: meta.decoderConfig.codec, codedWidth: meta.decoderConfig.codedWidth, codedHeight: meta.decoderConfig.codedHeight, sampleRate: meta.decoderConfig.sampleRate, numberOfChannels: meta.decoderConfig.numberOfChannels, hasDescription: !!meta.decoderConfig.description };
          return out(chunk, meta);
        },
        error: (e) => { if (rec.errors.length < 20) rec.errors.push(ser(e)); return err?.(e); },
      });
      const configure = enc.configure.bind(enc), encode = enc.encode.bind(enc), close = enc.close.bind(enc);
      enc.configure = (c) => {
        const entry = { config: cfg(c), ms: Math.round(performance.now()) };
        if (rec.configs.length < 20) rec.configs.push(entry);
        D.webcodecs.configures.push({ kind, id: rec.id, ...entry });
        try { return configure(c); } catch (e) { entry.threw = ser(e); throw e; }
      };
      enc.encode = (...a) => { rec.encodes++; return encode(...a); };
      enc.close = () => { rec.closed = true; return close(); };
      return enc;
    };
    Wrapped.isConfigSupported = C.isConfigSupported;
    Wrapped.prototype = C.prototype;
    window[kind] = Wrapped;
  }
})();`;

/** Deep-replace every secret representation in strings (tokens, key encodings). */
export function redact(value, secrets) {
  const list = secrets.filter((s) => typeof s === "string" && s.length >= 8);
  const fix = (s) => list.reduce((acc, x) => acc.split(x).join("[REDACTED]"), s);
  const walk = (v) => {
    if (typeof v === "string") return fix(v);
    if (Array.isArray(v)) return v.map(walk);
    if (v && typeof v === "object") return Object.fromEntries(Object.entries(v).map(([k, x]) => [k, walk(x)]));
    return v;
  };
  return walk(value);
}

/** Playwright `pageerror` (an Error) as a structured value, cause chain included. */
export function pageErrorValue(e, depth = 0) {
  if (!e || typeof e !== "object" || depth > 8) return e === undefined ? null : String(e);
  return { errorName: e.name, message: String(e.message ?? ""), stack: String(e.stack ?? ""), ...(e.cause !== undefined ? { cause: pageErrorValue(e.cause, depth + 1) } : {}) };
}

/** Collect the page's diagnostics plus a summary of the publisher's emitted (plaintext) catalog. */
export async function collect(page) {
  return page.evaluate(() => {
    const d = window.__diag ?? { missing: true };
    let catalog = null;
    try {
      const c = window.publisher?.broadcast?.catalog?.peek?.();
      const pick = (sec) =>
        sec ? Object.fromEntries(Object.entries(sec.renditions ?? {}).map(([k, v]) => [k, { codec: v?.codec, codedWidth: v?.codedWidth, codedHeight: v?.codedHeight, sampleRate: v?.sampleRate, numberOfChannels: v?.numberOfChannels }])) : null;
      catalog = c ? { keys: Object.keys(c), video: pick(c.video), audio: pick(c.audio) } : null;
    } catch (e) {
      catalog = { error: String(e) };
    }
    return { ...d, emittedCatalog: catalog };
  });
}
