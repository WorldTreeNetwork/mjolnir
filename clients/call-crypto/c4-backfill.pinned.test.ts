// The backward FETCH walk at the pin, on moq-lite-06 (mjolnir-rurh.9.2): regression tests for the
// fix in owned-reader.ts and bridge.ts, and the measurements they came from (C4 slice S0).
// Design: openspec/changes/add-call-e2ee/proposal-2026-12-26-subscription-fix.md.
//
// Counted, never timed. The pin's own `Manual` clock is installed, so a group goes stale only when
// a test moves time: a walk ends by running out of keys, or at a clock jump the test makes.
// A FETCH is counted where it is served (`Publisher.runFetch`), its outcome from the pin's own
// `fetch error:` / `fetch done:` lines, the lines the browser logs hold.
//
// The variable that decides a join is the order of two QUIC streams: SUBSCRIBE_START on the
// subscribe stream, and the first group on its own stream. QUIC orders neither, and the in-memory
// transport always delivers START first, so `gate()` holds the decoded START back at the reader.
//
// Three kinds of test:
//   product   the bridges as shipped. Each asserts a hard bound on FETCHes, stated in its name.
//   control   the same scenario with the two product changes answered as if never made (`unfixed`).
//             It must show the walk, or the product test beside it proves nothing.
//   pin       one bare track on the pinned library, no bridge: the mechanism itself (P1 to P8).
import "./test-writable-signal.ts"; // side-effect import (a named import would be elided)
import { after, before, test } from "node:test";
import assert from "node:assert/strict";
import { Origin, Path, Time, Track } from "@moq/net";
import { Duration, Instant, now as clockNow, sleep as clockSleep } from "@moq/clock";
import { accept, connect } from "./node_modules/@moq/net/src/connection/index.ts";
import { Publisher } from "./node_modules/@moq/net/src/lite/publisher.ts";
import { Subscriber as WireSubscriber } from "./node_modules/@moq/net/src/lite/subscriber.ts";
import { SubscribeStart } from "./node_modules/@moq/net/src/lite/subscribe.ts";
import { Fetch as FetchMessage } from "./node_modules/@moq/net/src/lite/fetch.ts";
import { createMockTransportPair, manual } from "./node_modules/@moq/net/src/mock.ts";
import { BRIDGE_LIMITS, DecryptBridge, EncryptBridge, followConnector, startWaitFor, type BridgeEvent } from "./bridge.ts";
import { GROUP_READERS_PER_TRACK, OwnedTrack } from "./owned-reader.ts";
import { InstancePolicy } from "./reader-policy.ts";
import { cred, editTrack, enc, readFrames, sleep, until } from "./pinned-support.ts";

type Sub = Track.Subscription;
type Fetched = { broadcast: string; track: string; group: bigint; outcome?: string };

const LITE06 = "moq-lite-06";
const MICRO = Time.Timescale.MICRO;
const MILLI = Time.Timescale.MILLI;
const MAX_AGE_MS = 30_000; // what Hang declares for its catalog and media tracks
const ms = (n: number) => Duration.millis(n);
/** The product's constant (bridge.ts `SUB`), and the settings S0 tried in its place. */
const PRODUCT: Sub = { delay: { max: ms(60_000) } };
const live = (budget: number): Sub => ({ ranges: [{ start: { relative: 0n } }], delay: { max: ms(budget) } });
const oldest = (budget: number): Sub => ({ delay: { max: ms(budget) } });

// ---- instrumentation, restored afterwards
const fetches: Fetched[] = [];
const open = new Map<string, Fetched>();
let startGate: Promise<void> | undefined;
/** Every SUBSCRIBE_START decoded while this is set reaches the reader that many ms later, on the manual clock. */
let startDelayMs = 0;
let substitute: Sub | undefined;
/** Control: the product's wait for SUBSCRIBE_START and its read floor answered as if never made. */
let unfixed = false;
/** Control: the bridge takes groups without waiting for room under the reader cap. */
let unpaced = false;
/** Control: the bridge's clock stands still, so its quiet rule never falls due. */
let stillClock = false;
/** A page whose timers are throttled: the bridge's timers never fire, its clock still moves. */
let noTimers = false;
/** FETCH messages the reader encoded: the requests counted where they are sent. */
let sent = 0;
/** Per protected track subscription, in order: each read floor set and each receive started. */
const trace: { id: number; track: string; what: "floor" | "recv"; group?: bigint }[] = [];
const traceIds = new WeakMap<OwnedTrack, number>();
let traceNext = 0;
const traced = (t: OwnedTrack, what: "floor" | "recv", group?: bigint) => {
  if (!traceIds.has(t)) traceIds.set(t, traceNext++);
  trace.push({ id: traceIds.get(t)!, track: t.semantic, what, group });
};
/** Wire subscriptions with a group that reached the reader while SUBSCRIBE_START was held. */
const beat = new Set<bigint>();
/** Group keys whose stream is reset at the reader after its header, before its first frame. */
const resetInTransit = new Set<bigint>();
/** The same, every time the group is sent: on the first subscription and on every one after it. */
const resetAlways = new Set<bigint>();
const reset$ = (stream: any) =>
  new Proxy(stream, {
    get(t, k) {
      const v = Reflect.get(t, k, t);
      if (typeof v !== "function") return v;
      if (k === "stop") return v.bind(t);
      return () => { throw new Error("group stream reset in transit"); };
    },
  });
/** Group keys whose frames are kept back at the reader, after the header, until the promise resolves. */
const heldFrames = new Map<bigint, Promise<void>>();
const hold$ = (stream: any, release: Promise<void>) => {
  let held = true;
  void release.then(() => (held = false));
  return new Proxy(stream, {
    get(t, k) {
      const v = Reflect.get(t, k, t);
      if (typeof v !== "function") return v;
      if (k === "tryDecode") return (d: unknown) => (held ? undefined : v.call(t, d));
      if (k === "decodeMaybe") return async (d: unknown) => (await release, v.call(t, d));
      return v.bind(t);
    },
  });
};
/** Group keys whose frames are kept back at the reader after the header, and whose stream is reset when the promise resolves. */
const stalledGroups = new Map<bigint, Promise<void>>();
const stall$ = (stream: any, release: Promise<void>) => {
  let held = true;
  void release.then(() => (held = false));
  const fail = () => { throw new Error("group stream reset in transit"); };
  return new Proxy(stream, {
    get(t, k) {
      const v = Reflect.get(t, k, t);
      if (typeof v !== "function") return v;
      if (k === "stop") return v.bind(t);
      if (k === "tryDecode") return () => (held ? undefined : fail());
      if (k === "decodeMaybe") return async () => (await release, fail());
      return held ? v.bind(t) : fail;
    },
  });
};
/** Group keys whose whole stream, header included, reaches the reader only once the promise resolves. */
const lateGroups = new Map<bigint, Promise<void>>();
/** Group keys whose header reached the reader, by wire subscription. */
const arrived = new Map<bigint, Set<bigint>>();
const proto = Publisher.prototype;
const saved = {
  runFetch: proto.runFetch, decode: SubscribeStart.decode, subscribe: Track.Consumer.prototype.subscribe,
  runGroup: WireSubscriber.prototype.runGroup, start: Track.Subscriber.prototype.start, floor: OwnedTrack.prototype.floor,
  room: OwnedTrack.prototype.room, recv: OwnedTrack.prototype.recvGroup, encode: FetchMessage.prototype.encode,
  warn: console.warn, debug: console.debug,
};
before(() => {
  proto.runFetch = async function (this: Publisher, msg, stream) {
    const f: Fetched = { broadcast: String(msg.broadcast), track: msg.track, group: msg.group };
    fetches.push(f);
    open.set(`${f.broadcast} ${f.track} ${f.group}`, f);
    // One host task per FETCH, standing in for a round trip. Without it a walk over the in-memory
    // transport is an unbroken microtask chain, and no timer of the test or the product ever fires.
    await new Promise((r) => setImmediate(r));
    return saved.runFetch.call(this, msg, stream);
  };
  SubscribeStart.decode = async (r, v) => {
    const start = await saved.decode.call(SubscribeStart, r, v);
    if (startDelayMs > 0) await clockSleep(Duration.millis(startDelayMs));
    else await startGate;
    return start;
  };
  WireSubscriber.prototype.runGroup = function (this: WireSubscriber, group, stream) {
    const late = lateGroups.get(group.key);
    if (late && lateGroups.delete(group.key)) return late.then(() => this.runGroup(group, stream));
    if (startGate) beat.add(group.subscribe);
    if (!arrived.has(group.subscribe)) arrived.set(group.subscribe, new Set());
    arrived.get(group.subscribe)!.add(group.key);
    const held = heldFrames.get(group.key);
    if (held) return saved.runGroup.call(this, group, hold$(stream, held));
    const stalled = stalledGroups.get(group.key);
    if (stalled && stalledGroups.delete(group.key)) return saved.runGroup.call(this, group, stall$(stream, stalled));
    const lost = resetAlways.has(group.key) || resetInTransit.delete(group.key);
    return saved.runGroup.call(this, group, lost ? reset$(stream) : stream);
  };
  Track.Consumer.prototype.subscribe = function (this: Track.Consumer, s?: Sub) {
    const product = s?.ranges === undefined && s?.delay?.max?.asMillis() === 60_000;
    return saved.subscribe.call(this, product && substitute ? substitute : s);
  };
  // The fix is two calls on the pinned subscriber. Nothing in the pin calls the public `start()`.
  Track.Subscriber.prototype.start = function (this: Track.Subscriber) {
    return unfixed ? Promise.resolve(undefined) : saved.start.call(this);
  };
  OwnedTrack.prototype.floor = function (this: OwnedTrack, group: bigint) {
    traced(this, "floor", group);
    if (!unfixed) saved.floor.call(this, group);
  };
  OwnedTrack.prototype.room = function (this: OwnedTrack) {
    return unpaced ? Promise.resolve() : saved.room.call(this);
  };
  OwnedTrack.prototype.recvGroup = function (this: OwnedTrack) {
    traced(this, "recv");
    return saved.recv.call(this);
  };
  FetchMessage.prototype.encode = function (this: FetchMessage, ...a: any[]) {
    sent++;
    return (saved.encode as any).apply(this, a);
  };
  const outcome = (line: unknown) => {
    const m = /^fetch (error|done): broadcast=(\S+) track=(\S+) group=(\d+)(?: error=(.*))?$/s.exec(String(line));
    if (!m) return;
    const f = open.get(`${m[2]} ${m[3]} ${m[4]}`);
    if (f) f.outcome = m[1] === "done" ? "served" : m[5]!.replace(/: group \d+$/, "");
  };
  console.warn = (...a: unknown[]) => outcome(a[0]);
  console.debug = (...a: unknown[]) => outcome(a[0]);
});
after(async () => {
  await leftover?.().catch(() => {});
  proto.runFetch = saved.runFetch;
  SubscribeStart.decode = saved.decode;
  Track.Consumer.prototype.subscribe = saved.subscribe;
  WireSubscriber.prototype.runGroup = saved.runGroup;
  Track.Subscriber.prototype.start = saved.start;
  OwnedTrack.prototype.floor = saved.floor;
  OwnedTrack.prototype.room = saved.room;
  OwnedTrack.prototype.recvGroup = saved.recv;
  FetchMessage.prototype.encode = saved.encode;
  console.warn = saved.warn;
  console.debug = saved.debug;
});

/** Wait until no FETCH has been served for a while: every walk ended or there was none. */
async function settle(count = () => fetches.length) {
  const watchdog = Date.now() + 10_000;
  for (let n = -1; n !== count(); ) {
    if (Date.now() > watchdog) throw new Error(`a walk is still going after ${count()} FETCHes`);
    n = count();
    await sleep(80);
  }
}
function tally(list: Fetched[]) {
  const outcomes: Record<string, number> = {};
  for (const f of list) outcomes[f.outcome ?? "unanswered"] = (outcomes[f.outcome ?? "unanswered"] ?? 0) + 1;
  return list.length === 0 ? { fetches: 0 } : { fetches: list.length, first: String(list[0]!.group), last: String(list.at(-1)!.group), outcomes };
}
const report = (scenario: string, counts: unknown) => console.log(`C4-S0 ${scenario}: ${JSON.stringify(counts)}`);
/** `list` asked `from`, `from - 1`, ... with no key left out or asked twice. */
function assertDescends(list: Fetched[], from: bigint) {
  list.forEach((f, i) => assert.equal(f.group, from - BigInt(i), `fetch ${i}`));
}
/** Hold every SUBSCRIBE_START decoded from now on at the reader. */
function gate() {
  const shut = () => {
    let release!: () => void;
    startGate = new Promise((r) => (release = r));
    return release;
  };
  let release = shut();
  return {
    /** Let through the STARTs held so far, and hold every later one. */
    cycle() {
      const held = release;
      release = shut();
      held();
    },
    release() {
      startGate = undefined;
      release();
    },
  };
}
/** The close of a world a failed test left open, so its walk cannot run into the next test. */
let leftover: (() => Promise<void>) | undefined;
async function fresh(sub?: Sub, control = false) {
  const close = leftover;
  leftover = undefined;
  await close?.().catch(() => {});
  reset(sub, control);
}
function reset(sub?: Sub, control = false) {
  fetches.length = 0;
  beat.clear();
  resetInTransit.clear();
  resetAlways.clear();
  heldFrames.clear();
  stalledGroups.clear();
  lateGroups.clear();
  arrived.clear();
  trace.length = 0;
  sent = 0;
  unpaced = false;
  stillClock = false;
  noTimers = false;
  substitute = sub;
  unfixed = control;
  startGate = undefined;
  startDelayMs = 0;
}

// ---------------------------------------------------------------- product bridges

const ROOM = Path.from("t/owner/room");
const LOCAL = Path.from("local/cam");
const SCALE = { "catalog.json": MILLI, video: MICRO, audio: MICRO } as const;
type Name = keyof typeof SCALE;
/** 5 s into a call: a millisecond catalog key and microsecond media keys. */
const CATALOG = 5000n;
const VIDEO = 5_000_000n;
const AUDIO = 4_980_000n;
/** The FETCH bound of every product test but M1: none. */
const NONE = 0;

