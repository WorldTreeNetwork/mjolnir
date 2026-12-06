// SPDX-License-Identifier: AGPL-3.0-or-later
// C3 product review R1 (attempt authority), R3 (make-before-break reconnect) and R9 (finite log
// codes), against the real lifecycle core with deferred fake ports. Each test resolves an await
// AFTER leave / replacement / handoff, as the review probe does.
import { test } from "node:test";
import assert from "node:assert/strict";
import { Lifetime } from "./lifetime.ts";
import { CallSession, type Announcement, type AnnouncementStream, type CaptureTrack, type Reader, type ReaderFacts, type Rendition, type SessionPorts } from "./session.ts";
import type { Capabilities } from "./codec-policy.ts";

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
  close() {
    this.closes += 1;
  }
}

/** Ports whose every async boundary is a queue of deferreds the test resolves explicitly. */
function harness(opts: { relays?: string[]; token?: () => string; caps?: Capabilities } = {}) {
  const dials: { url: string; input: number; d: Deferred<FakeTransport> }[] = [];
  const streams = new Map<number, FakeStream>();
  const readers: { label: string; d: Deferred<FakeReader>; input: () => number | undefined; audio: boolean; ownEpoch?: string }[] = [];
  const peers: { label: string; facts: ReaderFacts }[] = [];
  const audioStates: string[] = [];
  const receive: string[] = [];
  const publishers: Deferred<{ epoch: string; retire(): Promise<unknown>; retired: number }>[] = [];
  const acquires: { kind: string; d: Deferred<CaptureTrack> }[] = [];
  const renditions: { kind: string; r: FakeRendition }[] = [];
  const logs: string[] = [];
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
    reader: (label, input, o) => {
      const d = deferred<FakeReader>();
      readers.push({ label, d, input, audio: o.audio, ownEpoch: o.ownEpoch });
      return d.promise;
    },
    publisher: () => {
      const d = deferred<{ epoch: string; retire(): Promise<unknown>; retired: number }>();
      publishers.push(d);
      return d.promise;
    },
    acquire: (kind) => {
      const d = deferred<CaptureTrack>();
      acquires.push({ kind, d });
      return d.promise;
    },
    video: (kind) => {
      const r = new FakeRendition();
      renditions.push({ kind, r });
      return r;
    },
    audio: () => {
      const r = new FakeRendition();
      renditions.push({ kind: "audio", r });
      return r;
    },
    classify: () => Promise.resolve("supported"),
    log: (c) => void logs.push(c),
  };
  const session = new CallSession<number>(
    { label: "me", removedLabels: ["gone"], relays: opts.relays ?? ["https://relay.example.test:443"], token: opts.token ?? (() => "TOKEN_SENTINEL_1") },
    { state: (c) => void states.push(c), video: () => {}, audio: (a) => void audioStates.push(a.code), receive: (c) => void receive.push(c), peer: (label, facts) => void peers.push({ label, facts }) },
    ports,
  );
  const publisher = (epoch = "e5") => {
    const p = { epoch, retired: 0, retire: () => ((p.retired += 1), order.push("retire"), Promise.resolve(true)) };
    return p;
  };
  return { session, dials, streams, readers, publishers, acquires, renditions, logs, states, inputsClosed, order, publisher, audioStates, receive, peers };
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
  const pub = { retired: 0, retire: () => ((pub.retired += 1), slow.promise) };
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
