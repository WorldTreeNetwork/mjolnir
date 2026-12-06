// SPDX-License-Identifier: AGPL-3.0-or-later
// Review 07711e22 R1 at the real adapter boundary: the lifecycle core (call/session.ts) drives the
// actual allocating factories (page/ports.ts) whose Hang/bridge constructors are stubs that record
// every construction, start, retire and close. These are constructor stubs, not the pinned Hang
// classes and not browser media; they prove ordering and custody, not media behaviour.
import { test } from "node:test";
import assert from "node:assert/strict";
import { CallSession, type Announcement, type AnnouncementStream, type CaptureTrack, type SessionPorts } from "../call/session.ts";
import type { Capabilities } from "../call/codec-policy.ts";
import { hangFactories, type BridgeReport, type Getter, type HangDeps, type ReaderStatus } from "./ports.ts";

type Deferred<T> = { promise: Promise<T>; resolve(v: T): void; reject(e: unknown): void };
function deferred<T>(): Deferred<T> {
  let resolve!: (v: T) => void;
  let reject!: (e: unknown) => void;
  const promise = new Promise<T>((a, b) => {
    resolve = a;
    reject = b;
  });
  return { promise, resolve, reject };
}
const tick = () => new Promise<void>((r) => setImmediate(r));
const ALL: Capabilities = { secure: true, transport: true, videoPublish: true, videoWatch: true, audioPublish: true, audioWatch: true, screen: true };

