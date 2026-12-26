// C4 slice S0: count the FETCH streams a protected subscription costs, at the pin, on moq-lite-06.
// Measurement only. Product code is unchanged; what C4 proposes is applied here by substituting the
// one product constant (`SUB`, bridge.ts) as it reaches the pinned `Track.Consumer.subscribe`.
//
// Counted, never timed. The pin's own `Manual` clock is installed, so a group goes stale only when
// a test moves time: a walk ends by running out of keys, or at a clock jump the test makes.
// A FETCH is counted where it is served (`Publisher.runFetch`), its outcome from the pin's own
// `fetch error:` / `fetch done:` lines, the lines the browser logs hold.
//
// The variable that decides everything is the order of two QUIC streams: SUBSCRIBE_START on the
// subscribe stream, and the first group on its own stream. QUIC orders neither, and the in-memory
// transport always delivers START first, so `startLate` holds the decoded START back at the reader.
import "./test-writable-signal.ts"; // side-effect import (a named import would be elided)
import { after, before, test } from "node:test";
import assert from "node:assert/strict";
import { Origin, Path, Time, Track } from "@moq/net";
import { Duration } from "@moq/clock";
import { accept, connect } from "./node_modules/@moq/net/src/connection/index.ts";
import { Publisher } from "./node_modules/@moq/net/src/lite/publisher.ts";
import { SubscribeStart } from "./node_modules/@moq/net/src/lite/subscribe.ts";
import { createMockTransportPair, manual } from "./node_modules/@moq/net/src/mock.ts";
import { DecryptBridge, EncryptBridge, followConnector, type BridgeEvent } from "./bridge.ts";
import { InstancePolicy } from "./reader-policy.ts";
import { cred, enc, sleep, until } from "./pinned-support.ts";

type Sub = Track.Subscription;
type Fetched = { broadcast: string; track: string; group: bigint; outcome?: string };

const LITE06 = "moq-lite-06";
const MICRO = Time.Timescale.MICRO;
const MILLI = Time.Timescale.MILLI;
const MAX_AGE_MS = 30_000; // what Hang declares for its catalog and media tracks
const ms = (n: number) => Duration.millis(n);
/** The product's constant (bridge.ts:59), and what C4 rule R1/R2 would put in its place. */
const PRODUCT: Sub = { delay: { max: ms(60_000) } };
const live = (budget: number): Sub => ({ ranges: [{ start: { relative: 0n } }], delay: { max: ms(budget) } });
const oldest = (budget: number): Sub => ({ delay: { max: ms(budget) } });

