// SPDX-License-Identifier: AGPL-3.0-or-later
// C3 product review R1 (attempt authority), R3 (make-before-break reconnect) and R9 (finite log
// codes), against the real lifecycle core with deferred fake ports. Each test resolves an await
// AFTER leave / replacement / handoff, as the review probe does.
import { test } from "node:test";
import assert from "node:assert/strict";
import { Lifetime } from "./lifetime.ts";
import { CallSession, Cancelled, type Attempt, type Announcement, type AnnouncementStream, type CaptureTrack, type Reader, type ReaderFacts, type Rendition, type SessionPorts } from "./session.ts";
import type { Capabilities } from "./codec-policy.ts";
import { DeviceCounts, PAGE_DEVICES } from "./media-state.ts";
import { setFlagsFromString } from "node:v8";
import { runInNewContext } from "node:vm";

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

class FakeTransport {
  closes = 0;
  #closed = deferred<void>();
  closed = this.#closed.promise;
  close() {
    this.closes += 1;
    this.#closed.resolve();
  }
  /** The relay dropped us. */
  drop() {
    this.#closed.resolve();
  }
}

class FakeStream implements AnnouncementStream {
  queue: Announcement[] = [];
  waiting: ((a: Announcement | undefined) => void) | undefined;
  isSynced = false;
  listeners = new Set<() => void>();
  closed = false;
  push(kind: string, prefix: string) {
    const a = { kind, prefix };
    if (this.waiting) {
      const w = this.waiting;
      this.waiting = undefined;
      w(a);
    } else this.queue.push(a);
  }
  sync() {
    this.isSynced = true;
    for (const l of this.listeners) l();
  }
  next() {
    if (this.closed) return Promise.resolve(undefined);
    const a = this.queue.shift();
    if (a) return Promise.resolve(a);
    return new Promise<Announcement | undefined>((r) => (this.waiting = r));
  }
  synced() {
    return this.isSynced;
  }
  onSynced(fn: () => void) {
    this.listeners.add(fn);
    return () => this.listeners.delete(fn);
  }
  close() {
    this.closed = true;
    this.waiting?.(undefined);
    this.waiting = undefined;
  }
}

const FACTS: ReaderFacts = { playback: false, superseded: false, olderStreamOnly: false, retryable: false, metadataDifference: false };

class FakeReader implements Reader {
  log: string[] = [];
  closes = 0;
  facts: ((f: ReaderFacts) => void) | undefined;
  onFacts(fn: (f: ReaderFacts) => void) {
    this.facts = fn;
    return () => (this.facts = undefined);
  }
  emit(f: Partial<ReaderFacts>) {
    this.facts?.({ ...FACTS, ...f });
  }
  announce(p: string) {
    this.log.push(`+${p}`);
  }
  withdraw(p: string) {
    this.log.push(`-${p}`);
  }
  reconcile(active: string[]) {
    this.log.push(`=${[...active].sort().join(",")}`);
  }
  close() {
    this.closes += 1;
    return Promise.resolve(true);
  }
}

class FakeTrack implements CaptureTrack {
  stops = 0;
  stop() {
    this.stops += 1;
  }
  ended: (() => void) | undefined;
  onEnded(fn: () => void) {
    this.ended = fn;
    return () => (this.ended = undefined);
  }
  muted: ((m: boolean) => void) | undefined;
  onMuted(fn: (m: boolean) => void) {
    this.muted = fn;
    return () => (this.muted = undefined);
  }
}

class FakeRendition implements Rendition {
  closes = 0;
  catalog: ((c: string | undefined) => void) | undefined;
  onCatalog(fn: (c: string | undefined) => void) {
    this.catalog = fn;
    return () => (this.catalog = undefined);
  }
  error: (() => void) | undefined;
  onError(fn: () => void) {
    this.error = fn;
    return () => (this.error = undefined);
  }
  active: ((a: boolean) => void) | undefined;
  onActive(fn: (a: boolean) => void) {
    this.active = fn;
    fn(true); // the adapter delivers the current value first (Signal.subscribe fires only on change)
    return () => (this.active = undefined);
  }
  config: ((k: string | undefined) => void) | undefined;
  onConfig(fn: (k: string | undefined) => void) {
    this.config = fn;
    return () => (this.config = undefined);
  }
  close() {
    this.closes += 1;
  }
}

interface FakePub {
  epoch: string;
  retired: number;
  retire(): Promise<unknown>;
  onFailed(fn: () => void): () => void;
  fail(): void;
}
function fakePub(epoch: string, retire: () => Promise<unknown>, opts: { stickyListener?: boolean } = {}): FakePub {
  let failed: (() => void) | undefined;
  const p: FakePub = {
    epoch,
    retired: 0,
    retire: () => ((p.retired += 1), retire()),
    // stickyListener: a port whose disposer is ineffective (the core's own fence must still hold).
    onFailed: (fn) => ((failed = fn), () => (opts.stickyListener ? undefined : (failed = undefined))),
    fail: () => failed?.(),
  };
  return p;
}

/** Ports whose every async boundary is a queue of deferreds the test resolves explicitly. */
function harness(
  opts: { relays?: string[]; token?: () => string; caps?: Capabilities; onState?: (c: string, s: CallSession<number>) => void; laxPublisher?: boolean; classify?: SessionPorts<number>["classify"]; label?: string; devices?: DeviceCounts | "page" } = {},
) {
  // The counts of one page. A test of two sessions in one tab gives both the same; "page" leaves
  // the port out, as the page does. Otherwise every harness is a page of its own.
  const devices = opts.devices === "page" ? undefined : (opts.devices ?? new DeviceCounts());
  const dials: { url: string; input: number; d: Deferred<FakeTransport> }[] = [];
  const streams = new Map<number, FakeStream>();
  const readers: { label: string; d: Deferred<FakeReader>; input: () => number | undefined; audio: boolean; ownEpoch?: string; at: Attempt }[] = [];
  const peers: { label: string; facts: ReaderFacts }[] = [];
  const audioStates: string[] = [];
  const videoStates: string[] = [];
  const receive: string[] = [];
  const publishers: Deferred<FakePub>[] = [];
  const publisherAts: Attempt[] = [];
  const acquires: { kind: string; d: Deferred<CaptureTrack> }[] = [];
  const renditions: { kind: string; r: FakeRendition; at: Attempt; track: CaptureTrack }[] = [];
  /** Optional per-test factory behaviour, run inside the port before the deferred is awaited. */
  const hooks: { publisher?: (at: Attempt) => void; video?: (at: Attempt) => void; audio?: (at: Attempt) => void; reader?: (at: Attempt) => void } = {};
  const logs: string[] = [];
  const intents: string[] = [];
  /** Every reported device phase, in order, as `kind:phase`. */
  const phases: string[] = [];
  const states: string[] = [];
  const inputsClosed: number[] = [];
  const order: string[] = [];
  let inputSeq = 0;
  const ports: SessionPorts<number> = {
    caps: () => opts.caps ?? ALL,
    timers: { set: () => 0, clear: () => {} },
    newInput: () => ++inputSeq,
    closeInput: (i) => void inputsClosed.push(i),
    dial: (url, input) => {
      const d = deferred<FakeTransport>();
      dials.push({ url, input, d });
      return d.promise;
    },
    announcements: (input) => {
      const s = new FakeStream();
      streams.set(input, s);
      return s;
    },
    // Contract-following fakes: the resolved resource is owned by the attempt the moment it exists;
    // a late one (attempt closed) is released at once and the factory reports Cancelled.
    reader: (label, input, o, at) => {
      const d = deferred<FakeReader>();
      readers.push({ label, d, input, audio: o.audio, ownEpoch: o.ownEpoch, at });
      hooks.reader?.(at);
      return d.promise.then((r) => {
        if (!at.own(() => r.close())) throw new Cancelled();
        return r;
      });
    },
    publisher: (at) => {
      const d = deferred<FakePub>();
      publishers.push(d);
      publisherAts.push(at);
      hooks.publisher?.(at);
      if (opts.laxPublisher) return d.promise; // a NON-compliant factory: resolves without owning or checking
      return d.promise.then((p) => {
        if (!at.own(() => p.retire())) throw new Cancelled();
        return p;
      });
    },
    acquire: (kind) => {
      const d = deferred<CaptureTrack>();
      acquires.push({ kind, d });
      return d.promise;
    },
    video: (kind, track, at) => {
      hooks.video?.(at);
      const r = new FakeRendition();
      at.own(() => r.close());
      renditions.push({ kind, r, at, track });
      return r;
    },
    audio: (track, at) => {
      hooks.audio?.(at);
      const r = new FakeRendition();
      at.own(() => r.close());
      renditions.push({ kind: "audio", r, at, track });
      return r;
    },
    classify: opts.classify ?? (() => Promise.resolve("supported")),
    log: (c) => void logs.push(c),
    ...(devices ? { devices } : {}),
  };
  const session = new CallSession<number>(
    { label: opts.label ?? "me", removedLabels: ["gone"], relays: opts.relays ?? ["https://relay.example.test:443"], token: opts.token ?? (() => "TOKEN_SENTINEL_1") },
    { state: (c) => (states.push(c), opts.onState?.(c, session)), intent: (k, on) => void intents.push(`${k}:${on ? "on" : "off"}`), device: (k, ph) => void phases.push(`${k}:${ph}`), video: (k, v) => void videoStates.push(`${k}:${v.code}${v.reason ? `:${v.reason}` : ""}`), audio: (a) => void audioStates.push(a.code), receive: (c) => void receive.push(c), peer: (label, facts) => void peers.push({ label, facts }) },
    ports,
  );
  const publisher = (epoch = "e5") => fakePub(epoch, () => (order.push("retire"), Promise.resolve(true)));
  return { session, devices, dials, streams, readers, publishers, publisherAts, hooks, videoStates, acquires, renditions, logs, states, intents, phases, inputsClosed, order, publisher, audioStates, receive, peers };
}

/** The first reader built for a REMOTE label (the self reader has `ownEpoch`). */
function remoteReader(h: ReturnType<typeof harness>) {
  const r = h.readers.find((x) => x.ownEpoch === undefined);
  assert.ok(r, "a remote reader was requested");
  return r;
}
const selfReader = (h: ReturnType<typeof harness>) => h.readers.filter((x) => x.ownEpoch !== undefined);

/** Join fully: dial ok, publisher ok, camera + mic tracks granted. */
async function joined(h: ReturnType<typeof harness>) {
  const join = h.session.join();
  await tick();
  const t = new FakeTransport();
  h.dials[0].d.resolve(t);
  await tick();
  const pub = h.publisher();
  h.publishers[0].resolve(pub);
  await tick();
  for (const a of h.acquires) a.d.resolve(new FakeTrack());
  assert.equal(await join, true);
  return { t, pub };
}

// ---- Lifetime ----

test("Lifetime: adopt after close releases at once; releases run once, newest first, despite throws", () => {
  const order: string[] = [];
  const l = new Lifetime();
  l.adopt(() => order.push("a"));
  l.adopt(() => {
    order.push("b");
    throw new Error("x");
  });
  const child = new Lifetime(l);
  child.adopt(() => order.push("child"));
  l.close();
  l.close();
  assert.deepEqual(order, ["child", "b", "a"]);
  assert.equal(child.closed, true);
  let late = 0;
  assert.equal(
    l.adopt(() => (late += 1)),
    undefined,
  );
  assert.equal(late, 1);
  assert.equal(new Lifetime(l).closed, true);
});

// ---- R1: attempt authority ----

test("R1: a dial that resolves after leave is closed, never reported connected, never publishes", async () => {
  const h = harness();
  const join = h.session.join();
  await tick();
  await h.session.leave();
  const t = new FakeTransport();
  h.dials[0].d.resolve(t);
  assert.equal(await join, false);
  await tick();
  assert.equal(t.closes, 1);
  assert.ok(!h.states.includes("connected"), h.states.join());
  assert.equal(h.publishers.length, 0);
  assert.equal(h.streams.size, 0);
});

test("R1: microphone permission granted after leave stops the late track and builds no encoder", async () => {
  const h = harness();
  const join = h.session.join();
  await tick();
  h.dials[0].d.resolve(new FakeTransport());
  await tick();
  h.publishers[0].resolve(h.publisher());
  await tick();
  const mic = h.acquires.find((a) => a.kind === "microphone")!;
  const cam = h.acquires.find((a) => a.kind === "camera")!;
  await h.session.leave();
  const mt = new FakeTrack();
  const ct = new FakeTrack();
  mic.d.resolve(mt);
  cam.d.resolve(ct);
  await join;
  await tick();
  assert.equal(mt.stops, 1);
  assert.equal(ct.stops, 1);
  assert.equal(h.renditions.length, 0);
});

test("R1: publisher derivation finishing after leave is retired at once and acquires nothing", async () => {
  const h = harness();
  const join = h.session.join();
  await tick();
  h.dials[0].d.resolve(new FakeTransport());
  await tick();
  await h.session.leave();
  const pub = h.publisher();
  h.publishers[0].resolve(pub);
  await join;
  await tick();
  assert.equal(pub.retired, 1);
  assert.equal(h.acquires.length, 0);
});

test("R1: a reader whose derivation finishes after leave is closed and never fed", async () => {
  const h = harness();
  await joined(h);
  h.streams.get(1)!.push("present", "alice/opq/1");
  await tick();
  assert.equal(h.readers.filter((x) => x.ownEpoch === undefined).length, 1);
  await h.session.leave();
  const r = new FakeReader();
  remoteReader(h).d.resolve(r);
  await tick();
  assert.equal(r.closes, 1);
  assert.deepEqual(r.log, []);
});

test("R1: camera replaced while permission is pending: the old attempt's track is stopped", async () => {
  const h = harness();
  await joined(h);
  void h.session.camera(true);
  await tick();
  const first = h.acquires.filter((a) => a.kind === "camera").at(-1)!;
  void h.session.camera(false);
  const late = new FakeTrack();
  first.d.resolve(late);
  await tick();
  assert.equal(late.stops, 1);
  assert.equal(h.renditions.filter((r) => r.kind === "camera").length, 1, "only the joined camera's rendition");
});

test("R1: concurrent joins coalesce into one dial; leave is irreversible and idempotent", async () => {
  const h = harness();
  const a = h.session.join();
  const b = h.session.join();
  assert.equal(a, b);
  await tick();
  assert.equal(h.dials.length, 1);
  await h.session.leave();
  await h.session.leave();
  h.dials[0].d.resolve(new FakeTransport());
  assert.equal(await a, false);
  assert.equal(await h.session.join(), false);
  assert.equal(await h.session.reconnect(), false);
  await h.session.camera(true);
  await h.session.microphone(true);
  assert.equal(h.acquires.length, 0);
});

test("R1: leave releases media and readers, retires the publisher, THEN closes the transport", async () => {
  const h = harness();
  const { t, pub } = await joined(h);
  const realClose = t.close.bind(t);
  t.close = () => {
    h.order.push("transport");
    realClose();
  };
  h.streams.get(1)!.push("present", "alice/opq/1");
  await tick();
  const r = new FakeReader();
  remoteReader(h).d.resolve(r);
  await tick();
  await h.session.leave();
  assert.deepEqual(h.order, ["retire", "transport"]);
  assert.equal(pub.retired, 1);
  assert.equal(r.closes, 1);
  for (const x of h.renditions) assert.equal(x.r.closes, 1, x.kind);
  assert.equal(t.closes, 1);
});

// ---- R3: make-before-break reconnect ----

test("R3: a failed reconnect keeps the healthy old transport and input", async () => {
  const h = harness();
  const { t } = await joined(h);
  const id = h.session.connectionId;
  const rc = h.session.reconnect();
  await tick();
  h.dials[1].d.reject(new Error("refused"));
  assert.equal(await rc, false);
  assert.equal(t.closes, 0);
  assert.equal(h.session.connectionId, id);
  assert.ok(!h.inputsClosed.includes(1), "old input kept");
  assert.ok(h.inputsClosed.includes(2), "the failed attempt's fresh input is released");
  assert.equal(h.states.at(-1), "reconnect_kept");
});

