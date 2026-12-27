// SPDX-License-Identifier: AGPL-3.0-or-later
// What page/call-session.ts is given instead of the pinned packages in page/app.test.mjs: the
// relay connection, Hang's classes and the bridges, as far as the page's own code touches them.
// The page's code between them is the real one: app.ts, call-session.ts, ports.ts, copy.ts,
// peer-view.ts and call/*. Every object made is recorded in `made`, newest last.
export const made = { dials: [], inputs: [], encoders: [], decryptors: [], failDials: 0 };

export class Sig {
  #v;
  #subs = new Set();
  constructor(v) { this.#v = v; }
  peek() { return this.#v; }
  subscribe(fn) { this.#subs.add(fn); return () => void this.#subs.delete(fn); }
  set(v) { this.#v = v; for (const s of [...this.#subs]) s(v); }
}

// ---- @moq/net ----
class Producer {
  constructor() {
    this.synced = new Sig(false);
    this.queue = [];
    this.waiting = undefined;
    this.closed = false;
  }
  consume() { return {}; }
  /** The relay announces `prefix` on this connection. */
  push(kind, prefix) {
    if (this.waiting) { const w = this.waiting; this.waiting = undefined; w({ kind, prefix }); }
    else this.queue.push({ kind, prefix });
  }
  announced() {
    return {
      next: () => (this.closed ? Promise.resolve(undefined) : this.queue.length ? Promise.resolve(this.queue.shift()) : new Promise((r) => (this.waiting = r))),
      synced: this.synced,
      close: () => { this.closed = true; this.waiting?.(undefined); },
    };
  }
  close() { this.closed = true; }
}
export const Origin = { Producer };
export const Path = { from: (s) => s };
export const Connection = {
  connect: async ({ url, consume }) => {
    made.dials.push(String(url));
    if (made.failDials > 0) { made.failDials--; throw new Error("refused"); }
    made.inputs.push(consume);
    return { close() {}, closed: new Promise(() => {}) };
  },
};

// ---- @moq/e2ee ----
let epoch = 0;
/** A UUIDv7 text, greater for a greater `n`, and an opaque name: both of the shape reader-policy.ts takes. */
export const epochOf = (n) => `01a2b8b5-351e-7000-8000-${String(n).padStart(12, "0")}`;
export const OPAQUE = "A".repeat(22);
export class Credential {
  async path() { return OPAQUE; }
  produce() { return { epoch: epochOf(++epoch) }; }
}

// ---- @moq/publish and @moq/watch ----
export const assets = () => {};
class Closes { close() {} }
export class Broadcast extends Closes {}
/** An encoder that puts its catalog out one turn after it is made, as the pinned one does after its first config. */
class Encoder extends Closes {
  constructor(name, props) {
    super();
    const catalog = new Sig(undefined);
    this.out = { catalog, error: new Sig(undefined), stats: new Sig({ frames: 1 }) };
    made.encoders.push({ name, source: props.capture.source, catalog });
    setImmediate(() => catalog.set({ codec: name === "audio" ? "opus" : "avc1.640028" }));
  }
}
class Capture extends Closes {
  constructor(props) { super(); this.source = props.source; }
}
export const Video = { Capture, Encoder };
export const Audio = { Capture, Encoder };

// ---- ../bridge.ts ----
export class EncryptBridge {
  async start() {}
  async retire() { return true; }
}
export class DecryptBridge {
  tracks = [];
  manifestRetryAt = undefined;
  capacity = { sustained: false };
  policy = { status: { playback: "ready", superseded: false, olderStreamOnly: false, budgetExhausted: false } };
  constructor(o) { this.report = o.report; this.localPath = o.localPath; made.decryptors.push(this); }
  announce() {}
  withdraw() {}
  reconcile() {}
  async close() { return true; }
}
export const followConnector = () => async () => undefined;

// ---- ./video-player.ts ----
export class CallPlayer extends Closes {
  video = { out: { stats: new Sig({ frameCount: 0, errors: 0 }), error: new Sig(undefined) }, source: { out: { track: new Sig(undefined), error: new Sig(undefined) } } };
  renderer = { out: { timestamp: new Sig(undefined), visible: new Sig(true), error: new Sig(undefined) } };
  audio = { out: { stats: new Sig(undefined) } };
  broadcast = { out: { catalog: new Sig(undefined) } };
}
export class VideoOnlyPlayer extends CallPlayer {}

// ---- ./encoder-gate.ts ----
export const installEncoderGate = () => undefined;
