// SPDX-License-Identifier: AGPL-3.0-or-later
// Test-only MODEL of the Playwright surface r1-exec.mjs uses, for r1-exec.test.mjs. It is not a
// browser and proves nothing about one. It runs the harness's real init scripts and page functions
// in a node VM realm, fetches over real TLS (so through the driver's real proxy), applies the
// script-src / worker-src it was served, and behaves like the call page did in the 2026-12-15 runs.
// R1_MODEL_FAULT injects one misbehaviour that the harness must not pass.
import https from "node:https";
import vm from "node:vm";

const FAULT = process.env.R1_MODEL_FAULT || "";
const clone = (v) => (v === undefined ? undefined : JSON.parse(JSON.stringify(v)));
const agent = new https.Agent({ rejectUnauthorized: false, keepAlive: false });
const get = (url) =>
  new Promise((resolve, reject) => {
    const u = new URL(url);
    https.get({ host: "127.0.0.1", port: u.port, path: u.pathname + u.search, servername: u.hostname, headers: { host: u.host }, agent }, (res) => {
      const c = [];
      res.on("data", (d) => c.push(d));
      res.on("end", () => resolve({ status: res.statusCode, headers: res.headers, body: Buffer.concat(c).toString() }));
    }).on("error", reject);
  });
class Emitter {
  #l = {};
  addEventListener(t, f) { (this.#l[t] ??= []).push(f); }
  emit(t, e) {
    this[`on${t}`]?.(e);
    for (const f of this.#l[t] ?? []) f(e);
  }
}

class Page {
  handlers = {};
  timers = [];
  closed = false;
  s = { state: null, video: "video_idle", audio: "audio_idle", frames: 0 };
  constructor(ctx) { this.ctx = ctx; }
  on(t, f) { (this.handlers[t] ??= []).push(f); }
  fire(t, v) { for (const f of this.handlers[t] ?? []) f(v); }
  say(type, text) { this.fire("console", { type: () => type, text: () => text }); }
  every(ms, f) { this.timers.push(setInterval(() => !this.closed && f(), ms)); }
  request(url, type) { this.fire("request", { url: () => url, resourceType: () => type }); }

  async goto(url) {
    this.url = new URL(url);
    this.request(url, "document");
    const r = await get(`${this.url.origin}/call`);
    this.csp = Object.fromEntries((r.headers["content-security-policy"] ?? "").split(";").map((d) => d.trim().split(/ +/)).map(([k, ...v]) => [k, v]));
    this.realm();
    const src = /src="([^"]+)"/.exec(r.body)[1];
    this.request(new URL(src, url).href, "script");
    if (!this.allowed("script-src", new URL(src, url).href)) return { headers: () => r.headers };
    await get(new URL(src, url).href);
    this.guest = this.url.hash.length > 1;
    this.s.state = this.guest ? "guest_ready" : "invite_needed";
    return { headers: () => r.headers };
  }
  allowed(directive, url) {
    return (this.csp[directive] ?? []).some((s) => (s === "'self'" ? new URL(url).origin === this.url.origin : s === url));
  }
  refuse(directive, url, reported) {
    if (!reported) return;
    this.g.emitGlobal("securitypolicyviolation", { violatedDirective: directive, blockedURI: url });
    this.say("error", `[JavaScript Error: "Content-Security-Policy: The page’s settings blocked a script (${directive}) at ${url} from being executed"]`);
  }
  realm() {
    const page = this;
    const firefox = this.ctx.kind === "firefox";
    const globals = new Emitter();
    const load = async (raw, directive, reported) => {
      const url = new URL(raw, page.url).href;
      if (!page.allowed(directive.replace("-elem", ""), url)) {
        page.refuse(directive, url, reported);
        return null;
      }
      const r = await get(url);
      return r.status === 200 && /javascript/.test(r.headers["content-type"]) ? r : null;
    };
    class AudioWorklet {
      constructor(c) { this.c = c; }
      async addModule(raw) {
        if (!(await load(raw, "script-src-elem", firefox))) throw Object.assign(new Error("The operation was aborted. "), { name: "AbortError" });
        this.c.registered.add(/(capture|render)-worklet/.exec(raw)[1]);
      }
    }
    class AudioContext extends Emitter {
      registered = new Set();
      state = process.env.R1_AUDIO === "null-sink" ? "running" : "suspended";
      currentTime = 0;
      audioWorklet = new AudioWorklet(this);
    }
    class AudioWorkletNode {
      constructor(c, name) {
        if (!c.registered.has(name)) throw Object.assign(new Error(name), { name: "InvalidStateError" });
        this.port = new Emitter();
        page.ctx.cdp?.("WebAudio.audioNodeCreated", page, { node: { nodeType: "AudioWorklet" } });
        if (FAULT !== `silent-${name}`) page.every(200, () => this.port.emit("message", { data: {} }));
      }
    }
    const supported = !firefox;
    class Worker extends Emitter {
      constructor(raw) {
        super();
        load(raw, "worker-src", true).then((r) => {
          if (!r) return setTimeout(() => this.emit("error", { type: "error" }), 100);
          if (FAULT !== "worker-mute") setTimeout(() => this.emit("message", { data: { type: "ready", supported } }), 100);
        });
      }
      postMessage(m, transfer) {
        if (m.type === "start" && FAULT === "no-transfer") throw Object.assign(new Error("MediaStreamTrack could not be cloned"), { name: "DataCloneError" });
        if (m.type === "start" && transfer?.length !== 1) throw new Error("the track was not transferred");
        if (m.type === "pull") setTimeout(() => this.emit("message", { data: { type: "frame", frame: { close() {} } } }), 30);
      }
      terminate() {}
    }
    const track = { stop() {}, clone: () => ({ stop() {} }) };
    const g = { console, setTimeout, clearTimeout, performance, AudioWorklet, AudioWorkletNode, AudioContext, Worker, document: { baseURI: this.url.href }, location: { origin: this.url.origin, pathname: this.url.pathname }, navigator: { mediaDevices: { getUserMedia: async () => ({ getVideoTracks: () => [track] }) } }, addEventListener: (t, f) => globals.addEventListener(t, f) };
    this.g = vm.createContext(g);
    this.g.emitGlobal = (t, e) => globals.emit(t, e);
    for (const s of this.ctx.scripts) vm.runInContext(s, this.g);
  }
  file(n) { return this.ctx.assets(this) + n; }

  async media() {
    const { g, s } = this;
    this.say("warning", 'You should append .hang to broadcast name "local" to make the catalog format explicit.');
    if (this.ctx.kind === "firefox") {
      const w = new g.Worker(this.file("capture-worker.js"));
      w.onmessage = () => { s.video = "video_live"; };
      w.onerror = () => { s.video = "video_unavailable"; };
      s.video = "video_starting";
    } else s.video = "video_live";
    const node = async (name) => {
      const c = new g.AudioContext();
      const url = this.file(`${name}-worklet.js`);
      try {
        await c.audioWorklet.addModule(url);
      } catch (e) {
        if (FAULT === `fallback-${name}` && !this.fellBack) {
          this.fellBack = true;
          await c.audioWorklet.addModule(`/another/${name}-worklet.js`).catch(() => {});
        }
        throw e;
      }
      if (c.state === "running") return new g.AudioWorkletNode(c, name);
    };
    node("capture").then((n) => n && (s.audio = "audio_live"), () => {});
    const peer = () => this.ctx.pages.find((p) => p !== this && p.s.state === "connected");
    let rendering = false;
    this.every(500, () => {
      if (!peer()) return;
      if (!(FAULT === "stalled-frames" && s.frames > 11)) s.frames += 12;
      if (!rendering) node("render").catch(() => {});
      rendering = true;
    });
  }

  async click(sel) {
    const s = this.s;
    if (sel === "#start-call") s.state = "owner_setup";
    else if (sel === "#owner-mint-accept") s.state = "owner_ready";
    else if (sel === "#join") {
      const ok = !(FAULT === "relay-needs-flag" && !this.ctx.flagged);
      s.state = ok ? "connected" : "reconnect_failed";
      if (ok) this.media();
    }
  }
  async fill() {}
  async textContent(sel) { return sel === "#owner-mint-cmd" ? "mj relay token ROOM host-A --json" : "mj relay token ROOM guest-B --json"; }
  async inputValue() { return `${this.url.origin}/call#k=${"K".repeat(43)}`; }
  locator(sel) {
    const s = this.s;
    const v = { "#app": s.state, "#video-state": s.video, "#audio-state": s.audio, "#audio-receive-state": "audio_receive_ok" }[sel];
    const read = async (a) => (sel.startsWith("#peers") ? String(s.frames) : a === "data-codec" ? "avc1.42E01E" : v ?? null);
    return { first: () => ({ getAttribute: read }) };
  }
  async evaluate(fn, arg) {
    if (this.closed) throw new Error("Target closed");
    if (FAULT === "guest-unreadable" && this.guest && /mjolnir\.r1"/.test(fn.toString())) throw new Error("Execution context was destroyed");
    return clone(await vm.runInContext(`(${fn})`, this.g)(arg));
  }
}

const launcher = (kind) => ({
  executablePath: () => `/model/${kind}`,
  async launchPersistentContext(_dir, o) {
    const ctx = {
      kind, pages: [], scripts: [], flagged: (o.args ?? []).includes("--webtransport-developer-mode") || Object.keys(o.firefoxUserPrefs ?? {}).some((k) => /third_party_roots/.test(k)),
      assets: () => `/call/assets/${process.env.R1_MODEL_BUILD}/`,
      browser: () => ({ version: () => "model" }),
      addInitScript: async (s) => void ctx.scripts.push(s),
      newPage: async () => { const p = new Page(ctx); ctx.pages.push(p); return p; },
      newCDPSession: async (page) => {
        const l = {};
        const prev = ctx.cdp;
        ctx.cdp = (t, p, e) => { prev?.(t, p, e); if (p === page) for (const f of l[t] ?? []) f(e); };
        return { on: (t, f) => (l[t] ??= []).push(f), send: async () => {} };
      },
      close: async () => { for (const p of ctx.pages) { p.closed = true; p.timers.forEach(clearInterval); } },
    };
    return ctx;
  },
});
export const chromium = launcher("chromium");
export const firefox = launcher("firefox");