test("R3: a successful reconnect hands off atomically; the old close does not report failure", async () => {
  const h = harness();
  const { t: old } = await joined(h);
  const rc = h.session.reconnect();
  await tick();
  const next = new FakeTransport();
  h.dials[1].d.resolve(next);
  assert.equal(await rc, true);
  await tick();
  assert.equal(old.closes, 1);
  assert.equal(next.closes, 0);
  assert.equal(h.states.at(-1), "connected");
  assert.ok(!h.states.slice(h.states.indexOf("reconnecting")).includes("reconnect_failed"), h.states.join());
  assert.equal(h.session.connectionId, 2);
  // Losing the NEW connection is reported.
  next.drop();
  await tick();
  assert.equal(h.states.at(-1), "reconnect_failed");
});

test("R3: concurrent reconnects coalesce; reconnect presents the CURRENT (refreshed) token", async () => {
  let token = "TOKEN_SENTINEL_1";
  const h = harness({ token: () => token });
  await joined(h);
  token = "TOKEN_SENTINEL_2";
  const a = h.session.reconnect();
  const b = h.session.reconnect();
  assert.equal(a, b);
  await tick();
  assert.equal(h.dials.length, 2);
  assert.match(h.dials[1].url, /jwt=TOKEN_SENTINEL_2/);
  h.dials[1].d.resolve(new FakeTransport());
  assert.equal(await a, true);
});

test("R3: after handoff the old feed is ignored and readers are reconciled with the new complete set", async () => {
  const h = harness();
  await joined(h);
  const s1 = h.streams.get(1)!;
  s1.push("present", "alice/opq/5");
  await tick();
  const r = new FakeReader();
  remoteReader(h).d.resolve(r);
  await tick();
  assert.deepEqual(r.log, ["+alice/opq/5"]);
  const rc = h.session.reconnect();
  await tick();
  h.dials[1].d.resolve(new FakeTransport());
  await rc;
  await tick();
  // The old stream is closed and can no longer mutate the reader.
  assert.equal(s1.closed, true);
  s1.push("absent", "alice/opq/5");
  const s2 = h.streams.get(2)!;
  s2.push("present", "alice/opq/6");
  await tick();
  assert.deepEqual(r.log, ["+alice/opq/5", "+alice/opq/6"]);
  s2.sync();
  await tick();
  // Authoritative: 5 is not active on the new stream, 6 is. The reader (and its marks) is the same object.
  assert.deepEqual(r.log, ["+alice/opq/5", "+alice/opq/6", "=alice/opq/6"]);
  assert.equal(h.readers.filter((x) => x.label === "alice").length, 1, "no second reader for the same label");
  assert.equal(r.closes, 0);
});

test("R1: a reader resolving while leave is still retiring the publisher is closed and never fed", async () => {
  const h = harness();
  const join = h.session.join();
  await tick();
  h.dials[0].d.resolve(new FakeTransport());
  await tick();
  const slow = deferred<boolean>();
  const pub = fakePub("e5", () => slow.promise);
  h.publishers[0].resolve(pub);
  await tick();
  for (const a of h.acquires) a.d.resolve(new FakeTrack());
  await join;
  h.streams.get(1)!.push("present", "alice/opq/1");
  await tick();
  const leaving = h.session.leave(); // retirement pending: connections still open
  const r = new FakeReader();
  remoteReader(h).d.resolve(r);
  await tick();
  assert.deepEqual(r.log, []);
  assert.equal(r.closes, 1);
  slow.resolve(true);
  await leaving;
});

test("R3: an old-feed event whose reader is still deriving at handoff is never applied", async () => {
  const h = harness();
  await joined(h);
  h.streams.get(1)!.push("present", "alice/opq/7"); // reader derivation now pending on the OLD feed
  await tick();
  const rc = h.session.reconnect();
  await tick();
  h.dials[1].d.resolve(new FakeTransport());
  await rc;
  await tick();
  const r = new FakeReader();
  remoteReader(h).d.resolve(r);
  await tick();
  assert.deepEqual(r.log, [], "the old connection's announcement must not reach the reader");
  h.streams.get(2)!.sync();
  await tick();
  assert.deepEqual(r.log, ["="], "the new stream's complete set (empty) is authoritative");
});

test("R3: the reader connector follows the current connection's input", async () => {
  const h = harness();
  await joined(h);
  h.streams.get(1)!.push("present", "alice/opq/1");
  await tick();
  const getInput = remoteReader(h).input;
  assert.equal(getInput(), 1);
  const rc = h.session.reconnect();
  await tick();
  h.dials[1].d.resolve(new FakeTransport());
  await rc;
  assert.equal(getInput(), 2);
  await h.session.leave();
  assert.equal(getInput(), undefined);
});

test("R3: reconnect is refused before a successful join", async () => {
  const h = harness();
  assert.equal(await h.session.reconnect(), false);
  assert.equal(h.dials.length, 0);
});

test("mjolnir-hqdn: the Reconnect button joins again after a failed first dial, and reconnects once joined", async () => {
  const h = harness();
  const first = h.session.join();
  await tick();
  h.dials[0].d.reject(new Error("WebTransport construction failed"));
  assert.equal(await first, false);
  assert.equal(h.states.at(-1), "reconnect_failed");
  // The instruction on screen says "press Reconnect": pressing it dials a second time.
  const pressed = h.session.retry();
  await tick();
  assert.equal(h.dials.length, 2, "a second dial");
  assert.equal(h.states.at(-1), "connecting");
  // Pressed again while that join is pending: shared, not doubled.
  const again = h.session.retry();
  await tick();
  assert.equal(h.dials.length, 2);
  h.dials[1].d.resolve(new FakeTransport());
  await tick();
  h.publishers[0].resolve(h.publisher());
  await tick();
  for (const a of h.acquires) a.d.resolve(new FakeTrack());
  assert.deepEqual([await pressed, await again], [true, true]);
  assert.ok(h.states.includes("connected"));
  // Joined: now the button is a reconnect, which keeps the old connection until the new one is up.
  const re = h.session.retry();
  await tick();
  assert.deepEqual([h.dials.length, h.states.at(-1)], [3, "reconnecting"]);
  h.dials[2].d.resolve(new FakeTransport());
  assert.equal(await re, true);
  // After Leave it does nothing.
  await h.session.leave();
  assert.equal(await h.session.retry(), false);
  assert.equal(h.dials.length, 3);
});

test("mjolnir-hqdn: after a join that connected and could not publish, the button joins again", async () => {
  const h = harness();
  const join = h.session.join();
  await tick();
  h.dials[0].d.resolve(new FakeTransport());
  await tick();
  h.publishers[0].reject(new Error("start failed"));
  assert.equal(await join, false);
  assert.equal(await h.session.reconnect(), false, "reconnect itself is still refused before a successful join (R3)");
  void h.session.retry();
  await tick();
  assert.equal(h.dials.length, 2);
});

test("repair review, P1: a retried join that cannot dial does not say there is no connection while the earlier one carries the call", async () => {
  const h = harness();
  const join = h.session.join();
  await tick();
  const first = new FakeTransport();
  h.dials[0].d.resolve(first);
  await tick();
  h.publishers[0].reject(new Error("start failed"));
  assert.equal(await join, false);
  assert.equal(h.states.at(-1), "publish_failed");
  // Kept: the retry's dial is refused, connection 1 is still installed and was never closed.
  const retry = h.session.retry();
  await tick();
  assert.equal(h.states.at(-1), "connecting");
  h.dials[1].d.reject(new Error("refused"));
  assert.equal(await retry, false);
  assert.equal(first.closes, 0);
  assert.equal(h.states.at(-1), "publish_failed", "what was true before the retry is still what is true");
  assert.ok(!h.states.slice(h.states.lastIndexOf("connecting")).includes("reconnect_failed"));
  // Dropped: connection 1 is lost while the next retry is dialing, and that dial is refused too.
  const again = h.session.retry();
  await tick();
  first.drop();
  await tick();
  h.dials[2].d.reject(new Error("refused"));
  assert.equal(await again, false);
  assert.equal(h.states.at(-1), "reconnect_failed", "now there is none");
  // A first join with no connection at all is unchanged.
  const none = harness();
  const j = none.session.join();
  await tick();
  none.dials[0].d.reject(new Error("refused"));
  assert.equal(await j, false);
  assert.equal(none.states.at(-1), "reconnect_failed");
});

test("own and removed labels are never read as remotes; concurrent events build one reader per label", async () => {
  const h = harness();
  await joined(h);
  const s = h.streams.get(1)!;
  s.push("present", "me/opq/1");
  s.push("present", "gone/opq/1");
  s.push("present", "bob/opq/1");
  s.push("present", "bob/opq/2");
  await tick();
  assert.deepEqual(
    h.readers.filter((r) => r.ownEpoch === undefined).map((r) => r.label),
    ["bob"],
  );
});

// ---- R9: finite log codes ----

test("R9: a dial error whose name carries a secret and URL is logged only as a fixed code", async () => {
  const h = harness({ relays: ["https://a.example.test:443", "https://b.example.test:443"] });
  const join = h.session.join();
  await tick();
  const err = Object.assign(new Error("https://a.example.test/?jwt=eyJSECRET.x.y"), { name: "Bad#k=SECRET_KEY_SENTINEL https://x/?jwt=eyJabc" });
  h.dials[0].d.reject(err);
  await tick();
  h.dials[1].d.reject(err);
  assert.equal(await join, false);
  assert.deepEqual(h.logs, ["relay_connect_failed", "relay_connect_failed"]);
  assert.ok(!h.states.join().includes("SECRET"));
});

// ---- R4: native audio gates at the actual construction boundaries ----

test("R4: without the audio watch gate, readers are built with audio off and the state says so; video unaffected", async () => {
  const h = harness({ caps: { ...ALL, audioWatch: false, audioPublish: false } });
  await joined(h);
  assert.deepEqual(h.receive, ["audio_receive_api_missing"]);
  assert.ok(h.audioStates.includes("audio_api_missing"));
  assert.ok(!h.acquires.some((a) => a.kind === "microphone"), "no microphone request without the gate");
  assert.ok(h.renditions.some((r) => r.kind === "camera"), "video still published");
  h.streams.get(1)!.push("present", "alice/opq/1");
  await tick();
  assert.equal(remoteReader(h).audio, false);
});

test("R4: with the gate, readers get audio and the receive state is ok", async () => {
  const h = harness();
  await joined(h);
  assert.deepEqual(h.receive, ["audio_receive_ok"]);
  h.streams.get(1)!.push("present", "alice/opq/1");
  await tick();
  assert.equal(remoteReader(h).audio, true);
});

test("R4: microphone catalog withdrawal or encoder error after live clears the live state", async () => {
  for (const how of ["withdraw", "error"] as const) {
    const h = harness();
    await joined(h);
    const mic = h.renditions.find((r) => r.kind === "audio")!.r;
    mic.catalog!("opus");
    assert.equal(h.audioStates.at(-1), "audio_live");
    if (how === "withdraw") mic.catalog!(undefined);
    else mic.error!();
    assert.equal(h.audioStates.at(-1), "audio_unavailable", how);
  }
});

// ---- R2: authenticated own-label supersession, explicit resume, remote reader facts ----

/** Join, then resolve the self reader. */
async function joinedWithSelf(h: ReturnType<typeof harness>) {
  const j = await joined(h);
  const [self] = selfReader(h);
  assert.ok(self, "a self reader is built for the producing generation");
  assert.equal(self.label, "me");
  assert.equal(self.ownEpoch, "e5");
  assert.equal(self.audio, false);
  const r = new FakeReader();
  self.d.resolve(r);
  await tick();
  return { ...j, self: r };
}

test("R2: only own-label announcements ABOVE the producing epoch reach the self reader; never a remote", async () => {
  const h = harness();
  const { self } = await joinedWithSelf(h);
  const s = h.streams.get(1)!;
  s.push("present", "me/opq/e5"); // this device's own instance
  s.push("present", "me/opq/e1"); // older
  s.push("present", "me/opq/e9"); // greater: a candidate, not yet authenticated
  await tick();
  assert.deepEqual(self.log.filter((x) => x.startsWith("+")), ["+me/opq/e9"]);
  assert.equal(h.readers.filter((x) => x.label === "me" && x.ownEpoch === undefined).length, 0);
});

test("R2: a forged greater announcement (never authenticated) does not stop publication", async () => {
  const h = harness();
  const { self, pub } = await joinedWithSelf(h);
  h.streams.get(1)!.push("present", "me/opq/e9");
  await tick();
  self.emit({ retryable: true }); // probe failed authentication: no acceptance
  await tick();
  assert.equal(pub.retired, 0);
  assert.equal(h.session.superseded, false);
  assert.ok(!h.states.includes("superseded_by_another_instance"));
  for (const x of h.renditions) assert.equal(x.r.closes, 0, x.kind);
});

test("R2: an authenticated greater instance retires this generation, stops capture, never restarts by itself", async () => {
  const h = harness();
  const { self, pub } = await joinedWithSelf(h);
  h.streams.get(1)!.push("present", "alice/opq/1");
  await tick();
  const remote = new FakeReader();
  remoteReader(h).d.resolve(remote);
  h.streams.get(1)!.push("present", "me/opq/e9");
  await tick();
  self.emit({ playback: true, superseded: true });
  await tick();
  assert.equal(pub.retired, 1);
  assert.equal(self.closes, 1);
  for (const x of h.renditions) assert.equal(x.r.closes, 1, x.kind);
  assert.equal(h.states.at(-1), "superseded_by_another_instance");
  assert.equal(h.session.superseded, true);
  assert.equal(remote.closes, 0, "watching others continues");
  assert.equal(h.publishers.length, 1, "no automatic new generation");
  await h.session.camera(true);
  assert.equal(h.acquires.filter((a) => a.kind === "camera").length, 1, "no capture while superseded");
});

test("R2: resume is explicit, refused unless superseded, and mints a NEW generation with its own self reader", async () => {
  const h = harness();
  const { self } = await joinedWithSelf(h);
  assert.equal(await h.session.resume(), false);
  assert.equal(h.publishers.length, 1);
  self.emit({ playback: true, superseded: true });
  await tick();
  const resumed = h.session.resume();
  assert.equal(h.session.resume(), resumed, "coalesced");
  await tick();
  assert.equal(h.publishers.length, 2);
  h.publishers[1].resolve(h.publisher("e7"));
  await tick();
  const selves = selfReader(h);
  assert.equal(selves.length, 2);
  assert.equal(selves[1].ownEpoch, "e7");
  for (const a of h.acquires.slice(-2)) a.d.resolve(new FakeTrack());
  assert.equal(await resumed, true);
  assert.equal(h.session.superseded, false);
  assert.deepEqual(h.states.slice(-2), ["resuming", "connected"]);
});

test("R2: the self reader is reconciled with the greater own set at creation and after a reconnect", async () => {
  const h = harness();
  const join = h.session.join();
  await tick();
  h.dials[0].d.resolve(new FakeTransport());
  await tick();
  h.streams.get(1)!.push("present", "me/opq/e9"); // seen before our publisher exists
  h.streams.get(1)!.push("present", "me/opq/e2");
  await tick();
  h.publishers[0].resolve(h.publisher("e5"));
  await tick();
  for (const a of h.acquires) a.d.resolve(new FakeTrack());
  await join;
  const r = new FakeReader();
  selfReader(h)[0].d.resolve(r);
  await tick();
  assert.deepEqual(r.log, ["=me/opq/e9"]);
  const rc = h.session.reconnect();
  await tick();
  h.dials[1].d.resolve(new FakeTransport());
  await rc;
  h.streams.get(2)!.sync();
  await tick();
  assert.deepEqual(r.log, ["=me/opq/e9", "="]);
});