/** Product EncryptBridge -> real lite-06 session -> product DecryptBridge, on a frozen clock. */
async function call(sub?: Sub, control = false) {
  await fresh(sub, control);
  const clock = manual();
  const c = cred();
  const opaque = String(await c.path("call"));
  const abs = (e: string) => Path.join(ROOM, Path.from(`alice/${opaque}/${e}`));
  const pubLocal = new Origin.Producer();
  const pubSession = new Origin.Producer();
  const plain = pubLocal.route(LOCAL, { hidden: true });
  const tracks = Object.fromEntries(
    Object.entries(SCALE).map(([n, timescale]) => [n, plain.broadcast.createTrack(n, { timescale, maxAge: ms(MAX_AGE_MS) })]),
  ) as Record<Name, Track.Producer>;
  plain.announce();
  const stamp = (name: Name, key: bigint) => (SCALE[name] === MICRO ? Time.Timestamp.fromMicros(Number(key)) : Time.Timestamp.fromMillis(Number(key)));
  const write = (name: Name, key: bigint, frames = 1) => {
    const g = tracks[name].createGroup(key);
    for (let i = 0; i < frames; i++) g.writeFrame({ payload: enc.encode(`${name}:${key}:${i}`), timestamp: stamp(name, key) });
    g.finish();
  };
  /** A group the publisher sends whole and the reader loses: its stream is reset after the header. */
  const lose = (name: Name, key: bigint) => {
    resetInTransit.add(key);
    write(name, key);
  };
  const names = new Map<string, string>();
  const publish = async () => {
    const generation = c.produce();
    const epoch = String(generation.epoch);
    for (const n of [...Object.keys(SCALE), "bridge.tracks"]) names.set(String(await c.consume(generation.epoch).name(n)), n);
    // The publisher's refresh timer never fires by itself here. `refresh()` is one tick of it: one
    // new manifest group, as the product's publisher writes every second.
    let tick: (() => void) | undefined;
    const timers = { set: (fn: () => void) => ((tick = fn), fn), clear: () => {} };
    const bridge = new EncryptBridge({ local: pubLocal, localPath: LOCAL, relay: pubSession, path: abs(epoch), generation, refreshMs: 60_000, timers });
    await bridge.start();
    await until(() => bridge.snapshot.size === 3 && bridge.load.copies === 0, "publisher sealed its cache");
    return { bridge, epoch, refresh: () => tick?.() };
  };
  const readerSession = new Origin.Producer();
  const pair = createMockTransportPair(LITE06);
  const url = new URL("https://localhost/room");
  const [client, server] = await Promise.all([
    connect({ url, transport: pair.client as any, consume: readerSession }),
    accept({ url, transport: pair.server as any, publish: pubSession.consume() }),
  ]);
  const events: BridgeEvent[] = [];
  const subLocal = new Origin.Producer();
  const follow = followConnector(readerSession, abs);
  let edit: ((remote: any) => any) | undefined;
  const dec = new DecryptBridge({
    policy: new InstancePolicy({ profile: "moq-e2ee-01-wip", kid: 1, label: "alice", opaque }),
    credential: c,
    connect: async (epoch, signal) => {
      const remote = await follow(epoch, signal);
      return remote && edit ? edit(remote) : remote;
    },
    local: subLocal,
    localPath: Path.from("mirror/alice"),
    report: (e) => events.push(e),
    // One time base: the bridge's clock and timers are the pin's manual clock, so a `clock.jump`
    // ages the bridge's state with the pin's and fires the bridge timers that fall due.
    now: () => (stillClock ? 0 : Number(clockNow().since(Instant.ZERO).asNanos()) / 1e6),
    timers: {
      set: (fn, ms) => {
        const timer = { live: true };
        void clockSleep(Duration.millis(ms)).then(() => { if (timer.live && !noTimers) fn(); });
        return timer;
      },
      clear: (timer) => { if (timer) (timer as { live: boolean }).live = false; },
    },
  });
  const of = (epoch: string, name: string) => fetches.filter((f) => f.broadcast.endsWith(epoch) && names.get(f.track) === name);
  const applied = () => events.filter((e) => e.kind === "manifest_applied").length;
  const mark = (name: Name) => dec.policy.inspect().tracks.find((t) => t.name === name)?.mark;
  const close = async () => {
    leftover = undefined;
    await dec.close();
    await Promise.allSettled([Promise.resolve().then(() => client.close()), Promise.resolve().then(() => server.close())]);
    await sleep(30);
    clock[Symbol.dispose]();
    reset();
  };
  leftover = close;
  const delivered = () => until(() => Object.keys(SCALE).every((n) => mark(n as Name) !== undefined), "a frame of every track delivered");
  return {
    clock, tracks, write, lose, publish, dec, events, subLocal, pubSession, c, abs, of, mark,
    setEdit: (f: (remote: any) => any) => (edit = f),
    physical: async (epoch: string, name: Name) => String(await c.consume(epoch as any).name(name)),
    reached: (name: Name, key: bigint) => until(() => mark(name)?.group === key, `${name} ${key}`),
    counts: (epoch: string) => Object.fromEntries([...Object.keys(SCALE), "bridge.tracks"].map((n) => [n, tally(of(epoch, n))])),
    join: async (epoch: string) => {
      const seen = applied();
      dec.announce(`alice/${opaque}/${epoch}`);
      await until(() => applied() > seen, "manifest applied");
      await delivered();
    },
    /**
     * Join with the first group of every subscription at the reader before its SUBSCRIBE_START is
     * processed: the manifest's START is held until its group arrived, then the START of each
     * track's subscription until that track's cached group arrived. Each hold ends on that
     * arrival, never on a delay. Returns whether the product applied the manifest while its START
     * was still held, which only a reader that reads before START can do.
     */
    joinStartLate: async (epoch: string) => {
      const seen = applied();
      beat.clear();
      const hold = gate();
      dec.announce(`alice/${opaque}/${epoch}`);
      await until(() => beat.size >= 1, "the manifest group reached the reader with its START held");
      await sleep(40);
      const readEarly = applied() > seen;
      hold.cycle();
      await until(() => beat.size >= 4, "the first group of every track reached the reader with its START held");
      await sleep(40);
      hold.release();
      await until(() => applied() > seen, "manifest applied");
      await delivered();
      return readEarly;
    },
    /**
     * As `joinStartLate`, stopped where the first group of every track is at the reader and every
     * track's SUBSCRIBE_START is still held. The caller releases the hold.
     */
    startsHeld: async (epoch: string) => {
      beat.clear();
      const hold = gate();
      dec.announce(`alice/${opaque}/${epoch}`);
      await until(() => beat.size >= 1, "the manifest group reached the reader with its START held");
      await sleep(40);
      hold.cycle();
      await until(() => beat.size >= 4, "the first group of every track reached the reader with its START held");
      await sleep(40);
      return hold;
    },
    failures: (name: Name) => events.filter((e) => e.kind === "track_failed" && e.track === name) as Extract<BridgeEvent, { kind: "track_failed" }>[],
    refreshed: (name: Name) => events.filter((e) => e.kind === "track_refreshed" && e.track === name) as Extract<BridgeEvent, { kind: "track_refreshed" }>[],
    /** The bridge's read-only state of one track (`DecryptBridge.tracks`). */
    state: (name: Name) => dec.tracks.find((t) => t.name === name),
    /** The bridge's clock, as `DecryptOptions.now` reads it. */
    now: () => Number(clockNow().since(Instant.ZERO).asNanos()) / 1e6,
    applied,
    /** Every frame the local mirror hands out for `name`, as it is read. */
    mirrored: async (name: Name) => {
      const f = subLocal.follow(Path.from("mirror/alice"));
      await until(() => f.active.peek() !== undefined, "mirror announced");
      const sub = f.active.peek()!.track(name).subscribe(PRODUCT);
      const got = new Set<string>();
      void (async () => {
        for (let g = await sub.recvGroup(); g; g = await sub.recvGroup())
          void (async () => { for (let fr = await g.readFrame(); fr; fr = await g.readFrame()) got.add(new TextDecoder().decode(fr.payload)); })().catch(() => {});
      })().catch(() => {});
      return { got, close: () => { sub.close(); f.close(); } };
    },
    close,
  };
}
/** True once the header of group `key` reached the reader, on any subscription. */
const headerAt = (key: bigint) => [...arrived.values()].some((keys) => keys.has(key));
const noneFor = (counts: Record<string, { fetches: number }>) => Object.values(counts).every((c) => c.fetches === 0);
const sum = (counts: Record<string, { fetches: number }>) => Object.values(counts).reduce((n, c) => n + c.fetches, 0);

test("J1 join, SUBSCRIBE_START before the first group: no FETCH at all, with the product's 60 s budget", { timeout: 30_000 }, async () => {
  const s = await call();
  s.write("catalog.json", CATALOG); s.write("video", VIDEO); s.write("audio", AUDIO);
  const p = await s.publish();
  await s.join(p.epoch);
  await settle();
  report("J1 join, START first, 60 s", s.counts(p.epoch));
  assert.ok(noneFor(s.counts(p.epoch)), "the pin floors lite-06 fills at SUBSCRIBE_START (lite/version.ts fillsFromStart)");
  await s.close(); await p.bridge.retire();
});

test("J2 product: join with every first group before its SUBSCRIBE_START: 0 FETCH on every track", { timeout: 60_000 }, async () => {
  const s = await call();
  s.write("catalog.json", CATALOG); s.write("video", VIDEO); s.write("audio", AUDIO);
  const p = await s.publish();
  const readEarly = await s.joinStartLate(p.epoch);
  await settle();
  // A later group still arrives, and costs nothing.
  s.write("video", VIDEO + 1_000_000n);
  await s.reached("video", VIDEO + 1_000_000n);
  await settle();
  report("J2 product: join, START late on all four subscriptions", { ...s.counts(p.epoch), readBeforeStart: readEarly });
  // Bound 0: no read is made before START, and after START the pin asks nothing below it (J1).
  assert.equal(sum(s.counts(p.epoch)), NONE);
  assert.equal(fetches.length, NONE);
  assert.equal(readEarly, false, "the bridge read the manifest before its SUBSCRIBE_START was processed");
  assert.deepEqual(s.mark("catalog.json"), { group: CATALOG, index: 0 }, "the group that beat START is delivered");
  await s.close(); await p.bridge.retire();
});

test("J2 control: the same join read before SUBSCRIBE_START: one refused FETCH per key below the first group, newest first, on every media track", { timeout: 60_000 }, async () => {
  const s = await call(undefined, true);
  s.write("catalog.json", CATALOG); s.write("video", VIDEO); s.write("audio", AUDIO);
  const p = await s.publish();
  const hold = gate();
  await s.join(p.epoch);
  const cat = () => s.of(p.epoch, "catalog.json");
  await until(() => cat().length >= Number(CATALOG) && s.of(p.epoch, "video").length > 1000 && s.of(p.epoch, "audio").length > 1000, "walks", 30_000);
  // H8: the media walks run beside the catalog's, not after it.
  const firstMedia = fetches.findIndex((f) => f.track === s.of(p.epoch, "video")[0]!.track);
  const lastCatalog = fetches.lastIndexOf(cat().at(-1)!);
  assert.ok(firstMedia < lastCatalog, "video walk starts before the catalog walk ends");
  // A walk in progress is not what holds new media back at the bridge: a later group still delivers.
  s.write("video", VIDEO + 1_000_000n);
  await s.reached("video", VIDEO + 1_000_000n);
  // SUBSCRIBE_START landing afterwards does not withdraw a walk already asked.
  hold.release();
  const atRelease = s.of(p.epoch, "video").length;
  await until(() => s.of(p.epoch, "video").length > atRelease + 1000, "walk goes on after START", 30_000);
  // The walk is bounded by the publisher's 30 s max age, not by the 60 s budget.
  // (P6 separates the max age from the pin's cache window, which is 30 s too.)
  s.clock.jump(ms(MAX_AGE_MS - 1000));
  const before30 = s.of(p.epoch, "video").length;
  await until(() => s.of(p.epoch, "video").length > before30 + 1000, "walk still going at 29 s", 30_000);
  s.clock.jump(ms(1000));
  await settle();
  const counts = s.counts(p.epoch);
  report("J2 control: join, START late, 60 s (catalog runs to key 0; media stopped by a clock jump to 30 s)", counts);
  assert.equal(cat().length, Number(CATALOG), "catalog: exactly one FETCH per key below the first group");
  assertDescends(cat(), CATALOG - 1n);
  assertDescends(s.of(p.epoch, "video").filter((f) => f.group < VIDEO), VIDEO - 1n);
  assertDescends(s.of(p.epoch, "audio"), AUDIO - 1n);
  for (const n of Object.keys(SCALE)) {
    const { outcomes } = tally(s.of(p.epoch, n));
    // The one FETCH in flight at the clock jump may be cancelled rather than refused.
    assert.ok((outcomes!["not found"] ?? 0) >= s.of(p.epoch, n).length - 1, `${n}: ${JSON.stringify(outcomes)}`);
  }
  assert.equal(s.of(p.epoch, "bridge.tracks").length, 0, "the manifest declares no max age, so its budget is 0 and it never walks");
  await s.close(); await p.bridge.retire();
});

for (const budget of [0, 250, 2000, 60_000])
  test(`J3 control (alternative not taken): read before SUBSCRIBE_START, start at the newest group, ${budget} ms: no FETCH`, { timeout: 30_000 }, async () => {
    const s = await call(live(budget), true);
    s.write("catalog.json", CATALOG); s.write("video", VIDEO); s.write("audio", AUDIO);
    const p = await s.publish();
    const hold = gate();
    await s.join(p.epoch);
    await settle();
    hold.release();
    await settle();
    report(`J3 control: join, START late, live edge ${budget} ms`, s.counts(p.epoch));
    assert.ok(noneFor(s.counts(p.epoch)));
    await s.close(); await p.bridge.retire();
  });

for (const late of [false, true])
  test(`G1 product: new generation after the old one is retired, START ${late ? "late" : "first"}: 0 FETCH for both`, { timeout: 60_000 }, async () => {
    const s = await call();
    s.write("catalog.json", CATALOG); s.write("video", VIDEO); s.write("audio", AUDIO);
    const old = await s.publish();
    await s.join(old.epoch);
    await settle();
    await old.bridge.retire();
    await settle();
    const next = await s.publish();
    const readEarly = late ? await s.joinStartLate(next.epoch) : (await s.join(next.epoch), false);
    await settle();
    report(`G1 product: new generation, START ${late ? "late" : "first"}`, { retired: s.counts(old.epoch), new: s.counts(next.epoch) });
    // Bound 0, for the reason J2 gives: a new generation is a join.
    assert.equal(sum(s.counts(old.epoch)), NONE, "the retired generation costs nothing");
    assert.equal(sum(s.counts(next.epoch)), NONE);
    assert.equal(fetches.length, NONE);
    assert.equal(readEarly, false);
    await s.close(); await next.bridge.retire();
  });

for (const [label, sub, late] of [["60 s", undefined, true], ["live edge 250 ms", live(250), false], ["live edge 250 ms", live(250), true]] as const)
  test(`G1 control: new generation read before SUBSCRIBE_START where START is ${late ? "late" : "first"}, ${label}`, { timeout: 60_000 }, async () => {
    const s = await call(sub, true);
    s.write("catalog.json", CATALOG); s.write("video", VIDEO); s.write("audio", AUDIO);
    const old = await s.publish();
    await s.join(old.epoch);
    await settle();
    await old.bridge.retire();
    await settle();
    const hold = late ? gate() : undefined;
    const next = await s.publish();
    await s.join(next.epoch);
    if (late && !sub) {
      await until(() => s.of(next.epoch, "catalog.json").length >= Number(CATALOG) && s.of(next.epoch, "video").length > 1000, "walk", 30_000);
      s.clock.jump(ms(MAX_AGE_MS));
    }
    await settle();
    hold?.release();
    await settle();
    report(`G1 control: new generation, START ${late ? "late" : "first"}, ${label}`, { retired: s.counts(old.epoch), new: s.counts(next.epoch) });
    assert.ok(noneFor(s.counts(old.epoch)), "the retired generation costs nothing");
    if (late && !sub) {
      assert.equal(s.of(next.epoch, "catalog.json").length, Number(CATALOG), "the walk is as long as the call is old, in key units");
      assertDescends(s.of(next.epoch, "catalog.json"), CATALOG - 1n);
      assertDescends(s.of(next.epoch, "video"), VIDEO - 1n);
    } else assert.ok(noneFor(s.counts(next.epoch)));
    await s.close(); await next.bridge.retire();
  });