// ---- instrumentation, restored afterwards
const fetches: Fetched[] = [];
const open = new Map<string, Fetched>();
let startGate: Promise<void> | undefined;
let substitute: Sub | undefined;
const proto = Publisher.prototype;
const saved = { runFetch: proto.runFetch, decode: SubscribeStart.decode, subscribe: Track.Consumer.prototype.subscribe, warn: console.warn, debug: console.debug };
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
    await startGate;
    return start;
  };
  Track.Consumer.prototype.subscribe = function (this: Track.Consumer, s?: Sub) {
    const product = s?.ranges === undefined && s?.delay?.max?.asMillis() === 60_000;
    return saved.subscribe.call(this, product && substitute ? substitute : s);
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
after(() => {
  proto.runFetch = saved.runFetch;
  SubscribeStart.decode = saved.decode;
  Track.Consumer.prototype.subscribe = saved.subscribe;
  console.warn = saved.warn;
  console.debug = saved.debug;
});

/** Wait until no FETCH has been served for a while: every walk ended or there was none. */
async function settle() {
  const watchdog = Date.now() + 10_000;
  for (let n = -1; n !== fetches.length; ) {
    if (Date.now() > watchdog) throw new Error(`a walk is still going after ${fetches.length} FETCHes`);
    n = fetches.length;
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
function gate() {
  let release!: () => void;
  startGate = new Promise((r) => (release = r));
  return () => {
    startGate = undefined;
    release();
  };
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

/** Product EncryptBridge -> real lite-06 session -> product DecryptBridge, on a frozen clock. */
async function call(sub?: Sub) {
  fetches.length = 0;
  substitute = sub;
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
  const write = (name: Name, key: bigint) => {
    const g = tracks[name].createGroup(key);
    g.writeFrame({ payload: enc.encode("x"), timestamp: SCALE[name] === MICRO ? Time.Timestamp.fromMicros(Number(key)) : Time.Timestamp.fromMillis(Number(key)) });
    g.finish();
  };
  const names = new Map<string, string>();
  const publish = async () => {
    const generation = c.produce();
    const epoch = String(generation.epoch);
    for (const n of [...Object.keys(SCALE), "bridge.tracks"]) names.set(String(await c.consume(generation.epoch).name(n)), n);
    const bridge = new EncryptBridge({ local: pubLocal, localPath: LOCAL, relay: pubSession, path: abs(epoch), generation, refreshMs: 60_000 });
    await bridge.start();
    await until(() => bridge.snapshot.size === 3 && bridge.load.copies === 0, "publisher sealed its cache");
    return { bridge, epoch };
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
  const dec = new DecryptBridge({
    policy: new InstancePolicy({ profile: "moq-e2ee-01-wip", kid: 1, label: "alice", opaque }),
    credential: c,
    connect: followConnector(readerSession, abs),
    local: subLocal,
    localPath: Path.from("mirror/alice"),
    report: (e) => events.push(e),
  });
  const of = (epoch: string, name: string) => fetches.filter((f) => f.broadcast.endsWith(epoch) && names.get(f.track) === name);
  return {
    clock, tracks, write, publish, dec, events, subLocal, pubSession, c, abs, of,
    counts: (epoch: string) => Object.fromEntries([...Object.keys(SCALE), "bridge.tracks"].map((n) => [n, tally(of(epoch, n))])),
    join: async (epoch: string) => {
      const seen = events.filter((e) => e.kind === "manifest_applied").length;
      dec.announce(`alice/${opaque}/${epoch}`);
      await until(() => events.filter((e) => e.kind === "manifest_applied").length > seen, "manifest applied");
      await until(() => Object.keys(SCALE).every((n) => dec.policy.inspect().tracks.some((t) => t.name === n && t.mark !== undefined)), "a frame of every track delivered");
    },
    close: async () => {
      await dec.close();
      await Promise.allSettled([Promise.resolve().then(() => client.close()), Promise.resolve().then(() => server.close())]);
      await sleep(30);
      clock[Symbol.dispose]();
      substitute = undefined;
      startGate = undefined;
    },
  };
}
const noneFor = (counts: Record<string, { fetches: number }>) => Object.values(counts).every((c) => c.fetches === 0);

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

test("J2 join, first group before SUBSCRIBE_START: one refused FETCH per key below it, newest first, on every media track", { timeout: 60_000 }, async () => {
  const s = await call();
  s.write("catalog.json", CATALOG); s.write("video", VIDEO); s.write("audio", AUDIO);
  const p = await s.publish();
  const release = gate();
  await s.join(p.epoch);
  const cat = () => s.of(p.epoch, "catalog.json");
  await until(() => cat().length >= Number(CATALOG) && s.of(p.epoch, "video").length > 1000 && s.of(p.epoch, "audio").length > 1000, "walks", 30_000);
  // H8: the media walks run beside the catalog's, not after it.
  const firstMedia = fetches.findIndex((f) => f.track === s.of(p.epoch, "video")[0]!.track);
  const lastCatalog = fetches.lastIndexOf(cat().at(-1)!);
  assert.ok(firstMedia < lastCatalog, "video walk starts before the catalog walk ends");
  // A walk in progress is not what holds new media back at the bridge: a later group still delivers.
  s.write("video", VIDEO + 1_000_000n);
  await until(() => s.dec.policy.inspect().tracks.find((t) => t.name === "video")!.mark?.group === VIDEO + 1_000_000n, "new video group delivered mid-walk");
  // SUBSCRIBE_START landing afterwards does not withdraw a walk already asked.
  release();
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
  report("J2 join, START late, 60 s (catalog runs to key 0; media stopped by a clock jump to 30 s)", counts);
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
  test(`J3 join, first group before SUBSCRIBE_START, start at the newest group, ${budget} ms: no FETCH`, { timeout: 30_000 }, async () => {
    const s = await call(live(budget));
    s.write("catalog.json", CATALOG); s.write("video", VIDEO); s.write("audio", AUDIO);
    const p = await s.publish();
    const release = gate();
    await s.join(p.epoch);
    await settle();
    release();
    await settle();
    report(`J3 join, START late, live edge ${budget} ms`, s.counts(p.epoch));
    assert.ok(noneFor(s.counts(p.epoch)));
    await s.close(); await p.bridge.retire();
  });

for (const [label, sub] of [["60 s", undefined], ["live edge 250 ms", live(250)]] as const)
  for (const late of [false, true])
    test(`G1 new generation after the old one is retired, START ${late ? "late" : "first"}, ${label}`, { timeout: 60_000 }, async () => {
      const s = await call(sub);
      s.write("catalog.json", CATALOG); s.write("video", VIDEO); s.write("audio", AUDIO);
      const old = await s.publish();
      await s.join(old.epoch);
      await settle();
      await old.bridge.retire();
      await settle();
      const release = late ? gate() : () => {};
      const next = await s.publish();
      await s.join(next.epoch);
      if (late && !sub) {
        await until(() => s.of(next.epoch, "catalog.json").length >= Number(CATALOG) && s.of(next.epoch, "video").length > 1000, "walk", 30_000);
        s.clock.jump(ms(MAX_AGE_MS));
      }
      await settle();
      release();
      await settle();
      report(`G1 new generation, START ${late ? "late" : "first"}, ${label}`, { retired: s.counts(old.epoch), new: s.counts(next.epoch) });
      assert.ok(noneFor(s.counts(old.epoch)), "the retired generation costs nothing");
      if (late && !sub) {
        assert.equal(s.of(next.epoch, "catalog.json").length, Number(CATALOG), "the walk is as long as the call is old, in key units");
        assertDescends(s.of(next.epoch, "catalog.json"), CATALOG - 1n);
        assertDescends(s.of(next.epoch, "video"), VIDEO - 1n);
      } else assert.ok(noneFor(s.counts(next.epoch)));
      await s.close(); await next.bridge.retire();
    });

test("G2 a generation retired in the middle of its walk: the walk stops with the product's abort", { timeout: 60_000 }, async () => {
  const s = await call();
  s.write("catalog.json", CATALOG); s.write("video", VIDEO); s.write("audio", AUDIO);
  const p = await s.publish();
  const release = gate();
  await s.join(p.epoch);
  // START is held on the subscribe stream, which also carries the end of the track: let it go first.
  release();
  await until(() => s.of(p.epoch, "video").length > 1000, "walk", 30_000);
  const at = fetches.length;
  await p.bridge.retire();
  await until(() => s.events.some((e) => e.kind === "instance_ended"), "reader ended the instance");
  const ended = fetches.length;
  await settle();
  report("G2 FETCHes around retire() in mid-walk", { before: at, untilReaderEnded: ended - at, afterReaderEnded: fetches.length - ended });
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

for (const [label, sub, expected] of [["60 s", undefined, 999], ["live edge 2000 ms", live(2000), 999], ["live edge 250 ms", live(250), 999], ["live edge 0 ms", live(0), 0]] as const)
  test(`Q1 catalog quiet past the pin's 30 s cache window, then one change, START first, ${label}: ${expected} FETCHes for the older gap`, { timeout: 30_000 }, async () => {
    const s = await call(sub);
    s.write("catalog.json", CATALOG); s.write("video", VIDEO); s.write("audio", AUDIO);
    const p = await s.publish();
    await s.join(p.epoch);
    const mark = (k: bigint) => until(() => s.dec.policy.inspect().tracks.find((t) => t.name === "catalog.json")!.mark?.group === k, `catalog ${k}`);
    // Keys are media milliseconds, so the clock moves with them.
    s.clock.jump(ms(1000));
    s.write("catalog.json", CATALOG + 1000n);
    await mark(CATALOG + 1000n);
    await settle();
    assert.equal(fetches.length, 0, "a gap between two live groups is not asked for at once");
    s.clock.jump(ms(39_000));
    await settle();
    assert.equal(fetches.length, 0, "nor when the wait for it ends");
    s.write("catalog.json", CATALOG + 40_000n);
    await mark(CATALOG + 40_000n);
    await settle();
    const cat = s.of(p.epoch, "catalog.json");
    report(`Q1 catalog keys 5000, 6000, 45000, ${label}`, tally(cat));
    assert.equal(cat.length, expected);
    assert.equal(fetches.length, expected);
    assertDescends(cat, CATALOG + 999n);
    await s.close(); await p.bridge.retire();
  });

// ---------------------------------------------------------------- the pin alone, one track

/** One millisecond track over a real lite-06 session, read with `sub`; no bridge, no encryption. */
async function raw(sub: Sub, history: number[], startLate: boolean, maxAge = MAX_AGE_MS) {
  fetches.length = 0;
  const clock = manual();
  const release = startLate ? gate() : () => {};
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
  void (async () => { for (let g = await s.recvGroup(); g; g = await s.recvGroup()) { got.push(Number(g.start)); g.close(); } })().catch(() => {});
  await until(() => got.length > 0, "first group");
  return {
    clock, track, write, got, release, route,
    close: async () => {
      s.close(); f.close();
      await Promise.allSettled([Promise.resolve().then(() => client.close()), Promise.resolve().then(() => server.close())]);
      await sleep(20);
      clock[Symbol.dispose]();
      startGate = undefined;
    },
  };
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

test("P4 (H6) a walk in progress when the publisher ends the track: abort against finish", { timeout: 60_000 }, async () => {
  const table: Record<string, number> = {};
  for (const withdrawn of [false, true])
    for (const how of ["abort", "finish"] as const) {
      const r = await raw(PRODUCT, [5_000_000], true);
      r.release();
      await until(() => fetches.length > 1000, "walk");
      const at = fetches.length;
      if (how === "abort") r.track.abort(new Error("retired"));
      else { r.track.finish(); r.track.close(); }
      if (withdrawn) { r.route.broadcast.close(); r.route.withdraw(); }
      const label = `${how}, broadcast ${withdrawn ? "closed and withdrawn" : "left open"}`;
      // Long enough for a walk that goes on to serve far more than this; the count is a floor then.
      for (let i = 0; i < 50 && fetches.length - at < 1000; i++) await sleep(20);
      table[label] = Math.min(fetches.length - at, 1000);
      await r.close();
    }
  report("P4 FETCHes served after the end of the track (1000 = the walk goes on)", table);
  assert.deepEqual(table, {
    "abort, broadcast left open": 0, "finish, broadcast left open": 0,
    "abort, broadcast closed and withdrawn": 0, "finish, broadcast closed and withdrawn": 0,
  });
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