test("R2: remote reader facts are reported beside playback, and stop after leave", async () => {
  const h = harness();
  await joined(h);
  h.streams.get(1)!.push("present", "alice/opq/1");
  await tick();
  const r = new FakeReader();
  remoteReader(h).d.resolve(r);
  await tick();
  r.emit({ playback: true, metadataDifference: true });
  r.emit({ playback: false, olderStreamOnly: true });
  r.emit({ playback: true, retryable: true });
  assert.deepEqual(
    h.peers.map((p) => [p.label, p.facts.playback, p.facts.metadataDifference, p.facts.olderStreamOnly, p.facts.retryable]),
    [
      ["alice", true, true, false, false],
      ["alice", false, false, true, false],
      ["alice", true, false, false, true],
    ],
  );
  await h.session.leave();
  r.emit({ playback: true });
  assert.equal(h.peers.length, 3);
});

// ---- R1 (review 07711e22): outer dial fence, schedules, join success boundary ----

test("R1b: dial resolves, Leave queued in the next microtask: no feed, no publisher, transport closed, join false", async () => {
  const h = harness();
  const join = h.session.join();
  await tick();
  const t = new FakeTransport();
  h.dials[0].d.resolve(t);
  queueMicrotask(() => void h.session.leave());
  assert.equal(await join, false);
  await tick();
  assert.equal(h.streams.size, 0, "no announcement feed");
  assert.equal(h.publishers.length, 0, "publisher factory not invoked");
  assert.equal(t.closes, 1);
});

test("R1b: reconnect dial resolves, Leave in the next microtask: reconnect false, no new feed, new transport closed", async () => {
  const h = harness();
  await joined(h);
  const rc = h.session.reconnect();
  await tick();
  const next = new FakeTransport();
  h.dials[1].d.resolve(next);
  queueMicrotask(() => void h.session.leave());
  assert.equal(await rc, false);
  await tick();
  assert.equal(h.streams.size, 1, "no feed for the post-leave connection");
  assert.equal(next.closes, 1);
});

test("R1b: expiry (timer-driven leave) while the publisher factory is pending: join false, nothing published", async () => {
  const h = harness();
  const join = h.session.join();
  await tick();
  h.dials[0].d.resolve(new FakeTransport());
  await tick();
  assert.equal(h.publishers.length, 1);
  await new Promise<void>((r) =>
    setTimeout(() => {
      void h.session.leave(); // the page's endCall("call_ended") path
      r();
    }, 0),
  );
  const pub = h.publisher();
  h.publishers[0].resolve(pub);
  assert.equal(await join, false);
  await tick();
  assert.equal(h.acquires.length, 0);
});

test("R1b: replacement (old leaves, new joins) in the microtask after the old dial resolved", async () => {
  const a = harness();
  const b = harness();
  const ja = a.session.join();
  await tick();
  const t = new FakeTransport();
  a.dials[0].d.resolve(t);
  let jb: Promise<boolean> | undefined;
  queueMicrotask(() => {
    void a.session.leave();
    jb = b.session.join();
  });
  assert.equal(await ja, false);
  await tick();
  assert.equal(a.streams.size, 0);
  assert.equal(a.publishers.length, 0);
  assert.equal(t.closes, 1);
  assert.equal(b.dials.length, 1, "the replacement dials on its own");
  void jb;
});

test("R1b: join() during the publisher phase shares the PENDING join, not an early true", async () => {
  const h = harness();
  const first = h.session.join();
  await tick();
  h.dials[0].d.resolve(new FakeTransport());
  await tick();
  const second = h.session.join();
  let settled = false;
  void second.then(() => (settled = true));
  await tick();
  assert.equal(settled, false, "second join must not resolve before the success boundary");
  assert.equal(second, first);
  h.publishers[0].reject(new Error("derive failed"));
  assert.equal(await first, false);
  assert.equal(await second, false);
});

test("R1b: a publisher factory failure is a failed join (never true); a later join retries", async () => {
  const h = harness();
  const join = h.session.join();
  await tick();
  h.dials[0].d.resolve(new FakeTransport());
  await tick();
  h.publishers[0].reject(new Error("start failed"));
  assert.equal(await join, false);
  assert.ok(h.states.includes("publish_failed"));
  assert.equal(await h.session.reconnect(), false, "no reconnect before a successful join");
  const again = h.session.join();
  await tick();
  assert.equal(h.dials.length, 2, "retry dials again");
  void again;
});

test("R1b: reconnect during a pending join shares the join instead of dialing", async () => {
  const h = harness();
  const join = h.session.join();
  await tick();
  h.dials[0].d.resolve(new FakeTransport());
  await tick();
  const rc = h.session.reconnect();
  await tick();
  assert.equal(h.dials.length, 1, "no second dial before the join boundary");
  h.publishers[0].resolve(h.publisher());
  await tick();
  for (const a of h.acquires) a.d.resolve(new FakeTrack());
  assert.equal(await join, true);
  assert.equal(await rc, true);
});

// ---- R1 (07711e22): factories hold attempt authority and register before they await ----

test("R1b: Leave closes a PENDING publisher factory's attempt and runs its early-registered retirement before transports close", async () => {
  const h = harness();
  const wake = deferred<void>();
  h.hooks.publisher = (at) => {
    at.own(() => (h.order.push("retire-early"), wake.resolve(), wake.promise)); // EncryptBridge.retire registered before await start
  };
  const join = h.session.join();
  await tick();
  const t = new FakeTransport();
  const close = t.close.bind(t);
  t.close = () => (h.order.push("transport"), close());
  h.dials[0].d.resolve(t);
  await tick();
  await h.session.leave();
  assert.equal(h.publisherAts[0].closed, true);
  assert.deepEqual(h.order, ["retire-early", "transport"]);
  h.publishers[0].resolve(h.publisher()); // start finally settles: late handle released at once
  assert.equal(await join, false);
  assert.equal(h.order.filter((x) => x === "retire").length, 1);
});

test("R1b: a rejected publisher factory has its attempt closed: partial registrations released, no field kept", async () => {
  const h = harness();
  const released: string[] = [];
  h.hooks.publisher = (at) => {
    at.own(() => released.push("broadcast"));
    at.own(() => {
      released.push("bridge");
      throw new Error("retire threw"); // must not skip the broadcast release
    });
  };
  const join = h.session.join();
  await tick();
  h.dials[0].d.resolve(new FakeTransport());
  await tick();
  h.publishers[0].reject(new Error("start rejected"));
  assert.equal(await join, false);
  assert.deepEqual(released, ["bridge", "broadcast"]);
  assert.equal(h.publisherAts[0].closed, true);
  await h.session.camera(true);
  assert.equal(h.acquires.length, 0, "no publisher field survived the failure");
});

test("R1b: Attempt.check throws Cancelled once closed; fence makes a direct callback inert", async () => {
  const h = harness();
  let at!: Attempt;
  h.hooks.publisher = (a) => (at = a);
  void h.session.join();
  await tick();
  h.dials[0].d.resolve(new FakeTransport());
  await tick();
  let calls = 0;
  const cb = at.fence(() => (calls += 1));
  cb();
  at.check();
  await h.session.leave();
  cb();
  assert.equal(calls, 1);
  assert.throws(() => at.check(), Cancelled);
  assert.equal(at.own(() => (calls += 10)), false);
  assert.equal(calls, 11, "own after close releases at once");
});

test("R1b: a rejected reader factory closes its attempt (a DecryptBridge built before a throwing Player is closed)", async () => {
  const h = harness();
  await joined(h);
  const closed: string[] = [];
  h.hooks.reader = (at) => void at.own(() => closed.push("decrypt-bridge"));
  h.streams.get(1)!.push("present", "alice/opq/1");
  await tick();
  remoteReader(h).d.reject(new Error("Player constructor threw"));
  await tick();
  assert.deepEqual(closed, ["decrypt-bridge"]);
  assert.equal(remoteReader(h).at.closed, true);
  assert.deepEqual(h.logs, ["reader_failed"]);
});

test("R1b: a video Encoder constructor throw after Capture closes the Capture and stops the track", async () => {
  const h = harness();
  await joined(h);
  const released: string[] = [];
  h.hooks.video = (at) => {
    at.own(() => released.push("capture"));
    throw new Error("Encoder constructor threw");
  };
  void h.session.camera(true);
  await tick();
  const track = new FakeTrack();
  h.acquires.filter((a) => a.kind === "camera").at(-1)!.d.resolve(track);
  await tick();
  assert.deepEqual(released, ["capture"]);
  assert.equal(track.stops, 1);
  assert.deepEqual(h.logs, ["rendition_failed"]);
  // Review of the repair, P1: nothing was built, so no encoder is blamed.
  assert.equal(h.videoStates.at(-1), "camera:video_unavailable:setup_failed");
  assert.ok(!h.videoStates.includes("camera:video_encoder_error"));
});

test("R1b: an audio Encoder constructor throw after Capture closes the Capture and stops the track", async () => {
  const h = harness();
  await joined(h);
  const released: string[] = [];
  h.hooks.audio = (at) => {
    at.own(() => released.push("capture"));
    throw new Error("Encoder constructor threw");
  };
  void h.session.microphone(true);
  await tick();
  const track = new FakeTrack();
  h.acquires.filter((a) => a.kind === "microphone").at(-1)!.d.resolve(track);
  await tick();
  assert.deepEqual(released, ["capture"]);
  assert.equal(track.stops, 1);
  assert.equal(h.audioStates.at(-1), "audio_unavailable");
});

test("R1b: publisher track failure reports publish_failed while live; inert after supersession and leave", async () => {
  const h = harness();
  const { pub, self } = await joinedWithSelf(h);
  (pub as FakePub).fail();
  assert.equal(h.states.at(-1), "publish_failed");
  self.emit({ playback: true, superseded: true });
  await tick();
  const n = h.states.length;
  (pub as FakePub).fail();
  await h.session.leave();
  (pub as FakePub).fail();
  assert.equal(h.states.length, n);
});

test("R1b: Leave while the self reader factory is pending closes its attempt; the late reader is released", async () => {
  const h = harness();
  await joined(h);
  const [self] = selfReader(h);
  await h.session.leave();
  assert.equal(self.at.closed, true);
  const r = new FakeReader();
  self.d.resolve(r);
  await tick();
  assert.equal(r.closes, 1);
  assert.deepEqual(r.log, []);
});

test("R1b: a remote reader factory pending across a reconnect keeps its attempt and is reconciled on the new stream", async () => {
  const h = harness();
  await joined(h);
  h.streams.get(1)!.push("present", "bob/opq/1");
  await tick();
  const rc = h.session.reconnect();
  await tick();
  h.dials[1].d.resolve(new FakeTransport());
  assert.equal(await rc, true);
  assert.equal(remoteReader(h).at.closed, false, "readers outlive a connection");
  const r = new FakeReader();
  remoteReader(h).d.resolve(r);
  await tick();
  h.streams.get(2)!.push("present", "bob/opq/2");
  await tick();
  h.streams.get(2)!.sync();
  await tick();
  assert.deepEqual(r.log, ["+bob/opq/2", "=bob/opq/2"]);
});

test("R1b: resume while a superseded generation's camera permission is pending: the late track belongs to the closed slot", async () => {
  const h = harness();
  const { self } = await joinedWithSelf(h);
  void h.session.camera(true); // replace: new permission request pending
  await tick();
  const pending = h.acquires.filter((a) => a.kind === "camera").at(-1)!;
  self.emit({ playback: true, superseded: true });
  await tick();
  const resumed = h.session.resume();
  await tick();
  h.publishers[1].resolve(h.publisher("e7"));
  await tick();
  const late = new FakeTrack();
  pending.d.resolve(late);
  await tick();
  assert.equal(late.stops, 1, "the old generation's late track is stopped");
  for (const a of h.acquires.slice(-2)) a.d.resolve(new FakeTrack());
  assert.equal(await resumed, true);
});

test("R1b: a re-entrant Leave from the 'connected' state callback: the publisher factory is never invoked", async () => {
  const h = harness({ onState: (c, s) => c === "connected" && void s.leave() });
  const join = h.session.join();
  await tick();
  h.dials[0].d.resolve(new FakeTransport());
  assert.equal(await join, false);
  assert.equal(h.publishers.length, 0);
});

test("R1b: a non-compliant factory resolving after Leave leaves no publisher field behind", async () => {
  const h = harness({ laxPublisher: true });
  const join = h.session.join();
  await tick();
  h.dials[0].d.resolve(new FakeTransport());
  await tick();
  await h.session.leave();
  h.publishers[0].resolve(h.publisher());
  assert.equal(await join, false);
  assert.equal(h.session.publishing, false);
  assert.equal(selfReader(h).length, 0, "no self reader factory call for a generation that ended");
});

test("R1b: a publisher whose failure-listener disposer is ineffective still cannot report after its generation ended", async () => {
  const h = harness();
  const join = h.session.join();
  await tick();
  h.dials[0].d.resolve(new FakeTransport());
  await tick();
  const pub = fakePub("e5", () => Promise.resolve(true), { stickyListener: true });
  h.publishers[0].resolve(pub);
  await tick();
  for (const a of h.acquires) a.d.resolve(new FakeTrack());
  assert.equal(await join, true);
  assert.equal(h.session.publishing, true);
  const [self] = selfReader(h);
  const r = new FakeReader();
  self.d.resolve(r);
  await tick();
  r.emit({ playback: true, superseded: true }); // the generation ends; the root stays open
  await tick();
  const n = h.states.length;
  pub.fail();
  assert.equal(h.states.length, n);
  assert.equal(h.session.publishing, false);
});

// ---- R5: observable capture / demand / config / catalog inputs reach availability ----

/** Joined, with the camera rendition and its track. */
async function joinedCamera(h: ReturnType<typeof harness>) {
  const join = h.session.join();
  await tick();
  h.dials[0].d.resolve(new FakeTransport());
  await tick();
  h.publishers[0].resolve(h.publisher());
  await tick();
  const track = new FakeTrack();
  h.acquires.find((a) => a.kind === "camera")!.d.resolve(track);
  const mic = new FakeTrack();
  h.acquires.find((a) => a.kind === "microphone")!.d.resolve(mic);
  assert.equal(await join, true);
  const r = h.renditions.find((x) => x.kind === "camera")!.r;
  return { track, mic, r };
}

test("R5 (review 2026-12-27, 6): a join does not wait for the encoder diagnosis; it reports whenever it arrives", async () => {
  const verdicts: Deferred<"supported" | "unsupported" | "encoder_error" | "inconclusive">[] = [];
  const h = harness({
    classify: () => {
      const d = deferred<"supported" | "unsupported" | "encoder_error" | "inconclusive">();
      verdicts.push(d);
      return d.promise;
    },
  });
  // joinedCamera asserts the join resolved true: with the diagnosis still pending.
  await joinedCamera(h);
  assert.equal(verdicts.length, 1);
  assert.equal(h.videoStates.at(-1), "camera:video_starting");
  verdicts[0]!.resolve("unsupported");
  await tick();
  assert.equal(h.videoStates.at(-1), "camera:video_codec_unsupported");
});

test("R5 (review 2026-12-27, 2): encoder errors are video_encoder_error, an undecided diagnosis changes nothing, a late one is ignored", async () => {
  const verdicts: Deferred<"supported" | "unsupported" | "encoder_error" | "inconclusive">[] = [];
  const h = harness({
    classify: () => {
      const d = deferred<"supported" | "unsupported" | "encoder_error" | "inconclusive">();
      verdicts.push(d);
      return d.promise;
    },
  });
  await joinedCamera(h);
  verdicts[0]!.resolve("encoder_error");
  await tick();
  assert.equal(h.videoStates.at(-1), "camera:video_encoder_error");
  // Camera off and on: a new attempt with its own diagnosis.
  void h.session.camera(true);
  await tick();
  h.acquires.at(-1)!.d.resolve(new FakeTrack());
  await tick();
  assert.equal(verdicts.length, 2);
  const before = h.videoStates.length;
  verdicts[1]!.resolve("inconclusive");
  await tick();
  assert.equal(h.videoStates.length, before, "inconclusive says nothing; the 10 s bound decides");
  // A diagnosis that arrives after its attempt was replaced is not the new attempt's.
  void h.session.camera(true);
  await tick();
  h.acquires.at(-1)!.d.resolve(new FakeTrack());
  await tick();
  void h.session.camera(false);
  await tick();
  const after = h.videoStates.length;
  verdicts[2]!.resolve("unsupported");
  await tick();
  assert.deepEqual(h.videoStates.slice(after), []);
  // A port that rejects is no diagnosis.
  const bad = harness({ classify: () => Promise.reject(new Error("x")) });
  await joinedCamera(bad);
  assert.equal(bad.videoStates.at(-1), "camera:video_starting");
});