test("G2 control: a generation retired in the middle of its walk: the walk stops with the product's abort", { timeout: 60_000 }, async () => {
  const s = await call(undefined, true);
  s.write("catalog.json", CATALOG); s.write("video", VIDEO); s.write("audio", AUDIO);
  const p = await s.publish();
  const hold = gate();
  await s.join(p.epoch);
  // START is held on the subscribe stream, which also carries the end of the track: let it go first.
  hold.release();
  await until(() => s.of(p.epoch, "video").length > 1000, "walk", 30_000);
  const at = fetches.length;
  await p.bridge.retire();
  await until(() => s.events.some((e) => e.kind === "instance_ended"), "reader ended the instance");
  const ended = fetches.length;
  await settle();
  report("G2 control: FETCHes around retire() in mid-walk", { before: at, untilReaderEnded: ended - at, afterReaderEnded: fetches.length - ended });
  // Each of the three walks has one FETCH out at a time; what was out may still be served.
  assert.ok(fetches.length - ended <= 3, `${fetches.length - ended} after the reader ended`);
  await s.close();
});

for (const [label, sub, sealed] of [["60 s", undefined, 10], ["live edge 250 ms", live(250), 1]] as const)
  test(`G3 (H7) groups a new generation re-seals from cached plaintext, none newly produced, local pump at ${label}`, { timeout: 30_000 }, async () => {
    const s = await call(sub);
    s.write("catalog.json", CATALOG); s.write("audio", AUDIO);
    for (let i = 0n; i < 10n; i++) s.write("video", VIDEO + i * 1_000_000n);
    const p = await s.publish();
    const f = s.pubSession.follow(s.abs(p.epoch));
    await until(() => f.active.peek() !== undefined, "generation announced");
    const physical = String(await s.c.consume(p.epoch as any).name("video"));
    const out = f.active.peek()!.track(physical).subscribe({ delay: { max: null } });
    const starts: bigint[] = [];
    void (async () => { for (let g = await out.recvGroup(); g; g = await out.recvGroup()) { starts.push(g.start); g.close(); } })().catch(() => {});
    await sleep(100);
    starts.sort((a, b) => (a < b ? -1 : 1));
    report(`G3 video groups sealed by a new generation, local pump ${label}`, { cachedPlaintext: 10, producedSince: 0, sealed: starts.length });
    assert.equal(starts.length, sealed);
    assert.equal(starts.at(-1), VIDEO + 9_000_000n);
    out.close(); f.close();
    await s.close(); await p.bridge.retire();
  });

/** Catalog groups 5000 and 6000, 39 s of quiet, then 45000. Returns the catalog's FETCHes. */
async function quietCatalog(sub: Sub | undefined, control: boolean) {
  const s = await call(sub, control);
  s.write("catalog.json", CATALOG); s.write("video", VIDEO); s.write("audio", AUDIO);
  const p = await s.publish();
  await s.join(p.epoch);
  // Keys are media milliseconds, so the clock moves with them.
  s.clock.jump(ms(1000));
  s.write("catalog.json", CATALOG + 1000n);
  await s.reached("catalog.json", CATALOG + 1000n);
  await settle();
  assert.equal(fetches.length, 0, "a gap between two live groups is not asked for at once");
  s.clock.jump(ms(39_000));
  await settle();
  assert.equal(fetches.length, 0, "nor when the wait for it ends");
  s.write("catalog.json", CATALOG + 40_000n);
  await s.reached("catalog.json", CATALOG + 40_000n);
  await settle();
  const cat = [...s.of(p.epoch, "catalog.json")];
  const all = fetches.length;
  await s.close(); await p.bridge.retire();
  return { cat, all };
}

test("Q1 product: catalog quiet past the pin's 30 s cache window, then one change: 0 FETCH", { timeout: 30_000 }, async () => {
  const { cat, all } = await quietCatalog(undefined, false);
  report("Q1 product: catalog keys 5000, 6000, 45000", tally(cat));
  // Bound 0: the older gap lies below group 6000, which was delivered, and the catalog's window
  // is 0, so the read floor is 6000 before 45000 arrives.
  assert.equal(all, NONE);
});

for (const [label, sub, expected] of [["60 s", undefined, 999], ["live edge 2000 ms", live(2000), 999], ["live edge 250 ms", live(250), 999], ["live edge 0 ms", live(0), 0]] as const)
  test(`Q1 control: the same with no read floor, ${label}: ${expected} FETCHes for the older gap`, { timeout: 30_000 }, async () => {
    const { cat, all } = await quietCatalog(sub, true);
    report(`Q1 control: catalog keys 5000, 6000, 45000, ${label}`, tally(cat));
    assert.equal(cat.length, expected);
    assert.equal(all, expected);
    assertDescends(cat, CATALOG + 999n);
  });

/**
 * A catalog and a video group every 2 s for 44 s, the 5th of each lost (P5's feed, through the
 * bridges). A gap is 1999 catalog keys and 1 999 999 video keys.
 */
async function lostGroup(control: boolean) {
  const s = await call(undefined, control);
  s.write("catalog.json", CATALOG); s.write("video", VIDEO); s.write("audio", AUDIO);
  const p = await s.publish();
  await s.join(p.epoch);
  for (let i = 1n; i <= 22n; i++) {
    s.clock.jump(ms(2000));
    for (const [name, key] of [["catalog.json", CATALOG + i * 2000n], ["video", VIDEO + i * 2_000_000n]] as const) {
      if (i === 5n) s.lose(name, key);
      else {
        s.write(name, key);
        await s.reached(name, key);
      }
    }
    // A control's video walk does not end by itself, so a control waits each step for the catalog alone.
    await settle(control ? () => s.of(p.epoch, "catalog.json").length : undefined);
  }
  return { s, p };
}

test("L1 product: a steady feed with one lost group on the catalog and on video: 0 FETCH", { timeout: 60_000 }, async () => {
  const { s, p } = await lostGroup(false);
  await settle();
  // The loss was real: the reader held each group's header and lost its stream.
  for (const [track, group] of [["catalog.json", CATALOG + 10_000n], ["video", VIDEO + 10_000_000n]] as const)
    assert.ok(s.events.some((e) => e.kind === "group_ended" && e.track === track && e.group === group && e.cause === "transport"), `${track} lost`);
  report("L1 product: one lost group in 44 s, catalog and video", s.counts(p.epoch));
  // Bound 0: the pin asks for the gap below a lost group once the 30 s it waits for the live feed
  // are over. By then the mark is 30 s of groups higher, and the gap is below the read floor.
  assert.equal(fetches.length, NONE);
  // The loss rule leaves it alone: the feed delivered above the lost group, so nothing is replaced.
  assert.deepEqual(s.events.filter((e) => e.kind === "track_refreshed"), []);
  await s.close(); await p.bridge.retire();
});

test("L1 control: the same feed with no read floor: 3998 FETCHes for the two catalog gaps, and a video walk", { timeout: 90_000 }, async () => {
  const { s, p } = await lostGroup(true);
  const cat = s.of(p.epoch, "catalog.json");
  const video = s.of(p.epoch, "video");
  report("L1 control: one lost group in 44 s, catalog and video", s.counts(p.epoch));
  // The gap on each side of the lost group, 1999 keys each: 30 s on, the pin no longer waits for
  // the live feed to fill them and asks for every key. P5 loses its group at the publisher instead.
  assert.equal(cat.length, 2 * 1999);
  // The two walks run side by side, each newest first.
  const below = (top: bigint) => cat.filter((f) => f.group <= top && f.group > top - 1999n);
  assertDescends(below(CATALOG + 7999n), CATALOG + 7999n);
  assertDescends(below(CATALOG + 9999n), CATALOG + 9999n);
  // The video gaps are 2,000,000 keys each; the walk is cut off by the next clock step.
  assert.ok(video.length > 1000, `video ${video.length}`);
  for (const f of video) assert.ok(f.group > VIDEO + 6_000_000n && f.group < VIDEO + 10_000_000n && f.group !== VIDEO + 8_000_000n, `video ${f.group}`);
  await s.close(); await p.bridge.retire();
});

/** Audio windows: 120 ms of microsecond keys. Six groups 20 ms apart put five gaps inside it. */
const AUDIO_STEP = 20_000n;
const AUDIO_GAPS = 5;
/** FETCHes one gap may have out before the resuming group's first frame is authenticated (M1). */
const M1_PER_GAP = 16;

/** Audio every 20 ms, then 40 s of quiet. `next` is the key of the group that will end the quiet. */
async function quietAudioHeld(control: boolean, still = false, throttled = false) {
  const s = await call(undefined, control);
  stillClock = still;
  noTimers = throttled;
  s.write("catalog.json", CATALOG); s.write("video", VIDEO); s.write("audio", AUDIO);
  const p = await s.publish();
  await s.join(p.epoch);
  let key = AUDIO;
  for (let i = 0; i < AUDIO_GAPS; i++) {
    s.clock.jump(ms(20));
    s.write("audio", (key += AUDIO_STEP));
    await s.reached("audio", key);
  }
  await settle();
  assert.equal(fetches.length, 0, "a steady feed asks nothing");
  s.clock.jump(ms(40_000));
  await settle();
  assert.equal(fetches.length, 0, "nor does the quiet");
  return { s, p, last: key, next: key + 40_000_000n };
}
/** The same, and then the one audio group that ends the quiet, delivered. */
async function quietAudio(control: boolean, still = false) {
  const q = await quietAudioHeld(control, still);
  q.s.write("audio", q.next);
  await q.s.reached("audio", q.next);
  return q;
}
/** Every FETCH lies in a gap of the 120 ms window below `last`, the mark before the quiet. */
function assertInWindow(audio: Fetched[], last: bigint) {
  for (const f of audio) assert.ok(f.group >= last - 120_000n && f.group < last, `FETCH for ${f.group} is outside the window below ${last}`);
}
/** Counted at both ends: the reader sent what the publisher served, but for one in flight per gap. */
function assertSentIsServed() {
  assert.ok(sent >= fetches.length && sent <= fetches.length + AUDIO_GAPS, `reader sent ${sent}, publisher served ${fetches.length}`);
}
const refusals = () => fetches.filter((f) => f.outcome === "not found").length;
/** Refusals a control lets complete before it lets the track recover (M2, M3). */
const REFUSALS = 200;
/** Host time a product test keeps the first frame away. The code before the quiet rule sent over 1000 FETCHes in it. */
const HELD_MS = 500;

test("M1 product: audio quiet for 40 s, then resumed: 0 FETCH", { timeout: 60_000 }, async () => {
  const { s, p } = await quietAudio(false);
  await settle();
  report("M1 product: audio resumed after 40 s of quiet", { ...tally(s.of(p.epoch, "audio")), sentByReader: sent });
  // Bound 0. The gaps inside the audio window stay readable while audio flows, because C1 would
  // still accept a late group there. 10 s into the quiet (BRIDGE_LIMITS.quietFloorMs) the read
  // floor rose to the mark, so when the resuming group arrives the pin reads no gap below it.
  assert.equal(fetches.length, NONE);
  assert.equal(sent, NONE, "counted where the reader sends them");
  await s.close(); await p.bridge.retire();
});

test(`M1 control (no quiet rule): the gaps inside the 120 ms window are asked until the first frame is authenticated: at most ${AUDIO_GAPS * M1_PER_GAP} here`, { timeout: 60_000 }, async () => {
  const { s, p, last } = await quietAudio(false, true);
  await settle();
  const audio = s.of(p.epoch, "audio");
  report("M1 control (no quiet rule): audio resumed after 40 s of quiet", { ...tally(audio), sentByReader: sent });
  // One FETCH out per gap, from the arrival of the resuming group until its first frame is
  // authenticated and the floor moves above the gaps. Here that frame is not delayed, so the
  // count is small. It is not a ceiling: M2 and M3 delay or lose that frame.
  assert.ok(audio.length >= 1 && audio.length <= AUDIO_GAPS * M1_PER_GAP, `${audio.length} FETCHes`);
  assert.equal(fetches.length, audio.length, "no other track asked");
  assertSentIsServed();
  assertInWindow(audio, last);
  await s.close(); await p.bridge.retire();
});

test(`M2 product: audio resumes and the first frame of the resuming group is ${HELD_MS} ms late: 0 FETCH`, { timeout: 60_000 }, async () => {
  const { s, p, next } = await quietAudioHeld(false);
  let release!: () => void;
  heldFrames.set(next, new Promise((r) => (release = r)));
  s.write("audio", next);
  await until(() => headerAt(next), "the resuming group's header at the reader");
  await sleep(HELD_MS);
  const held = { served: fetches.length, sentByReader: sent };
  release();
  await s.reached("audio", next);
  await settle();
  report(`M2 product: first frame of the resuming group ${HELD_MS} ms late`, { whileHeld: held, ...tally(s.of(p.epoch, "audio")), sentByReader: sent });
  // Bound 0, however late the frame is: the floor was at the mark before the group arrived, so
  // no gap below the mark is read, and the 40 s above the mark are still owed by the live feed.
  assert.deepEqual(held, { served: NONE, sentByReader: NONE });
  assert.equal(fetches.length, NONE);
  assert.equal(sent, NONE);
  await s.close(); await p.bridge.retire();
});

test(`M2 product, timers throttled: the same with no bridge timer ever firing: 0 FETCH`, { timeout: 60_000 }, async () => {
  const { s, p, next } = await quietAudioHeld(false, false, true);
  let release!: () => void;
  heldFrames.set(next, new Promise((r) => (release = r)));
  s.write("audio", next);
  await until(() => headerAt(next), "the resuming group's header at the reader");
  await sleep(HELD_MS);
  const held = { served: fetches.length, sentByReader: sent };
  release();
  await s.reached("audio", next);
  await settle();
  report(`M2 product, timers throttled: first frame of the resuming group ${HELD_MS} ms late`, { whileHeld: held, ...tally(s.of(p.epoch, "audio")), sentByReader: sent });
  // Bound 0: the quiet rule is also applied when a group is taken, before the next receive, and
  // the pin asks its fills only on that receive.
  assert.deepEqual(held, { served: NONE, sentByReader: NONE });
  assert.equal(fetches.length, NONE);
  assert.equal(sent, NONE);
  await s.close(); await p.bridge.retire();
});

test(`M2 control (no quiet rule): the same, the frame held until ${REFUSALS} FETCHes were refused: the walk lasts as long as the frame is away`, { timeout: 60_000 }, async () => {
  const { s, p, last, next } = await quietAudioHeld(false, true);
  let release!: () => void;
  heldFrames.set(next, new Promise((r) => (release = r)));
  s.write("audio", next);
  await until(() => refusals() >= REFUSALS, `${REFUSALS} refusals`, 30_000);
  release();
  await s.reached("audio", next);
  await settle();
  const audio = s.of(p.epoch, "audio");
  report(`M2 control (no quiet rule): first frame held until ${REFUSALS} refusals`, { ...tally(audio), sentByReader: sent });
  assert.ok(audio.length >= REFUSALS, `${audio.length} FETCHes`);
  assertSentIsServed();
  assertInWindow(audio, last);
  await s.close(); await p.bridge.retire();
});

