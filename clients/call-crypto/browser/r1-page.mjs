// SPDX-License-Identifier: AGPL-3.0-or-later
// add-call-e2ee C3 R1: the code the harness runs INSIDE the call page. Test-only; no product byte
// or header changes. The driver installs the init scripts before any page script and calls the
// functions through Playwright's evaluate, so each function is self-contained.

/**
 * Observation hooks (`observation: instrumented-realm`, packet §3.3). Every attempt records the raw
 * argument and the document base, so the URL it resolves to is decided outside the page. `installed`
 * says which wraps took: a hook that could not install is not silence.
 */
export const HOOKS = `(() => {
  const rec = { installed: { addModule: false, node: false, worker: false, csp: false }, addModule: [], nodes: [], workers: [], csp: [] };
  Object.defineProperty(globalThis, Symbol.for("mjolnir.r1"), { value: rec });
  const short = (e) => (String(e && e.name ? e.name + ": " + e.message : e) || "unnamed error").slice(0, 300);
  const base = () => String(document.baseURI).split("#")[0]; // an invite link's key is in the fragment
  addEventListener("securitypolicyviolation", (e) => rec.csp.push({ directive: String(e.violatedDirective), blocked: String(e.blockedURI).slice(0, 500) }));
  rec.installed.csp = true;
  if (globalThis.AudioWorklet) {
    const orig = AudioWorklet.prototype.addModule;
    AudioWorklet.prototype.addModule = function (url, ...rest) {
      const r = { raw: String(url), base: base(), state: "pending", error: null };
      rec.addModule.push(r);
      const p = orig.call(this, url, ...rest);
      p.then(() => { r.state = "resolved"; }, (e) => { r.state = "rejected"; r.error = short(e); });
      return p;
    };
    rec.installed.addModule = true;
  }
  if (globalThis.AudioWorkletNode) {
    globalThis.AudioWorkletNode = new Proxy(AudioWorkletNode, { construct(t, args, nt) {
      const r = { name: String(args[1]), ok: false, messages: 0, error: null };
      rec.nodes.push(r);
      try {
        const n = Reflect.construct(t, args, nt);
        r.ok = true;
        n.port.addEventListener("message", () => { r.messages++; }); // no port.start(): the page starts it
        return n;
      } catch (e) { r.error = short(e); throw e; }
    } });
    rec.installed.node = true;
  }
  if (globalThis.Worker) {
    globalThis.Worker = new Proxy(Worker, { construct(t, args, nt) {
      const o = args[1];
      const r = { raw: String(args[0]), base: base(), opts: o === undefined ? null : { type: String(o && o.type), name: String(o && o.name) }, ok: false, types: {}, supported: null, errors: [], error: null };
      rec.workers.push(r);
      try {
        const w = Reflect.construct(t, args, nt);
        r.ok = true;
        w.addEventListener("message", (e) => {
          const k = e.data && typeof e.data === "object" && typeof e.data.type === "string" ? e.data.type : "other";
          r.types[k] = (r.types[k] || 0) + 1;
          if (k === "ready") r.supported = e.data.supported === true;
        });
        w.addEventListener("error", (e) => { r.errors.push(String(e.message || e.type).slice(0, 300)); });
        return w;
      } catch (e) { r.error = short(e); throw e; }
    } });
    rec.installed.worker = true;
  }
})();`;

/** No-audio-server case only: every AudioContext the page builds, with its state changes. */
export const CONTEXT_HOOK = `(() => {
  if (!globalThis.AudioContext) return;
  const t0 = performance.now();
  const all = [];
  Object.defineProperty(globalThis, Symbol.for("mjolnir.r1.contexts"), { value: () => all.map((x) => ({ at: x.at, state: x.ctx.state, currentTime: x.ctx.currentTime, changes: x.changes })) });
  globalThis.AudioContext = new Proxy(AudioContext, { construct(t, args, nt) {
    const ctx = Reflect.construct(t, args, nt);
    const x = { ctx, at: Math.round(performance.now() - t0), changes: [] };
    ctx.addEventListener("statechange", () => x.changes.push({ at: Math.round(performance.now() - t0), state: ctx.state }));
    all.push(x);
    return ctx;
  } });
})();`;

/** Runs in the page: whether the hook object exists, its contents, and which document answered. */
export function readHooksInPage() {
  const r = globalThis[Symbol.for("mjolnir.r1")];
  const page = location.origin + location.pathname;
  return r === undefined ? { present: false, page } : { present: true, page, hooks: JSON.parse(JSON.stringify(r)) };
}

/** Runs in the page: states of the contexts seen by CONTEXT_HOOK, or null without it. */
export function readContextsInPage() {
  const f = globalThis[Symbol.for("mjolnir.r1.contexts")];
  return f ? JSON.parse(JSON.stringify(f())) : null;
}

/**
 * Runs in the page: PROBE:capture-worker. The same sequence as the pinned moq
 * publish/src/video/processor.ts `spawn`/`workerProcessor` (4a6f522): `new Worker(<constant hosted
 * path>)` with no options, then the first message; and, only if it reports support, a transferred
 * clone of a camera track and one pull per frame. The worker is kept alive for the observation window.
 */
export async function probeCaptureWorker({ path, readyMs, frameMs, pulls }) {
  const short = (e) => String(e && e.name ? `${e.name}: ${e.message}` : e).slice(0, 300);
  const out = { constructed: false, first: null, error: null, frames: { attempted: false, received: 0, error: null } };
  const queue = [];
  let wake;
  const push = (m) => {
    if (wake) wake(m);
    else queue.push(m);
  };
  const next = (ms) =>
    new Promise((resolve) => {
      if (queue.length) return resolve(queue.shift());
      const t = setTimeout(() => ((wake = undefined), resolve({ type: "timeout" })), ms);
      wake = (m) => (clearTimeout(t), (wake = undefined), resolve(m));
    });
  let worker;
  try {
    worker = new Worker(path);
  } catch (e) {
    out.error = short(e);
    return out;
  }
  out.constructed = true;
  Object.defineProperty(globalThis, Symbol.for("mjolnir.r1.probe"), { value: worker, configurable: true });
  worker.onmessage = (e) => push(e.data);
  worker.onerror = (e) => push({ type: "error", message: e.message || e.type });
  worker.onmessageerror = () => push({ type: "error", message: "failed to deserialize message" });

  const first = await next(readyMs);
  out.first = { type: first.type, supported: typeof first.supported === "boolean" ? first.supported : null, message: first.message ?? null };
  if (first.type !== "ready" || first.supported !== true) return out;

  out.frames.attempted = true;
  let source;
  try {
    const stream = await navigator.mediaDevices.getUserMedia({ video: true, audio: false });
    source = stream.getVideoTracks()[0];
    const track = source.clone();
    worker.postMessage({ type: "start", track }, [track]);
    for (let i = 0; i < pulls; i++) {
      worker.postMessage({ type: "pull" });
      const m = await next(frameMs);
      if (m.type !== "frame") {
        out.frames.error = `${m.type}${m.message ? `: ${m.message}` : ""}`;
        break;
      }
      m.frame.close();
      out.frames.received++;
    }
  } catch (e) {
    out.frames.error = short(e);
  } finally {
    source?.stop();
  }
  return out;
}