test("repair review, P2: a diagnosis is the attempt's it was asked in, and is never set over video that is being sent", async () => {
  type V = "supported" | "unsupported" | "encoder_error" | "inconclusive";
  const make = () => {
    const verdicts: Deferred<V>[] = [];
    const h = harness({
      classify: () => {
        const d = deferred<V>();
        verdicts.push(d);
        return d.promise;
      },
    });
    return { h, verdicts };
  };
  // The review's reproduction: two config IDs, a live catalog, then the old refusal.
  for (const verdict of ["unsupported", "encoder_error"] as const) {
    const { h, verdicts } = make();
    const { r } = await joinedCamera(h);
    r.config!("avc1.640028/1280x720@30");
    r.config!("avc1.4D401F/640x352@30"); // a new attempt
    r.catalog!("avc1.4D401F");
    assert.equal(h.videoStates.at(-1), "camera:video_live");
    const n = h.videoStates.length;
    verdicts[0]!.resolve(verdict);
    await tick();
    assert.deepEqual(h.videoStates.slice(n), [], `${verdict}: asked for the first config, live under the second`);
  }
  // A new config that is not live yet: the old diagnosis is still not the new attempt's.
  for (const verdict of ["unsupported", "encoder_error"] as const) {
    const pending = make();
    const p = await joinedCamera(pending.h);
    p.r.config!("avc1.640028/1280x720@30");
    p.r.config!("avc1.4D401F/640x352@30");
    const before = pending.h.videoStates.length;
    pending.verdicts[0]!.resolve(verdict);
    await tick();
    assert.deepEqual(pending.h.videoStates.slice(before), [], `${verdict}: not live yet under the second config`);
  }
  // The same attempt, already sending: a refusal that arrives now is about something else.
  const live = make();
  const l = await joinedCamera(live.h);
  l.r.catalog!("avc1.640028");
  const at = live.h.videoStates.length;
  live.verdicts[0]!.resolve("unsupported");
  await tick();
  assert.deepEqual(live.h.videoStates.slice(at), []);
  assert.equal(live.h.videoStates.at(-1), "camera:video_live");
});

test("R5: capture ended by the browser's own control after live: video_unavailable capture_ended", async () => {
  const h = harness();
  const { track, r } = await joinedCamera(h);
  r.catalog!("avc1.640028");
  assert.equal(h.videoStates.at(-1), "camera:video_live");
  track.ended!();
  assert.equal(h.videoStates.at(-1), "camera:video_unavailable:capture_ended");
});

test("R5: no demand (encoder inactive) never starts the bound; demand starts it; losing demand cancels it", async () => {
  const h = harness();
  const { r } = await joinedCamera(h);
  assert.equal(h.videoStates.at(-1), "camera:video_starting");
  r.active!(false);
  assert.equal(h.videoStates.at(-1), "camera:video_idle");
  r.active!(true);
  assert.equal(h.videoStates.at(-1), "camera:video_starting");
});

test("R5: an encoder config change is a new attempt: the bound restarts and the new catalog is live", async () => {
  const h = harness();
  const { r } = await joinedCamera(h);
  r.config!("avc1.640028/1280x720@30");
  r.catalog!("avc1.640028");
  assert.equal(h.videoStates.at(-1), "camera:video_live");
  const n = h.videoStates.length;
  r.config!("avc1.640028/1280x720@30"); // same config (a bitrate grant): not an input
  assert.equal(h.videoStates.length, n);
  r.config!("avc1.4D401F/640x352@30");
  assert.deepEqual(h.videoStates.slice(n), ["camera:video_idle", "camera:video_starting"]);
  r.catalog!("avc1.4D401F");
  assert.equal(h.videoStates.at(-1), "camera:video_live");
});

test("R5: track muted (no frames) cancels starting; unmuted resumes", async () => {
  const h = harness();
  const { track } = await joinedCamera(h);
  track.muted!(true);
  assert.equal(h.videoStates.at(-1), "camera:video_idle");
  track.muted!(false);
  assert.equal(h.videoStates.at(-1), "camera:video_starting");
});

test("R5: catalog withdrawn / disabled after success is no longer live; late recovery in the same attempt", async () => {
  const h = harness();
  const { r } = await joinedCamera(h);
  r.catalog!("avc1.640028");
  r.catalog!(undefined);
  assert.equal(h.videoStates.at(-1), "camera:video_unavailable:catalog_withdrawn");
  r.catalog!("avc1.640028");
  assert.equal(h.videoStates.at(-1), "camera:video_live");
});

test("R5: a capture-ended event from a REPLACED camera attempt is ignored", async () => {
  const h = harness();
  const { track } = await joinedCamera(h);
  void h.session.camera(true);
  await tick();
  const next = new FakeTrack();
  h.acquires.filter((a) => a.kind === "camera").at(-1)!.d.resolve(next);
  await tick();
  const n = h.videoStates.length;
  track.ended?.(); // disposer ran on replacement: listener gone; and the attempt is fenced
  assert.equal(h.videoStates.length, n);
  assert.equal(track.stops, 1);
});

test("R5: microphone capture ended after live: audio_unavailable", async () => {
  const h = harness();
  const { mic } = await joinedCamera(h);
  h.renditions.find((x) => x.kind === "audio")!.r.catalog!("opus");
  assert.equal(h.audioStates.at(-1), "audio_live");
  mic.ended!();
  assert.equal(h.audioStates.at(-1), "audio_unavailable");
});


test("R2: failed resume retains explicit retry until a new publisher is ready", async () => {
  const h = harness();
  const { self } = await joinedWithSelf(h);
  self.emit({ playback: true, superseded: true });
  await tick();
  const failed = h.session.resume();
  assert.equal(h.session.superseded, true, "still superseded while startup is pending");
  await tick();
  h.publishers[1].reject(new Error("startup failed"));
  assert.equal(await failed, false);
  assert.equal(h.session.superseded, true);
  assert.equal(h.session.publishing, false);
  const retry = h.session.resume();
  await tick();
  assert.equal(h.publishers.length, 3);
  h.publishers[2].resolve(h.publisher("e8"));
  await tick();
  for (const a of h.acquires.slice(-2)) a.d.resolve(new FakeTrack());
  assert.equal(await retry, true);
  assert.equal(h.session.superseded, false);
  await h.session.leave();
});

test("R2: reconnect status never erases the independent supersession fact", async () => {
  const observed: [string, boolean][] = [];
  const h = harness({ onState: (code, session) => observed.push([code, session.superseded]) });
  const { self } = await joinedWithSelf(h);
  self.emit({ playback: true, superseded: true });
  await tick();
  const reconnect = h.session.reconnect();
  await tick();
  h.dials[1].d.resolve(new FakeTransport());
  assert.equal(await reconnect, true);
  assert.deepEqual(observed.at(-1), ["connected", true]);
  assert.equal(h.session.publishing, false);
  const resume = h.session.resume();
  await tick();
  assert.equal(h.publishers.length, 2, "resume remains available after reconnect");
  h.publishers[1].reject(new Error("end test"));
  assert.equal(await resume, false);
  await h.session.leave();
});

// ---- mjolnir-hqdn.1: what is switched off is not acquired, on any way into a call ----
// (review 2026-12-27 of the repair, P0: Reconnect sent camera and microphone after both were
// switched off.) One test per path. `kinds` is every device the session asked the browser for.

const kinds = (h: ReturnType<typeof harness>) => h.acquires.map((a) => a.kind).sort();
const lastVideo = (h: ReturnType<typeof harness>, kind: string) => h.videoStates.filter((s) => s.startsWith(`${kind}:`)).at(-1);
type Off = ("camera" | "microphone")[];
const CASES: Off[] = [["camera"], ["microphone"], ["camera", "microphone"]];
const on = (off: Off) => (["camera", "microphone"] as const).filter((k) => !off.includes(k)).sort();
/** After a join with `off` switched off: only the rest was asked for, and the lines say muted. */
function assertOnlyWanted(h: ReturnType<typeof harness>, off: Off) {
  assert.deepEqual(kinds(h), on(off), `asked the browser only for what is on (${off.join("+")} off)`);
  assert.deepEqual(h.session.wants, { camera: !off.includes("camera"), microphone: !off.includes("microphone"), screen: false });
  if (off.includes("camera")) assert.equal(lastVideo(h, "camera"), "camera:video_disabled");
  if (off.includes("microphone")) assert.equal(h.audioStates.at(-1), "audio_disabled");
  assert.equal(h.renditions.filter((r) => off.includes(r.kind === "audio" ? "microphone" : (r.kind as "camera"))).length, 0, "no encoder for a device that is off");
}

test("mjolnir-hqdn.8: what `wants` and `devices` hand out is a copy: writing to it changes no choice and starts nothing", async () => {
  const h = harness();
  Object.assign(h.session.wants, { camera: false, microphone: false, screen: true });
  Object.assign(h.session.devices, { camera: "live", microphone: "off", screen: "live" });
  assert.deepEqual(h.session.wants, { camera: true, microphone: true, screen: false });
  assert.deepEqual(h.session.devices, { camera: "waiting", microphone: "waiting", screen: "off" });
  const join = h.session.join();
  await tick();
  h.dials[0].d.resolve(new FakeTransport());
  await tick();
  h.publishers[0].resolve(h.publisher());
  await tick();
  assert.deepEqual(kinds(h), ["camera", "microphone"]);
  for (const a of h.acquires) a.d.resolve(new FakeTrack());
  assert.equal(await join, true);
  await h.session.leave();
});

test("mjolnir-hqdn.8: the publisher failed on a connection that is there, then Reconnect: camera and microphone both start if both are on, and only what is on", async () => {
  for (const off of [[], ...CASES] as Off[]) {
    const h = harness();
    const first = h.session.join();
    await tick();
    h.dials[0].d.resolve(new FakeTransport());
    await tick();
    h.publishers[0].reject(new Error("start failed"));
    assert.equal(await first, false);
    assert.equal(h.states.at(-1), "publish_failed");
    assert.ok(h.session.connectionId > 0, "the connection is still there");
    for (const k of off) await h.session[k](false);
    assert.deepEqual(kinds(h), [], "nothing is asked for without a publisher");
    const again = h.session.retry();
    await tick();
    h.dials[1].d.resolve(new FakeTransport());
    await tick();
    h.publishers[1].resolve(h.publisher());
    await tick();
    for (const a of h.acquires) a.d.resolve(new FakeTrack());
    assert.equal(await again, true);
    assertOnlyWanted(h, off);
    await h.session.leave();
  }
});

test("mjolnir-hqdn.1: switched off after a failed first join, then Reconnect pressed twice: nothing that is off is acquired", async () => {
  for (const off of CASES) {
    const h = harness();
    const first = h.session.join();
    await tick();
    h.dials[0].d.reject(new Error("WebTransport construction failed"));
    assert.equal(await first, false);
    for (const k of off) await h.session[k](false);
    const a = h.session.retry();
    const b = h.session.retry();
    await tick();
    h.dials[1].d.resolve(new FakeTransport());
    await tick();
    h.publishers[0].resolve(h.publisher());
    await tick();
    assertOnlyWanted(h, off);
    for (const x of h.acquires) x.d.resolve(new FakeTrack());
    assert.deepEqual([await a, await b], [true, true]);
    assert.equal(h.publishers.length, 1, "one publisher for two presses");
    assertOnlyWanted(h, off);
    // Switched on: now, and only now, the device is asked for.
    for (const k of off) void h.session[k](true);
    await tick();
    assert.deepEqual(kinds(h), ["camera", "microphone"]);
    await h.session.leave();
  }
});

test("mjolnir-hqdn.1: switched off while the first dial is still pending: the join starts only what is on", async () => {
  for (const off of CASES) {
    const h = harness();
    const join = h.session.join();
    await tick();
    for (const k of off) await h.session[k](false);
    h.dials[0].d.resolve(new FakeTransport());
    await tick();
    h.publishers[0].resolve(h.publisher());
    await tick();
    assertOnlyWanted(h, off);
    for (const x of h.acquires) x.d.resolve(new FakeTrack());
    assert.equal(await join, true);
    assertOnlyWanted(h, off);
    await h.session.leave();
  }
});

test("mjolnir-hqdn.1: switched off while the publisher is starting: the join starts only what is on", async () => {
  for (const off of CASES) {
    const h = harness();
    const join = h.session.join();
    await tick();
    h.dials[0].d.resolve(new FakeTransport());
    await tick();
    assert.equal(h.publishers.length, 1, "the publisher is being made");
    for (const k of off) await h.session[k](false);
    h.publishers[0].resolve(h.publisher());
    await tick();
    assertOnlyWanted(h, off);
    for (const x of h.acquires) x.d.resolve(new FakeTrack());
    assert.equal(await join, true);
    await h.session.leave();
  }
});

test("mjolnir-hqdn.1: switched off while the browser is still handing over the device: the late track is stopped and never encoded", async () => {
  const h = harness();
  const join = h.session.join();
  await tick();
  h.dials[0].d.resolve(new FakeTransport());
  await tick();
  h.publishers[0].resolve(h.publisher());
  await tick();
  assert.deepEqual(kinds(h), ["camera", "microphone"], "both were on, both are being acquired");
  await h.session.camera(false);
  await h.session.microphone(false);
  const tracks = h.acquires.map(() => new FakeTrack());
  h.acquires.forEach((a, i) => a.d.resolve(tracks[i]!));
  assert.equal(await join, true);
  assert.deepEqual(tracks.map((t) => t.stops), [1, 1], "each track is stopped the moment it arrives");
  assert.equal(h.renditions.length, 0, "no encoder was made for either");
  assert.equal(lastVideo(h, "camera"), "camera:video_disabled");
  assert.equal(h.audioStates.at(-1), "audio_disabled");
  await h.session.leave();
});

test("mjolnir-hqdn.1: switched off and on again before the join completes: it is on, and started once by the join", async () => {
  const h = harness();
  const join = h.session.join();
  await tick();
  await h.session.camera(false);
  await h.session.microphone(false);
  await h.session.camera(true);
  await h.session.microphone(true);
  assert.deepEqual(kinds(h), [], "no publisher yet: nothing is acquired, the choice is kept");
  assert.equal(lastVideo(h, "camera"), "camera:video_idle", "not shown as muted once switched on");
  assert.equal(h.audioStates.at(-1), "audio_idle");
  h.dials[0].d.resolve(new FakeTransport());
  await tick();
  h.publishers[0].resolve(h.publisher());
  await tick();
  assert.deepEqual(kinds(h), ["camera", "microphone"]);
  for (const x of h.acquires) x.d.resolve(new FakeTrack());
  assert.equal(await join, true);
  assert.deepEqual(h.intents, ["camera:off", "microphone:off", "camera:on", "microphone:on"], "each change is reported once");
  await h.session.leave();
});

test("mjolnir-hqdn.1: publishing again after another device took over starts only what is on, and never the screen share", async () => {
  for (const off of CASES) {
    const h = harness();
    const { self } = await joinedWithSelf(h);
    void h.session.screen(true);
    await tick();
    h.acquires.at(-1)!.d.resolve(new FakeTrack());
    await tick();
    assert.equal(h.session.wants.screen, true);
    for (const k of off) await h.session[k](false);
    const before = h.acquires.length;
    self.emit({ playback: true, superseded: true });
    await tick();
    assert.equal(h.session.wants.screen, false, "the screen share ended with its generation");
    assert.equal(h.intents.at(-1), "screen:off");
    if (off.includes("camera")) assert.equal(lastVideo(h, "camera"), "camera:video_disabled", "still shown as muted while not publishing");
    if (off.includes("microphone")) assert.equal(h.audioStates.at(-1), "audio_disabled");
    const resume = h.session.resume();
    await tick();
    h.publishers[1].resolve(h.publisher("e8"));
    await tick();
    assert.deepEqual(h.acquires.slice(before).map((a) => a.kind).sort(), on(off), "only what is on, and no screen");
    for (const a of h.acquires.slice(before)) a.d.resolve(new FakeTrack());
    assert.equal(await resume, true);
    assert.deepEqual(h.session.wants, { camera: !off.includes("camera"), microphone: !off.includes("microphone"), screen: false });
    await h.session.leave();
  }
});