test(`M3 product: audio resumes with a group lost in transit, and the next one arrives ${HELD_MS} ms later: 0 FETCH`, { timeout: 60_000 }, async () => {
  const { s, p, next } = await quietAudioHeld(false);
  s.lose("audio", next);
  await until(() => s.events.some((e) => e.kind === "group_ended" && e.track === "audio" && e.group === next), "the resuming group lost");
  await sleep(HELD_MS);
  const lost = { served: fetches.length, sentByReader: sent };
  s.clock.jump(ms(20));
  s.write("audio", next + AUDIO_STEP);
  await s.reached("audio", next + AUDIO_STEP);
  await settle();
  report("M3 product: the resuming group lost, the next one delivered", { beforeRecovery: lost, ...tally(s.of(p.epoch, "audio")), sentByReader: sent });
  // Bound 0, for M2's reason. The gap between the mark and the lost group is still owed by the
  // live feed for 30 s, and the next group's first frame moves the floor above it.
  assert.deepEqual(lost, { served: NONE, sentByReader: NONE });
  assert.equal(fetches.length, NONE);
  assert.equal(sent, NONE);
  // The next group was delivered inside the loss rule's wait, so the subscription stays; a full
  // wait later it is still the same one.
  s.clock.jump(ms(BRIDGE_LIMITS.lossWaitMs + 200));
  await sleep(150);
  assert.deepEqual(s.refreshed("audio"), []);
  await s.close(); await p.bridge.retire();
});

test(`M3 control (no quiet rule): the same, recovery held until ${REFUSALS} FETCHes were refused`, { timeout: 60_000 }, async () => {
  const { s, p, last, next } = await quietAudioHeld(false, true);
  s.lose("audio", next);
  await until(() => refusals() >= REFUSALS, `${REFUSALS} refusals`, 30_000);
  s.clock.jump(ms(20));
  s.write("audio", next + AUDIO_STEP);
  await s.reached("audio", next + AUDIO_STEP);
  await settle();
  const audio = s.of(p.epoch, "audio");
  report(`M3 control (no quiet rule): the resuming group lost, recovery after ${REFUSALS} refusals`, { ...tally(audio), sentByReader: sent });
  assert.ok(audio.length >= REFUSALS, `${audio.length} FETCHes`);
  assertSentIsServed();
  assertInWindow(audio, last);
  await s.close(); await p.bridge.retire();
});

/** Keys between the mark and the group lost above it in M4. */
const TAIL_GAP = 2_000n;
const LOSS_WAIT = BRIDGE_LIMITS.lossWaitMs;

/**
 * Audio every 20 ms, then one more group `gap` keys on that is lost in transit, then silence.
 * `always`: the group is lost again each time it is sent. `throttled`: no bridge timer ever fires.
 */
async function lostTail(o: { still?: boolean; gap?: bigint; always?: boolean; throttled?: boolean } = {}) {
  const s = await call();
  stillClock = o.still ?? false;
  noTimers = o.throttled ?? false;
  s.write("catalog.json", CATALOG); s.write("video", VIDEO); s.write("audio", AUDIO);
  const p = await s.publish();
  await s.join(p.epoch);
  let key = AUDIO;
  for (let i = 0; i < AUDIO_GAPS; i++) {
    s.clock.jump(ms(20));
    s.write("audio", (key += AUDIO_STEP));
    await s.reached("audio", key);
  }
  s.clock.jump(ms(2));
  const lost = key + (o.gap ?? TAIL_GAP);
  if (o.always) resetAlways.add(lost);
  s.lose("audio", lost);
  await until(() => lostCount(s, lost) === 1, "the last group lost");
  await settle();
  assert.equal(fetches.length, 0, "the loss asks nothing at once");
  return { s, p, mark: key, lost };
}
type World = Awaited<ReturnType<typeof call>>;
/** How many wire subscriptions were sent group `key`. */
const sentTimes = (key: bigint) => [...arrived.values()].filter((keys) => keys.has(key)).length;
/** How many times audio group `key` ended with a stream error at the reader. */
const lostCount = (s: World, key: bigint) => s.events.filter((e) => e.kind === "group_ended" && e.track === "audio" && e.group === key).length;
const charged = (s: World, name: Name) => s.dec.policy.inspect().tracks.find((t) => t.name === name)?.resubs;

for (const gap of [TAIL_GAP, 2n * TAIL_GAP]) {
  test(`M4 product: the last group before a silence is lost in transit, ${gap - 1n} keys above the mark: the subscription is replaced ${LOSS_WAIT} ms later, uncharged: 0 FETCH`, { timeout: 90_000 }, async () => {
    const { s, p, mark, lost } = await lostTail({ gap });
    assert.deepEqual(s.mark("audio"), { group: mark, index: 0 });
    s.clock.jump(ms(LOSS_WAIT - 200));
    await sleep(100);
    assert.deepEqual(s.refreshed("audio"), [], "nothing is replaced short of the wait");
    s.clock.jump(ms(400));
    await until(() => s.refreshed("audio").length === 1, "the audio subscription replaced");
    // The successor starts at the oldest group again, so the publisher's cache is sent once
    // more, and this time the lost group arrives whole. It is not delivered: the bridge ended
    // its mirror group when it failed, and an ended mirror group is not opened again.
    await until(() => sentTimes(lost) === 2, "the lost group sent to the successor");
    await until(() => s.events.some((e) => e.kind === "frame_refused" && e.track === "audio" && e.group === lost), "the lost group read by the successor");
    s.clock.jump(ms(29_000 - LOSS_WAIT - 200));
    await settle();
    const at29 = { served: fetches.length, sentByReader: sent };
    s.clock.jump(ms(42_000));
    await settle();
    report(`M4 product: last group lost ${gap - 1n} keys above the mark, then 71 s of silence`, { at29s: at29, ...tally(s.of(p.epoch, "audio")), sentByReader: sent, refreshed: s.refreshed("audio").length });
    // Bound 0. Before the loss rule the pinned reader asked every key between the mark and the
    // lost group once the live feed's 30 s were over: 1999 FETCHes for this gap at 2 ms, 3999 at
    // 4 ms. Closing the subscription before then withdraws the gap with it.
    assert.deepEqual(at29, { served: NONE, sentByReader: NONE });
    assert.equal(fetches.length, NONE);
    assert.equal(sent, NONE, "counted where the reader sends them");
    assert.deepEqual(s.refreshed("audio"), [{ kind: "track_refreshed", track: "audio", group: lost }]);
    assert.deepEqual(s.failures("audio"), [], "a replacement by the loss rule is not a failure");
    assert.equal(charged(s, "audio"), 0, "and C1's budget is not charged");
    assert.deepEqual(s.mark("audio"), { group: mark, index: 0 });
    assert.deepEqual(s.events.filter((e) => e.kind === "frame_refused" && e.track === "audio" && e.group === lost).map((e) => (e as any).result), ["mirror_group"]);
    // The track goes on.
    s.write("audio", lost + 71_000_000n);
    await s.reached("audio", lost + 71_000_000n);
    await s.close(); await p.bridge.retire();
  });
}

test(`M4 product, the group is lost every time it is sent: at most one replacement per ${LOSS_WAIT} ms, 0 FETCH for 71 s`, { timeout: 90_000 }, async () => {
  const { s, p, mark, lost } = await lostTail({ always: true });
  const STEPS = 7;
  for (let i = 1; i <= STEPS; i++) {
    s.clock.jump(ms(LOSS_WAIT + 200));
    await sleep(150);
    await settle();
    assert.ok(s.refreshed("audio").length <= i, `${s.refreshed("audio").length} replacements after ${i} waits`);
  }
  const replaced = s.refreshed("audio").length;
  report("M4 product: the group lost every time it is sent, 71 s", { ...tally(s.of(p.epoch, "audio")), sentByReader: sent, refreshed: replaced, lostTimes: lostCount(s, lost) });
  assert.ok(replaced >= 1, "the first loss is answered");
  assert.equal(lostCount(s, lost), replaced + 1, "each successor was sent the group once and lost it");
  assert.equal(fetches.length, NONE);
  assert.equal(sent, NONE);
  assert.deepEqual(s.mark("audio"), { group: mark, index: 0 });
  assert.deepEqual(s.failures("audio"), []);
  assert.equal(charged(s, "audio"), 0);
  // The track is not harmed: once the group, or a later one, gets through, it plays.
  resetAlways.clear();
  s.write("audio", lost + 71_000_000n);
  await s.reached("audio", lost + 71_000_000n);
  await s.close(); await p.bridge.retire();
});

test(`M5 product: audio quiet for 40 s, the resuming group lost every time it is sent, then silence: the gap of 40 s of keys above the mark is never asked: 0 FETCH`, { timeout: 90_000 }, async () => {
  const { s, p, last, next } = await quietAudioHeld(false);
  resetAlways.add(next);
  s.write("audio", next);
  await until(() => lostCount(s, next) === 1, "the resuming group lost");
  for (let i = 0; i < 4; i++) {
    s.clock.jump(ms(LOSS_WAIT + 200));
    await sleep(150);
    await settle();
  }
  report("M5 product: resuming group lost after 40 s of quiet, then 41 s of silence", { ...tally(s.of(p.epoch, "audio")), sentByReader: sent, refreshed: s.refreshed("audio").length, keysInGap: String(next - last - 1n) });
  // Bound 0. The gap between the mark and the lost group holds 39,999,999 keys. Before the loss
  // rule the pinned reader walked it from the top once the live feed's 30 s were over.
  assert.equal(fetches.length, NONE);
  assert.equal(sent, NONE);
  assert.ok(s.refreshed("audio").length >= 1);
  assert.deepEqual(s.mark("audio"), { group: last, index: 0 });
  await s.close(); await p.bridge.retire();
});

test("M4 product, timers throttled: no bridge timer ever fires and a manifest group arrives: both rules are applied when it is taken: 0 FETCH at both ends", { timeout: 90_000 }, async () => {
  const { s, p, lost } = await lostTail({ throttled: true });
  s.clock.jump(ms(LOSS_WAIT + 200));
  await sleep(200);
  assert.deepEqual(s.refreshed("audio"), [], "no timer fired, so no rule was applied yet");
  // One tick of the publisher's refresh. The product's publisher writes one every second.
  const seen = s.applied();
  p.refresh();
  await until(() => s.applied() > seen, "the manifest group taken");
  await until(() => s.refreshed("audio").length === 1, "the audio subscription replaced");
  await until(() => sentTimes(lost) === 2, "the lost group sent to the successor");
  s.clock.jump(ms(71_000));
  await sleep(500);
  await settle();
  report("M4 product, timers throttled, one manifest group 10 s after the loss", { ...tally(s.of(p.epoch, "audio")), sentByReader: sent, refreshed: s.refreshed("audio").length });
  assert.equal(fetches.length, NONE, "counted where the publisher serves them");
  assert.equal(sent, NONE, "counted where the reader sends them");
  await s.close(); await p.bridge.retire();
});

test("M7 product, timers throttled: the next audio group arrives 15 s after the loss with its first frame held: the loss rule is applied when that group is taken, before the receive that would ask: 0 FETCH", { timeout: 90_000 }, async () => {
  const { s, p, mark, lost } = await lostTail({ throttled: true, always: true });
  s.clock.jump(ms(15_000));
  await sleep(100);
  assert.deepEqual(s.refreshed("audio"), [], "no timer fired");
  const next = lost + 15_000_000n;
  heldFrames.set(next, new Promise(() => {}));
  s.write("audio", next);
  await until(() => s.refreshed("audio").length === 1, "the audio subscription replaced when the group was taken");
  await until(() => sentTimes(next) === 2, "the group sent to the successor");
  // Past the 30 s after which the first subscription's reader would have asked the gap above the
  // mark: the group that ended the silence has not failed, so that gap was not stale, and no
  // frame of it was authenticated, so no floor had moved.
  s.clock.jump(ms(20_000));
  await sleep(500);
  await settle();
  report("M7 product, timers throttled: a group with a held first frame 15 s after the loss", { ...tally(s.of(p.epoch, "audio")), sentByReader: sent, refreshed: s.refreshed("audio").length });
  assert.equal(fetches.length, NONE);
  assert.equal(sent, NONE);
  assert.deepEqual(s.mark("audio"), { group: mark, index: 0 });
  await s.close(); await p.bridge.retire();
});

/** Audio every 20 ms up to the returned key, every group delivered, nothing lost yet. */
async function steadyAudio() {
  const s = await call();
  s.write("catalog.json", CATALOG); s.write("video", VIDEO); s.write("audio", AUDIO);
  const p = await s.publish();
  await s.join(p.epoch);
  let key = AUDIO;
  for (let i = 0; i < AUDIO_GAPS; i++) {
    s.clock.jump(ms(20));
    s.write("audio", (key += AUDIO_STEP));
    await s.reached("audio", key);
  }
  s.clock.jump(ms(2));
  return { s, p, key };
}
/** Keeps the frames of group `key` back at the reader until the returned function is called. */
const hold = (key: bigint) => {
  let release!: () => void;
  heldFrames.set(key, new Promise((r) => (release = r)));
  return release;
};

const LOSS_MAX = BRIDGE_LIMITS.lossMaxMs;
const refreshedOnce = (s: World, key: bigint) => assert.deepEqual(s.refreshed("audio"), [{ kind: "track_refreshed", track: "audio", group: key }]);
/** 71 s after the loss, well past the 30 s after which the pinned reader asks: nothing was. */
async function noneAsked(s: World, sinceLossMs: number) {
  s.clock.jump(ms(71_000 - sinceLossMs));
  await sleep(150);
  await settle();
  assert.equal(fetches.length, NONE);
  assert.equal(sent, NONE, "counted where the reader sends them");
  assert.deepEqual(s.failures("audio"), [], "a replacement by the loss rule is not a failure");
  assert.equal(charged(s, "audio"), 0, "and C1's budget is not charged");
}

test(`M8 product: a group below the lost one is delivered 9.1 s after the loss: the subscription is not replaced 1 s later but ${LOSS_WAIT} ms after that delivery: 0 FETCH`, { timeout: 90_000 }, async () => {
  const { s, p, key } = await steadyAudio();
  const low = key + AUDIO_STEP, lost = low + AUDIO_STEP;
  const release = hold(low);
  s.write("audio", low);
  await until(() => headerAt(low), "the lower group's header at the reader");
  s.lose("audio", lost);
  await until(() => lostCount(s, lost) === 1, "the group above it lost");
  s.clock.jump(ms(9_100));
  await sleep(100);
  assert.deepEqual(s.refreshed("audio"), []);
  release();
  await s.reached("audio", low);
  // 10.2 s after the loss, 1.1 s after the delivery (review 2026-12-27, P2: replaced here before).
  s.clock.jump(ms(1_100));
  await sleep(150);
  assert.deepEqual(s.refreshed("audio"), [], "not replaced one second after a frame was delivered");
  s.clock.jump(ms(LOSS_WAIT - 1_100 - 300));
  await sleep(150);
  assert.deepEqual(s.refreshed("audio"), [], `nor short of ${LOSS_WAIT} ms after it`);
  s.clock.jump(ms(600));
  await until(() => s.refreshed("audio").length === 1, "the audio subscription replaced");
  refreshedOnce(s, lost);
  assert.deepEqual(s.mark("audio"), { group: low, index: 0 });
  await noneAsked(s, 9_100 + LOSS_WAIT + 300);
  refreshedOnce(s, lost);
  await s.close(); await p.bridge.retire();
});