class Sig<T> implements Getter<T> {
  #v: T;
  #subs = new Set<(v: T) => void>();
  constructor(v: T) {
    this.#v = v;
  }
  peek() {
    return this.#v;
  }
  subscribe(fn: (v: T) => void) {
    this.#subs.add(fn);
    return () => void this.#subs.delete(fn);
  }
  set(v: T) {
    this.#v = v;
    for (const s of this.#subs) s(v);
  }
}

class Stream implements AnnouncementStream {
  queue: Announcement[] = [];
  waiting: ((a: Announcement | undefined) => void) | undefined;
  closed = false;
  push(kind: string, prefix: string) {
    const a = { kind, prefix };
    if (this.waiting) {
      const w = this.waiting;
      this.waiting = undefined;
      w(a);
    } else this.queue.push(a);
  }
  next() {
    if (this.closed) return Promise.resolve(undefined);
    const a = this.queue.shift();
    return a ? Promise.resolve(a) : new Promise<Announcement | undefined>((r) => (this.waiting = r));
  }
  synced() {
    return false;
  }
  onSynced() {
    return () => {};
  }
  close() {
    this.closed = true;
    this.waiting?.(undefined);
  }
}

/** Stub knobs a test may set before the constructor runs. */
interface Knobs {
  playerThrows?: boolean;
  playerCloseThrows?: boolean;
  videoEncoderThrows?: boolean;
  audioEncoderThrows?: boolean;
  encoderCloseThrows?: boolean;
  decryptCloseThrows?: boolean;
}

function rig() {
  const log: string[] = [];
  const knobs: Knobs = {};
  const paths: { label: string; d: Deferred<string> }[] = [];
  const starts: Deferred<void>[] = [];
  const reports: { kind: string; fn: (e: BridgeReport) => void }[] = [];
  const encoders: { kind: string; catalog: Sig<{ codec?: string } | undefined>; error: Sig<unknown> }[] = [];
  const intervals: { fn: () => void; cleared: boolean }[] = [];
  const canvases: { label: string; canvas: unknown }[] = [];
  const peers: unknown[] = [];
  const states: string[] = [];
  const videos: string[] = [];
  const transports: { closes: number }[] = [];
  const dials: Deferred<void>[] = [];
  const streams: Stream[] = [];
  const acquires: { kind: string; d: Deferred<CaptureTrack> }[] = [];
  let epochSeq = 0;

  const status: ReaderStatus = { playback: "waiting", superseded: false, olderStreamOnly: false, budgetExhausted: false };
  const deps: HangDeps<string, string, { epoch: string }, number> = {
    profile: "P",
    kid: 1,
    label: "me",
    credential: (label) => ({
      path: () => {
        const d = deferred<string>();
        paths.push({ label, d });
        return d.promise;
      },
      produce: () => (log.push("new Generation"), { epoch: `e${++epochSeq}` }),
    }),
    path: (s) => s,
    origins: { relayOut: "relayOut", local: "local", mirror: "mirror", selfMirror: "selfMirror" },
    localPath: "local",
    Broadcast: class {
      constructor() {
        log.push("new Broadcast");
      }
      close() {
        log.push("close Broadcast");
      }
    },
    EncryptBridge: class {
      #start = deferred<void>();
      constructor(o: { report(e: BridgeReport): void }) {
        log.push("new EncryptBridge");
        reports.push({ kind: "encrypt", fn: o.report });
        starts.push(this.#start);
      }
      start() {
        log.push("start");
        return this.#start.promise;
      }
      retire() {
        log.push("retire");
        this.#start.reject(new Error("retired")); // pinned V5c: retirement wakes a pending start
        return Promise.resolve(true);
      }
    },
    DecryptBridge: class {
      policy = { status };
      constructor(o: { report(e: BridgeReport): void; local: string }) {
        log.push(`new DecryptBridge(${o.local})`);
        reports.push({ kind: "decrypt", fn: o.report });
      }
      announce() {}
      withdraw() {}
      reconcile() {}
      close() {
        log.push("close DecryptBridge");
        if (knobs.decryptCloseThrows) throw new Error("close threw");
        return Promise.resolve(true);
      }
    },
    InstancePolicy: class {},
    connector: () => () => Promise.resolve(undefined),
    Player: class {
      video = { out: { stats: new Sig<{ frameCount?: number } | undefined>({ frameCount: 3 }) } };
      constructor() {
        if (knobs.playerThrows) throw new Error("Player constructor threw");
        log.push("new Player");
      }
      close() {
        log.push("close Player");
        if (knobs.playerCloseThrows) throw new Error("close threw");
      }
    },
    VideoCapture: class {
      constructor() {
        log.push("new VideoCapture");
      }
      close() {
        log.push("close VideoCapture");
      }
    },
    VideoEncoder: class {
      out = { catalog: new Sig<{ codec?: string } | undefined>(undefined), error: new Sig<unknown>(undefined) };
      constructor(name: string, props: { config: { codec: string } }) {
        if (knobs.videoEncoderThrows) throw new Error("Encoder constructor threw");
        log.push(`new VideoEncoder(${name},${props.config.codec})`);
        encoders.push({ kind: name, ...this.out });
      }
      close() {
        log.push("close VideoEncoder");
        if (knobs.encoderCloseThrows) throw new Error("close threw");
      }
    },
    AudioCapture: class {
      constructor() {
        log.push("new AudioCapture");
      }
      close() {
        log.push("close AudioCapture");
      }
    },
    AudioEncoder: class {
      out = { catalog: new Sig<{ codec?: string } | undefined>(undefined), error: new Sig<unknown>(undefined) };
      constructor() {
        if (knobs.audioEncoderThrows) throw new Error("Encoder constructor threw");
        log.push("new AudioEncoder");
        encoders.push({ kind: "audio", ...this.out });
      }
      close() {
        log.push("close AudioEncoder");
        if (knobs.encoderCloseThrows) throw new Error("close threw");
      }
    },
    canvas: (label) => (log.push(`canvas(${label})`), { label }),
    setInterval: (fn) => {
      const h = { fn, cleared: false };
      intervals.push(h);
      log.push("setInterval");
      return h;
    },
    clearInterval: (h) => {
      (h as { cleared: boolean }).cleared = true;
      log.push("clearInterval");
    },
  };
  const factories = hangFactories(deps, {
    peers: (list) => void peers.push(list),
    remoteCanvas: (label, canvas) => void canvases.push({ label, canvas }),
  });
  let inputs = 0;
  const ports: SessionPorts<number> = {
    caps: () => ALL,
    timers: { set: () => 0, clear: () => {} },
    newInput: () => ++inputs,
    closeInput: () => {},
    dial: async () => {
      const d = deferred<void>();
      dials.push(d);
      await d.promise;
      const t = { closes: 0, closed: new Promise<void>(() => {}), close: () => void (t.closes += 1, log.push("close transport")) };
      transports.push(t);
      return t;
    },
    announcements: () => {
      const s = new Stream();
      streams.push(s);
      return s;
    },
    ...factories,
    acquire: (kind) => {
      const d = deferred<CaptureTrack>();
      acquires.push({ kind, d });
      return d.promise;
    },
    classify: () => Promise.resolve("supported"),
    log: (c) => void log.push(`log:${c}`),
  };
  const session = new CallSession<number>(
    { label: "me", removedLabels: [], relays: ["https://relay.example.test:443"], token: () => "TOKEN_SENTINEL_1" },
    { state: (c) => void states.push(c), video: (k, s) => void videos.push(`${k}:${s.code}`), audio: () => {}, receive: () => {}, peer: () => {} },
    ports,
  );
  const track = (name: string) => ({ media: { name }, stops: 0, stop() {
    this.stops += 1;
    log.push(`stop ${name}`);
  } });
  return { session, log, knobs, videos, paths, starts, reports, encoders, intervals, canvases, peers, states, transports, dials, streams, acquires, track, status };
}
type Rig = ReturnType<typeof rig>;

/** Join through the publisher's start; the own-label path is the first path request. */
async function toStart(r: Rig) {
  const join = r.session.join();
  await tick();
  r.dials[0].resolve();
  await tick();
  r.paths.find((p) => p.label === "me")!.d.resolve("OPQ_ME");
  await tick();
  return { join }; // wrapped: an async function returning the promise itself would adopt (await) it
}

/** Fully joined: publisher started, camera and microphone tracks granted. */
async function joinedRig(r: Rig) {
  const { join } = await toStart(r);
  r.starts[0].resolve();
  await tick();
  const cam = r.track("camera");
  const mic = r.track("microphone");
  r.acquires.find((a) => a.kind === "camera")!.d.resolve(cam);
  r.acquires.find((a) => a.kind === "microphone")!.d.resolve(mic);
  assert.equal(await join, true);
  return { cam, mic };
}

test("ports: Leave during Credential.path: the late path allocates no Generation, Broadcast or EncryptBridge", async () => {
  const r = rig();
  const join = r.session.join();
  await tick();
  r.dials[0].resolve();
  await tick();
  assert.equal(r.paths.length, 1);
  await r.session.leave();
  r.paths[0].d.resolve("OPQ_ME");
  assert.equal(await join, false);
  await tick();
  assert.deepEqual(
    r.log.filter((x) => x.startsWith("new")),
    [],
  );
});

test("ports: Leave during a pending EncryptBridge.start retires (waking start) BEFORE transports close; Broadcast closes after", async () => {
  const r = rig();
  const { join } = await toStart(r);
  assert.deepEqual(r.log, ["new Generation", "new Broadcast", "new EncryptBridge", "start"]);
  await r.session.leave();
  assert.equal(await join, false);
  assert.deepEqual(r.log.slice(4), ["retire", "close Broadcast", "close transport"]);
});

test("ports: a rejected start (not Leave) retires the bridge and closes the Broadcast; join is false", async () => {
  const r = rig();
  const { join } = await toStart(r);
  r.starts[0].reject(new Error("relay refused"));
  assert.equal(await join, false);
  await tick();
  // The Broadcast closes once retirement has SETTLED (asynchronously), after the synchronous log code.
  assert.deepEqual(r.log.slice(4), ["retire", "log:publish_failed", "close Broadcast"]);
  assert.ok(r.states.includes("publish_failed"));
  assert.equal(r.acquires.length, 0);
});

test("ports: track_failed reports go through the core: publish_failed while live, nothing after Leave", async () => {
  const r = rig();
  await joinedRig(r);
  const enc = r.reports.find((x) => x.kind === "encrypt")!;
  enc.fn({ kind: "track_failed" });
  assert.equal(r.states.at(-1), "publish_failed");
  const n = r.states.length;
  await r.session.leave();
  enc.fn({ kind: "track_failed" });
  assert.equal(r.states.length, n);
});

test("ports: Leave during a remote reader's Credential.path: no DecryptBridge, Player, canvas, interval or remoteCanvas", async () => {
  const r = rig();
  await joinedRig(r);
  r.streams[0].push("present", "alice/opq/1");
  await tick();
  const alice = r.paths.find((p) => p.label === "alice")!;
  const before = r.log.length;
  await r.session.leave();
  alice.d.resolve("OPQ_ALICE");
  await tick();
  assert.deepEqual(
    r.log.slice(before).filter((x) => x.startsWith("new") || x.startsWith("canvas") || x === "setInterval"),
    [],
  );
  assert.deepEqual(r.canvases, []);
});

test("ports: a throwing Player constructor closes the DecryptBridge already built for that reader", async () => {
  const r = rig();
  await joinedRig(r);
  r.knobs.playerThrows = true;
  r.streams[0].push("present", "alice/opq/1");
  await tick();
  r.paths.find((p) => p.label === "alice")!.d.resolve("OPQ_ALICE");
  await tick();
  const tail = r.log.slice(r.log.indexOf("new DecryptBridge(mirror)"));
  assert.deepEqual(tail, ["new DecryptBridge(mirror)", "canvas(alice)", "close DecryptBridge", "log:reader_failed"]);
  assert.deepEqual(r.canvases, [], "no remoteCanvas for a reader that failed to build");
});

test("ports: a remote reader's compound release survives throwing closes; its interval and canvas callbacks stop", async () => {
  const r = rig();
  await joinedRig(r);
  r.streams[0].push("present", "alice/opq/1");
  await tick();
  r.paths.find((p) => p.label === "alice")!.d.resolve("OPQ_ALICE");
  await tick();
  assert.deepEqual(r.canvases.map((c) => [c.label, c.canvas !== undefined]), [["alice", true]]);
  r.intervals[0].fn();
  assert.equal(r.peers.length, 1);
  r.knobs.playerCloseThrows = true;
  r.knobs.decryptCloseThrows = true;
  const before = r.log.length;
  await r.session.leave();
  const tail = r.log.slice(before);
  for (const x of ["clearInterval", "close Player", "close DecryptBridge"]) assert.ok(tail.includes(x), `${x} in ${tail.join()}`);
  assert.ok(tail.indexOf("close Player") < tail.indexOf("close DecryptBridge"), "newest first, and the throw did not stop the next");
  r.intervals[0].fn(); // a timer already queued fires after Leave: fenced
  assert.equal(r.peers.length, 1);
  assert.deepEqual(r.canvases.at(-1), { label: "alice", canvas: undefined });
});

test("ports: the self reader builds a DecryptBridge into the self mirror and no Player or canvas", async () => {
  const r = rig();
  await joinedRig(r);
  r.paths.find((p) => p.label === "me" && p !== r.paths[0])!.d.resolve("OPQ_ME");
  await tick();
  assert.ok(r.log.includes("new DecryptBridge(selfMirror)"));
  assert.ok(!r.log.includes("canvas(me)"));
});

test("ports: a video Encoder constructor throw closes the Capture and stops the track", async () => {
  const r = rig();
  await joinedRig(r);
  r.knobs.videoEncoderThrows = true;
  void r.session.camera(true);
  await tick();
  const t = r.track("camera2");
  r.acquires.filter((a) => a.kind === "camera").at(-1)!.d.resolve(t);
  await tick();
  const tail = r.log.slice(r.log.lastIndexOf("new VideoCapture"));
  assert.deepEqual(tail, ["new VideoCapture", "log:rendition_failed", "close VideoCapture", "stop camera2"]);
});

test("ports: an audio Encoder constructor throw closes the Capture and stops the track", async () => {
  const r = rig();
  await joinedRig(r);
  r.knobs.audioEncoderThrows = true;
  void r.session.microphone(true);
  await tick();
  const t = r.track("mic2");
  r.acquires.filter((a) => a.kind === "microphone").at(-1)!.d.resolve(t);
  await tick();
  const tail = r.log.slice(r.log.lastIndexOf("new AudioCapture"));
  assert.deepEqual(tail, ["new AudioCapture", "log:rendition_failed", "close AudioCapture", "stop mic2"]);
});

test("ports: a throwing Encoder.close still closes the Capture and stops the track; H.264 is the only video codec", async () => {
  const r = rig();
  const { cam, mic } = await joinedRig(r);
  assert.ok(r.log.includes("new VideoEncoder(video,avc1)"));
  r.knobs.encoderCloseThrows = true;
  await r.session.leave();
  for (const x of ["close VideoEncoder", "close VideoCapture", "close AudioEncoder", "close AudioCapture"]) assert.ok(r.log.includes(x), x);
  assert.equal(cam.stops, 1);
  assert.equal(mic.stops, 1);
});

test("ports: encoder Signal callbacks are fenced: catalog/error changes after Leave report nothing", async () => {
  const r = rig();
  await joinedRig(r);
  const enc = r.encoders.find((e) => e.kind === "video")!;
  enc.catalog.set({ codec: "avc1.640028" });
  assert.ok(r.videos.includes("camera:video_live"), r.videos.join());
  await r.session.leave();
  const n = r.videos.length;
  enc.catalog.set({ codec: "avc1.4D401F" });
  enc.error.set(new Error("late"));
  assert.equal(r.videos.length, n);
});