test("mjolnir-hqdn.1: a reconnect in a call acquires nothing, whatever is on or off", async () => {
  for (const off of [[], ...CASES] as Off[]) {
    const h = harness();
    await joined(h);
    for (const k of off) await h.session[k](false);
    const before = h.acquires.length;
    const a = h.session.retry();
    const b = h.session.retry();
    await tick();
    h.dials[1].d.resolve(new FakeTransport());
    assert.deepEqual([await a, await b], [true, true]);
    assert.equal(h.acquires.length, before, "a new connection asks for no device");
    assert.equal(h.publishers.length, 1, "and starts no publisher");
    assert.deepEqual(h.session.wants, { camera: !off.includes("camera"), microphone: !off.includes("microphone"), screen: false });
    await h.session.leave();
  }
});

test("mjolnir-hqdn.1: after Leave nothing is acquired and no choice is recorded, including by a join that was pending", async () => {
  const h = harness();
  const join = h.session.join();
  await tick();
  await h.session.camera(false);
  const left = h.session.leave();
  h.dials[0].d.resolve(new FakeTransport());
  assert.equal(await join, false);
  await left;
  const told = h.intents.length;
  void h.session.camera(true);
  void h.session.microphone(true);
  void h.session.screen(true);
  void h.session.retryVideo();
  await tick();
  assert.equal(await h.session.retry(), false);
  assert.deepEqual(kinds(h), []);
  assert.equal(h.publishers.length, 0);
  assert.equal(h.intents.length, told, "nothing is reported after Leave");
});

test("mjolnir-hqdn.1: Retry video restarts a camera that is on and never switches on one that is off", async () => {
  const h = harness();
  await joined(h);
  const before = h.acquires.length;
  await h.session.camera(false);
  void h.session.retryVideo();
  await tick();
  assert.equal(h.acquires.length, before, "off: nothing is asked for");
  assert.equal(h.session.wants.camera, false);
  assert.equal(lastVideo(h, "camera"), "camera:video_disabled");
  void h.session.camera(true);
  await tick();
  void h.session.retryVideo();
  await tick();
  assert.deepEqual(h.acquires.slice(before).map((a) => a.kind), ["camera", "camera"], "on: the press and the retry each start it");
  await h.session.leave();
});

test("mjolnir-hqdn.1: a screen share starts only from a press with a publisher, and its choice falls back to off when it is refused or ends", async () => {
  const h = harness();
  const join = h.session.join();
  await tick();
  // Pressed before there is anything to carry it: not kept for later.
  await h.session.screen(true);
  assert.equal(h.session.wants.screen, false);
  h.dials[0].d.resolve(new FakeTransport());
  await tick();
  h.publishers[0].resolve(h.publisher());
  await tick();
  assert.deepEqual(kinds(h), ["camera", "microphone"], "the join starts no screen share");
  for (const x of h.acquires) x.d.resolve(new FakeTrack());
  assert.equal(await join, true);
  // Refused by the person or the browser: the button is off again, the reason stays on the line.
  void h.session.screen(true);
  await tick();
  assert.equal(h.session.wants.screen, true);
  h.acquires.at(-1)!.d.reject(Object.assign(new Error("denied"), { name: "NotAllowedError" }));
  await tick();
  assert.equal(h.session.wants.screen, false);
  assert.equal(lastVideo(h, "screen"), "screen:video_permission_denied");
  // Granted, then stopped with the browser's own control.
  void h.session.screen(true);
  await tick();
  const share = new FakeTrack();
  h.acquires.at(-1)!.d.resolve(share);
  await tick();
  assert.equal(h.session.wants.screen, true);
  share.ended?.();
  assert.equal(h.session.wants.screen, false);
  assert.equal(lastVideo(h, "screen"), "screen:video_unavailable:capture_ended");
  assert.deepEqual(h.intents, ["screen:on", "screen:off", "screen:on", "screen:off"]);
  // A camera that ends on its own stays wanted: that is a failure to show, not a choice.
  assert.equal(h.session.wants.camera, true);
  await h.session.leave();
});

// ---------- mjolnir-hqdn.5: what the page may say about each device, at every transition ----------
// Review of repair 2, P0: the page said "Microphone off." while the microphone was acquired and
// preparing to send. `h.phases` is every phase the session reported, in order; `devices` is what it
// says now. The rule under test, at every step of every path: no device reads `off` while it is
// switched on, asked for or held, and none reads `live` before it is announced.

const said = (h: ReturnType<typeof harness>, kind: string) => h.phases.filter((p) => p.startsWith(`${kind}:`)).map((p) => p.slice(kind.length + 1));
const acquire = (h: ReturnType<typeof harness>, kind: string) => h.acquires.filter((a) => a.kind === kind).at(-1)!;
const rendition = (h: ReturnType<typeof harness>, kind: string) => h.renditions.filter((r) => r.kind === kind).at(-1)!.r;
const denied = () => Object.assign(new Error("denied"), { name: "NotAllowedError" });
/** Dial and publisher done; the browser has been asked for whatever is on and has not answered. */
async function asked(h: ReturnType<typeof harness>) {
  const join = h.session.join();
  await tick();
  h.dials[0].d.resolve(new FakeTransport());
  await tick();
  h.publishers[0].resolve(h.publisher());
  await tick();
  // In an object: an async function that returns a promise waits for it, and this one is not done.
  return { join };
}

test("mjolnir-hqdn.5: from Join to live, each device reads waiting, then starting from the request, and live only when announced", async () => {
  const h = harness();
  assert.deepEqual(h.session.devices, { camera: "waiting", microphone: "waiting", screen: "off" }, "before Join: on, nothing asked for");
  // A copy: nobody outside the session can change what it says.
  (h.session.devices as Record<string, string>).camera = "off";
  assert.equal(h.session.devices.camera, "waiting");
  const join = h.session.join();
  await tick();
  h.dials[0].d.resolve(new FakeTransport());
  await tick();
  assert.deepEqual(h.phases, [], "connected, no publisher yet: still waiting, nothing new to say");
  assert.deepEqual(h.session.devices, { camera: "waiting", microphone: "waiting", screen: "off" });
  h.publishers[0].resolve(h.publisher());
  await tick();
  // Request: the browser is being asked. This is the moment the page used to say "off".
  assert.deepEqual(kinds(h), ["camera", "microphone"]);
  assert.deepEqual(h.session.devices, { camera: "starting", microphone: "starting", screen: "off" });
  assert.equal(h.audioStates.at(-1), "audio_idle", "the code is still idle: the phase, not the code, is what is shown");
  // Grant: held, an encoder being set up, nothing announced.
  for (const a of h.acquires) a.d.resolve(new FakeTrack());
  assert.equal(await join, true);
  assert.deepEqual(h.session.devices, { camera: "starting", microphone: "starting", screen: "off" }, "held and not announced is starting, not live and not off");
  // Announced: live, one device at a time.
  rendition(h, "audio").catalog?.("opus");
  assert.deepEqual(h.session.devices, { camera: "starting", microphone: "live", screen: "off" });
  rendition(h, "camera").catalog?.("avc1.64001f");
  assert.deepEqual(h.session.devices, { camera: "live", microphone: "live", screen: "off" });
  assert.deepEqual(said(h, "camera"), ["starting", "live"]);
  assert.deepEqual(said(h, "microphone"), ["starting", "live"]);
  // Switched off while live: the track is stopped in the same step, and then, only then, it is off.
  const tracks = h.acquires.map((a) => a.d.promise);
  await h.session.camera(false);
  await h.session.microphone(false);
  for (const t of tracks) assert.equal(((await t) as FakeTrack).stops, 1);
  assert.deepEqual(h.session.devices, { camera: "off", microphone: "off", screen: "off" });
  assert.deepEqual(said(h, "camera"), ["starting", "live", "off"]);
  assert.deepEqual(said(h, "microphone"), ["starting", "live", "off"]);
  assert.deepEqual(said(h, "screen"), [], "the screen share was never touched");
  await h.session.leave();
});

test("mjolnir-hqdn.5: switched off while the browser is still answering reads switching off until the late track is stopped, then off", async () => {
  const h = harness();
  const { join } = await asked(h);
  await h.session.camera(false);
  await h.session.microphone(false);
  // The request is outstanding: a track may still arrive. Not off yet.
  assert.deepEqual(h.session.devices, { camera: "stopping", microphone: "stopping", screen: "off" });
  const [cam, mic] = [new FakeTrack(), new FakeTrack()];
  acquire(h, "camera").d.resolve(cam);
  await tick();
  assert.equal(cam.stops, 1, "stopped the moment it arrived");
  assert.deepEqual(h.session.devices, { camera: "off", microphone: "stopping", screen: "off" }, "each device by its own request");
  acquire(h, "microphone").d.resolve(mic);
  assert.equal(await join, true);
  assert.equal(mic.stops, 1);
  assert.deepEqual(h.session.devices, { camera: "off", microphone: "off", screen: "off" });
  assert.equal(h.renditions.length, 0, "nothing of either was ever encoded");
  assert.deepEqual(said(h, "camera"), ["starting", "stopping", "off"]);
  assert.deepEqual(said(h, "microphone"), ["starting", "stopping", "off"]);
  await h.session.leave();
});

test("mjolnir-hqdn.5: switched off and on again while the first request is outstanding: never off, the late first track is stopped, the second goes live", async () => {
  const h = harness();
  const { join } = await asked(h);
  await h.session.camera(false);
  await h.session.microphone(false);
  void h.session.camera(true);
  void h.session.microphone(true);
  await tick();
  assert.deepEqual(h.acquires.map((a) => a.kind), ["camera", "microphone", "camera", "microphone"], "each press on asks again");
  assert.deepEqual(h.session.devices, { camera: "starting", microphone: "starting", screen: "off" });
  const late = [new FakeTrack(), new FakeTrack()];
  h.acquires[0]!.d.resolve(late[0]!);
  h.acquires[1]!.d.resolve(late[1]!);
  assert.equal(await join, true);
  assert.deepEqual(late.map((t) => t.stops), [1, 1], "the tracks of the attempts that were switched off are stopped at once");
  assert.equal(h.renditions.length, 0);
  assert.deepEqual(h.session.devices, { camera: "starting", microphone: "starting", screen: "off" }, "the second request is still outstanding");
  const kept = [new FakeTrack(), new FakeTrack()];
  h.acquires[2]!.d.resolve(kept[0]!);
  h.acquires[3]!.d.resolve(kept[1]!);
  await tick();
  rendition(h, "camera").catalog?.("avc1.64001f");
  rendition(h, "audio").catalog?.("opus");
  assert.deepEqual(kept.map((t) => t.stops), [0, 0]);
  assert.deepEqual(h.session.devices, { camera: "live", microphone: "live", screen: "off" });
  for (const kind of ["camera", "microphone"]) assert.ok(!said(h, kind).includes("off"), `${kind} was asked for or held throughout: ${said(h, kind).join(" ")}`);
  await h.session.leave();
});

test("mjolnir-hqdn.5: a refusal reads as the failure, not as off; switched off after it reads off; switched on asks again", async () => {
  const h = harness();
  const { join } = await asked(h);
  acquire(h, "camera").d.reject(denied());
  acquire(h, "microphone").d.reject(Object.assign(new Error("none"), { name: "NotFoundError" }));
  assert.equal(await join, true);
  assert.deepEqual(h.session.devices, { camera: "failed", microphone: "failed", screen: "off" });
  assert.equal(lastVideo(h, "camera"), "camera:video_permission_denied");
  assert.equal(h.audioStates.at(-1), "audio_no_device");
  assert.deepEqual(said(h, "camera"), ["starting", "failed"]);
  assert.deepEqual(said(h, "microphone"), ["starting", "failed"]);
  // Nothing is asked for and nothing is held: the choice alone now decides between failed and off.
  await h.session.camera(false);
  await h.session.microphone(false);
  assert.deepEqual(h.session.devices, { camera: "off", microphone: "off", screen: "off" });
  void h.session.camera(true);
  void h.session.microphone(true);
  await tick();
  assert.equal(h.acquires.length, 4);
  assert.deepEqual(h.session.devices, { camera: "starting", microphone: "starting", screen: "off" });
  await h.session.leave();
});

test("mjolnir-hqdn.5: a refusal that arrives after the device was switched off ends switching off as off, and reports no failure", async () => {
  const h = harness();
  const { join } = await asked(h);
  await h.session.camera(false);
  await h.session.microphone(false);
  acquire(h, "camera").d.reject(denied());
  acquire(h, "microphone").d.reject(denied());
  assert.equal(await join, true);
  assert.deepEqual(h.session.devices, { camera: "off", microphone: "off", screen: "off" });
  assert.equal(lastVideo(h, "camera"), "camera:video_disabled", "the refusal belongs to an attempt that was switched off");
  assert.equal(h.audioStates.at(-1), "audio_disabled");
  assert.deepEqual(said(h, "camera"), ["starting", "stopping", "off"]);
  assert.deepEqual(said(h, "microphone"), ["starting", "stopping", "off"]);
  await h.session.leave();
});

test("mjolnir-hqdn.5: every failure of a device that is on reads failed, and a later announcement in the same attempt reads live again", async () => {
  // Setup that throws: the track is released, the device is on and not sending.
  const broken = harness();
  broken.hooks.video = () => {
    throw new Error("VideoEncoder is not defined");
  };
  broken.hooks.audio = () => {
    throw new Error("AudioEncoder is not defined");
  };
  const tracks = [new FakeTrack(), new FakeTrack()];
  const { join } = await asked(broken);
  broken.acquires.forEach((a, i) => a.d.resolve(tracks[i]!));
  assert.equal(await join, true);
  assert.deepEqual(tracks.map((t) => t.stops), [1, 1]);
  assert.deepEqual(broken.session.devices, { camera: "failed", microphone: "failed", screen: "off" });
  assert.equal(lastVideo(broken, "camera"), "camera:video_unavailable:setup_failed");
  for (const kind of ["camera", "microphone"]) assert.deepEqual(said(broken, kind), ["starting", "failed"], `${kind}: from starting straight to the failure`);
  await broken.session.leave();

  const h = harness();
  const { track, mic, r } = await joinedCamera(h);
  const audio = rendition(h, "audio");
  r.catalog?.("avc1.64001f");
  audio.catalog?.("opus");
  assert.deepEqual(h.session.devices, { camera: "live", microphone: "live", screen: "off" });
  // The encoder reports an error: not live. The track is still held; it is not shown as off.
  r.error?.();
  audio.error?.();
  assert.deepEqual(h.session.devices, { camera: "failed", microphone: "failed", screen: "off" });
  r.catalog?.("avc1.64001f");
  audio.catalog?.("opus");
  assert.deepEqual(h.session.devices, { camera: "live", microphone: "live", screen: "off" });
  // The announcement is withdrawn: no longer live.
  r.catalog?.(undefined);
  audio.catalog?.(undefined);
  assert.deepEqual(h.session.devices, { camera: "failed", microphone: "failed", screen: "off" });
  r.catalog?.("avc1.64001f");
  audio.catalog?.("opus");
  // The capture ends under the page (unplugged, or stopped with the browser's control).
  track.ended?.();
  mic.ended?.();
  assert.deepEqual(h.session.devices, { camera: "failed", microphone: "failed", screen: "off" });
  assert.deepEqual(h.session.wants, { camera: true, microphone: true, screen: false }, "a failure is not a choice");
  assert.deepEqual(said(h, "camera"), ["starting", "live", "failed", "live", "failed", "live", "failed"]);
  assert.deepEqual(said(h, "microphone"), ["starting", "live", "failed", "live", "failed", "live", "failed"]);
  await h.session.leave();
});