test(`M9 product: frames below a loss keep being delivered, and a second group is lost 9 s after the first: the subscription is replaced ${LOSS_MAX} ms after the first loss whatever was delivered since: 0 FETCH`, { timeout: 90_000 }, async () => {
  const { s, p, key } = await steadyAudio();
  const low = [key + AUDIO_STEP, key + 2n * AUDIO_STEP], first = key + 3n * AUDIO_STEP, second = key + 4n * AUDIO_STEP;
  const release = low.map(hold);
  for (const k of low) s.write("audio", k);
  await until(() => low.every(headerAt), "the lower groups' headers at the reader");
  s.lose("audio", first);
  await until(() => lostCount(s, first) === 1, "the first group lost");
  s.clock.jump(ms(9_000));
  await sleep(100);
  s.lose("audio", second);
  await until(() => lostCount(s, second) === 1, "the second group lost");
  s.clock.jump(ms(500));
  release[0]!();
  await s.reached("audio", low[0]!);
  s.clock.jump(ms(8_500));
  await sleep(100);
  assert.deepEqual(s.refreshed("audio"), [], `18 s: the delivery at 9.5 s put the ${LOSS_WAIT} ms off`);
  release[1]!();
  await s.reached("audio", low[1]!);
  s.clock.jump(ms(LOSS_MAX - 18_000 - 200));
  await sleep(150);
  assert.deepEqual(s.refreshed("audio"), [], `nothing is replaced short of ${LOSS_MAX} ms`);
  // A frame was delivered 2 s ago. The pinned reader asks the gaps below the first lost group
  // 30 s after it arrived, whatever was delivered below it, so the wait is not put off again.
  s.clock.jump(ms(400));
  await until(() => s.refreshed("audio").length === 1, `the audio subscription replaced ${LOSS_MAX} ms after the first loss`);
  refreshedOnce(s, second);
  await noneAsked(s, LOSS_MAX + 200);
  refreshedOnce(s, second);
  assert.deepEqual(s.mark("audio"), { group: low[1]!, index: 0 });
  await s.close(); await p.bridge.retire();
});

test(`M10 product: two groups lost 9 s apart, the higher one second, nothing delivered: one replacement, ${LOSS_WAIT} ms after the first loss, naming the higher group: 0 FETCH`, { timeout: 90_000 }, async () => {
  const { s, p, key } = await steadyAudio();
  const first = key + TAIL_GAP, second = first + TAIL_GAP;
  s.lose("audio", first);
  await until(() => lostCount(s, first) === 1, "the first group lost");
  s.clock.jump(ms(9_000));
  await sleep(100);
  s.lose("audio", second);
  await until(() => lostCount(s, second) === 1, "the second group lost");
  s.clock.jump(ms(LOSS_WAIT - 9_000 - 200));
  await sleep(150);
  assert.deepEqual(s.refreshed("audio"), [], "nothing is replaced short of the wait");
  // 1.2 s after the second loss: the wait runs from the earliest loss not yet passed, because the
  // gap below that one is the first the pinned reader would ask.
  s.clock.jump(ms(400));
  await until(() => s.refreshed("audio").length === 1, "the audio subscription replaced, counted from the first loss");
  refreshedOnce(s, second);
  await noneAsked(s, LOSS_WAIT + 200);
  refreshedOnce(s, second);
  assert.deepEqual(s.mark("audio"), { group: key, index: 0 });
  await s.close(); await p.bridge.retire();
});

test(`M11 product: two groups lost, the lower one's failure reported last, then a group between them delivered: the higher loss is still on record and the subscription is replaced ${LOSS_WAIT} ms after that delivery: 0 FETCH`, { timeout: 90_000 }, async () => {
  const { s, p, key } = await steadyAudio();
  const lower = key + AUDIO_STEP, between = lower + AUDIO_STEP, higher = between + AUDIO_STEP;
  let fail!: () => void;
  stalledGroups.set(lower, new Promise((r) => (fail = r)));
  s.write("audio", lower);
  await until(() => headerAt(lower), "the lower group's header at the reader");
  // The group between them is sent in order and delayed whole in transit, header included.
  let arrive!: () => void;
  lateGroups.set(between, new Promise((r) => (arrive = r)));
  s.write("audio", between);
  s.lose("audio", higher);
  await until(() => lostCount(s, higher) === 1, "the higher group lost");
  s.clock.jump(ms(3_000));
  await sleep(100);
  fail();
  await until(() => lostCount(s, lower) === 1, "the lower group lost, 3 s after the higher one");
  s.clock.jump(ms(1_000));
  arrive();
  await s.reached("audio", between);
  assert.deepEqual(s.mark("audio"), { group: between, index: 0 }, "the mark is past the lower loss and short of the higher");
  s.clock.jump(ms(LOSS_WAIT - 200));
  await sleep(150);
  assert.deepEqual(s.refreshed("audio"), [], "nothing is replaced short of the wait after the delivery");
  s.clock.jump(ms(400));
  await until(() => s.refreshed("audio").length === 1, "the audio subscription replaced for the higher loss");
  refreshedOnce(s, higher);
  await noneAsked(s, 4_000 + LOSS_WAIT + 200);
  refreshedOnce(s, higher);
  assert.deepEqual(s.mark("audio"), { group: between, index: 0 });
  await s.close(); await p.bridge.retire();
});

test("M12 product: a group above the loss is still arriving when the subscription is replaced: it is cancelled with it, sent again to the successor from the publisher's cache, and plays: 0 FETCH", { timeout: 90_000 }, async () => {
  const { s, p, key } = await steadyAudio();
  const lost = key + AUDIO_STEP, good = lost + AUDIO_STEP;
  s.lose("audio", lost);
  await until(() => lostCount(s, lost) === 1, "the group lost");
  s.clock.jump(ms(5_000));
  await sleep(100);
  const release = hold(good);
  s.write("audio", good);
  await until(() => headerAt(good), "the next group's header at the reader");
  s.clock.jump(ms(LOSS_WAIT - 5_000 - 200));
  await sleep(150);
  assert.deepEqual(s.refreshed("audio"), [], "nothing is replaced short of the wait");
  s.clock.jump(ms(400));
  await until(() => s.refreshed("audio").length === 1, "the audio subscription replaced with the group above the loss still held");
  assert.deepEqual(s.mark("audio"), { group: key, index: 0 }, "no frame of it was delivered on the subscription that was closed");
  await until(() => sentTimes(good) === 2, "the group sent to the successor");
  release();
  // The group the bridge closed itself is not ended on the mirror, so the second copy is delivered.
  // The lost one was ended there when it failed, and its second copy is refused (M4).
  await s.reached("audio", good);
  refreshedOnce(s, lost);
  await noneAsked(s, LOSS_WAIT + 200);
  refreshedOnce(s, lost);
  assert.deepEqual(s.mark("audio"), { group: good, index: 0 });
  await s.close(); await p.bridge.retire();
});

test("M4 control, known gap (timers throttled and no group of any track): neither rule is applied, and the pinned reader walks above the mark and below it", { timeout: 90_000 }, async () => {
  const { s, p, mark, lost } = await lostTail({ throttled: true });
  s.clock.jump(ms(71_000));
  const audio = () => s.of(p.epoch, "audio");
  await until(() => audio().some((f) => f.group < mark) && audio().some((f) => f.group > mark), "a FETCH on each side of the mark", 30_000);
  await sleep(500);
  const got = audio();
  const above = got.filter((f) => f.group > mark).length;
  report("M4 control, known gap: timers throttled, no manifest group, 71 s (stopped by closing)", { ...tally(got), above, below: got.length - above, sentByReader: sent, servedByPublisher: fetches.length });
  // What is left open: a page on which no timer fires, and to which no group of the track and no
  // manifest group comes, for 20 s after a rule fell due. The count is what this fixture sent
  // before the test closed it. Nothing in the reader limits it but the keys of the gaps.
  assert.equal(fetches.length, got.length, "no other track asked");
  for (const f of got) assert.ok(f.group > mark - 120_000n && f.group < lost && f.group !== mark, `FETCH for ${f.group}`);
  // Counted at both ends: one request may be out per gap, five below the mark and one above.
  assert.ok(sent >= fetches.length && sent <= fetches.length + AUDIO_GAPS + 1, `reader sent ${sent}, publisher served ${fetches.length}`);
  await s.close(); await p.bridge.retire();
});

test("M4 control (no quiet rule, no loss rule): the same loss walks the gap above the mark and the gaps below it", { timeout: 90_000 }, async () => {
  const { s, p, mark } = await lostTail({ still: true });
  s.clock.jump(ms(71_000));
  await until(() => s.of(p.epoch, "audio").some((f) => f.group < mark), "a FETCH below the mark", 30_000);
  report("M4 control (bridge clock still): last group lost, then 71 s of silence (stopped by closing)", tally(s.of(p.epoch, "audio")));
  await s.close(); await p.bridge.retire();
});

test(`M6 product: a group above the mark stalls for 40 s and then fails: the loss rule is applied when the failure is reported, not ${LOSS_WAIT} ms after it`, { timeout: 90_000 }, async () => {
  const s = await call();
  s.write("catalog.json", CATALOG); s.write("video", VIDEO); s.write("audio", AUDIO);
  const p = await s.publish();
  await s.join(p.epoch);
  let key = AUDIO;
  for (let i = 0; i < AUDIO_GAPS; i++) {
    s.clock.jump(ms(20));
    s.write("audio", (key += AUDIO_STEP));
    await s.reached("audio", key);
  }
  s.clock.jump(ms(2));
  const stalled = key + TAIL_GAP;
  let fail!: () => void;
  stalledGroups.set(stalled, new Promise((r) => (fail = r)));
  s.write("audio", stalled);
  await until(() => headerAt(stalled), "the stalled group's header at the reader");
  s.clock.jump(ms(40_000));
  await settle();
  // A group that has not failed is an arrival: the gap below it went stale with it.
  assert.equal(fetches.length, NONE, "a stalled group asks nothing");
  assert.deepEqual(s.refreshed("audio"), []);
  fail();
  await until(() => s.refreshed("audio").length === 1, "the audio subscription replaced");
  await settle();
  const audio = s.of(p.epoch, "audio");
  report("M6 product: a group stalled 40 s, then failed", { ...tally(audio), sentByReader: sent });
  // The gap is 40 s old when the group fails, so the pinned reader may ask at once. The rule runs
  // in the step that reports the failure. What can be sent before it is one request, the one
  // the pinned reader has out for the gap: it sends the next only after an answer.
  assert.ok(sent <= 1, `reader sent ${sent}`);
  assert.ok(fetches.length <= 1, `publisher served ${fetches.length}`);
  for (const f of audio) assert.ok(f.group > key && f.group < stalled, `FETCH for ${f.group}`);
  assert.deepEqual(s.failures("audio"), []);
  await s.close(); await p.bridge.retire();
});

test("M1 control: the same with no read floor: every gap is walked", { timeout: 90_000 }, async () => {
  const { s, p } = await quietAudio(true);
  await until(() => s.of(p.epoch, "audio").length > 20 * AUDIO_GAPS * M1_PER_GAP, "walks", 30_000);
  s.clock.jump(ms(MAX_AGE_MS));
  await settle();
  report("M1 control: audio resumed after 40 s of quiet (stopped by a clock jump)", tally(s.of(p.epoch, "audio")));
  await s.close(); await p.bridge.retire();
});

/**
 * An authentication failure in video group V1 after its frame 0, then a resubscription whose
 * SUBSCRIBE_START is held until its first group arrived, with a newer group V2 already published.
 */
async function resubscribe(control: boolean) {
  const s = await call(undefined, control);
  const V1 = VIDEO + 1_000_000n;
  // Inside V1's 120 ms window: C1 goes on accepting V1's frames once V2 is the mark.
  const V2 = V1 + 100_000n;
  s.write("catalog.json", CATALOG); s.write("video", VIDEO); s.write("audio", AUDIO);
  const p = await s.publish();
  // Corrupt exactly one transport index on the video track, once (as B05).
  const physical = await s.physical(p.epoch, "video");
  let corrupt = 1;
  s.setEdit((remote) => editTrack(remote, () => physical, (f) => (f && f.index === 1 && corrupt-- > 0 ? { ...f, index: 7 } : f)));
  await s.join(p.epoch);
  const mirror = s.subLocal.follow(Path.from("mirror/alice"));
  await until(() => mirror.active.peek() !== undefined, "mirror announced");
  const video = mirror.active.peek()!.track("video").subscribe(PRODUCT);
  const hold = gate();
  s.clock.jump(ms(1000));
  s.write("video", V1, 3);
  await until(() => s.events.some((e) => e.kind === "track_failed" && e.track === "video"), "video authentication failure");
  assert.deepEqual(s.events.find((e) => e.kind === "track_failed"), { kind: "track_failed", track: "video", error: "Failure:authentication", action: "resubscribe" });
  // A control reads at once, so its mark has already moved on.
  if (!control) assert.deepEqual(s.mark("video"), { group: V1, index: 0 });
  s.clock.jump(ms(100));
  s.write("video", V2);
  await until(() => beat.size >= 1, "a group of the new subscription reached the reader with its START held");
  await sleep(40);
  return { s, p, hold, video, mirror, V1, V2 };
}

test("R1 product: resubscription with its first group before SUBSCRIBE_START and a newer group cached: 0 FETCH, and the equal group resumes", { timeout: 60_000 }, async () => {
  const { s, p, hold, video, mirror, V1, V2 } = await resubscribe(false);
  assert.deepEqual(s.mark("video"), { group: V1, index: 0 }, "nothing is read before START");
  hold.release();
  await s.reached("video", V2);
  await settle();
  report("R1 product: resubscription, START late, newer group cached", s.counts(p.epoch));
  // Bound 0, for the reason J2 gives. The oldest start is kept, so the equal group is still read.
  assert.equal(fetches.length, NONE);
  const got = (await readFrames(video, 5)).sort();
  assert.deepEqual(got, [`video:${VIDEO}:0`, `video:${V1}:0`, `video:${V1}:1`, `video:${V1}:2`, `video:${V2}:0`]);
  assert.ok(s.events.some((e) => e.kind === "frame_refused" && e.track === "video" && e.result === "duplicate"), "the equal group was offered again from frame 0");
  // The saved floor. The replacement starts at the oldest group again, and the publisher still
  // caches the first video group, 1 s below the mark. The replacement sets its floor to the mark
  // less the window before its first receive, so that group is never taken; taken, C1 would
  // refuse it as too_old.
  const replacement = trace.filter((t) => t.track === "video" && t.id === Math.max(...trace.filter((x) => x.track === "video").map((x) => x.id)));
  assert.deepEqual(replacement.slice(0, 2), [
    { id: replacement[0]!.id, track: "video", what: "floor", group: V1 - 120_000n },
    { id: replacement[0]!.id, track: "video", what: "recv", group: undefined },
  ], "the saved floor is set before the first receive");
  assert.ok(VIDEO < V1 - 120_000n);
  assert.deepEqual(s.events.filter((e) => e.kind === "frame_refused" && e.track === "video" && e.result !== "duplicate"), [], "a cached group below the saved floor was read again");
  video.close(); mirror.close();
  await s.close(); await p.bridge.retire();
});

test("R1 control: the same resubscription read before SUBSCRIBE_START: a walk below its first group", { timeout: 90_000 }, async () => {
  const { s, p, hold, video, mirror } = await resubscribe(true);
  await until(() => s.of(p.epoch, "video").length > 1000, "walk", 30_000);
  hold.release();
  s.clock.jump(ms(MAX_AGE_MS));
  await settle();
  report("R1 control: resubscription, START late (stopped by a clock jump)", s.counts(p.epoch));
  video.close(); mirror.close();
  await s.close(); await p.bridge.retire();
});

