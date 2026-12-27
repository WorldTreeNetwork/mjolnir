// SPDX-License-Identifier: AGPL-3.0-or-later
// Review 07711e22 R1 at the real adapter boundary: the lifecycle core (call/session.ts) drives the
// actual allocating factories (page/ports.ts) whose Hang/bridge constructors are stubs that record
// every construction, start, retire and close. These are constructor stubs, not the pinned Hang
// classes and not browser media; they prove ordering and custody, not media behaviour.
import { test } from "node:test";
import assert from "node:assert/strict";
import { CallSession, type Announcement, type AnnouncementStream, type SessionPorts } from "../call/session.ts";
import type { Capabilities } from "../call/codec-policy.ts";
import { DeviceCounts, OUTGOING_STALLED_MS, type OutgoingState } from "../call/media-state.ts";
import { hangFactories, OUTGOING_SAMPLE_MS, PlatformTrack, VISIBLE_UNKNOWN_MS, type BridgeReport, type CredentialLike, type Disposable, type Getter, type HangDeps, type HangTypes, type MediaTrack, type PeerSample, type ReaderStatus, type TrackSource, type TrackStateLike } from "./ports.ts";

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
  /** How many are subscribed now. */
  get subs() {
    return this.#subs.size;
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

/** A MediaStreamTrack stand-in: EventTarget-style listeners, `muted`, `stop`. */
class FakeSource implements TrackSource {
  muted = false;
  stops = 0;
  /** Unset: either kind (most tests). Set: the stub kind guards refuse the other one. */
  kind: "video" | "audio" | undefined;
  #l = new Map<string, Set<() => void>>();
  readonly name: string;
  readonly #log: string[];
  constructor(name: string, log: string[]) {
    this.name = name;
    this.#log = log;
  }
  stop() {
    this.stops += 1;
    this.#log.push(`stop ${this.name}`);
  }
  addEventListener(type: string, fn: () => void) {
    if (!this.#l.has(type)) this.#l.set(type, new Set());
    this.#l.get(type)!.add(fn);
  }
  removeEventListener(type: string, fn: () => void) {
    this.#l.get(type)?.delete(fn);
  }
  fire(type: "ended" | "mute" | "unmute") {
    if (type === "mute") this.muted = true;
    if (type === "unmute") this.muted = false;
    for (const f of [...(this.#l.get(type) ?? [])]) f();
  }
  listeners() {
    return [...this.#l.values()].reduce((n, s) => n + s.size, 0);
  }
}

/** The stub binding of the adapter's types (page/call-session.ts binds the real Hang ones). */
interface StubTypes extends HangTypes {
  origin: string;
  path: string;
  generation: { epoch: string };
  input: number;
  credential: CredentialLike<{ epoch: string }>;
  policy: object;
  broadcast: Disposable;
  videoCapture: Disposable;
  audioCapture: Disposable;
  source: FakeSource;
  videoSource: FakeSource;
  audioSource: FakeSource;
  consumer: never;
  canvas: { label: string };
}
type StubTrack = MediaTrack<FakeSource>;

/** Stub knobs a test may set before the constructor runs. */
interface Knobs {
  /** Close the audio receive gate (caps.audioWatch false). */
  noAudioWatch?: boolean;
  playerThrows?: boolean;
  playerCloseThrows?: boolean;
  videoEncoderThrows?: boolean;
  audioEncoderThrows?: boolean;
  encoderCloseThrows?: boolean;
  decryptCloseThrows?: boolean;
  /** The remote player can build its video path again (mjolnir-hqdn.2): the stub has `retryVideo`. */
  videoRetry?: boolean;
  /** `retryVideo` throws after closing the path it had. */
  videoRetryThrows?: boolean;
  /** A new path's renderer reports the tile off screen until told otherwise, as a real one does. */
  newPathStartsUnseen?: boolean;
  /** A new path has chosen the rendition `video`, read from this track, by the time it is watched. */
  newPathReads?: string;
  /** The microphone's encoder has no count of what it produced. */
  audioEncoderHasNoStats?: boolean;
}
/** One video path of the remote player stub: what its decoder and renderer report. */
interface StubPath {
  stats: Sig<{ frameCount?: number; errors?: number } | undefined>;
  decodeError: Sig<unknown>;
  sourceError: Sig<unknown>;
  painted: Sig<{ asMicros(): number } | undefined>;
  visible: Sig<boolean>;
  renderError: Sig<unknown>;
  rendition: Sig<string | undefined>;
  /** The chosen rendition's catalog entry: `track` when it is read from a track named otherwise. */
  config: Sig<{ track?: string } | undefined>;
}

function rig() {
  const log: string[] = [];
  const knobs: Knobs = {};
  const paths: { label: string; d: Deferred<string> }[] = [];
  const starts: Deferred<void>[] = [];
  const reports: { kind: string; fn: (e: BridgeReport) => void; local?: string }[] = [];
  const notes: { label: string; e: BridgeReport }[] = [];
  /** The remote person's catalog as the Player stub reports it. */
  const catalog = new Sig<{ video?: { renditions?: Record<string, { codec?: string; enabled?: boolean }> } } | undefined>(undefined);
  const audioStats = new Sig<{ bytesReceived?: number } | undefined>(undefined);
  /** The remote player as its stubs report it: input counted, picture painted, tile on screen, drawing error, rendition. */
  const videoStats = new Sig<{ frameCount?: number; errors?: number } | undefined>({ frameCount: 3 });
  const decodeError = new Sig<unknown>(undefined);
  const sourceError = new Sig<unknown>(undefined);
  const painted = new Sig<{ asMicros(): number } | undefined>(undefined);
  const visible = new Sig<boolean>(true);
  const renderError = new Sig<unknown>(undefined);
  const rendition = new Sig<string | undefined>(undefined);
  const config = new Sig<{ track?: string } | undefined>(undefined);
  /** Every video path the remote player stub has had; the first is the signals above. */
  const videoPaths: StubPath[] = [{ stats: videoStats, decodeError, sourceError, painted, visible, renderError, rendition, config }];
  /** The clock the adapter counts video retries on. */
  const clock = { now: 0 };
  /** What the remote reader's bridge states about its tracks. */
  const bridge = { tracks: [] as TrackStateLike[], manifestRetryAt: undefined as number | undefined, capacity: undefined as { sustained: boolean } | undefined, reads: 0 };
  const encoders: { kind: string; catalog: Sig<{ codec?: string; enabled?: boolean } | undefined>; error: Sig<unknown>; active?: Sig<boolean>; resolved?: Sig<{ codec: string; width?: number; height?: number; framerate?: number } | undefined>; stats?: Sig<{ frames?: number } | undefined> }[] = [];
  /** The timers that ask the microphone's encoder what it produced, apart from the readers' own. */
  const outgoingTimers: { fn: () => void; cleared: boolean; ms: number }[] = [];
  const intervals: { fn: () => void; cleared: boolean; ms: number }[] = [];
  const outgoing: OutgoingState[] = [];
  const canvases: { label: string; canvas: unknown }[] = [];
  const peers: unknown[] = [];
  const states: string[] = [];
  const videos: string[] = [];
  const transports: { closes: number }[] = [];
  const dials: Deferred<void>[] = [];
  const streams: Stream[] = [];
  const acquires: { kind: string; d: Deferred<StubTrack> }[] = [];
  /** One record per video publishing attempt the factories opened at the encoder gate. */
  const gateRecords: { n: number; ended: boolean; d: Deferred<"supported" | "unsupported" | "encoder_error" | "inconclusive"> }[] = [];
  let epochSeq = 0;

  const status: ReaderStatus = { playback: "waiting", superseded: false, olderStreamOnly: false, budgetExhausted: false };
  const deps: HangDeps<StubTypes> = {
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
      get tracks() {
        bridge.reads++;
        return Object.freeze([...bridge.tracks]);
      }
      get manifestRetryAt() {
        return bridge.manifestRetryAt;
      }
      get capacity() {
        return bridge.capacity;
      }
      constructor(o: { report(e: BridgeReport): void; local: string }) {
        log.push(`new DecryptBridge(${o.local})`);
        reports.push({ kind: "decrypt", fn: o.report, local: o.local });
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
      video = { out: { stats: videoStats, error: decodeError }, source: { out: { track: rendition, config, error: sourceError } } };
      renderer = { out: { timestamp: painted, visible, error: renderError } };
      audio = { out: { stats: audioStats } };
      broadcast = { out: { catalog } };
      retryVideo?: () => void;
      constructor(props: { audio: { muted: boolean } }) {
        if (knobs.playerThrows) throw new Error("Player constructor threw");
        log.push(`new Player(muted=${props.audio.muted})`);
        if (!knobs.videoRetry) return;
        this.retryVideo = () => {
          log.push("retryVideo");
          if (knobs.videoRetryThrows) throw new Error("retryVideo threw");
          const p: StubPath = { stats: new Sig<{ frameCount?: number; errors?: number } | undefined>({ frameCount: 0, errors: 0 }), decodeError: new Sig<unknown>(undefined), sourceError: new Sig<unknown>(undefined), painted: new Sig<{ asMicros(): number } | undefined>(undefined), visible: new Sig<boolean>(knobs.newPathStartsUnseen !== true), renderError: new Sig<unknown>(undefined), rendition: new Sig<string | undefined>(knobs.newPathReads && "video"), config: new Sig<{ track?: string } | undefined>(knobs.newPathReads ? { track: knobs.newPathReads } : undefined) };
          videoPaths.push(p);
          this.video = { out: { stats: p.stats, error: p.decodeError }, source: { out: { track: p.rendition, config: p.config, error: p.sourceError } } };
          this.renderer = { out: { timestamp: p.painted, visible: p.visible, error: p.renderError } };
        };
      }
      close() {
        log.push("close Player");
        if (knobs.playerCloseThrows) throw new Error("close threw");
      }
    },
    VideoPlayer: class {
      video = { out: { stats: new Sig<{ frameCount?: number } | undefined>({ frameCount: 2 }) } };
      renderer = { out: { timestamp: painted, visible, error: renderError } };
      constructor(props: object) {
        log.push(`new VideoPlayer(${"audio" in props ? "audio prop" : "video only"})`);
      }
      close() {
        log.push("close VideoPlayer");
      }
    },
    videoSource: (s) => (s.kind === "audio" ? undefined : s),
    audioSource: (s) => (s.kind === "video" ? undefined : s),
    VideoCapture: class {
      constructor() {
        log.push("new VideoCapture");
      }
      close() {
        log.push("close VideoCapture");
      }
    },
    VideoEncoder: class {
      out = {
        catalog: new Sig<{ codec?: string; enabled?: boolean } | undefined>(undefined),
        error: new Sig<unknown>(undefined),
        active: new Sig<boolean>(true),
        resolved: new Sig<{ codec: string; width?: number; height?: number; framerate?: number } | undefined>(undefined),
      };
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
      out: { catalog: Sig<{ codec?: string } | undefined>; error: Sig<unknown>; stats?: Sig<{ frames?: number } | undefined> } = { catalog: new Sig<{ codec?: string } | undefined>(undefined), error: new Sig<unknown>(undefined) };
      constructor() {
        if (knobs.audioEncoderThrows) throw new Error("Encoder constructor threw");
        log.push("new AudioEncoder");
        if (!knobs.audioEncoderHasNoStats) this.out.stats = new Sig<{ frames?: number } | undefined>({ frames: 0 });
        encoders.push({ kind: "audio", ...this.out });
      }
      close() {
        log.push("close AudioEncoder");
        if (knobs.encoderCloseThrows) throw new Error("close threw");
      }
    },
    canvas: (label) => (log.push(`canvas(${label})`), { label }),
    gate: {
      begin: () => {
        const rec = { n: gateRecords.length + 1, ended: false, d: deferred<"supported" | "unsupported" | "encoder_error" | "inconclusive">() };
        gateRecords.push(rec);
        log.push(`gate begin ${rec.n}`);
        return { verdict: () => rec.d.promise, end: () => void ((rec.ended = true), log.push(`gate end ${rec.n}`)) };
      },
    },
    setInterval: (fn, ms) => {
      const h = { fn, cleared: false, ms };
      const mine = ms === OUTGOING_SAMPLE_MS;
      (mine ? outgoingTimers : intervals).push(h);
      log.push(mine ? "setInterval outgoing" : "setInterval");
      return h;
    },
    clearInterval: (h) => {
      (h as { cleared: boolean }).cleared = true;
      log.push(outgoingTimers.includes(h as (typeof outgoingTimers)[number]) ? "clearInterval outgoing" : "clearInterval");
    },
    now: () => clock.now,
  };
  const factories = hangFactories(deps, {
    peers: (list) => void peers.push(list),
    remoteCanvas: (label, canvas) => void canvases.push({ label, canvas }),
    readerReport: (label, e) => void notes.push({ label, e }),
    outgoingAudio: (s) => void outgoing.push(s),
  });
  let inputs = 0;
  const ports: SessionPorts<number, StubTrack> = {
    caps: () => (knobs.noAudioWatch ? { ...ALL, audioWatch: false } : ALL),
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
      const d = deferred<StubTrack>();
      acquires.push({ kind, d });
      return d.promise;
    },
    log: (c) => void log.push(`log:${c}`),
    // Each rig is a page of its own: a request one test leaves unanswered is not another's.
    devices: new DeviceCounts(),
  };
  const session = new CallSession<number, StubTrack>(
    { label: "me", removedLabels: [], relays: ["https://relay.example.test:443"], token: () => "TOKEN_SENTINEL_1" },
    { state: (c) => void states.push(c), intent: () => {}, device: () => {}, video: (k, s) => void videos.push(`${k}:${s.code}`), audio: () => {}, receive: () => {}, peer: () => {} },
    ports,
  );
  const track = (name: string) => {
    const src = new FakeSource(name, log);
    const t = new PlatformTrack(src);
    // defineProperty, not Object.assign: assign would copy the getter's current value, not the getter.
    return Object.defineProperties(t, { src: { value: src }, stops: { get: () => src.stops } }) as typeof t & { src: FakeSource; stops: number };
  };
  return { session, log, knobs, factories, outgoing, outgoingTimers, videoPaths, clock, videos, paths, starts, reports, notes, catalog, audioStats, videoStats, decodeError, sourceError, painted, visible, renderError, rendition, bridge, encoders, intervals, canvases, peers, states, transports, dials, streams, acquires, track, status, gateRecords };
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

test("ports 5.3: the peers sample says whether the person's catalog offers video, so a missing video can be told from a playing one", async () => {
  const r = rig();
  await joinedRig(r);
  r.streams[0].push("present", "alice/opq/1");
  await tick();
  r.paths.find((p) => p.label === "alice")!.d.resolve("OPQ_ALICE");
  await tick();
  const sample = () => {
    r.intervals[0].fn();
    return (r.peers.at(-1) as PeerSample[])[0];
  };
  assert.deepEqual(
    sample(),
    { label: "alice", codec: undefined, frames: 3, video: undefined, audio: undefined, painted: undefined, visible: true, renderError: false, decodeError: false, decodeFailures: 0, rendition: undefined, videoRetry: "none", tracks: [], manifestWaiting: false, readerFull: false },
    "no catalog yet: nothing is claimed about video",
  );
  r.catalog.set({});
  assert.equal(sample().video, false, "a catalog with no video: the person sends none (Firefox 161 on 2026-12-26)");
  r.catalog.set({ video: { renditions: { video: { codec: "avc1.42E01E" } } } });
  assert.deepEqual([sample().video, sample().codec], [true, "avc1.42E01E"]);
  r.catalog.set({ video: { renditions: { video: { codec: "avc1.42E01E", enabled: false } } } });
  assert.equal(sample().video, false, "a rendition the sender disabled (camera muted) is not offered video");
  // The audio bytes the player has received are passed on, so the page can tell audio that came
  // back after a failed track from audio that did not (mjolnir-a8tt).
  r.audioStats.set({ bytesReceived: 4_096 });
  assert.equal(sample().audio, 4_096);
  await r.session.leave();
});

test("ports (review 2026-12-27, 1): the sample carries what was painted, apart from the input counter, and whether the tile is drawing at all", async () => {
  const r = rig();
  await joinedRig(r);
  r.streams[0].push("present", "alice/opq/1");
  await tick();
  r.paths.find((p) => p.label === "alice")!.d.resolve("OPQ_ALICE");
  await tick();
  const sample = () => {
    r.intervals[0].fn();
    return (r.peers.at(-1) as PeerSample[])[0];
  };
  // The decoder accepts encoded frames and nothing is painted: the input counter grows, `painted` does not.
  r.videoStats.set({ frameCount: 500 });
  assert.deepEqual([sample().frames, sample().painted], [500, undefined]);
  r.painted.set({ asMicros: () => 33_366 });
  assert.equal(sample().painted, 33_366, "the media time of the picture the renderer painted last");
  r.videoStats.set({ frameCount: 900 });
  assert.deepEqual([sample().frames, sample().painted], [900, 33_366], "more input, the same picture");
  r.painted.set({ asMicros: () => Number.NaN });
  assert.equal(sample().painted, undefined);
  // Offscreen or in a background tab; a renderer that stopped; the rendition the player chose.
  assert.deepEqual([sample().visible, sample().renderError, sample().rendition], [true, false, undefined]);
  r.visible.set(false);
  r.renderError.set(new Error("context lost"));
  r.rendition.set("screen");
  assert.deepEqual([sample().visible, sample().renderError, sample().rendition], [false, true, "screen"]);
  await r.session.leave();
});

test("ports (second review, P1): decoder and source failures are in the sample, and a picture taken off the tile or a failure is sampled when it happens", async () => {
  const r = rig();
  await joinedRig(r);
  r.streams[0].push("present", "alice/opq/1");
  await tick();
  r.paths.find((p) => p.label === "alice")!.d.resolve("OPQ_ALICE");
  await tick();
  const last = () => (r.peers.at(-1) as PeerSample[])[0];
  const onTimer = () => (r.intervals[0].fn(), last());
  assert.deepEqual([onTimer().decodeError, onTimer().decodeFailures], [false, 0]);
  // The decoder's count of failures, and a failure it or its source holds.
  r.videoStats.set({ frameCount: 40, errors: 2 });
  assert.equal(onTimer().decodeFailures, 2);
  r.videoStats.set({ frameCount: 40, errors: Number.NaN });
  assert.equal(onTimer().decodeFailures, 0);
  r.painted.set({ asMicros: () => 33_366 });
  assert.equal(onTimer().painted, 33_366);

  // The picture is taken off the tile between two timer samples: the page is told now.
  let told = r.peers.length;
  r.painted.set(undefined);
  await tick();
  assert.equal(r.peers.length, told + 1, "one sample, without waiting for the timer");
  assert.equal(last().painted, undefined);
  // A new picture is not a reason to sample: that is what the timer is for (30 a second otherwise).
  told = r.peers.length;
  r.painted.set({ asMicros: () => 66_733 });
  r.painted.set({ asMicros: () => 100_100 });
  await tick();
  assert.equal(r.peers.length, told, "pictures arriving do not sample");
  // Clearing a tile that the last sample already saw empty: nothing new to say.
  r.painted.set(undefined);
  await tick();
  assert.equal(r.peers.length, told);

  // Each kind of failure is sampled as it is set, and as it clears.
  for (const [sig, field] of [[r.decodeError, "decodeError"], [r.sourceError, "decodeError"], [r.renderError, "renderError"]] as const) {
    told = r.peers.length;
    sig.set(new Error("failed"));
    await tick();
    assert.equal(r.peers.length, told + 1, `${field} set`);
    assert.equal(last()[field], true);
    sig.set(undefined);
    await tick();
    assert.equal(r.peers.length, told + 2, `${field} cleared`);
    assert.equal(last()[field], false);
  }
  // After Leave none of them reaches the page.
  await r.session.leave();
  told = r.peers.length;
  r.decodeError.set(new Error("late"));
  r.painted.set({ asMicros: () => 1 });
  r.painted.set(undefined);
  await tick();
  assert.equal(r.peers.length, told);
});

test("ports (review 2026-12-27, 5; mjolnir-rurh.9.2.7): the bridge's own track state is read on the timer and after each report", async () => {
  const r = rig();
  await joinedRig(r);
  r.streams[0].push("present", "alice/opq/1");
  await tick();
  r.paths.find((p) => p.label === "alice")!.d.resolve("OPQ_ALICE");
  await tick();
  r.paths.find((p) => p.label === "me" && p !== r.paths[0])!.d.resolve("OPQ_ME");
  await tick();
  const last = () => (r.peers.at(-1) as PeerSample[])[0];
  // On the timer: a wait that ends with nothing to report changes the state silently.
  r.bridge.tracks = [{ name: "video", phase: "starting", deliveredAt: undefined, startTimeouts: 0, failure: undefined }];
  r.intervals[0].fn();
  assert.deepEqual(last().tracks, r.bridge.tracks);
  assert.equal(last().manifestWaiting, false);
  // Room for a new stream (mjolnir-zyuz): a run of refusals grows old with no report, so the timer
  // sees it; one that is not old yet is nothing to say; and it is over as soon as it reads so.
  const full = (capacity: { sustained: boolean } | undefined) => {
    r.bridge.capacity = capacity;
    r.intervals[0].fn();
    return last().readerFull;
  };
  assert.deepEqual([undefined, { sustained: false }, { sustained: true }, { sustained: false }].map(full), [false, false, true, false]);
  // After a report: once the bridge has finished the step it reports from, never inside it.
  const remote = r.reports.find((x) => x.kind === "decrypt" && x.local === "mirror")!;
  const before = r.peers.length;
  const reads = r.bridge.reads;
  remote.fn({ kind: "track_failed", track: "video", error: "Refused:start", action: "resubscribe" });
  // The bridge goes on after its report: here it closes the subscription and records the wait.
  r.bridge.tracks = [{ name: "video", phase: "opening", deliveredAt: undefined, startTimeouts: 1, failure: { error: "Refused:start", action: "resubscribe", at: 7 } }];
  r.bridge.manifestRetryAt = 99;
  remote.fn({ kind: "track_refused", track: "video", reason: "reopen_rate" });
  assert.deepEqual([r.peers.length, r.bridge.reads], [before, reads], "not read inside the report");
  await tick();
  assert.equal(r.peers.length, before + 1, "two reports in one turn, one sample");
  assert.deepEqual(last().tracks, r.bridge.tracks);
  assert.equal(last().manifestWaiting, true);
  // The self reader has no player and takes no sample.
  const self = r.reports.find((x) => x.kind === "decrypt" && x.local === "selfMirror")!;
  self.fn({ kind: "track_failed", track: "audio", error: "Refused:start", action: "resubscribe" });
  await tick();
  assert.equal(r.peers.length, before + 1);
  await r.session.leave();
  remote.fn({ kind: "track_failed", track: "video", error: "Refused:start", action: "resubscribe" });
  await tick();
  assert.equal(r.peers.length, before + 1, "fenced after Leave");
});

test("ports 5.3: a remote reader's bridge reports are passed on as emitted; never the self reader's, and none after Leave", async () => {
  const r = rig();
  await joinedRig(r);
  r.streams[0].push("present", "alice/opq/1");
  await tick();
  r.paths.find((p) => p.label === "alice")!.d.resolve("OPQ_ALICE");
  await tick();
  r.paths.find((p) => p.label === "me" && p !== r.paths[0])!.d.resolve("OPQ_ME");
  await tick();
  const remote = r.reports.find((x) => x.kind === "decrypt" && x.local === "mirror")!;
  const self = r.reports.find((x) => x.kind === "decrypt" && x.local === "selfMirror")!;
  const failed = { kind: "track_failed", track: "video", error: "Refused:start", action: "resubscribe" };
  remote.fn(failed);
  self.fn({ kind: "track_failed", track: "audio", error: "Refused:start", action: "resubscribe" });
  assert.deepEqual(r.notes, [{ label: "alice", e: failed }]);
  await r.session.leave();
  remote.fn({ kind: "track_refused", track: "video", reason: "exhausted" });
  assert.equal(r.notes.length, 1, "fenced after Leave");
});

test("ports R4: without the audio receive gate a remote reader is video-only: no Player, no audio prop; released on Leave", async () => {
  const r = rig();
  r.knobs.noAudioWatch = true;
  await joinedRig(r);
  r.streams[0].push("present", "alice/opq/1");
  await tick();
  r.paths.find((p) => p.label === "alice")!.d.resolve("OPQ_ALICE");
  await tick();
  assert.ok(r.log.includes("new VideoPlayer(video only)"), r.log.join("|"));
  assert.ok(!r.log.some((l) => l.startsWith("new Player")), "the full Watch.Player (audio graph) is never constructed");
  r.intervals[0].fn();
  assert.match(JSON.stringify(r.peers.at(-1)), /"label":"alice","frames":2/); // video stats still reported
  assert.equal((r.peers.at(-1) as { audio?: number }[])[0].audio, undefined, "a video-only player counts no audio");
  await r.session.leave();
  assert.ok(r.log.includes("close VideoPlayer"));
});

test("ports R4: with the audio receive gate the full Player plays audio unmuted", async () => {
  const r = rig();
  await joinedRig(r);
  r.streams[0].push("present", "alice/opq/1");
  await tick();
  r.paths.find((p) => p.label === "alice")!.d.resolve("OPQ_ALICE");
  await tick();
  assert.ok(r.log.includes("new Player(muted=false)"), r.log.join("|"));
  assert.ok(!r.log.some((l) => l.startsWith("new VideoPlayer")));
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
  assert.deepEqual(tail, ["new VideoCapture", "log:rendition_failed", "close VideoCapture", "gate end 2", "stop camera2"]);
});

test("ports (review 2026-12-27, 3): each video publisher has its own record at the encoder gate, opened before its encoder and ended with it", async () => {
  const r = rig();
  await joinedRig(r);
  // Opened before the Capture and the Encoder exist, so every question Hang asks falls inside it.
  const start = r.log.indexOf("gate begin 1");
  assert.deepEqual(r.log.slice(start, start + 3), ["gate begin 1", "new VideoCapture", "new VideoEncoder(video,avc1)"]);
  assert.equal(r.gateRecords.length, 1, "the microphone opens none");
  // Screen share beside the camera: a second record; each verdict reaches its own publisher only.
  void r.session.screen(true);
  await tick();
  r.acquires.find((a) => a.kind === "screen")!.d.resolve(r.track("screen"));
  await tick();
  assert.equal(r.gateRecords.length, 2);
  r.gateRecords[1]!.d.resolve("unsupported");
  await tick();
  assert.deepEqual([r.videos.filter((v) => v.startsWith("camera:")).at(-1), r.videos.filter((v) => v.startsWith("screen:")).at(-1)], ["camera:video_starting", "screen:video_codec_unsupported"]);
  r.gateRecords[0]!.d.resolve("encoder_error");
  await tick();
  assert.equal(r.videos.filter((v) => v.startsWith("camera:")).at(-1), "camera:video_encoder_error");
  // Camera off: its record ends (which stops a probe still running); the screen's stays.
  await r.session.camera(false);
  assert.deepEqual(r.gateRecords.map((g) => g.ended), [true, false]);
  // Camera on again: a new record, never the old one.
  void r.session.camera(true);
  await tick();
  r.acquires.filter((a) => a.kind === "camera").at(-1)!.d.resolve(r.track("camera2"));
  await tick();
  assert.equal(r.gateRecords.length, 3);
  assert.equal(r.videos.filter((v) => v.startsWith("camera:")).at(-1), "camera:video_starting", "the old record's verdict is not the new attempt's");
  await r.session.leave();
  assert.deepEqual(r.gateRecords.map((g) => g.ended), [true, true, true]);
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

test("ports: a track of the wrong kind never reaches a Capture: no Capture or Encoder, the track stops", async () => {
  const r = rig();
  await joinedRig(r);
  void r.session.camera(true);
  await tick();
  const t = r.track("not-video");
  t.src.kind = "audio";
  const before = r.log.length;
  r.acquires.filter((a) => a.kind === "camera").at(-1)!.d.resolve(t);
  await tick();
  const tail = r.log.slice(before);
  assert.ok(!tail.some((l) => l.startsWith("new VideoCapture") || l.startsWith("new VideoEncoder")), tail.join("|"));
  assert.ok(tail.includes("log:rendition_failed"));
  assert.ok(tail.includes("stop not-video"));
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

// ---- R5 at the adapter boundary: the page supplies the observable inputs ----

test("ports R5: the browser's stop-sharing control (track 'ended') makes screen video unavailable; listeners removed on release", async () => {
  const r = rig();
  await joinedRig(r);
  void r.session.screen(true);
  await tick();
  const t = r.track("screen");
  r.acquires.find((a) => a.kind === "screen")!.d.resolve(t);
  await tick();
  r.encoders.find((e) => e.kind === "screen")!.catalog.set({ codec: "avc1.640028" });
  assert.equal(r.videos.at(-1), "screen:video_live");
  t.src.fire("ended");
  assert.equal(r.videos.at(-1), "screen:video_unavailable");
  await r.session.leave();
  assert.equal(t.src.listeners(), 0);
});

test("ports R5: Hang out.active is demand; out.resolved identity changes restart the attempt; bitrate does not", async () => {
  const r = rig();
  await joinedRig(r);
  const enc = r.encoders.find((e) => e.kind === "video")!;
  assert.equal(r.videos.at(-1), "camera:video_starting");
  enc.active!.set(false);
  assert.equal(r.videos.at(-1), "camera:video_idle");
  enc.active!.set(true);
  enc.resolved!.set({ codec: "avc1.640028", width: 1280, height: 720, framerate: 30 });
  enc.catalog.set({ codec: "avc1.640028" });
  assert.equal(r.videos.at(-1), "camera:video_live");
  const n = r.videos.length;
  enc.resolved!.set({ codec: "avc1.640028", width: 1280, height: 720, framerate: 30, bitrate: 900_000 } as never);
  assert.equal(r.videos.length, n, "a bitrate-only change is not a new config");
  enc.resolved!.set({ codec: "avc1.640028", width: 640, height: 352, framerate: 30 });
  assert.deepEqual(r.videos.slice(n), ["camera:video_idle", "camera:video_starting"]);
});

test("ports R5: a catalog reporting enabled:false after success is withdrawn; re-enabled recovers", async () => {
  const r = rig();
  await joinedRig(r);
  const enc = r.encoders.find((e) => e.kind === "video")!;
  enc.catalog.set({ codec: "avc1.640028" });
  enc.catalog.set({ codec: "avc1.640028", enabled: false });
  assert.equal(r.videos.at(-1), "camera:video_unavailable");
  enc.catalog.set({ codec: "avc1.640028", enabled: true });
  assert.equal(r.videos.at(-1), "camera:video_live");
});

test("ports R5: a track already muted at capture does not start the bound until unmuted", async () => {
  const r = rig();
  await joinedRig(r);
  void r.session.camera(true);
  await tick();
  const t = r.track("camera3");
  t.src.muted = true;
  r.acquires.filter((a) => a.kind === "camera").at(-1)!.d.resolve(t);
  await tick();
  assert.equal(r.videos.at(-1), "camera:video_idle");
  t.src.fire("unmute");
  assert.equal(r.videos.at(-1), "camera:video_starting");
});

// ---------- mjolnir-hqdn.2: a person's video that failed in this browser is built again ----------

/** A joined rig with one remote person whose player can build its video path again. */
async function withAlice(knobs: Knobs = { videoRetry: true }) {
  const r = rig();
  Object.assign(r.knobs, knobs);
  await joinedRig(r);
  r.streams[0].push("present", "alice/opq/1");
  await tick();
  r.paths.find((p) => p.label === "alice")!.d.resolve("OPQ_ALICE");
  await tick();
  const sample = (at: number) => {
    r.clock.now = at;
    r.intervals[0].fn();
    return (r.peers.at(-1) as PeerSample[])[0];
  };
  const retries = () => r.log.filter((l) => l === "retryVideo").length;
  const watched = (p: StubPath) => p.painted.subs + p.renderError.subs + p.decodeError.subs + p.sourceError.subs + p.visible.subs;
  return { r, sample, retries, watched };
}
const fail = (p: StubPath, errors: number) => {
  p.stats.set({ frameCount: p.stats.peek()?.frameCount ?? 0, errors });
  p.decodeError.set(new Error("decoder failed"));
};

/** The player chooses the catalog's rendition `video`, read from the track `name`. */
const choose = (p: StubPath, name: string) => {
  p.config.set(name === "video" ? {} : { track: name });
  p.rendition.set("video");
};
const listed = (...names: string[]): TrackStateLike[] => names.map((name) => ({ name, phase: "reading", deliveredAt: undefined, startTimeouts: 0, failure: undefined }));

test("mjolnir-hqdn.13: a rendition the player chose before the reader had its track gets a new video path once the track is there, and only then", async () => {
  const { r, sample, retries } = await withAlice();
  r.bridge.tracks = listed("catalog.json", "video");
  choose(r.videoPaths[0], "video");
  assert.equal(sample(0).rendition, "video");
  assert.equal(retries(), 0, "the track was there when it was chosen");

  // The camera comes back under a new track name, and the catalog overtakes the list of tracks.
  // The rendition keeps its ID in the catalog: only its entry names the new track.
  choose(r.videoPaths[0], "video/1");
  assert.deepEqual([sample(500).videoRetry, sample(500).rendition], ["none", "video/1"], "the name the bridge knows it by");
  sample(60_000);
  assert.equal(retries(), 0, "nothing to read yet: nothing is built");
  r.bridge.tracks = listed("catalog.json", "video", "video/1");
  // Its settings change before the next sample: it is still the track that was refused.
  r.videoPaths[0].config.set({ track: "video/1" });
  let s = sample(60_500);
  assert.equal(retries(), 1, "the track came: the path that was refused is replaced at the next sample");
  assert.deepEqual([s.videoRetry, s.decodeError, s.decodeFailures, s.frames], ["none", false, 0, 3], "it is no decoder failure, and the frames counted before stay");
  choose(r.videoPaths[1], "video/1");
  for (let at = 61_000; at < 70_000; at += 500) s = sample(at);
  assert.equal(retries(), 1, "once");

  // It spent none of the decoder's own tries.
  fail(r.videoPaths[1], 1);
  assert.equal(sample(70_000).videoRetry, "trying");
  sample(71_000);
  assert.equal(retries(), 2, "one second after the decoder's first failure");

  // A choice that is given up before its track comes leaves nothing behind.
  choose(r.videoPaths[2], "video/2");
  sample(72_000);
  choose(r.videoPaths[2], "video");
  r.bridge.tracks = listed("catalog.json", "video", "video/1", "video/2");
  sample(72_500);
  assert.equal(retries(), 2);
});

test("mjolnir-hqdn.13: a new video path that again chooses before the track is there waits for it as the first did", async () => {
  const { r, sample, retries } = await withAlice();
  choose(r.videoPaths[0], "video/1");
  r.bridge.tracks = listed("video/1");
  sample(0);
  assert.equal(retries(), 1);
  r.bridge.tracks = [];
  choose(r.videoPaths[1], "video/1");
  sample(500);
  assert.equal(retries(), 1);
  r.bridge.tracks = listed("video/1");
  sample(1_000);
  assert.equal(retries(), 2);
});

test("mjolnir-hqdn.13: one catalog update can name another track under the same rendition, and a new path can have chosen before it is watched", async () => {
  const { r, sample, retries } = await withAlice();
  r.bridge.tracks = listed("video");
  choose(r.videoPaths[0], "video");
  sample(0);
  r.videoPaths[0].config.set({ track: "video/1" }); // the ID stays: only the entry changes
  assert.equal(sample(500).rendition, "video/1");
  r.bridge.tracks = listed("video", "video/1");
  r.knobs.newPathReads = "video/1";
  sample(1_000);
  assert.equal(retries(), 1);
  sample(1_500);
  sample(2_000);
  assert.equal(retries(), 1, "the new path chose the same track, which is there: it was not refused");

  r.knobs.newPathReads = "video/2";
  r.videoPaths[1].config.set({ track: "video/2" });
  r.bridge.tracks = listed("video", "video/1", "video/2");
  sample(2_500);
  assert.equal(retries(), 2);
  // The path after that is refused at once: the track it chose went in the meantime.
  r.bridge.tracks = listed("video");
  r.knobs.newPathReads = "video/3";
  fail(r.videoPaths[2], 1);
  sample(3_000);
  sample(4_000);
  assert.equal(retries(), 3, "the decoder's own try");
  r.bridge.tracks = listed("video", "video/3");
  sample(4_500);
  assert.equal(retries(), 4, "what it had chosen when it was made has come");
});

test("mjolnir-hqdn.2: a decoder failure is tried again by building the video path anew after 1 s, then 5 s, then 15 s, and then no more", async () => {
  const { r, sample, retries, watched } = await withAlice();
  assert.deepEqual([sample(0).videoRetry, sample(0).decodeError, retries()], ["none", false, 0], "nothing failed: nothing is built");
  assert.equal(watched(r.videoPaths[0]), 5, "the first path is watched");

  fail(r.videoPaths[0], 1);
  let s = sample(1_000);
  assert.deepEqual([s.videoRetry, s.decodeError, s.decodeFailures, retries()], ["trying", true, 1, 0], "seen at 1,000: said, and not yet built");
  s = sample(1_999);
  assert.deepEqual([s.videoRetry, retries()], ["trying", 0]);
  s = sample(2_000);
  assert.deepEqual([retries(), r.videoPaths.length], [1, 2], "one second after it was seen");
  assert.deepEqual([s.videoRetry, s.decodeError, s.renderError, s.painted], ["none", false, false, undefined], "the sample is of the new path: no failure, no picture yet");
  assert.equal(s.decodeFailures, 1, "the failures of the path that was closed are still counted");
  assert.equal(s.frames, 3, "and its frames");
  assert.deepEqual([watched(r.videoPaths[0]), watched(r.videoPaths[1])], [0, 5], "the old path is no longer watched; the new one is");

  // The new path plays, and fails again within the 30 s: the second wait is five seconds.
  r.videoPaths[1].stats.set({ frameCount: 40, errors: 0 });
  r.videoPaths[1].painted.set({ asMicros: () => 5_000 });
  s = sample(2_500);
  assert.deepEqual([s.painted, s.frames, s.decodeFailures, s.videoRetry], [5_000, 43, 1, "none"]);
  fail(r.videoPaths[1], 1);
  s = sample(3_000);
  assert.deepEqual([s.videoRetry, s.decodeFailures, retries()], ["trying", 2, 1]);
  assert.equal(sample(7_999).videoRetry, "trying");
  assert.equal(retries(), 1);
  s = sample(8_000);
  assert.deepEqual([retries(), s.videoRetry, s.decodeFailures], [2, "none", 2]);

  // The third wait is fifteen seconds.
  fail(r.videoPaths[2], 1);
  assert.equal(sample(8_500).videoRetry, "trying");
  assert.equal(sample(23_499).videoRetry, "trying");
  assert.equal(retries(), 2);
  assert.equal(sample(23_500).videoRetry, "none");
  assert.equal(retries(), 3);

  // It fails a fourth time: given up. Nothing more is built, however long it lasts.
  fail(r.videoPaths[3], 1);
  s = sample(24_000);
  assert.deepEqual([s.videoRetry, s.decodeError, s.decodeFailures], ["given_up", true, 4]);
  for (let at = 25_000; at <= 600_000; at += 25_000) assert.equal(sample(at).videoRetry, "given_up", `at ${at}`);
  assert.equal(retries(), 3, "three tries and no more");
  assert.equal(r.log.filter((l) => l.startsWith("new Player")).length, 1, "the player itself was made once: its audio was never made again");
  assert.equal(r.log.includes("close Player"), false);
  await r.session.leave();
  assert.equal(watched(r.videoPaths[3]), 0, "Leave ends the watching of the path in use");
});

test("mjolnir-hqdn.2: a press of Reconnect builds a given-up video once more, and does nothing for a video that holds no failure", async () => {
  const { r, sample, retries } = await withAlice();
  // No failure: a press builds nothing.
  r.factories.retryPeerVideo();
  await tick();
  assert.equal(retries(), 0);
  // Three tries used up.
  let at = 0;
  for (const wait of [1_000, 5_000, 15_000]) {
    fail(r.videoPaths.at(-1)!, 1);
    sample(at);
    at += wait;
    sample(at);
    at += 500;
  }
  fail(r.videoPaths.at(-1)!, 1);
  assert.equal(sample(at).videoRetry, "given_up");
  assert.equal(retries(), 3);
  // The press: built at once, with no sample from the timer in between.
  await tick(); // the sample the failure itself asked for has been taken
  assert.equal(retries(), 3);
  const before = r.peers.length;
  r.clock.now = at + 100;
  r.factories.retryPeerVideo();
  assert.equal(retries(), 3, "not inside the press");
  await tick();
  assert.equal(retries(), 4, "in the sample the press asked for");
  assert.equal(r.peers.length, before + 1);
  assert.equal((r.peers.at(-1) as PeerSample[])[0].videoRetry, "none");
  // The press was the first try of a new round: the next failure is tried after five seconds, not never.
  fail(r.videoPaths.at(-1)!, 1);
  assert.equal(sample(at + 1_000).videoRetry, "trying");
  assert.equal(sample(at + 5_999).videoRetry, "trying");
  assert.equal(retries(), 4);
  assert.equal(sample(at + 6_000).videoRetry, "none");
  assert.equal(retries(), 5);
  // After Leave a press reaches nothing.
  await r.session.leave();
  r.factories.retryPeerVideo();
  await tick();
  assert.equal(retries(), 5);
});

test("mjolnir-hqdn.2: thirty seconds without a failure, and a later one has all three tries again", async () => {
  const { r, sample, retries } = await withAlice();
  fail(r.videoPaths[0], 1);
  sample(0);
  sample(1_000);
  fail(r.videoPaths[1], 1);
  sample(1_500);
  sample(6_500);
  assert.equal(retries(), 2);
  // Clear from 7,000. A failure at 36,999 is the third of this round: fifteen seconds.
  sample(7_000);
  sample(36_999);
  fail(r.videoPaths[2], 1);
  sample(37_000);
  assert.equal(sample(51_999).videoRetry, "trying");
  assert.equal(retries(), 2);
  sample(52_000);
  assert.equal(retries(), 3);
  // Clear for a full thirty seconds: the next failure is the first of a new round, one second.
  sample(52_500);
  sample(82_500);
  fail(r.videoPaths[3], 1);
  sample(83_000);
  sample(84_000);
  assert.equal(retries(), 4);
  await r.session.leave();
});

test("mjolnir-hqdn.2: only the decoder's own failure is tried again; a source with nothing this browser can play is not, and a player that cannot rebuild is left alone", async () => {
  const a = await withAlice();
  a.r.sourceError.set(new Error("no rendition this browser can decode"));
  for (const at of [0, 1_000, 6_000, 60_000]) assert.deepEqual([a.sample(at).videoRetry, a.sample(at).decodeError], ["none", true], `at ${at}`);
  assert.equal(a.retries(), 0);
  await a.r.session.leave();

  // The stub without retryVideo: the failure is shown as before, and nothing is promised.
  const b = await withAlice({});
  fail(b.r.videoPaths[0], 1);
  for (const at of [0, 1_000, 6_000, 60_000]) assert.deepEqual([b.sample(at).videoRetry, b.sample(at).decodeError], ["none", true], `at ${at}`);
  b.r.factories.retryPeerVideo();
  await tick();
  assert.equal(b.r.videoPaths.length, 1);
  await b.r.session.leave();
});

test("mjolnir-hqdn.2: a failure of the new path is sampled when it happens; the closed path's signals reach nobody", async () => {
  const { r, sample } = await withAlice();
  fail(r.videoPaths[0], 1);
  sample(0);
  sample(1_000);
  await tick(); // the sample the failure itself asked for
  let n = r.peers.length;
  r.videoPaths[0].decodeError.set(new Error("late news from the closed path"));
  r.videoPaths[0].painted.set(undefined);
  await tick();
  assert.equal(r.peers.length, n, "nothing is sampled for a path that was closed");
  r.videoPaths[1].painted.set({ asMicros: () => 1 });
  sample(1_500);
  n = r.peers.length;
  r.videoPaths[1].painted.set(undefined);
  await tick();
  assert.equal(r.peers.length, n + 1, "the picture taken off the new path's tile is sampled at once");
  assert.equal((r.peers.at(-1) as PeerSample[])[0].painted, undefined);
  await r.session.leave();
});

test("mjolnir-hqdn.2: building the path again throws: the tile reads as not drawing, nothing is promised, and it is not tried again", async () => {
  const { r, sample, retries } = await withAlice({ videoRetry: true, videoRetryThrows: true });
  fail(r.videoPaths[0], 1);
  sample(0);
  const s = sample(1_000);
  assert.equal(retries(), 1);
  assert.deepEqual([s.videoRetry, s.renderError], ["none", true]);
  for (const at of [2_000, 10_000, 100_000]) assert.deepEqual([sample(at).videoRetry, sample(at).renderError], ["none", true]);
  r.factories.retryPeerVideo();
  await tick();
  assert.equal(retries(), 1);
  assert.equal(r.log.includes("close Player"), false, "the player, and its audio, stay");
  await r.session.leave();
  assert.equal(r.log.includes("close Player"), true);
});

test("mjolnir-hqdn.2: a path that was just built has not said where its tile is: the tile stays where it was, until the renderer reports or two seconds pass", async () => {
  // On screen before: the new renderer says "not visible" until its observer has looked.
  const a = await withAlice({ videoRetry: true, newPathStartsUnseen: true });
  fail(a.r.videoPaths[0], 1);
  assert.equal(a.sample(0).visible, true);
  let s = a.sample(1_000);
  assert.equal(a.retries(), 1);
  assert.deepEqual([a.r.videoPaths[1].visible.peek(), s.visible], [false, true], "not called off screen for being new");
  assert.equal(a.sample(1_500).visible, true);
  // The renderer reports, and by the next sample the tile has gone off screen: it is believed,
  // although that sample finds it "not visible" as a new one would be.
  a.r.videoPaths[1].visible.set(true);
  a.r.videoPaths[1].visible.set(false);
  assert.equal(a.sample(2_000).visible, false, "once the renderer has reported, it is believed");
  a.r.videoPaths[1].visible.set(true);
  assert.equal(a.sample(2_100).visible, true);
  await a.r.session.leave();

  // The renderer never reports: believed after the two seconds, not for ever.
  const b = await withAlice({ videoRetry: true, newPathStartsUnseen: true });
  fail(b.r.videoPaths[0], 1);
  b.sample(0);
  b.sample(1_000);
  assert.equal(b.sample(1_000 + VISIBLE_UNKNOWN_MS - 1).visible, true);
  assert.equal(b.sample(1_000 + VISIBLE_UNKNOWN_MS).visible, false);
  await b.r.session.leave();

  // Off screen before: it stays off screen, and is said to be.
  const c = await withAlice({ videoRetry: true, newPathStartsUnseen: true });
  c.r.visible.set(false);
  fail(c.r.videoPaths[0], 1);
  c.sample(0);
  s = c.sample(1_000);
  assert.equal(c.retries(), 1);
  assert.equal(s.visible, false);
  c.r.videoPaths[1].visible.set(true);
  assert.equal(c.sample(1_100).visible, true);
  await c.r.session.leave();
});

// ---- mjolnir-hqdn.3: whether this browser goes on producing its microphone's sound ----

/** One look by the timer, a second later. */
const look = (r: Rig, frames?: number) => {
  r.clock.now += OUTGOING_SAMPLE_MS;
  const enc = r.encoders.filter((e) => e.kind === "audio").at(-1)!;
  if (frames !== undefined) enc.stats!.set({ frames });
  r.outgoingTimers.at(-1)!.fn();
};

test("mjolnir-hqdn.3: the microphone's encoder is asked every second what it has produced; the page is told when that starts, stops for five seconds, and starts again, each once", async () => {
  const r = rig();
  await joinedRig(r);
  assert.equal(r.outgoingTimers.length, 1);
  assert.equal(r.outgoingTimers[0].ms, 1_000);
  assert.deepEqual(r.outgoing, [], "nothing produced yet: nothing is said");
  look(r, 50);
  look(r, 100);
  assert.deepEqual(r.outgoing, ["flowing"]);
  // The count stands still: nothing new is said for four seconds, and the fifth says stalled, once.
  for (let i = 0; i < OUTGOING_STALLED_MS / OUTGOING_SAMPLE_MS - 1; i += 1) look(r);
  assert.deepEqual(r.outgoing, ["flowing"]);
  look(r);
  look(r);
  assert.deepEqual(r.outgoing, ["flowing", "stalled"]);
  look(r, 101);
  assert.deepEqual(r.outgoing, ["flowing", "stalled", "flowing"]);
  // A count that changes between looks changes nothing by itself: it is read on the timer.
  r.encoders.find((e) => e.kind === "audio")!.stats!.set({ frames: 500 });
  assert.deepEqual(r.outgoing, ["flowing", "stalled", "flowing"]);
});

test("mjolnir-hqdn.3: an encoder that never produced a frame is said to be stalled after five seconds", async () => {
  const r = rig();
  await joinedRig(r);
  // The first look was at the moment the encoder was made; five more, a second apart.
  for (let i = 0; i < 4; i += 1) look(r);
  assert.deepEqual(r.outgoing, []);
  look(r);
  assert.deepEqual(r.outgoing, ["stalled"]);
  // The encoder of the same microphone switched on again has its own five seconds.
  await r.session.microphone(false);
  const on = r.session.microphone(true);
  await tick();
  r.acquires.filter((a) => a.kind === "microphone").at(-1)!.d.resolve(r.track("microphone"));
  await on;
  for (let i = 0; i < 4; i += 1) look(r);
  assert.deepEqual(r.outgoing, ["stalled", "unknown"]);
  look(r);
  assert.deepEqual(r.outgoing, ["stalled", "unknown", "stalled"]);
});

test("mjolnir-hqdn.3: switched off, the microphone's timer is cleared and the page is told nothing is known, once; a look already queued says nothing; switched on again starts from nothing", async () => {
  const r = rig();
  await joinedRig(r);
  look(r, 50);
  for (let i = 0; i < 5; i += 1) look(r);
  assert.deepEqual(r.outgoing, ["flowing", "stalled"]);
  const first = r.outgoingTimers[0];
  await r.session.microphone(false);
  assert.equal(first.cleared, true);
  assert.deepEqual(r.outgoing, ["flowing", "stalled", "unknown"]);
  // In the order the attempt releases: the encoder is closed first, then the timer, then the word.
  const tail = r.log.slice(r.log.lastIndexOf("close AudioEncoder"));
  assert.deepEqual(tail.filter((x) => x === "close AudioEncoder" || x === "clearInterval outgoing"), ["close AudioEncoder", "clearInterval outgoing"]);
  r.clock.now += 60_000;
  first.fn();
  assert.deepEqual(r.outgoing, ["flowing", "stalled", "unknown"], "the cleared timer's look is fenced");
  // On again: another encoder, another timer, and the five seconds are its own.
  const on = r.session.microphone(true);
  await tick();
  r.acquires.filter((a) => a.kind === "microphone").at(-1)!.d.resolve(r.track("microphone"));
  await on;
  assert.equal(r.outgoingTimers.length, 2);
  assert.equal(r.encoders.filter((e) => e.kind === "audio").length, 2);
  for (let i = 0; i < 4; i += 1) look(r);
  assert.deepEqual(r.outgoing, ["flowing", "stalled", "unknown"]);
  look(r, 3);
  assert.deepEqual(r.outgoing, ["flowing", "stalled", "unknown", "flowing"]);
});

test("mjolnir-hqdn.3: Leave tells the page nothing is known and a late look says nothing; a microphone that never said anything says nothing at its end", async () => {
  const r = rig();
  await joinedRig(r);
  look(r, 50);
  await r.session.leave();
  assert.deepEqual(r.outgoing, ["flowing", "unknown"]);
  assert.equal(r.outgoingTimers[0].cleared, true);
  r.encoders.find((e) => e.kind === "audio")!.stats!.set({ frames: 900 });
  r.outgoingTimers[0].fn();
  assert.deepEqual(r.outgoing, ["flowing", "unknown"]);
  const quiet = rig();
  await joinedRig(quiet);
  await quiet.session.leave();
  assert.deepEqual(quiet.outgoing, []);
});

test("mjolnir-hqdn.3: an encoder with no count to give is never said to be stalled, and one whose constructor throws starts no timer", async () => {
  const r = rig();
  r.knobs.audioEncoderHasNoStats = true;
  await joinedRig(r);
  assert.equal(r.outgoingTimers.length, 1);
  for (let i = 0; i < 20; i += 1) {
    r.clock.now += OUTGOING_SAMPLE_MS;
    r.outgoingTimers[0].fn();
  }
  assert.deepEqual(r.outgoing, []);
  const t = rig();
  t.knobs.audioEncoderThrows = true;
  const { join } = await toStart(t);
  t.starts[0].resolve();
  await tick();
  t.acquires.find((a) => a.kind === "camera")!.d.resolve(t.track("camera"));
  t.acquires.find((a) => a.kind === "microphone")!.d.resolve(t.track("microphone"));
  await join;
  assert.equal(t.outgoingTimers.length, 0);
  assert.deepEqual(t.outgoing, []);
});