test("mjolnir-hqdn.5: a device the browser cannot send reads failed at once, with nothing asked for", async () => {
  const h = harness({ caps: { ...ALL, videoPublish: false, audioPublish: false } });
  assert.equal(await (await asked(h)).join, true);
  assert.deepEqual(kinds(h), []);
  assert.deepEqual(h.session.devices, { camera: "failed", microphone: "failed", screen: "off" });
  assert.equal(lastVideo(h, "camera"), "camera:video_api_missing");
  assert.equal(h.audioStates.at(-1), "audio_api_missing");
  await h.session.leave();
});

test("mjolnir-hqdn.5: Retry video reads starting from the new request and live when announced; never off, and never live in between", async () => {
  const h = harness();
  const { r } = await joinedCamera(h);
  r.catalog?.("avc1.64001f");
  r.error?.();
  assert.equal(h.session.devices.camera, "failed");
  const from = h.phases.length;
  void h.session.retryVideo();
  await tick();
  assert.equal(h.acquires.filter((a) => a.kind === "camera").length, 2);
  assert.equal(h.session.devices.camera, "starting");
  acquire(h, "camera").d.resolve(new FakeTrack());
  await tick();
  assert.equal(h.session.devices.camera, "starting");
  rendition(h, "camera").catalog?.("avc1.64001f");
  assert.equal(h.session.devices.camera, "live");
  assert.deepEqual(h.phases.slice(from), ["camera:starting", "camera:live"], "the camera alone: from failed to starting to live, nothing in between");
  await h.session.leave();
});

test("mjolnir-hqdn.5: a failed first dial leaves both devices on and waiting; Reconnect then starts them without another press", async () => {
  const h = harness();
  const first = h.session.join();
  await tick();
  h.dials[0].d.reject(new Error("WebTransport construction failed"));
  assert.equal(await first, false);
  // The review's second case: nothing is held here, and both are still switched on. Not off.
  assert.deepEqual(h.session.devices, { camera: "waiting", microphone: "waiting", screen: "off" });
  assert.deepEqual(h.phases, []);
  const again = h.session.retry();
  await tick();
  h.dials[1].d.resolve(new FakeTransport());
  await tick();
  h.publishers[0].resolve(h.publisher());
  await tick();
  assert.deepEqual(h.session.devices, { camera: "starting", microphone: "starting", screen: "off" });
  for (const a of h.acquires) a.d.resolve(new FakeTrack());
  assert.equal(await again, true);
  rendition(h, "camera").catalog?.("avc1.64001f");
  rendition(h, "audio").catalog?.("opus");
  assert.deepEqual(said(h, "camera"), ["starting", "live"]);
  assert.deepEqual(said(h, "microphone"), ["starting", "live"]);
  await h.session.leave();
});

test("mjolnir-hqdn.5: a failed first dial with a device switched off: it reads off throughout, and the other one waiting", async () => {
  for (const off of CASES) {
    const h = harness();
    const first = h.session.join();
    await tick();
    h.dials[0].d.reject(new Error("WebTransport construction failed"));
    assert.equal(await first, false);
    for (const k of off) await h.session[k](false);
    const expected = { camera: off.includes("camera") ? "off" : "waiting", microphone: off.includes("microphone") ? "off" : "waiting", screen: "off" };
    assert.deepEqual(h.session.devices, expected);
    const again = h.session.retry();
    await tick();
    h.dials[1].d.resolve(new FakeTransport());
    await tick();
    h.publishers[0].resolve(h.publisher());
    await tick();
    for (const a of h.acquires) a.d.resolve(new FakeTrack());
    assert.equal(await again, true);
    for (const k of off) assert.deepEqual(said(h, k), ["off"], `${k} was switched off before anything was asked for`);
    for (const k of on(off)) assert.deepEqual(said(h, k), ["starting"]);
    await h.session.leave();
  }
});

test("mjolnir-hqdn.5: a reconnect in a call says nothing new about any device", async () => {
  const h = harness();
  const { r } = await joinedCamera(h);
  r.catalog?.("avc1.64001f");
  rendition(h, "audio").catalog?.("opus");
  await h.session.microphone(false);
  const from = h.phases.length;
  const again = h.session.retry();
  await tick();
  h.dials[1].d.resolve(new FakeTransport());
  assert.equal(await again, true);
  assert.deepEqual(h.phases.slice(from), [], "the publisher and its tracks carry over");
  assert.deepEqual(h.session.devices, { camera: "live", microphone: "off", screen: "off" });
  await h.session.leave();
});

test("mjolnir-hqdn.5: another device takes over, then this one publishes again: what is on reads waiting, starting, live; what is off stays off; the share ends off", async () => {
  for (const off of [[], ...CASES] as Off[]) {
    const h = harness();
    const { self } = await joinedWithSelf(h);
    rendition(h, "camera").catalog?.("avc1.64001f");
    rendition(h, "audio").catalog?.("opus");
    void h.session.screen(true);
    await tick();
    assert.equal(h.session.devices.screen, "starting");
    acquire(h, "screen").d.resolve(new FakeTrack());
    await tick();
    rendition(h, "screen").catalog?.("avc1.64001f");
    assert.deepEqual(h.session.devices, { camera: "live", microphone: "live", screen: "live" });
    for (const k of off) await h.session[k](false);
    const from = h.phases.length;
    self.emit({ playback: true, superseded: true });
    await tick();
    // The generation is retired: every track is stopped. What is on is on and not started.
    const idle = { camera: off.includes("camera") ? "off" : "waiting", microphone: off.includes("microphone") ? "off" : "waiting", screen: "off" };
    assert.deepEqual(h.session.devices, idle);
    const resume = h.session.resume();
    await tick();
    h.publishers[1].resolve(h.publisher("e8"));
    await tick();
    assert.deepEqual(h.session.devices, { camera: off.includes("camera") ? "off" : "starting", microphone: off.includes("microphone") ? "off" : "starting", screen: "off" });
    for (const a of h.acquires.filter((a) => a.kind !== "screen").slice(2)) a.d.resolve(new FakeTrack());
    assert.equal(await resume, true);
    if (!off.includes("camera")) rendition(h, "camera").catalog?.("avc1.64001f");
    if (!off.includes("microphone")) rendition(h, "audio").catalog?.("opus");
    assert.deepEqual(h.session.devices, { camera: off.includes("camera") ? "off" : "live", microphone: off.includes("microphone") ? "off" : "live", screen: "off" });
    const since = h.phases.slice(from);
    for (const k of on(off)) assert.deepEqual(since.filter((p) => p.startsWith(`${k}:`)), [`${k}:waiting`, `${k}:starting`, `${k}:live`], `${k} stayed on, and is live again only when the new publisher announces it`);
    for (const k of off) assert.deepEqual(since.filter((p) => p.startsWith(`${k}:`)), [], `${k} was off and stays off`);
    assert.deepEqual(since.filter((p) => p.startsWith("screen:")), ["screen:off"], "the share ended with its generation");
    await h.session.leave();
  }
});

test("mjolnir-hqdn.5: the screen share reads starting from the press, live when announced, stopping then off when stopped", async () => {
  const h = harness();
  await joined(h);
  void h.session.screen(true);
  await tick();
  assert.equal(h.session.devices.screen, "starting");
  // Stopped while the picker is still open: the late track is stopped, and only then is it off.
  await h.session.screen(false);
  assert.equal(h.session.devices.screen, "stopping");
  const late = new FakeTrack();
  acquire(h, "screen").d.resolve(late);
  await tick();
  assert.equal(late.stops, 1);
  assert.equal(h.session.devices.screen, "off");
  void h.session.screen(true);
  await tick();
  const share = new FakeTrack();
  acquire(h, "screen").d.resolve(share);
  await tick();
  assert.equal(h.session.devices.screen, "starting");
  rendition(h, "screen").catalog?.("avc1.64001f");
  assert.equal(h.session.devices.screen, "live");
  await h.session.screen(false);
  assert.equal(share.stops, 1);
  assert.equal(h.session.devices.screen, "off");
  // One report per press or answer, of how things stand at its end: a press on is `starting` (the
  // browser has been asked), and stopping a share that is held is `off` (its track is stopped in
  // the same step). `stopping` is said only while an answer from the browser is still awaited.
  assert.deepEqual(said(h, "screen"), ["starting", "stopping", "off", "starting", "live", "off"]);
  await h.session.leave();
});

test("mjolnir-hqdn.5: Leave reports nothing about a device, neither as it starts nor after", async () => {
  const h = harness();
  const { r } = await joinedCamera(h);
  r.catalog?.("avc1.64001f");
  rendition(h, "audio").catalog?.("opus");
  const from = h.phases.length;
  await h.session.leave();
  void h.session.camera(false);
  void h.session.microphone(true);
  await tick();
  assert.deepEqual(h.phases.slice(from), [], "the page takes its device lines away when Leave starts");

  // A request that is outstanding at Leave: its late track is stopped, and nothing is said.
  const pending = harness();
  const { join } = await asked(pending);
  const left = pending.session.leave();
  const late = [new FakeTrack(), new FakeTrack()];
  pending.acquires.forEach((a, i) => a.d.resolve(late[i]!));
  await join;
  await left;
  assert.deepEqual(late.map((t) => t.stops), [1, 1]);
  assert.deepEqual(pending.phases, ["camera:starting", "microphone:starting"]);
});

// ---------- mjolnir-hqdn.7: the screen button returns to off however the share fails ----------
// Review of repair 2, P2: a browser without screen sharing and a share whose encoder could not be
// set up left the button pressed, so the next press read as "stop" and did nothing.

test("mjolnir-hqdn.7: a browser that cannot share a screen: the choice is off again at once, the line says why, and every press asks again", async () => {
  const h = harness({ caps: { ...ALL, screen: false } });
  await joined(h);
  const before = h.acquires.length;
  for (const press of [1, 2]) {
    await h.session.screen(true);
    assert.equal(h.session.wants.screen, false, `press ${press}: not left on`);
    assert.equal(h.session.devices.screen, "off");
    assert.equal(lastVideo(h, "screen"), "screen:video_api_missing");
    assert.deepEqual(h.intents.slice(-2), ["screen:on", "screen:off"], `press ${press} was taken as a press to start`);
  }
  assert.equal(h.intents.length, 4);
  assert.equal(h.acquires.length, before, "the browser is not asked for what it does not have");
  // The press ends where it began: nothing was asked for, so there is no phase to report, and the
  // share is never shown as starting, or as on and failed.
  assert.deepEqual(said(h, "screen"), []);
  assert.deepEqual([h.session.devices.camera, h.session.wants.camera, h.session.wants.microphone], ["starting", true, true], "the camera and microphone are untouched");
  await h.session.leave();
});

test("mjolnir-hqdn.7: a share whose encoder cannot be set up: the track is released, the choice is off, and the next press shares", async () => {
  const h = harness();
  await joined(h);
  h.hooks.video = () => {
    throw new Error("VideoEncoder.configure failed");
  };
  void h.session.screen(true);
  await tick();
  assert.equal(h.session.wants.screen, true);
  const failed = new FakeTrack();
  acquire(h, "screen").d.resolve(failed);
  await tick();
  assert.equal(failed.stops, 1, "nothing of the screen is held");
  assert.equal(h.session.wants.screen, false, "the button is off again");
  assert.equal(h.session.devices.screen, "off");
  assert.equal(lastVideo(h, "screen"), "screen:video_unavailable:setup_failed");
  assert.deepEqual(said(h, "screen"), ["starting", "off"]);
  assert.deepEqual(h.intents, ["screen:on", "screen:off"]);
  assert.ok(h.logs.includes("rendition_failed"));
  // The next press is a press to start, and this time it works.
  h.hooks.video = undefined;
  void h.session.screen(true);
  await tick();
  assert.equal(h.acquires.filter((a) => a.kind === "screen").length, 2, "asked again");
  const share = new FakeTrack();
  acquire(h, "screen").d.resolve(share);
  await tick();
  rendition(h, "screen").catalog?.("avc1.64001f");
  assert.deepEqual([h.session.wants.screen, h.session.devices.screen, share.stops], [true, "live", 0]);
  await h.session.leave();
});

test("mjolnir-hqdn.7: after every way a share can end, the choice and the phase are off and a press starts a new one", async () => {
  const ends: [string, (h: ReturnType<typeof harness>) => Promise<string>, string[]][] = [
    ["refused", async (h) => (acquire(h, "screen").d.reject(denied()), await tick(), "screen:video_permission_denied"), ["starting", "off"]],
    ["nothing to share", async (h) => (acquire(h, "screen").d.reject(Object.assign(new Error("none"), { name: "NotFoundError" })), await tick(), "screen:video_no_device"), ["starting", "off"]],
    ["ended by the browser's control before it was announced", async (h) => {
      const t = new FakeTrack();
      acquire(h, "screen").d.resolve(t);
      await tick();
      t.ended?.();
      assert.equal(t.stops, 1);
      return "screen:video_unavailable:capture_ended";
    }, ["starting", "off"]],
    ["ended by the browser's control while live", async (h) => {
      const t = new FakeTrack();
      acquire(h, "screen").d.resolve(t);
      await tick();
      rendition(h, "screen").catalog?.("avc1.64001f");
      assert.equal(h.session.devices.screen, "live");
      t.ended?.();
      assert.equal(t.stops, 1);
      return "screen:video_unavailable:capture_ended";
    }, ["starting", "live", "off"]],
  ];
  for (const [name, end, phases] of ends) {
    const h = harness();
    await joined(h);
    void h.session.screen(true);
    await tick();
    assert.equal(h.session.devices.screen, "starting", name);
    const code = await end(h);
    assert.equal(lastVideo(h, "screen"), code, name);
    assert.deepEqual([h.session.wants.screen, h.session.devices.screen], [false, "off"], name);
    assert.deepEqual(said(h, "screen"), phases, `${name}: straight to off; a share is never shown as on and failed`);
    assert.equal(h.intents.at(-1), "screen:off", name);
    const asked = h.acquires.length;
    void h.session.screen(true);
    await tick();
    assert.equal(h.acquires.length, asked + 1, `${name}: the next press asks the browser again`);
    assert.equal(h.session.devices.screen, "starting", name);
    await h.session.leave();
  }
});

test("mjolnir-hqdn.7: the refusal of an earlier request does not end a share that was started after it", async () => {
  const h = harness();
  await joined(h);
  void h.session.screen(true);
  await tick();
  const first = acquire(h, "screen");
  await h.session.screen(false);
  void h.session.screen(true);
  await tick();
  assert.equal(h.acquires.filter((a) => a.kind === "screen").length, 2);
  // The picker of the first press is closed only now. It is not the current attempt's answer.
  first.d.reject(denied());
  await tick();
  assert.deepEqual([h.session.wants.screen, h.session.devices.screen], [true, "starting"], "the newer share is still being asked for");
  assert.notEqual(lastVideo(h, "screen"), "screen:video_permission_denied");
  const share = new FakeTrack();
  acquire(h, "screen").d.resolve(share);
  await tick();
  rendition(h, "screen").catalog?.("avc1.64001f");
  assert.deepEqual([h.session.wants.screen, h.session.devices.screen, share.stops], [true, "live", 0]);
  await h.session.leave();
});

// ---------- mjolnir-hqdn.9: a second session in the same tab ----------
// Review of repair 3, P0: Leave, then Join again from the returned home view, while the first
// session's device requests were unanswered; the new lines said "off". Two harnesses given the same
// `devices` are two sessions of one page, one after the other. `first` is always the one that left.

/** A track whose stop is written into `into`, among whatever else is written there. */
class NotedTrack extends FakeTrack {
  readonly into: string[];
  readonly name: string;
  constructor(into: string[], name: string) {
    super();
    this.into = into;
    this.name = name;
  }
  override stop() {
    super.stop();
    this.into.push(`${this.name}:stopped`);
  }
}
const NOTHING = { requests: 0, held: 0 };
const pageCounts = (h: ReturnType<typeof harness>) => (["camera", "microphone", "screen"] as const).map((k) => `${h.devices!.of(k).requests}/${h.devices!.of(k).held}`).join(" ");