// ---------------------------------------------------------------- a backlog behind a late START

/** Whole audio groups at the reader while its SUBSCRIBE_START is held: more than the reader cap. */
const BACKLOG = GROUP_READERS_PER_TRACK + 23;

/** Join with every track START held, then audio groups 20 ms apart until `BACKLOG` are at the reader. */
async function backlog(control: boolean) {
  const s = await call();
  unpaced = control;
  s.write("catalog.json", CATALOG); s.write("video", VIDEO); s.write("audio", AUDIO);
  const p = await s.publish();
  const hold = await s.startsHeld(p.epoch);
  let key = AUDIO;
  const keys = [key];
  for (let i = 1; i < BACKLOG; i++) {
    s.clock.jump(ms(20));
    const k = (key += AUDIO_STEP);
    s.write("audio", k);
    keys.push(k);
    await until(() => headerAt(k), `audio ${k} at the reader`);
  }
  await sleep(40);
  return { s, p, hold, keys, last: key };
}

test(`S1 product: SUBSCRIBE_START arrives after ${BACKLOG} whole audio groups: every one plays, audio goes on, no cap failure, 0 FETCH`, { timeout: 60_000 }, async () => {
  const { s, p, hold, keys, last } = await backlog(false);
  const mirror = await s.mirrored("audio");
  assert.equal(s.mark("audio"), undefined, "nothing is read before START");
  hold.release();
  await s.reached("audio", last);
  // Fresh audio after the backlog.
  s.clock.jump(ms(20));
  const fresh = last + AUDIO_STEP;
  s.write("audio", fresh);
  await s.reached("audio", fresh);
  await until(() => mirror.got.size >= BACKLOG + 1, "every audio frame at the local mirror");
  await settle();
  report(`S1 product: START after ${BACKLOG} audio groups`, { mirrored: mirror.got.size, failures: s.failures("audio").length, fetches: fetches.length, sentByReader: sent });
  assert.deepEqual([...mirror.got].sort(), [...keys, fresh].map((k) => `audio:${k}:0`).sort(), "every buffered group and the fresh one reached the mirror");
  assert.deepEqual(s.events.filter((e) => e.kind === "track_failed" || e.kind === "track_refused" || e.kind === "frame_refused" || e.kind === "group_ended"), []);
  assert.equal(fetches.length, NONE);
  assert.equal(sent, NONE);
  mirror.close();
  await s.close(); await p.bridge.retire();
});

test(`S1 control: the same backlog taken without waiting for room under the cap of ${GROUP_READERS_PER_TRACK}: the track fails at the cap and audio stops`, { timeout: 60_000 }, async () => {
  const { s, p, hold, last } = await backlog(true);
  hold.release();
  await until(() => s.failures("audio").some((e) => e.error === "Refused:cap"), "a cap failure");
  await sleep(400);
  const failures = s.failures("audio");
  report(`S1 control: START after ${BACKLOG} audio groups, no pacing`, { capFailures: failures.filter((e) => e.error === "Refused:cap").length, actions: [...new Set(failures.map((e) => e.action))], mark: String(s.mark("audio")?.group), last: String(last) });
  assert.ok((s.mark("audio")?.group ?? 0n) < last, "audio did not reach the newest group");
  await s.close(); await p.bridge.retire();
});

test(`S2 product: ${GROUP_READERS_PER_TRACK} audio groups that never deliver a frame fill the cap: nothing fails, and closing settles every task`, { timeout: 60_000 }, async () => {
  const s = await call();
  s.write("catalog.json", CATALOG); s.write("video", VIDEO); s.write("audio", AUDIO);
  const p = await s.publish();
  await s.join(p.epoch);
  let release!: () => void;
  const never = new Promise<void>((r) => (release = r));
  let key = AUDIO;
  for (let i = 0; i < GROUP_READERS_PER_TRACK + 3; i++) {
    s.clock.jump(ms(20));
    const k = (key += AUDIO_STEP);
    if (i < GROUP_READERS_PER_TRACK) heldFrames.set(k, never);
    s.write("audio", k);
    await until(() => headerAt(k), `audio ${k} at the reader`);
  }
  await sleep(100);
  report("S2 product: stuck readers at the cap", { failures: s.failures("audio").length, mark: String(s.mark("audio")?.group), tasks: s.dec.load.tasks });
  assert.deepEqual(s.failures("audio"), [], "waiting for room is not a failure");
  assert.deepEqual(s.mark("audio"), { group: AUDIO, index: 0 }, "the whole groups behind the stuck ones wait in the pin");
  const settled = await s.dec.close();
  release();
  assert.equal(settled, true, "close cancelled the wait for room and every stuck read");
  assert.equal(s.dec.load.tasks, 0);
  await s.close(); await p.bridge.retire();
});

test(`S3 product: the same stuck readers are released when the pin gives their groups up, 30 s after a newer group arrived: nothing fails and audio goes on`, { timeout: 60_000 }, async () => {
  const s = await call();
  s.write("catalog.json", CATALOG); s.write("video", VIDEO); s.write("audio", AUDIO);
  const p = await s.publish();
  await s.join(p.epoch);
  let release!: () => void;
  const never = new Promise<void>((r) => (release = r));
  let key = AUDIO;
  for (let i = 0; i < GROUP_READERS_PER_TRACK + 3; i++) {
    s.clock.jump(ms(20));
    const k = (key += AUDIO_STEP);
    if (i < GROUP_READERS_PER_TRACK) heldFrames.set(k, never);
    s.write("audio", k);
    await until(() => headerAt(k), `audio ${k} at the reader`);
  }
  await sleep(100);
  assert.deepEqual(s.mark("audio"), { group: AUDIO, index: 0 });
  const mirror = await s.mirrored("audio");
  const ended = () => s.events.filter((e) => e.kind === "group_ended" && e.track === "audio").length;
  s.clock.jump(ms(MAX_AGE_MS + 500));
  await until(() => ended() === GROUP_READERS_PER_TRACK, "every stuck group ended");
  // The newest whole group was waiting in the pin behind them.
  await s.reached("audio", key);
  s.clock.jump(ms(20));
  s.write("audio", key + AUDIO_STEP);
  await s.reached("audio", key + AUDIO_STEP);
  await until(() => mirror.got.has(`audio:${key + AUDIO_STEP}:0`), "the fresh group at the mirror");
  await settle();
  const whole = [key - 2n * AUDIO_STEP, key - AUDIO_STEP, key];
  const played = whole.filter((k) => mirror.got.has(`audio:${k}:0`));
  report("S3 product: stuck readers released by the pin", { ended: ended(), failures: s.failures("audio").length, fetches: fetches.length, wholeGroupsBehindThem: whole.map(String), ofThoseAtTheMirror: played.map(String) });
  assert.deepEqual(s.failures("audio"), []);
  assert.equal(fetches.length, NONE);
  // Not every group plays. Three whole groups waited behind the stuck ones for 30.5 s. The two
  // older ones had a successor that arrived a whole budget before they could be taken, so the
  // pinned reader skipped them as stale; only the newest was delivered.
  assert.deepEqual(played, [key], "of the three whole groups that waited, the newest alone reached the mirror");
  assert.deepEqual(s.refreshed("audio"), [], "a group the cache let go of is not a loss for the loss rule");
  mirror.close();
  release();
  await s.close(); await p.bridge.retire();
});

// ---------------------------------------------------------------- what the quiet rule keeps and gives up

test("W1 product: while audio flows a group that arrives after its successors, inside the 120 ms window, is delivered, however long the call; once the quiet rule was applied (here by its timer, after BRIDGE_LIMITS.quietFloorMs of quiet) a group below the mark is no longer read", { timeout: 60_000 }, async () => {
  const s = await call();
  s.write("catalog.json", CATALOG); s.write("video", VIDEO); s.write("audio", AUDIO);
  const p = await s.publish();
  await s.join(p.epoch);
  const mirror = await s.mirrored("audio");
  // Well past quietFloorMs since admission, and audio flows again.
  s.clock.jump(ms(BRIDGE_LIMITS.quietFloorMs + 1000));
  const K = AUDIO + 11_000_000n;
  const at = (n: bigint) => K + n * 1000n;
  const releases: Record<string, () => void> = {};
  s.write("audio", at(0n));
  await s.reached("audio", at(0n));
  // Two groups the publisher sends in order and the network holds back.
  for (const n of [20n, 30n]) {
    lateGroups.set(at(n), new Promise((r) => (releases[String(n)] = r)));
    s.clock.jump(ms(10));
    s.write("audio", at(n));
  }
  for (const n of [40n, 60n]) {
    s.clock.jump(ms(10));
    s.write("audio", at(n));
    await s.reached("audio", at(n));
  }
  // The first arrives now, 40 ms of keys below the mark: inside the window, so it plays.
  releases["20"]!();
  await until(() => mirror.got.has(`audio:${at(20n)}:0`), "the late group inside the window at the mirror");
  // Then quiet. The second arrives after quietFloorMs: below the mark, so it is not read at all.
  s.clock.jump(ms(BRIDGE_LIMITS.quietFloorMs + 10));
  await sleep(50);
  releases["30"]!();
  await until(() => headerAt(at(30n)), "the second late group at the reader");
  await settle();
  await sleep(200);
  report("W1 product: late groups inside the window", { mirrored: [...mirror.got].sort() });
  assert.ok(!mirror.got.has(`audio:${at(30n)}:0`), "a group below the mark was read after the quiet");
  assert.deepEqual(s.events.filter((e) => e.kind === "frame_refused" && e.track === "audio"), [], "it is not read, so C1 never sees it");
  assert.deepEqual(s.mark("audio"), { group: at(60n), index: 0 });
  // The track itself goes on.
  s.write("audio", at(80n));
  await s.reached("audio", at(80n));
  assert.equal(fetches.length, NONE);
  mirror.close();
  await s.close(); await p.bridge.retire();
});

/**
 * W1 up to the quiet: audio flows, two groups are held back by the network, the first of them is
 * delivered late inside the window, and then nothing is delivered for quietFloorMs + 10 ms. From
 * the quiet on no bridge timer fires. The second late group, 30 ms of keys below the mark, is
 * still held; `release` lets it reach the reader.
 */
async function quietWithLateGroup() {
  const s = await call();
  s.write("catalog.json", CATALOG); s.write("video", VIDEO); s.write("audio", AUDIO);
  const p = await s.publish();
  await s.join(p.epoch);
  const mirror = await s.mirrored("audio");
  s.clock.jump(ms(BRIDGE_LIMITS.quietFloorMs + 1000));
  const K = AUDIO + 11_000_000n;
  const at = (n: bigint) => K + n * 1000n;
  const releases: Record<string, () => void> = {};
  s.write("audio", at(0n));
  await s.reached("audio", at(0n));
  for (const n of [20n, 30n]) {
    lateGroups.set(at(n), new Promise((r) => (releases[String(n)] = r)));
    s.clock.jump(ms(10));
    s.write("audio", at(n));
  }
  for (const n of [40n, 60n]) {
    s.clock.jump(ms(10));
    s.write("audio", at(n));
    await s.reached("audio", at(n));
  }
  releases["20"]!();
  await until(() => mirror.got.has(`audio:${at(20n)}:0`), "the late group inside the window at the mirror");
  // Let the bridge's timer for this subscription run once more, then stop every bridge timer.
  await sleep(50);
  noTimers = true;
  s.clock.jump(ms(BRIDGE_LIMITS.quietFloorMs + 10));
  await sleep(50);
  return { s, p, mirror, late: at(30n), mark: at(60n), release: releases["30"]! };
}

test("W1 product, timers throttled: the quiet rule takes effect at a check, not at a deadline: with no timer firing and no group taken since, a group below the mark that arrives after quietFloorMs of quiet is still handed over and plays", { timeout: 60_000 }, async () => {
  const { s, p, mirror, late, mark, release } = await quietWithLateGroup();
  release();
  await until(() => mirror.got.has(`audio:${late}:0`), "the late group at the mirror");
  await settle();
  report("W1 product, timers throttled: a late group 10.01 s into the quiet", { mirrored: [...mirror.got].sort() });
  // The receive that was pending when the group arrived hands it over before any check runs.
  // C1 accepts it: it is inside the window. Nothing is asked for it.
  assert.deepEqual(s.mark("audio"), { group: mark, index: 0 });
  assert.deepEqual(s.events.filter((e) => e.kind === "frame_refused" && e.track === "audio"), []);
  assert.equal(fetches.length, NONE);
  mirror.close();
  await s.close(); await p.bridge.retire();
});

test("W1 product, timers throttled, a manifest group taken first: the quiet rule is applied on it, and the late group below the mark is not read", { timeout: 60_000 }, async () => {
  const { s, p, mirror, late, mark, release } = await quietWithLateGroup();
  const seen = s.applied();
  p.refresh();
  await until(() => s.applied() > seen, "the manifest group taken");
  release();
  await until(() => headerAt(late), "the late group at the reader");
  await settle();
  await sleep(200);
  report("W1 product, timers throttled, a manifest group before the late group", { mirrored: [...mirror.got].sort() });
  assert.ok(!mirror.got.has(`audio:${late}:0`), "a group below the mark was read after the rule was applied");
  assert.deepEqual(s.events.filter((e) => e.kind === "frame_refused" && e.track === "audio"), [], "it is not read, so C1 never sees it");
  assert.deepEqual(s.mark("audio"), { group: mark, index: 0 });
  assert.equal(fetches.length, NONE);
  mirror.close();
  await s.close(); await p.bridge.retire();
});

// ---------------------------------------------------------------- a SUBSCRIBE_START that never comes

test("T1 product: groups arrive and SUBSCRIBE_START does not: after BRIDGE_LIMITS.startWaitMs each subscription fails once and its replacement plays; a track with no group is not timed; 0 FETCH", { timeout: 60_000 }, async () => {
  const s = await call();
  // No audio group yet: its START may rightly wait.
  s.write("catalog.json", CATALOG); s.write("video", VIDEO);
  const p = await s.publish();
  beat.clear();
  const hold = gate();
  s.dec.announce(`alice/${String(await s.c.path("call"))}/${p.epoch}`);
  await until(() => beat.size >= 1, "the manifest group reached the reader with its START held");
  await sleep(40);
  hold.cycle();
  await until(() => beat.size >= 3, "the catalog and video groups reached the reader with their STARTs held");
  await sleep(40);
  const failed = () => s.events.filter((e) => e.kind === "track_failed");
  s.clock.jump(ms(BRIDGE_LIMITS.startWaitMs - 200));
  await sleep(100);
  assert.deepEqual(failed(), [], "nothing fails short of the deadline");
  s.clock.jump(ms(400));
  await until(() => failed().length >= 2, "the two subscriptions with a group failed");
  await sleep(100);
  assert.deepEqual(
    failed().map((e) => JSON.stringify(e)).sort(),
    ["catalog.json", "video"].map((track) => JSON.stringify({ kind: "track_failed", track, error: "Refused:start", action: "resubscribe" })).sort(),
  );
  assert.equal(s.mark("catalog.json"), undefined, "nothing was read without START");
  // A whole budget window more: the track with no group is still not failed.
  s.clock.jump(ms(60_000));
  await sleep(100);
  assert.deepEqual(s.failures("audio"), [], "a track with no group is not timed");
  // The STARTs of the replacements, and of audio, are let through.
  hold.release();
  s.write("audio", AUDIO);
  await until(() => Object.keys(SCALE).every((n) => s.mark(n as Name) !== undefined), "a frame of every track delivered");
  await settle();
  report("T1 product: START withheld from subscriptions that have a group", { failed: failed().map((e) => `${(e as any).track}:${(e as any).error}`), fetches: fetches.length });
  assert.equal(fetches.length, NONE);
  assert.equal(await s.dec.close(), true);
  await s.close(); await p.bridge.retire();
});

const START_WAIT = BRIDGE_LIMITS.startWaitMs;
const startFailure = (track: string) => ({ kind: "track_failed", track, error: "Refused:start", action: "resubscribe" });
/** A join stopped where the catalog and video groups are at the reader and their STARTs are held; audio has no group. */
async function startsWithheld(s: World, epoch: string) {
  beat.clear();
  const hold = gate();
  s.dec.announce(`alice/${String(await s.c.path("call"))}/${epoch}`);
  await until(() => beat.size >= 1, "the manifest group reached the reader with its START held");
  await sleep(40);
  hold.cycle();
  await until(() => beat.size >= 3, "the catalog and video groups reached the reader with their STARTs held");
  await until(() => s.state("catalog.json")?.phase === "starting" && s.state("video")?.phase === "starting", "both subscriptions timed");
  return hold;
}

test("T2 product: every SUBSCRIBE_START takes a steady 10.1 s: the first subscription of a track times out once, its successor waits twice as long and plays; no failure after that; 0 FETCH", { timeout: 60_000 }, async () => {
  const DELAY = START_WAIT + 100;
  const s = await call();
  s.write("catalog.json", CATALOG); s.write("video", VIDEO);
  const p = await s.publish();
  beat.clear();
  const hold = gate();
  s.dec.announce(`alice/${String(await s.c.path("call"))}/${p.epoch}`);
  await until(() => beat.size >= 1, "the manifest group reached the reader with its START held");
  await sleep(40);
  // The manifest's START goes through. Every START decoded from here on is DELAY late.
  startDelayMs = DELAY;
  hold.release();
  await until(() => s.state("catalog.json")?.phase === "starting" && s.state("video")?.phase === "starting", "both subscriptions timed");
  const failed = () => s.events.filter((e) => e.kind === "track_failed");
  s.clock.jump(ms(START_WAIT - 100));
  await sleep(100);
  assert.deepEqual(failed(), [], "nothing fails short of the first wait");
  // 10.05 s: the first wait is over, 50 ms before the answer.
  s.clock.jump(ms(150));
  await until(() => failed().length === 2, "the first subscription of each track timed out");
  assert.deepEqual(failed().map((e) => JSON.stringify(e)).sort(), ["catalog.json", "video"].map((t) => JSON.stringify(startFailure(t))).sort());
  await until(() => s.state("video")?.phase === "starting" && s.state("catalog.json")?.phase === "starting", "the successors timed");
  assert.deepEqual({ ...s.state("video") }, { name: "video", phase: "starting", deliveredAt: undefined, startTimeouts: 1, startWaitMs: 2 * START_WAIT, startDue: s.now() + 2 * START_WAIT, failure: { error: "Refused:start", action: "resubscribe", at: s.now() }, retryAt: undefined });
  // Fresh video while the successor waits.
  s.write("video", VIDEO + 10_000_000n);
  // 20.25 s: past the fixed wait a successor used to get (20.05 s), and past its answer (20.15 s).
  s.clock.jump(ms(DELAY + 100));
  await s.reached("video", VIDEO + 10_000_000n);
  await s.reached("catalog.json", CATALOG);
  assert.equal(failed().length, 2, "the successor's answer came inside its doubled wait");
  assert.deepEqual({ ...s.state("video") }, { name: "video", phase: "reading", deliveredAt: s.now(), startTimeouts: 0, startWaitMs: START_WAIT, startDue: undefined, failure: { error: "Refused:start", action: "resubscribe", at: START_WAIT + 50 }, retryAt: undefined });
  // To 40.25 s and beyond: with a fixed 10 s wait video failed four times by 40.1 s.
  for (let i = 1; i <= 4; i++) {
    s.clock.jump(ms(10_000));
    s.write("video", VIDEO + 10_000_000n + BigInt(i) * 10_000_000n);
    await s.reached("video", VIDEO + 10_000_000n + BigInt(i) * 10_000_000n);
  }
  await settle();
  report("T2 product: every START 10.1 s late", { failed: failed().map((e) => `${(e as any).track}:${(e as any).error}`), charged: charged(s, "video"), fetches: fetches.length });
  assert.equal(failed().length, 2);
  assert.equal(charged(s, "video"), 1);
  assert.equal(fetches.length, NONE);
  assert.equal(await s.dec.close(), true);
  await s.close(); await p.bridge.retire();
});

test("T3 product: SUBSCRIBE_START never comes: a subscription fails after 10, 20, 40, 60 and 60 s in turn, each replaced at once, the budget never spent; released, the next one plays and the wait starts over; 0 FETCH", { timeout: 90_000 }, async () => {
  const s = await call();
  s.write("catalog.json", CATALOG); s.write("video", VIDEO);
  const p = await s.publish();
  const hold = await startsWithheld(s, p.epoch);
  const waits = [10_000, 20_000, 40_000, 60_000, 60_000];
  assert.deepEqual(waits.map((_, i) => startWaitFor(i)), waits);
  assert.equal(startWaitFor(1000), BRIDGE_LIMITS.startWaitMaxMs);
  for (const [i, wait] of waits.entries()) {
    const v = s.state("video")!;
    assert.deepEqual([v.phase, v.startTimeouts, v.startWaitMs, v.startDue], ["starting", i, wait, s.now() + wait], `subscription ${i + 1}`);
    s.clock.jump(ms(wait - 200));
    await sleep(100);
    assert.equal(s.failures("video").length, i, `subscription ${i + 1} is not failed 200 ms short of its ${wait} ms`);
    s.clock.jump(ms(400));
    await until(() => s.failures("video").length === i + 1 && s.failures("catalog.json").length === i + 1, `subscription ${i + 1} failed`);
    await until(() => s.state("video")?.phase === "starting" && s.state("catalog.json")?.phase === "starting", "the successors timed");
  }
  assert.deepEqual(s.failures("video"), waits.map(() => startFailure("video")), "every one was replaced at once: failures this far apart leave the budget room");
  assert.equal(s.mark("catalog.json"), undefined, "nothing was read without START");
  assert.equal(s.mark("video"), undefined);
  assert.deepEqual(s.failures("audio"), [], "a track with no group is not timed");
  assert.equal(s.state("audio")?.phase, "idle");
  // The STARTs of the current subscriptions, and of audio, are let through.
  hold.release();
  s.write("audio", AUDIO);
  await until(() => Object.keys(SCALE).every((n) => s.mark(n as Name) !== undefined), "a frame of every track delivered");
  await settle();
  assert.deepEqual([s.state("video")!.phase, s.state("video")!.startTimeouts, s.state("video")!.startWaitMs], ["reading", 0, START_WAIT]);
  report("T3 product: START withheld for 190 s", { videoFailures: s.failures("video").length, charged: charged(s, "video"), fetches: fetches.length });
  assert.equal(fetches.length, NONE);
  assert.equal(await s.dec.close(), true);
  await s.close(); await p.bridge.retire();
});

/** The loss target of the C4 plan (r2): at most two FETCHes for a lost group. */
const LOSS_CEILING = 2;
/**
 * The reviewer's combined case (review 2026-12-27 of the follow-ups, P1): the manifest's START goes
 * through and every later START is 35 s late, so video's third subscription (opened at 30 s, with
 * a 40 s wait) is the first to get one, at 65 s. At 32 s video group VIDEO + 20 ms is lost in
 * transit and no more video is sent. The clock moves in steps of 1001 ms, each with a manifest
 * refresh that is applied, so every bridge timer fires and a manifest group arrives every second.
 */
async function slowStartWithLoss(lost: boolean, steps = 67, above = false) {
  const s = await call();
  s.write("catalog.json", CATALOG); s.write("video", VIDEO);
  const p = await s.publish();
  beat.clear();
  const hold = gate();
  s.dec.announce(`alice/${String(await s.c.path("call"))}/${p.epoch}`);
  await until(() => beat.size >= 1, "the manifest group reached the reader with its START held");
  await sleep(40);
  startDelayMs = 35_000;
  hold.release();
  await until(() => s.state("catalog.json")?.phase === "starting" && s.state("video")?.phase === "starting", "both subscriptions timed");
  const key = VIDEO + 20_000n;
  const at: Record<number, { sent: number; served: number }> = {};
  for (let step = 1; step <= steps; step++) {
    s.clock.jump(ms(1001));
    const seen = s.applied();
    p.refresh();
    await until(() => s.applied() > seen, `manifest refresh ${step} applied`);
    if (step === 32) {
      if (lost) s.lose("video", key);
      else s.write("video", key);
      await until(() => headerAt(key), "the group's header reached the reader");
    }
    if (step === 33 && above) {
      s.write("video", key + 20_000n);
      await until(() => headerAt(key + 20_000n), "the next group's header reached the reader");
    }
    if (step === 65) await sleep(400);
    if ((step >= 64 && step <= 67) || step === steps) at[step] = { sent, served: fetches.length };
  }
  const video = s.of(p.epoch, "video");
  return { s, p, key, at, video };
}

test("T6 product: a group lost while its subscription waits 35 s for SUBSCRIBE_START, timers working and a manifest group every second: the gap below it is not walked when START comes", { timeout: 120_000 }, async () => {
  const { s, p, key, at, video } = await slowStartWithLoss(true, 140);
  report("T6 product: START 35 s late, a group lost at 32 s, 140 s", {
    at, video: tally(video), sentByReader: sent, failures: s.failures("video").map((e) => e.error), ended: s.events.filter((e) => e.kind === "group_ended" && e.track === "video").length,
    refreshed: s.refreshed("video").length, mark: String(s.mark("video")?.group), state: s.state("video")?.phase, charged: charged(s, "video"),
  });
  assert.ok(at[67]!.sent <= LOSS_CEILING && at[67]!.served <= LOSS_CEILING, `at 67 s, where the review counted: ${JSON.stringify(at[67])}`);
  assert.equal(s.refreshed("video").length, 1, "replaced once, when the lost group was handed over and failed");
  assert.deepEqual(s.refreshed("video")[0], { kind: "track_refreshed", track: "video", group: key });
  assert.ok(sent <= LOSS_CEILING, `${sent} FETCHes sent`);
  assert.ok(fetches.length <= LOSS_CEILING, `${fetches.length} FETCHes served`);
  await s.close(); await p.bridge.retire();
});

test("T7 product: the same, and a whole group above the lost one waits behind the same START: it is delivered, and the gap below the lost one is not walked", { timeout: 120_000 }, async () => {
  const { s, p, key, at, video } = await slowStartWithLoss(true, 140, true);
  const good = key + 20_000n;
  report("T7 product: START 35 s late, a group lost at 32 s and a whole one above it at 33 s, 140 s", {
    at, video: tally(video), sentByReader: sent, failures: s.failures("video").map((e) => e.error), sentTimes: sentTimes(good),
    refreshed: s.refreshed("video"), mark: String(s.mark("video")?.group), state: s.state("video")?.phase, charged: charged(s, "video"),
  });
  assert.ok(sent <= LOSS_CEILING, `${sent} FETCHes sent`);
  assert.ok(fetches.length <= LOSS_CEILING, `${fetches.length} FETCHes served`);
  // In the runs recorded the whole group was delivered before the lost one's failure was handled,
  // so the mark was past the loss and nothing was replaced. Were the failure handled first, the
  // replacement would be immediate and the successor would be sent the whole group again (M12).
  assert.ok(s.refreshed("video").length <= 1, `${s.refreshed("video").length} replacements`);
  assert.deepEqual(s.mark("video"), { group: good, index: 0 }, "the group above the loss was delivered");
  await s.close(); await p.bridge.retire();
});

test("T6 control: the same with the group delivered: 0 FETCH, and video plays from START", { timeout: 120_000 }, async () => {
  const { s, p, key } = await slowStartWithLoss(false);
  await s.reached("video", key);
  assert.equal(sent, NONE);
  assert.equal(fetches.length, NONE);
  assert.equal(s.refreshed("video").length, 0);
  await s.close(); await p.bridge.retire();
});

/** Video, with the transport index of frame 1 corrupted as many times as `corrupt.n` says (as B05, R1). */
async function corruptible() {
  const s = await call();
  s.write("catalog.json", CATALOG); s.write("video", VIDEO); s.write("audio", AUDIO);
  const p = await s.publish();
  const physical = await s.physical(p.epoch, "video");
  const corrupt = { n: 0 };
  s.setEdit((remote) => editTrack(remote, () => physical, (f) => (f && f.index === 1 && corrupt.n-- > 0 ? { ...f, index: 7 } : f)));
  return { s, p, corrupt };
}

test("T4 product: after a SUBSCRIBE_START that came inside a doubled wait, the wait starts over: a later subscription that gets none fails after 10 s, not 20", { timeout: 60_000 }, async () => {
  const { s, p, corrupt } = await corruptible();
  const hold = await startsWithheld(s, p.epoch);
  s.clock.jump(ms(START_WAIT + 100));
  await until(() => s.failures("video").length === 1, "the first video subscription timed out");
  await until(() => s.state("video")?.phase === "starting", "its successor timed");
  assert.deepEqual([s.state("video")!.startTimeouts, s.state("video")!.startWaitMs], [1, 2 * START_WAIT]);
  hold.release();
  await until(() => Object.keys(SCALE).every((n) => s.mark(n as Name) !== undefined), "a frame of every track delivered");
  assert.deepEqual([s.state("video")!.startTimeouts, s.state("video")!.startWaitMs], [0, START_WAIT], "a processed START puts the wait back");
  // A later failure of another kind, and its replacement gets no START.
  beat.clear();
  const again = gate();
  corrupt.n = 1;
  const V1 = VIDEO + 1_000_000n;
  s.clock.jump(ms(1000));
  s.write("video", V1, 3);
  await until(() => s.failures("video").length === 2, "video authentication failure");
  assert.equal(s.failures("video")[1]!.error, "Failure:authentication");
  await until(() => s.state("video")?.phase === "starting", "the replacement timed");
  s.clock.jump(ms(START_WAIT - 200));
  await sleep(100);
  assert.equal(s.failures("video").length, 2, "not failed short of the first wait");
  s.clock.jump(ms(400));
  await until(() => s.failures("video").length === 3, "the replacement timed out after the first wait");
  assert.deepEqual(s.failures("video")[2], startFailure("video"));
  again.release();
  await until(() => s.mark("video")?.group === V1 && s.mark("video")?.index === 2, "video resumed");
  assert.equal(fetches.length, NONE);
  await s.close(); await p.bridge.retire();
});