test("mjolnir-hqdn.9: left with three requests unanswered and joined again in the same tab: each device reads switching off until its own earlier request is answered, and only then off", async () => {
  const first = harness();
  await asked(first);
  void first.session.screen(true);
  await tick();
  assert.deepEqual(kinds(first), ["camera", "microphone", "screen"]);
  await first.session.camera(false);
  await first.session.microphone(false);
  await first.session.screen(false);
  assert.deepEqual(first.session.devices, { camera: "stopping", microphone: "stopping", screen: "stopping" });
  // Leave does not wait for the browser.
  await first.session.leave();
  const saidByFirst = first.phases.length;
  assert.equal(pageCounts(first), "1/0 1/0 1/0", "the page is still being asked for all three");

  // The same invite from the home view: a new session of the same page.
  const h = harness({ devices: first.devices });
  assert.deepEqual(h.session.devices, { camera: "starting", microphone: "starting", screen: "stopping" }, "from its first moment: asked for, whoever asked");
  const join = h.session.join();
  // At once, during the dial.
  void h.session.camera(false);
  void h.session.microphone(false);
  assert.deepEqual(h.session.devices, { camera: "stopping", microphone: "stopping", screen: "stopping" }, "the review read off, off and a blank line here");
  await tick();
  h.dials[0].d.resolve(new FakeTransport());
  await tick();
  h.publishers[0].resolve(h.publisher());
  assert.equal(await join, true);
  assert.deepEqual(h.session.devices, { camera: "stopping", microphone: "stopping", screen: "stopping" });

  // The browser answers the three one at a time. Each control changes with its own answer only.
  const cam = new NotedTrack(h.phases, "camera");
  acquire(first, "camera").d.resolve(cam);
  await tick();
  assert.deepEqual(h.session.devices, { camera: "off", microphone: "stopping", screen: "stopping" });
  acquire(first, "microphone").d.reject(denied());
  await tick();
  assert.deepEqual(h.session.devices, { camera: "off", microphone: "off", screen: "stopping" });
  const share = new NotedTrack(h.phases, "screen");
  acquire(first, "screen").d.resolve(share);
  await tick();
  assert.deepEqual(h.session.devices, { camera: "off", microphone: "off", screen: "off" });
  // The late tracks were stopped by the session that asked, before the new one said off.
  assert.deepEqual(h.phases, ["camera:stopping", "microphone:stopping", "camera:stopped", "camera:off", "microphone:off", "screen:stopped", "screen:off"]);
  assert.deepEqual([cam.stops, share.stops], [1, 1]);
  assert.equal(h.acquires.length, 0, "the new session asked for nothing");
  assert.equal(first.renditions.length + h.renditions.length, 0, "nothing was encoded by either");
  assert.equal(first.phases.length, saidByFirst, "the session that was left says nothing more");
  assert.notEqual(h.audioStates.at(-1), "audio_permission_denied", "the refusal was the earlier session's");
  assert.equal(pageCounts(h), "0/0 0/0 0/0");
  await h.session.leave();
});

test("mjolnir-hqdn.9: joined again with a device on while an earlier request for it is unanswered: it reads starting, waits for that answer, then asks once itself; the earlier track is stopped and never used", async () => {
  const first = harness();
  await asked(first);
  await first.session.leave();
  const h = harness({ devices: first.devices });
  assert.deepEqual(h.session.devices, { camera: "starting", microphone: "starting", screen: "off" });
  const { join } = await asked(h);
  // A publisher exists: a first session asks the browser now. This one does not ask a second time.
  assert.equal(h.acquires.length, 0, "the browser is not asked for a device it is still being asked for");
  assert.equal(pageCounts(h), "1/0 1/0 0/0", "one request per device in the page, not two");
  assert.deepEqual(h.phases, []);

  // The earlier camera request is granted, late.
  const late = new NotedTrack(h.phases, "late camera");
  acquire(first, "camera").d.resolve(late);
  await tick();
  assert.equal(late.stops, 1, "stopped by the session that asked for it");
  assert.equal(h.renditions.length, 0, "and not given to the new one");
  assert.deepEqual(h.acquires.map((a) => a.kind), ["camera"], "now the new session asks, once");
  assert.equal(pageCounts(h), "1/0 1/0 0/0");
  // The earlier microphone request is refused: not this session's refusal.
  acquire(first, "microphone").d.reject(denied());
  await tick();
  assert.deepEqual(h.acquires.map((a) => a.kind), ["camera", "microphone"]);
  assert.deepEqual(h.audioStates.filter((a) => a !== "audio_idle"), []);
  assert.deepEqual(h.session.devices, { camera: "starting", microphone: "starting", screen: "off" });
  assert.deepEqual(h.phases, ["late camera:stopped"], "starting throughout: never waiting, never off");

  const [cam, mic] = [new FakeTrack(), new FakeTrack()];
  acquire(h, "camera").d.resolve(cam);
  acquire(h, "microphone").d.resolve(mic);
  assert.equal(await join, true);
  assert.equal(h.renditions.find((r) => r.kind === "camera")!.track, cam, "its own track is what it encodes");
  assert.equal(h.renditions.find((r) => r.kind === "audio")!.track, mic);
  rendition(h, "camera").catalog?.("avc1.64001f");
  rendition(h, "audio").catalog?.("opus");
  assert.deepEqual(h.session.devices, { camera: "live", microphone: "live", screen: "off" });
  assert.equal(pageCounts(h), "0/1 0/1 0/0");
  // Nothing stays counted: switched off is off.
  await h.session.camera(false);
  await h.session.microphone(false);
  assert.deepEqual(h.session.devices, { camera: "off", microphone: "off", screen: "off" });
  assert.equal(pageCounts(h), "0/0 0/0 0/0");
  assert.deepEqual([late.stops, cam.stops, mic.stops], [1, 1, 1]);
  assert.deepEqual(said(h, "camera"), ["live", "off"]);
  assert.deepEqual(said(h, "microphone"), ["live", "off"]);
  // With the earlier answers in, a press asks the browser in the same turn, as in a first session.
  void h.session.camera(true);
  assert.equal(h.acquires.length, 3);
  void h.session.screen(true);
  assert.equal(h.acquires.length, 4);
  await h.session.leave();
});

test("mjolnir-hqdn.9: two earlier requests for one device: the new session waits for both answers", async () => {
  const first = harness();
  await asked(first);
  await first.session.camera(false);
  void first.session.camera(true);
  await tick();
  const [one, two] = first.acquires.filter((a) => a.kind === "camera");
  await first.session.leave();
  assert.equal(pageCounts(first), "2/0 1/0 0/0");
  const h = harness({ devices: first.devices });
  await asked(h);
  two!.d.resolve(new FakeTrack());
  await tick();
  assert.equal(h.acquires.length, 0, "one of the two is still unanswered");
  assert.equal(h.session.devices.camera, "starting");
  one!.d.reject(denied());
  await tick();
  assert.deepEqual(h.acquires.map((a) => a.kind), ["camera"]);
  assert.deepEqual(h.phases, []);
  await h.session.leave();
});

test("mjolnir-hqdn.9: switched off, or left, while waiting for an earlier request's answer: switching off until that answer, then off, and the browser is never asked", async () => {
  const first = harness();
  await asked(first);
  await first.session.leave();
  const h = harness({ devices: first.devices });
  await asked(h);
  await h.session.camera(false);
  assert.deepEqual(h.session.devices, { camera: "stopping", microphone: "starting", screen: "off" });
  const late = new FakeTrack();
  acquire(first, "camera").d.resolve(late);
  await tick();
  assert.equal(late.stops, 1);
  assert.equal(h.session.devices.camera, "off");
  assert.deepEqual(said(h, "camera"), ["stopping", "off"]);
  assert.equal(h.acquires.length, 0, "the request that waited was given up: the browser was not asked");
  // Leave while the microphone's request still waits: at once, and nothing is asked afterwards.
  assert.equal(h.devices!.watchers, 1);
  await h.session.leave();
  assert.equal(h.devices!.watchers, 0, "the page keeps nothing of a session that was left");
  const saidBy = h.phases.length;
  const mic = new FakeTrack();
  acquire(first, "microphone").d.resolve(mic);
  await tick();
  assert.equal(mic.stops, 1);
  assert.equal(h.acquires.length, 0);
  assert.equal(h.phases.length, saidBy);
  assert.equal(pageCounts(h), "0/0 0/0 0/0");
});

test("mjolnir-hqdn.9: an earlier request the browser never answers: on reads starting, off reads switching off, in every later session; never off, never live; Reconnect and Leave do not wait for it", async () => {
  const first = harness();
  await asked(first);
  await first.session.leave();
  const h = harness({ devices: first.devices });
  const { join } = await asked(h);
  let settled = false;
  void join.then(() => (settled = true));
  for (let i = 0; i < 10; i++) await tick();
  assert.deepEqual(h.session.devices, { camera: "starting", microphone: "starting", screen: "off" });
  assert.equal(h.acquires.length, 0);
  assert.equal(settled, false, "as with a prompt nobody answers in a first session");
  await h.session.camera(false);
  assert.equal(h.session.devices.camera, "stopping", "not off: the page is still being asked for the camera");
  void h.session.camera(true);
  await tick();
  assert.equal(h.session.devices.camera, "starting");
  await h.session.microphone(false);
  assert.deepEqual(h.phases, ["camera:stopping", "camera:starting", "microphone:stopping"]);
  // The call itself goes on: a reconnect needs nothing from the device.
  const again = h.session.reconnect();
  await tick();
  h.dials[1].d.resolve(new FakeTransport());
  assert.equal(await again, true);
  await h.session.leave();
  // A third session, a fourth: the same, and the one request is counted once however many waited.
  for (let i = 0; i < 2; i++) {
    const later = harness({ devices: first.devices });
    assert.deepEqual(later.session.devices, { camera: "starting", microphone: "starting", screen: "off" });
    await asked(later);
    assert.equal(later.acquires.length, 0);
    assert.equal(pageCounts(later), "1/0 1/0 0/0");
    await later.session.leave();
  }
});

test("mjolnir-hqdn.9: a new session takes nothing from an earlier one but the page's counts: not its choices, failures, share or label", async () => {
  const first = harness({ label: "host-a" });
  const { r } = await joinedCamera(first);
  r.catalog?.("avc1.64001f");
  rendition(first, "audio").error?.();
  void first.session.screen(true);
  await tick();
  acquire(first, "screen").d.resolve(new FakeTrack());
  await tick();
  rendition(first, "screen").catalog?.("avc1.64001f");
  await first.session.camera(false);
  assert.deepEqual(first.session.wants, { camera: false, microphone: true, screen: true });
  assert.deepEqual(first.session.devices, { camera: "off", microphone: "failed", screen: "live" });
  await first.session.leave();
  assert.equal(pageCounts(first), "0/0 0/0 0/0", "Leave stopped what was held");
  assert.equal(first.devices!.watchers, 0);
  const told = [first.phases.length, first.intents.length, first.videoStates.length, first.audioStates.length];

  // Another invite, another label, the same tab.
  const h = harness({ devices: first.devices, label: "guest-b" });
  assert.deepEqual(h.session.wants, { camera: true, microphone: true, screen: false });
  assert.deepEqual(h.session.devices, { camera: "waiting", microphone: "waiting", screen: "off" });
  assert.deepEqual([h.phases, h.intents, h.videoStates, h.audioStates], [[], [], [], []]);
  assert.equal(h.devices!.watchers, 1);
  // And nothing the new session does reaches the one that was left.
  await joinedCamera(h);
  rendition(h, "camera").catalog?.("avc1.64001f");
  await h.session.microphone(false);
  assert.deepEqual([first.phases.length, first.intents.length, first.videoStates.length, first.audioStates.length], told);
  await h.session.leave();

  // One device's unanswered request is that device's only.
  const one = harness();
  await asked(one);
  acquire(one, "camera").d.resolve(new FakeTrack());
  await tick();
  await one.session.leave();
  assert.equal(pageCounts(one), "0/0 1/0 0/0");
  const next = harness({ devices: one.devices, label: "guest-c" });
  assert.deepEqual(next.session.devices, { camera: "waiting", microphone: "starting", screen: "off" });
  // And only that device waits for it: the camera and a screen share are asked for at once.
  await asked(next);
  assert.deepEqual(next.acquires.map((a) => a.kind), ["camera"]);
  void next.session.screen(true);
  assert.deepEqual(next.acquires.map((a) => a.kind), ["camera", "screen"]);
  await next.session.leave();
});

test("mjolnir-hqdn.9: sessions that are given no counts share the page's, as the page's sessions do", async () => {
  const zero = () => (["camera", "microphone", "screen"] as const).every((k) => PAGE_DEVICES.of(k).requests === 0 && PAGE_DEVICES.of(k).held === 0);
  assert.ok(zero() && PAGE_DEVICES.watchers === 0, "no test leaves anything in the page's counts");
  const first = harness({ devices: "page" });
  await asked(first);
  await first.session.leave();
  const h = harness({ devices: "page" });
  try {
    assert.deepEqual(PAGE_DEVICES.of("camera"), { requests: 1, held: 0 });
    assert.deepEqual(h.session.devices, { camera: "starting", microphone: "starting", screen: "off" });
    await h.session.camera(false);
    assert.equal(h.session.devices.camera, "stopping");
  } finally {
    // The answers, so that the page's counts are as they were found.
    for (const a of first.acquires) a.d.reject(denied());
    await tick();
    assert.equal(h.session.devices.camera, "off");
    await h.session.leave();
  }
  assert.ok(zero() && PAGE_DEVICES.watchers === 0);
});

// ---------- mjolnir-hqdn.8: release order (review of repair 3, P2) ----------

test("mjolnir-hqdn.9: a start waits behind an earlier request for its own device, and behind no other device's", async () => {
  for (const pending of ["camera", "microphone"] as const) {
    const other = pending === "camera" ? "microphone" : "camera";
    const first = harness();
    await asked(first);
    acquire(first, other).d.reject(denied());
    await tick();
    await first.session.leave();
    assert.equal(first.devices!.of(pending).requests, 1);
    assert.equal(first.devices!.of(other).requests, 0);
    const h = harness({ devices: first.devices });
    assert.deepEqual([h.session.devices[pending], h.session.devices[other]], ["starting", "waiting"]);
    await asked(h);
    assert.deepEqual(h.acquires.map((a) => a.kind), [other], `only the ${pending} is still being asked for: the ${other} is asked for at once`);
    assert.equal(first.devices!.waiting, 1);
    acquire(first, pending).d.reject(denied());
    await tick();
    assert.deepEqual(h.acquires.map((a) => a.kind), [other, pending]);
    await h.session.leave();
  }
});

// ---------- mjolnir-hqdn.11: what the page keeps of a call that has been left ----------
// Review of repair 4, P1: every later session stayed reachable from the page's counts, through the
// wait for an earlier session's answer, until the browser answered: its callbacks and the token
// callback with it, also when it never asked for a device. Now a session is reachable from the
// counts through its watcher and through the wait of a start that is still wanted, and takes both
// away itself.

/** Everything a session can do to the outside: one number per port and per event. */
const touched = (h: ReturnType<typeof harness>) =>
  [h.dials, h.readers, h.publishers, h.publisherAts, h.acquires, h.renditions, h.logs, h.intents, h.phases, h.states, h.audioStates, h.videoStates, h.receive, h.peers, h.inputsClosed].map((a) => a.length).join(",");

/** A first session that asked for all three devices and was left with every request unanswered. */
async function leftAsking() {
  const first = harness();
  await asked(first);
  void first.session.screen(true);
  await tick();
  await first.session.leave();
  assert.equal(pageCounts(first), "1/0 1/0 1/0");
  assert.deepEqual([first.devices!.watchers, first.devices!.waiting], [0, 0], "a session waits for its own request through the browser's promise, not through the page");
  return first;
}