test("T5 product: START timeouts share the name's budget with every other failure: two of them and five authentication failures inside 60 s make the track unavailable_retryable, and it plays again when C1's clock admits it", { timeout: 60_000 }, async () => {
  const { s, p, corrupt } = await corruptible();
  await s.join(p.epoch);
  beat.clear();
  const hold = gate();
  // 1 s: an authentication failure. Its replacement gets no START.
  corrupt.n = 1;
  const V1 = VIDEO + 1_000_000n;
  s.clock.jump(ms(1000));
  const first = s.now();
  s.write("video", V1, 3);
  await until(() => s.failures("video").length === 1, "video authentication failure");
  await until(() => s.state("video")?.phase === "starting", "the replacement timed");
  // 11.1 s and 31.2 s: two START timeouts, 10 s and 20 s after their subscriptions.
  for (const [i, wait] of [START_WAIT, 2 * START_WAIT].entries()) {
    s.clock.jump(ms(wait + 100));
    await until(() => s.failures("video").length === 2 + i, `START timeout ${i + 1}`);
    await until(() => s.state("video")?.phase === "starting", "the replacement timed");
  }
  assert.equal(charged(s, "video"), 3, "one charge per replacement, whatever failed");
  // START comes now, and the group fails authentication four more times.
  corrupt.n = 4;
  hold.release();
  await until(() => s.failures("video").length === 7, "seven failures");
  const actions = s.failures("video").map((e) => `${e.error}:${e.action}`);
  report("T5 product: mixed failures of one name inside 60 s", { actions, charged: charged(s, "video"), state: s.state("video") });
  assert.deepEqual(actions, [
    "Failure:authentication:resubscribe", "Refused:start:resubscribe", "Refused:start:resubscribe",
    "Failure:authentication:resubscribe", "Failure:authentication:resubscribe", "Failure:authentication:resubscribe",
    "Failure:authentication:unavailable_retryable",
  ]);
  assert.equal(charged(s, "video"), 6, "the budget is full");
  // The first charge was made at 1 s, so C1 admits the name again at 61 s.
  assert.deepEqual({ ...s.state("video") }, { name: "video", phase: "retrying", deliveredAt: first, startTimeouts: 0, startWaitMs: START_WAIT, startDue: undefined, failure: { error: "Failure:authentication", action: "unavailable_retryable", at: s.now() }, retryAt: first + 60_000 });
  assert.deepEqual(s.mark("video"), { group: V1, index: 0 });
  s.clock.jump(ms(first + 60_000 - s.now() - 200));
  await sleep(100);
  assert.equal(s.state("video")?.phase, "retrying", "not before C1's time");
  s.clock.jump(ms(400));
  await until(() => s.mark("video")?.group === V1 && s.mark("video")?.index === 2, "video resumed at the clocked retry");
  assert.equal(s.state("video")?.phase, "reading");
  assert.equal(s.failures("video").length, 7);
  assert.equal(fetches.length, NONE);
  await s.close(); await p.bridge.retire();
});

// ---------------------------------------------------------------- the pin alone, one track

/** One millisecond track over a real lite-06 session, read with `sub`; no bridge, no encryption. */
async function raw(sub: Sub, history: number[], startLate: boolean, maxAge = MAX_AGE_MS, window?: bigint) {
  await fresh();
  const clock = manual();
  const hold = startLate ? gate() : undefined;
  const release = () => hold?.release();
  const origin = new Origin.Producer();
  const session = new Origin.Producer();
  const path = Path.from("a/b");
  const route = origin.route(path);
  const track = route.broadcast.createTrack("t", { timescale: MILLI, maxAge: ms(maxAge) });
  route.announce();
  const write = (k: number) => {
    const g = track.createGroup(BigInt(k));
    g.writeFrame({ payload: enc.encode("x"), timestamp: Time.Timestamp.fromMillis(k) });
    g.finish();
  };
  for (const k of history) write(k);
  const pair = createMockTransportPair(LITE06);
  const url = new URL("https://localhost/");
  const [client, server] = await Promise.all([
    connect({ url, transport: pair.client as any, consume: session }),
    accept({ url, transport: pair.server as any, publish: origin.consume() }),
  ]);
  const f = session.follow(path);
  await until(() => f.active.peek() !== undefined, "announced");
  const s = f.active.peek()!.track("t").subscribe(sub);
  const got: number[] = [];
  let top = -1n;
  void (async () => {
    for (let g = await s.recvGroup(); g; g = await s.recvGroup()) {
      got.push(Number(g.start));
      // The bridge's read floor (OwnedTrack.floor), `window` below the newest group taken.
      if (window !== undefined && g.start > top) s.withRange({ start: { included: (top = g.start) > window ? top - window : 0n } });
      g.close();
    }
  })().catch(() => {});
  const close = async () => {
    leftover = undefined;
    s.close(); f.close();
    await Promise.allSettled([Promise.resolve().then(() => client.close()), Promise.resolve().then(() => server.close())]);
    await sleep(20);
    clock[Symbol.dispose]();
    reset();
  };
  leftover = close;
  await until(() => got.length > 0, "first group");
  return { clock, track, write, got, release, route, close };
}

test("P1 what removes the walk is the range, not the budget: START late, first key 3000", { timeout: 60_000 }, async () => {
  const table: Record<string, number> = {};
  for (const [label, sub, expected] of [
    ["oldest 60000", PRODUCT, 3000], ["oldest 250", oldest(250), 3000], ["oldest 0", oldest(0), 0],
    ["live 60000", live(60_000), 0], ["live 250", live(250), 0], ["live 0", live(0), 0],
  ] as const) {
    const r = await raw(sub, [3000], true);
    await settle();
    r.release();
    await settle();
    table[label] = fetches.length;
    assert.equal(fetches.length, expected, label);
    assertDescends(fetches, 2999n);
    await r.close();
  }
  report("P1 FETCHes by range and budget, START late, first key 3000", table);
});

test("P2 lite-06 does not carry the live-edge start: cached groups inside the budget still arrive", { timeout: 60_000 }, async () => {
  const table: Record<string, number[]> = {};
  for (const [label, sub, expected] of [["live 2000", live(2000), 3], ["live 250", live(250), 2], ["live 0", live(0), 1]] as const) {
    const r = await raw(sub, [1000, 2000, 3000], false);
    await settle();
    table[label] = [...r.got].sort((a, b) => a - b);
    assert.equal(r.got.length, expected, label);
    assert.equal(fetches.length, 0);
    await r.close();
  }
  report("P2 groups delivered to a live-edge join of a track caching 1000, 2000, 3000", table);
});

test("P3 (R3) skipGroups holds off the quiet-track burst only until the pin forgets the skip", { timeout: 60_000 }, async () => {
  const table: Record<string, number> = {};
  for (const [label, sub] of [["oldest 60000", PRODUCT], ["live 250", live(250)], ["live 0", live(0)]] as const)
    for (const [quiet, skip, expected] of [
      [29_500, false, 0], [31_500, false, 999], [38_000, false, 999],
      [29_500, true, 0], [31_500, true, 0], [38_000, true, 999],
    ] as const) {
      const r = await raw(sub, [1000], false);
      r.clock.jump(ms(1000));
      if (skip) r.track.skipGroups(1001n, 2000n);
      r.write(2000);
      await until(() => r.got.includes(2000), "second group");
      r.clock.jump(ms(quiet));
      await settle();
      const third = 2000 + quiet;
      if (skip) r.track.skipGroups(2001n, BigInt(third));
      r.write(third);
      await until(() => r.got.includes(third), "third group");
      await settle();
      table[`${label}, quiet ${quiet}${skip ? ", gaps skipped" : ""}`] = fetches.length;
      assert.equal(fetches.length, label === "live 0" ? 0 : expected, `${label} ${quiet} ${skip}`);
      assertDescends(fetches, 1999n);
      await r.close();
    }
  report("P3 FETCHes when a quiet track speaks again", table);
});

/**
 * P4's allowance for requests on their way when the track ends. The walk is one request at a time:
 * the reader sends the next when the last is answered. So when the publisher ends the track one
 * request can be between the two ends, and the reader can send one more before the end of the
 * track reaches it.
 */
const P4_IN_FLIGHT = 2;
test("P4 (H6) a walk in progress when the publisher ends the track: abort against finish", { timeout: 60_000 }, async () => {
  type Counts = { sent: number; served: number };
  const now = (): Counts => ({ sent, served: fetches.length });
  const since = (from: Counts): Counts => ({ sent: sent - from.sent, served: fetches.length - from.served });
  const inFlight: Record<string, Counts & { unserved: number }> = {};
  const after: Record<string, Counts> = {};
  for (const withdrawn of [false, true])
    for (const how of ["abort", "finish"] as const) {
      const r = await raw(PRODUCT, [5_000_000], true);
      r.release();
      await until(() => fetches.length > 1000, "walk");
      // Counted at both ends: where the reader sends a request and where the publisher starts on it.
      const end = now();
      if (how === "abort") r.track.abort(new Error("retired"));
      else { r.track.finish(); r.track.close(); }
      if (withdrawn) { r.route.broadcast.close(); r.route.withdraw(); }
      const label = `${how}, broadcast ${withdrawn ? "closed and withdrawn" : "left open"}`;
      // First the requests already on their way: wait until neither end has counted one for
      // 200 ms. A walk that goes on never gets there, and is cut off at 1000 more.
      for (let last = -1, still = Date.now(); Date.now() - still < 200 && since(end).served < 1000; await sleep(10)) {
        const n = sent + fetches.length;
        if (n !== last) { last = n; still = Date.now(); }
      }
      inFlight[label] = { ...since(end), unserved: end.sent - end.served };
      // Then one second in which a walk that goes on would serve far more than 1000.
      const drained = now();
      for (let i = 0; i < 50 && since(drained).served < 1000; i++) await sleep(20);
      after[label] = since(drained);
      await r.close();
    }
  report("P4 requests on their way when the track ended (sent and served after the end; unserved = sent before it and not yet started)", inFlight);
  report("P4 FETCHes after those, in one second (1000 served = the walk goes on)", after);
  const none = { sent: 0, served: 0 };
  assert.deepEqual(after, {
    "abort, broadcast left open": none, "finish, broadcast left open": none,
    "abort, broadcast closed and withdrawn": none, "finish, broadcast closed and withdrawn": none,
  }, "nothing is sent or served once the requests on their way are done");
  for (const [label, c] of Object.entries(inFlight)) {
    assert.ok(c.sent <= P4_IN_FLIGHT, `${label}: the reader sent ${c.sent} after the end of the track`);
    assert.ok(c.served <= c.unserved + c.sent, `${label}: ${c.served} served, of ${c.unserved} + ${c.sent} sent`);
  }
});

test("P5 (U4) a steady feed for 40 s, START first: none lost, one lost, one lost with the gaps declared", { timeout: 60_000 }, async () => {
  const table: Record<string, unknown> = {};
  for (const [label, sub, lostCost, askedAt] of [
    ["oldest 60000", PRODUCT, 1999, 20], ["live 2000", live(2000), 1999, 6], ["live 250", live(250), 1999, 6], ["live 0", live(0), 0, undefined],
  ] as const)
    for (const mode of ["none lost", "one lost", "one lost, gaps skipped"] as const) {
      const r = await raw(sub, [2000], false);
      const at: number[] = [];
      // A group every 2 s, so an asked gap is 1999 keys; the 5th may be lost.
      for (let i = 2; i <= 20; i++) {
        r.clock.jump(ms(2000));
        const before = fetches.length;
        if (mode === "one lost, gaps skipped") r.track.skipGroups(BigInt((i - 1) * 2000 + 1), BigInt(i * 2000));
        if (mode !== "none lost" && i === 5) r.track.createGroup(BigInt(i * 2000)).abort(new Error("lost"));
        else {
          r.write(i * 2000);
          await until(() => r.got.includes(i * 2000), `group ${i}`);
        }
        await settle();
        if (fetches.length > before) at.push(i);
      }
      table[`${label}, ${mode}`] = { ...tally(fetches), askedAtGroup: at };
      const cost = mode === "one lost" ? lostCost : 0;
      assert.equal(fetches.length, cost, `${label}, ${mode}`);
      assert.deepEqual(at, cost ? [askedAt] : []);
      assertDescends(fetches, 9999n);
      await r.close();
    }
  report("P5 FETCHes over a steady 40 s feed", table);
});

test("P6 a walk ends at min(budget, the publisher's max age), here 10 s", { timeout: 60_000 }, async () => {
  const table: Record<string, string> = {};
  for (const [label, sub, limit] of [["budget 60000, max age 10000", PRODUCT, 10_000], ["budget 2000, max age 10000", oldest(2000), 2000]] as const) {
    const r = await raw(sub, [5_000_000], true, 10_000);
    r.release();
    r.clock.jump(ms(limit - 500));
    const at = fetches.length;
    await until(() => fetches.length > at + 1000, "still walking just inside the limit");
    r.clock.jump(ms(500));
    await settle(); // throws if the walk goes on
    table[label] = `ends at ${limit}`;
    await r.close();
  }
  report("P6 where a walk of 5,000,000 keys ends", table);
});

test("P7 what a zero budget costs: a group arriving after its successor is not delivered", { timeout: 30_000 }, async () => {
  const table: Record<string, number[]> = {};
  for (const [label, sub, expected] of [["oldest 60000", PRODUCT, [1000, 1040, 1020]], ["live 250", live(250), [1000, 1040, 1020]], ["live 0", live(0), [1000, 1040]]] as const) {
    const r = await raw(sub, [1000], false);
    r.clock.jump(ms(40));
    r.write(1040);
    await until(() => r.got.includes(1040), "1040");
    r.write(1020);
    await settle();
    table[label] = r.got;
    assert.deepEqual(r.got, expected, label);
    assert.equal(fetches.length, 0);
    await r.close();
  }
  report("P7 groups delivered when 1020 is produced after 1040", table);
});

test("P8 the read floor: a late group inside the window is delivered, one below it is not, and neither a quiet track nor a lost group costs a FETCH", { timeout: 60_000 }, async () => {
  const table: Record<string, unknown> = {};
  // 1020 is produced after 1040 and is inside a window of 120; 800 is below it. No floor reads both.
  for (const [label, window, expected] of [["no floor", undefined, [1000, 1040, 1020, 800]], ["window 120", 120n, [1000, 1040, 1020]], ["window 0", 0n, [1000, 1040]]] as const) {
    const r = await raw(PRODUCT, [1000], false, MAX_AGE_MS, window);
    r.clock.jump(ms(40));
    r.write(1040);
    await until(() => r.got.includes(1040), "1040");
    r.write(1020);
    await settle();
    r.write(800);
    await settle();
    table[`late groups, ${label}`] = r.got;
    assert.deepEqual(r.got, expected, label);
    assert.equal(fetches.length, 0);
    await r.close();
  }
  // P3's quiet track and P5's lost group, which cost 999 and 1999 without a floor.
  for (const window of [0n, 120n]) {
    let r = await raw(PRODUCT, [1000], false, MAX_AGE_MS, window);
    r.clock.jump(ms(1000));
    r.write(2000);
    await until(() => r.got.includes(2000), "second group");
    r.clock.jump(ms(38_000));
    await settle();
    r.write(40_000);
    await until(() => r.got.includes(40_000), "third group");
    await settle();
    table[`quiet 38 s, window ${window}`] = fetches.length;
    assert.equal(fetches.length, 0, `quiet, window ${window}`);
    await r.close();
    r = await raw(PRODUCT, [2000], false, MAX_AGE_MS, window);
    for (let i = 2; i <= 20; i++) {
      r.clock.jump(ms(2000));
      if (i === 5) r.track.createGroup(BigInt(i * 2000)).abort(new Error("lost"));
      else {
        r.write(i * 2000);
        await until(() => r.got.includes(i * 2000), `group ${i}`);
      }
      await settle();
    }
    table[`one lost in 40 s, window ${window}`] = fetches.length;
    assert.equal(fetches.length, 0, `lost, window ${window}`);
    await r.close();
  }
  report("P8 a read floor below the newest group taken", table);
});