test("mjolnir-hqdn.11: a session that was left is held by nothing in the page's counts while an earlier request is still unanswered: no watcher, no wait, and none of its callbacks is called when the answer comes", async () => {
  const first = await leftAsking();
  const page = first.devices!;
  const tokens: string[] = [];
  const later: ReturnType<typeof harness>[] = [];
  const open = (name: string) => {
    const h = harness({ devices: page, token: () => (tokens.push(name), "TOKEN_SENTINEL_1") });
    later.push(h);
    return h;
  };

  // 1. Never wanted a device: both switched off before Join, no share. Nothing waits for anything.
  const quiet = open("quiet");
  await quiet.session.camera(false);
  await quiet.session.microphone(false);
  assert.deepEqual([page.watchers, page.waiting], [1, 0], "a session that asks for nothing has no wait in the page");
  await asked(quiet);
  assert.equal(quiet.acquires.length, 0);
  assert.deepEqual([page.watchers, page.waiting], [1, 0]);
  await quiet.session.leave();
  assert.deepEqual([page.watchers, page.waiting], [0, 0]);

  // 2. Wanted camera and microphone, and pressed Share: three starts wait. Left while they wait.
  const waiting = open("waiting");
  await asked(waiting);
  void waiting.session.screen(true);
  await tick();
  assert.equal(waiting.acquires.length, 0);
  assert.deepEqual([page.watchers, page.waiting], [1, 3], "one wait for each start that is still wanted");
  await waiting.session.leave();
  assert.deepEqual([page.watchers, page.waiting], [0, 0], "Leave takes them away at once, with the request still unanswered");

  // 3. A join that never got a connection, left: the reviewer's later calls.
  const failed = open("failed");
  await failed.session.camera(false);
  await failed.session.microphone(false);
  const join = failed.session.join();
  await tick();
  failed.dials[0].d.reject(new Error("refused"));
  assert.equal(await join, false);
  await failed.session.leave();
  assert.deepEqual([page.watchers, page.waiting], [0, 0]);

  // The original requests are still counted, and still the first session's to stop.
  assert.equal(pageCounts(first), "1/0 1/0 1/0");
  const before = later.map(touched);
  const asked0 = tokens.length;
  const tracks = [new FakeTrack(), new FakeTrack()];
  acquire(first, "camera").d.resolve(tracks[0]!);
  acquire(first, "microphone").d.reject(denied());
  acquire(first, "screen").d.resolve(tracks[1]!);
  for (let i = 0; i < 5; i++) await tick();
  assert.deepEqual(tracks.map((t) => t.stops), [1, 1], "late tracks are stopped by the session that asked");
  assert.equal(pageCounts(first), "0/0 0/0 0/0");
  assert.deepEqual(later.map(touched), before, "no port and no event of a left session was called by the answer");
  assert.equal(tokens.length, asked0, "and no token callback");
  assert.equal(later.reduce((n, h) => n + h.acquires.length, 0), 0, "none of them ever asked the browser");
});

test("mjolnir-hqdn.11: a start that is given up withdraws its wait in that moment: switched off, replaced by a newer start, a share stopped", async () => {
  const first = await leftAsking();
  const page = first.devices!;
  const h = harness({ devices: page });
  await asked(h);
  assert.equal(page.waiting, 2, "camera and microphone");
  await h.session.camera(false);
  assert.equal(page.waiting, 1, "switched off: its wait is gone before the browser has answered anything");
  void h.session.camera(true);
  await tick();
  assert.equal(page.waiting, 2);
  // Pressed again while on (Retry video does this): the newer start waits, the older no longer does.
  void h.session.retryVideo();
  await tick();
  assert.equal(page.waiting, 2, "one wait per device, not one per press");
  void h.session.screen(true);
  await tick();
  assert.equal(page.waiting, 3);
  await h.session.screen(false);
  assert.equal(page.waiting, 2);
  assert.deepEqual(h.session.devices, { camera: "starting", microphone: "starting", screen: "stopping" }, "the earlier share request is still unanswered");
  assert.equal(h.acquires.length, 0);
  // The answers: each wait that is still there is called once, and holds nothing afterwards.
  acquire(first, "camera").d.reject(denied());
  await tick();
  assert.equal(page.waiting, 1);
  assert.deepEqual(h.acquires.map((a) => a.kind), ["camera"]);
  acquire(first, "microphone").d.reject(denied());
  acquire(first, "screen").d.reject(denied());
  await tick();
  assert.equal(page.waiting, 0);
  assert.deepEqual(h.acquires.map((a) => a.kind), ["camera", "microphone"], "one request each; none for the share that was stopped");
  assert.deepEqual(h.session.devices, { camera: "starting", microphone: "starting", screen: "off" });
  // From here on nothing is behind anything: a press asks at once and registers no wait.
  await h.session.camera(false);
  void h.session.camera(true);
  assert.equal(h.acquires.length, 3);
  assert.equal(page.waiting, 0);
  await h.session.leave();
  assert.deepEqual([page.watchers, page.waiting], [0, 0]);
});

test("mjolnir-hqdn.11: switched off in the very turn in which the earlier request is answered: the start whose wait was just called asks for nothing", async () => {
  const first = await leftAsking();
  const page = first.devices!;
  const h = harness({ devices: page });
  await h.session.microphone(false);
  await asked(h);
  assert.equal(page.waiting, 1);
  // As a page would, pressing from the callback that tells it of the change: after the wait was
  // called, before the start it woke has run.
  let pressed = 0;
  const stop = page.watch((kind) => {
    if (kind !== "camera" || page.of("camera").requests !== 0 || pressed++) return;
    void h.session.camera(false);
  });
  acquire(first, "camera").d.reject(denied());
  for (let i = 0; i < 3; i++) await tick();
  stop();
  assert.equal(pressed > 0, true);
  assert.equal(h.acquires.length, 0, "it was switched off before it asked");
  assert.equal(h.session.devices.camera, "off");
  assert.equal(pageCounts(h).split(" ")[0], "0/0");
  await h.session.leave();
  assert.deepEqual([page.watchers, page.waiting], [0, 0]);
});

/** Ask the runtime to collect garbage, over several turns. False when it cannot be asked to. */
async function collect(): Promise<boolean> {
  const g = globalThis as { gc?: () => void; Bun?: { gc(full: boolean): void } };
  let gc = g.Bun ? () => g.Bun!.gc(true) : g.gc;
  if (!gc) {
    try {
      setFlagsFromString("--expose-gc");
      gc = runInNewContext("gc") as () => void;
    } catch {
      return false;
    }
  }
  if (typeof gc !== "function") return false;
  for (let i = 0; i < 6; i++) {
    gc();
    await tick();
  }
  return true;
}

/**
 * The review's probe: `n` sessions of one page, each with both devices off, joined and left, and
 * nothing of them kept by the test but weak references to the session and to an object that only
 * its token callback holds (as the page's token callback holds the admission and the call key).
 */
async function leftSessions(page: DeviceCounts, n: number) {
  const refs: { session: WeakRef<object>; marker: WeakRef<object> }[] = [];
  for (let i = 0; i < n; i++) {
    const marker = { secret: `call key ${i}` };
    const h = harness({ devices: page, token: () => (marker.secret.length > 0 ? "TOKEN_SENTINEL_1" : "") });
    await h.session.camera(false);
    await h.session.microphone(false);
    const join = h.session.join();
    await tick();
    h.dials[0]!.d.resolve(new FakeTransport());
    await tick();
    h.publishers[0]!.resolve(h.publisher());
    assert.equal(await join, true);
    await h.session.leave();
    refs.push({ session: new WeakRef(h.session), marker: new WeakRef(marker) });
  }
  return refs;
}
const alive = (refs: { session: WeakRef<object>; marker: WeakRef<object> }[]) => `${refs.filter((r) => r.session.deref()).length} sessions, ${refs.filter((r) => r.marker.deref()).length} token closures`;

test("mjolnir-hqdn.11: the review's probe: twenty sessions joined and left while an earlier share request is unanswered are all collected, their token callbacks with them", { skip: (process.versions as { bun?: string }).bun ? "Bun: collection cannot be relied on to show this" : false }, async (t) => {
  // Bun's collector reads the stack conservatively and has kept some of a group that nothing held.
  // Not run there, rather than run with an outcome that depends on what the stack happens to hold.
  // What is held is shown without a collector by the test of the counts' watchers and waits above.
  // Skipped where the test is registered: Bun 1.3.14 throws NotImplementedError from t.skip() inside a test.
  // Control: the same twenty with nothing outstanding. A runtime that keeps some of those cannot show anything here.
  const control = await leftSessions(new DeviceCounts(), 20);
  if (!(await collect())) return t.skip("this runtime cannot be asked to collect");
  if (alive(control) !== "0 sessions, 0 token closures") return t.skip(`this runtime kept ${alive(control)} with nothing outstanding`);
  t.diagnostic("control: 0 of 20 sessions kept with nothing outstanding");

  const page = new DeviceCounts();
  page.asked("screen"); // an earlier session's share request, never answered so far
  const refs = await leftSessions(page, 20);
  await collect();
  assert.equal(alive(refs), "0 sessions, 0 token closures", "kept by the page while the request is unanswered");
  assert.deepEqual([page.watchers, page.waiting], [0, 0]);
  assert.equal(page.of("screen").requests, 1, "the request itself is still counted");
  page.answered("screen", false);
  await collect();
  assert.equal(alive(refs), "0 sessions, 0 token closures");
});

// ---------- mjolnir-hqdn.12: switched off and on again while waiting ----------
// Review of repair 4, P2: nothing answered after the cycling. With "a wait that was given up asks
// anyway, if the device is on again" every suite passed and the browser was asked four times.

for (const kind of ["camera", "microphone", "screen"] as const) {
  const press = (h: ReturnType<typeof harness>, on: boolean) => (kind === "camera" ? h.session.camera(on) : kind === "microphone" ? h.session.microphone(on) : h.session.screen(on));
  const others = (["camera", "microphone", "screen"] as const).filter((k) => k !== kind);
  /** Second session of the page, everything else switched off, `kind` on and waiting, then off and on three times. */
  const cycled = async () => {
    const first = await leftAsking();
    const h = harness({ devices: first.devices });
    for (const k of others) if (k !== "screen") await (k === "camera" ? h.session.camera(false) : h.session.microphone(false));
    if (kind !== "screen") await asked(h);
    else {
      await h.session.camera(false);
      await h.session.microphone(false);
      await asked(h);
      void press(h, true);
      await tick();
    }
    assert.equal(first.devices!.waiting, 1);
    for (let i = 0; i < 3; i++) {
      await press(h, false);
      assert.equal(first.devices!.waiting, 0, "given up: nothing waits");
      assert.equal(h.session.devices[kind], "stopping");
      void press(h, true);
      await tick();
      assert.equal(first.devices!.waiting, 1, "one wait, however often it was switched");
      assert.equal(h.session.devices[kind], "starting");
    }
    assert.equal(h.acquires.length, 0, "the browser was not asked while the earlier request was unanswered");
    return { first, h };
  };
  const answerOthers = async (first: ReturnType<typeof harness>) => {
    for (const k of others) acquire(first, k).d.reject(denied());
    await tick();
  };
  const made = (h: ReturnType<typeof harness>) => h.renditions.filter((r) => r.kind === (kind === "microphone" ? "audio" : kind));

  for (const answer of ["granted", "refused"] as const) {
    test(`mjolnir-hqdn.12: ${kind} switched off and on three times while it waits for an earlier request, which is then ${answer}: the browser is asked once, and only that request's track is encoded`, async () => {
      const { first, h } = await cycled();
      const late = new FakeTrack();
      if (answer === "granted") acquire(first, kind).d.resolve(late);
      else acquire(first, kind).d.reject(denied());
      await tick();
      assert.equal(late.stops, answer === "granted" ? 1 : 0);
      assert.deepEqual(h.acquires.map((a) => a.kind), [kind], "one request: the three starts that were given up ask for nothing");
      assert.equal(pageCounts(h).split(" ")[["camera", "microphone", "screen"].indexOf(kind)], "1/0");
      assert.equal(h.session.devices[kind], "starting");
      assert.equal(made(h).length, 0);
      const own = new FakeTrack();
      acquire(h, kind).d.resolve(own);
      await tick();
      assert.equal(made(h).length, 1, "one encoder");
      assert.equal(made(h)[0]!.track, own, "over the track of the one request that was made");
      assert.equal(own.stops, 0);
      await answerOthers(first);
      assert.deepEqual(h.acquires.map((a) => a.kind), [kind], "and nothing for what is off");
      assert.equal(first.devices!.waiting, 0);
      await h.session.leave();
      assert.equal(own.stops, 1);
      assert.equal(pageCounts(h), "0/0 0/0 0/0");
    });
  }

  test(`mjolnir-hqdn.12: ${kind} switched off and on while it waits, and off at the end, or the call left: the browser is never asked`, async () => {
    for (const end of ["off", "left"] as const) {
      const { first, h } = await cycled();
      if (end === "off") await press(h, false);
      else await h.session.leave();
      assert.equal(first.devices!.waiting, 0);
      acquire(first, kind).d.resolve(new FakeTrack());
      await answerOthers(first);
      for (let i = 0; i < 3; i++) await tick();
      assert.equal(h.acquires.length, 0, `ended ${end}`);
      assert.equal(made(h).length, 0);
      assert.equal(pageCounts(h), "0/0 0/0 0/0");
      if (end === "off") {
        assert.equal(h.session.devices[kind], "off");
        await h.session.leave();
      }
    }
  });
}

test("mjolnir-hqdn.8: a late track stopped beside its replacement leaves the replacement counted: still starting, not waiting", async () => {
  const h = harness();
  await asked(h);
  await h.session.camera(false);
  void h.session.camera(true);
  await tick();
  const [firstAsk, secondAsk] = h.acquires.filter((a) => a.kind === "camera");
  // The second request is answered first: held, its encoder being set up, nothing announced.
  const kept = new FakeTrack();
  secondAsk!.d.resolve(kept);
  await tick();
  assert.deepEqual(h.devices!.of("camera"), { requests: 1, held: 1 });
  assert.equal(h.session.devices.camera, "starting");
  // The first, late: for a moment two tracks of the camera are held. Stopping it leaves the other.
  const late = new FakeTrack();
  firstAsk!.d.resolve(late);
  await tick();
  assert.deepEqual([late.stops, kept.stops], [1, 0]);
  assert.deepEqual(h.devices!.of("camera"), { requests: 0, held: 1 });
  assert.equal(h.session.devices.camera, "starting");
  assert.deepEqual(said(h, "camera"), ["starting", "stopping", "starting"], "it never read waiting: a track was held throughout");
  await h.session.camera(false);
  assert.equal(kept.stops, 1);
  assert.deepEqual(h.devices!.of("camera"), NOTHING);
  assert.equal(h.session.devices.camera, "off");
  await h.session.leave();
});

test("mjolnir-hqdn.8: a track is stopped before its release is counted or reported: when a device reads off, its track has been stopped", async () => {
  const h = harness();
  const log = h.phases;
  // Told after the session (which watched first): the count, in the order it changed.
  h.devices!.watch((k) => void log.push(`${k} counted ${h.devices!.of(k).requests}/${h.devices!.of(k).held}`));
  const { join } = await asked(h);
  await h.session.camera(false);
  // A late grant, outside any press: answered, stopped, and only then released and read as off.
  let from = log.length;
  acquire(h, "camera").d.resolve(new NotedTrack(log, "camera"));
  await tick();
  assert.deepEqual(log.slice(from), ["camera counted 0/1", "camera:stopped", "camera:off", "camera counted 0/0"]);
  // A press that stops a live track: stopped inside the press, reported once at its end.
  const mic = new NotedTrack(log, "microphone");
  acquire(h, "microphone").d.resolve(mic);
  assert.equal(await join, true);
  rendition(h, "audio").catalog?.("opus");
  from = log.length;
  await h.session.microphone(false);
  assert.deepEqual(log.slice(from), ["microphone:stopped", "microphone counted 0/0", "microphone:off"]);
  await h.session.leave();
});
