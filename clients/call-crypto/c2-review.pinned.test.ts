// Regressions for C2 product review c17cba40 (mjolnir-rurh.9.6), findings F1–F5. Each V test is
// the inverse of the review's retained observation R2–R6 plus the cases its "finite next proof"
// lists. Real pinned @moq/e2ee/@moq/net (moq 4a6f522); in-process origins; Bun.
import { test } from "node:test";
import assert from "node:assert/strict";
import { Broadcast as NetBroadcast, Origin, Path, Time } from "@moq/net";
import { Duration } from "@moq/clock";
import { Broadcast, Credential, Epoch } from "@moq/e2ee";
import * as bridge from "./bridge.ts";
import { DecryptBridge, EncryptBridge, followConnector, type BridgeEvent } from "./bridge.ts";
// Read through the namespace so these regressions also run (red) against the reviewed commit.
const BRIDGE_LIMITS = (bridge as any).BRIDGE_LIMITS ?? { probeGenerations: 256, publisherNames: 128, publisherGroupsPerTrack: 32 };
import { encodeManifest, parseManifest } from "./manifest.ts";
import { ProtectedReader } from "./owned-reader.ts";
import { InstancePolicy, LIMITS } from "./reader-policy.ts";
import { editTrack, enc, follow, ms, sleep, until, world } from "./pinned-support.ts";

const SUB = { delay: { max: Duration.millis(60_000) } };
const bound = (t: any, k: PropertyKey) => {
  const v = Reflect.get(t, k, t);
  return typeof v === "function" ? v.bind(t) : v;
};
const meta = { timescale: 1000, maxAgeMs: null, priority: 0 };
/** Count AES-GCM seals (encrypt) and opens (decrypt) through WebCrypto while `fn` runs. */
async function countingCrypto<T>(fn: (c: { seals: number; opens: number; gate?: Promise<void> }) => Promise<T>): Promise<T> {
  const subtle = globalThis.crypto.subtle as any;
  const e = subtle.encrypt;
  const d = subtle.decrypt;
  const c: { seals: number; opens: number; gate?: Promise<void> } = { seals: 0, opens: 0 };
  subtle.encrypt = async (...a: any[]) => {
    c.seals++;
    if (c.gate) await c.gate;
    return e.apply(subtle, a);
  };
  subtle.decrypt = (...a: any[]) => {
    c.opens++;
    return d.apply(subtle, a);
  };
  try {
    return await fn(c);
  } finally {
    subtle.encrypt = e;
    subtle.decrypt = d;
  }
}

// ---------------------------------------------------------------- F1 retirement

test("V5 (R5 inverse) no seal starts after retire, even for plaintext appended to an open group", async () => {
  const w = await world({ tracks: { video: 1000 }, refreshMs: 60_000 });
  const { b } = await w.startPublisher();
  await until(() => b.snapshot.has("video"), "publisher sees video");
  await countingCrypto(async (c) => {
    const g = w.write("video", 1234, 1);
    await until(() => c.seals >= 1, "first seal");
    await sleep(30);
    const settled = b.retire();
    const before = c.seals;
    g.writeFrame({ payload: enc.encode("AFTER RETIRE"), timestamp: ms(1235) });
    w.write("video", 2000, 3).finish();
    await sleep(100);
    assert.equal(c.seals - before, 0);
    assert.equal(await settled, true);
    g.finish();
  });
  await w.dec.close();
});

test("V5b queued writes and a held seal: zero new seals after retire, held ciphertext never reaches the relay", async () => {
  const w = await world({ tracks: { video: 1000 }, refreshMs: 60_000 });
  const pub = await w.startPublisher();
  await until(() => pub.b.snapshot.has("video"), "publisher sees video");
  const physical = String(await pub.generation.name("video"));
  const relayBc = (await follow(w.relay, w.abs(pub.epoch)))!;
  const relaySub = relayBc.track(physical).subscribe(SUB);
  const relayed: number[] = [];
  void (async () => {
    for (let g = await relaySub.recvGroup(); g; g = await relaySub.recvGroup())
      for (let f = await g.readFrame(); f; f = await g.readFrame()) relayed.push(f.payload.byteLength);
  })().catch(() => {});
  await countingCrypto(async (c) => {
    let release!: () => void;
    c.gate = new Promise<void>((r) => (release = r));
    // One seal starts and is held. The other four frames wait in the LOCAL group (the bridge awaits
    // each write), so this proves the held-seal discard; pinned abort semantics cover queued writes.
    const g = w.write("video", 3000, 5);
    await until(() => c.seals === 1, "first seal held");
    const settled = pub.b.retire();
    release();
    await sleep(100);
    assert.equal(c.seals, 1, "queued writes were rejected before admitting a nonce");
    assert.equal(relayed.length, 0, "the held seal's ciphertext was discarded, not written");
    assert.equal(await settled, true);
    g.finish();
  });
  relaySub.close();
  await w.dec.close();
});

test("V5c retire during start (no local broadcast yet) wakes start; nothing is routed; tasks settle", async () => {
  const relay = new Origin.Producer();
  const local = new Origin.Producer();
  const c = new Credential({ context: enc.encode("mjolnir-call/v1/x/r/alice"), kid: 1, secret: new Uint8Array(32).fill(3) });
  const generation = c.produce();
  const path = Path.join(Path.from("t/o/r/alice"), Path.from(generation.epoch));
  const b = new EncryptBridge({ local, localPath: Path.from("never"), relay, path, generation });
  const started = b.start();
  await sleep(20);
  assert.equal(await b.retire(), true);
  await Promise.race([started, sleep(1000).then(() => assert.fail("start did not wake on retire"))]);
  assert.equal(await follow(relay, path, 100), undefined);
  // A local broadcast appearing afterwards changes nothing.
  local.route(Path.from("never"), { hidden: false }).broadcast.createTrack("video", {});
  await sleep(50);
  assert.equal(await follow(relay, path, 100), undefined);
  assert.equal(b.load.tasks, 0);
});

// ---------------------------------------------------------------- F2 ownership

async function protectedFixture(name = "video") {
  const c = new Credential({ context: enc.encode("mjolnir-call/v1/test"), kid: 1, secret: new Uint8Array(32) });
  const gen = c.produce();
  const net = new NetBroadcast.Producer();
  const bc = new Broadcast.Producer(net, gen);
  const out = await bc.createTrack(name, { timescale: Time.Timescale.MILLI });
  return { c, gen, net, bc, out };
}
function countingRemote(remote: any, counts: { subs: number; closes: number }) {
  return new Proxy(remote, {
    get(t, k) {
      if (k !== "track") return bound(t, k);
      return (n: string) =>
        new Proxy(t.track(n), {
          get(tt, kk) {
            if (kk !== "subscribe") return bound(tt, kk);
            return (s: any) => {
              counts.subs++;
              const sub = tt.subscribe(s);
              return new Proxy(sub, {
                get(st, sk) {
                  if (sk !== "close") return bound(st, sk);
                  return () => {
                    counts.closes++;
                    return st.close();
                  };
                },
              });
            };
          },
        });
    },
  });
}

test("V3 (R3 inverse) parent close cancels owned tracks/groups and closes raw subscriptions", async () => {
  const f = await protectedFixture();
  const g = f.out.createGroup(10n);
  await g.writeFrame(Time.Timestamp.fromMillis(10), new Uint8Array([1]));
  const counts = { subs: 0, closes: 0 };
  const r = new ProtectedReader(countingRemote(f.net.consume(), counts), f.c.consume(f.gen.epoch));
  const t = await r.open("video", SUB);
  const owned = (await t.recvGroup())!;
  const pendingRecv = t.recvGroup().then((v) => ({ v }), (e) => ({ e: e.code }));
  r.close();
  await assert.rejects(owned.read(), (e: any) => e.code === "closed");
  assert.deepEqual(await pendingRecv, { e: "cancelled" });
  assert.equal(t.live.size, 0);
  assert.equal(r.tracks, 0);
  assert.ok(counts.closes >= 1, "raw subscription closed");
  f.bc.close();
});

test("V3b close during an in-flight open: open rejects, its raw subscription is released", async () => {
  const f = await protectedFixture();
  const counts = { subs: 0, closes: 0 };
  const consuming = f.c.consume(f.gen.epoch);
  // Hold the physical-name resolution so close lands inside open.
  let release!: () => void;
  const held = new Promise<void>((r) => (release = r));
  const slow = new Proxy(consuming, {
    get(t, k) {
      if (k !== "name") return bound(t, k);
      return async (s: string) => {
        await held;
        return t.name(s);
      };
    },
  });
  const r = new ProtectedReader(countingRemote(f.net.consume(), counts), slow as any);
  const opening = r.open("video", SUB).then((v) => ({ v }), (e) => ({ e: e.code }));
  r.close();
  release();
  assert.deepEqual(await opening, { e: "closed" });
  assert.equal(counts.subs, 0, "no raw subscription created after close");
  f.bc.close();
});

test("V6 (R6 inverse) probe timeout closes its subscriber; a late frame is never decrypted; close settles", async () => {
  const f = await protectedFixture("bridge.tracks");
  const g = f.out.createGroup(10n);
  const opaque = String(await f.c.path("call"));
  let now = 0;
  let deadline: (() => void) | undefined;
  const counts = { subs: 0, closes: 0 };
  const events: BridgeEvent[] = [];
  const d = new DecryptBridge({
    credential: f.c,
    policy: new InstancePolicy({ profile: "moq-e2ee-01-wip", kid: 1, label: "alice", opaque }),
    local: new Origin.Producer(),
    localPath: Path.from("mirror"),
    connect: async () => countingRemote(f.net.consume(), counts),
    now: () => now,
    timers: {
      set(fn, ms) {
        if (ms === LIMITS.probeDeadlineMs + 1) deadline = fn;
        return fn;
      },
      clear() {},
    },
    report: (e) => events.push(e),
  });
  d.announce(`alice/${opaque}/${f.gen.epoch}`);
  await until(() => counts.subs === 1, "manifest subscribed");
  now = 1501;
  deadline!();
  assert.ok(events.some((e) => e.kind === "probe_timeout"));
  assert.ok(counts.closes >= 1, "timed-out probe released its raw subscription");
  await countingCrypto(async (c) => {
    await g.writeFrame(Time.Timestamp.fromMillis(10), enc.encode("{}"));
    await sleep(30);
    assert.equal(c.opens, 0, "late frame not decrypted");
  });
  assert.equal(await d.close(), true);
  assert.equal(d.load.tasks, 0);
  g.finish();
  f.bc.close();
});

test("V7 after DecryptBridge.close: no report, policy change or mirror write; owned tasks settled", async () => {
  const w = await world();
  const { b, epoch } = await w.startPublisher();
  w.dec.announce(w.rel(epoch));
  await until(() => w.events.some((e) => e.kind === "manifest_applied"), "manifest");
  const g = w.write("video", 5000, 1);
  await sleep(50);
  assert.equal(await w.dec.close(), true);
  const nEvents = w.events.length;
  const policy = JSON.stringify(w.dec.policy.inspect(), (_, x) => (typeof x === "bigint" ? String(x) : x));
  g.writeFrame({ payload: enc.encode("late"), timestamp: ms(5001) });
  w.write("video", 6000, 2).finish();
  await sleep(300); // several manifest refreshes
  assert.equal(w.events.length, nEvents);
  assert.equal(JSON.stringify(w.dec.policy.inspect(), (_, x) => (typeof x === "bigint" ? String(x) : x)), policy);
  assert.equal(await follow(w.subLocal, w.mirrorPath, 100), undefined);
  assert.deepEqual(w.dec.load, { epochs: 0, generations: 0, media: 0, meta: 0, mirrors: 0, tasks: 0, connecting: 0 });
  g.finish();
  await b.retire();
});

// ---------------------------------------------------------------- F3 bounds

test("V2 (R2 inverse) snapshot churn: C1 admits before allocation; state plateaus at caps", async () => {
  const w = await world();
  const generation = w.c.produce();
  const route = w.relay.route(w.abs(generation.epoch), { hidden: true, instance: { id: Epoch.instance(generation.epoch), epoch: 0n } });
  const bc = new Broadcast.Producer(route.broadcast, generation);
  const manifest = await bc.createTrack("bridge.tracks", { timescale: Time.Timescale.MILLI });
  route.announce();
  w.dec.announce(w.rel(generation.epoch));
  for (let batch = 0; batch < 10; batch++) {
    const snap = new Map(Array.from({ length: 32 }, (_, i) => [`t${batch * 32 + i}`, meta] as const));
    const g = manifest.createGroup(BigInt(100 + batch));
    await g.writeFrame(ms(100 + batch), encodeManifest(snap));
    g.finish();
    await until(() => w.dec.applied(generation.epoch) === BigInt(100 + batch), `snapshot ${batch}`);
    const load = w.dec.load;
    assert.ok(load.meta <= LIMITS.tracksPerInstance - 1 && load.media <= LIMITS.tracksPerInstance - 1, JSON.stringify(load));
    // Mirrors persist with their marks (round 3): bounded by C1 admission for the epoch life.
    assert.ok(load.mirrors <= LIMITS.tracksPerInstance - 1, `mirrors ${load.mirrors}`);
  }
  assert.equal(w.dec.policy.inspect().tracks.length, LIMITS.tracksPerInstance);
  assert.equal(w.dec.load.meta, LIMITS.tracksPerInstance - 1);
  const refused = w.events.filter((e) => e.kind === "track_refused" && e.reason === "track_limit").length;
  assert.equal(refused, 320 - (LIMITS.tracksPerInstance - 1));
  // Every admitted name keeps its mirror track for the epoch's life (127), none for refused names.
  const mirror = (await follow(w.subLocal, w.mirrorPath))!;
  const listing = mirror.tracks();
  let live = 0;
  for (let e = await listing.next(); e && e.kind !== "synced"; e = await listing.next()) if (e.kind === "added") live++;
  assert.equal(live, LIMITS.tracksPerInstance - 1);
  listing.close();
  await w.dec.close();
  bc.close();
  route.withdraw();
});

test("V8 probe generations: bounded, fail closed when full, never rebound (Q4 inverse)", async () => {
  const f = await protectedFixture("bridge.tracks");
  const g = f.out.createGroup(10n);
  await g.writeFrame(ms(10), enc.encode("{}"));
  g.finish();
  const opaque = String(await f.c.path("call"));
  const physical = String(await f.gen.name("bridge.tracks"));
  const empty = new NetBroadcast.Producer();
  let now = 0;
  const events: BridgeEvent[] = [];
  const bindings: unknown[] = [];
  const credential = new Proxy(f.c, {
    get(t, k) {
      if (k !== "consume") return bound(t, k);
      return (epoch: any) => {
        const x = t.consume(epoch);
        if (epoch === f.gen.epoch) bindings.push(x);
        return x;
      };
    },
  });
  // The real epoch's ciphertext arrives with a flipped byte: every probe of it is a bad-tag open.
  const flip = (remote: any) => {
    const sub = remote.track(physical);
    void sub;
    return new Proxy(remote, {
      get(t, k) {
        if (k !== "track") return bound(t, k);
        return (n: string) =>
          n !== physical
            ? t.track(n)
            : new Proxy(t.track(n), {
                get(tt, kk) {
                  if (kk !== "subscribe") return bound(tt, kk);
                  return (x: any) =>
                    new Proxy(tt.subscribe(x), {
                      get(st, sk) {
                        if (sk !== "recvGroup") return bound(st, sk);
                        return async () => {
                          const gg = await st.recvGroup();
                          return (
                            gg &&
                            new Proxy(gg, {
                              get(gt, gk) {
                                if (gk !== "readFrameIndex") return bound(gt, gk);
                                return async (...a: any[]) => {
                                  const fr = await gt.readFrameIndex(...a);
                                  if (!fr) return fr;
                                  const payload = fr.payload.slice();
                                  payload[0] ^= 1;
                                  return { ...fr, payload };
                                };
                              },
                            })
                          );
                        };
                      },
                    });
                },
              });
      },
    });
  };
  const d = new DecryptBridge({
    credential,
    policy: new InstancePolicy({ profile: "moq-e2ee-01-wip", kid: 1, label: "alice", opaque }),
    local: new Origin.Producer(),
    localPath: Path.from("mirror"),
    connect: async (epoch) => (epoch === f.gen.epoch ? flip(f.net.consume()) : empty.consume()),
    now: () => now,
    timers: { set: () => undefined, clear() {} },
    report: (e) => events.push(e),
  });
  const probe = async (epoch: string) => {
    const n = events.length;
    const p = `alice/${opaque}/${epoch}`;
    d.announce(p);
    await until(() => events.slice(n).some((e) => e.kind === "probe_failed" || e.kind === "probe_ended" || e.kind === "probe_refused"), `probe ${epoch}`);
    d.withdraw(p);
    now += 61_000; // past every bar/backoff and the probe budget window
    return events.slice(n).find((e) => e.kind === "probe_failed" || e.kind === "probe_ended" || e.kind === "probe_refused")!.kind;
  };
  // Real epochs are UUIDv7 in the current era; fixture epochs below are lower and distinct.
  assert.equal(await probe(f.gen.epoch), "probe_failed");
  for (let i = 1; i < BRIDGE_LIMITS.probeGenerations; i++) assert.equal(await probe(`${i.toString(16).padStart(8, "0")}-0000-7000-8000-000000000000`), "probe_ended");
  assert.equal(d.load.generations, BRIDGE_LIMITS.probeGenerations);
  // Full of reusable epochs (no accepted mark): a NEW epoch is refused, nothing is evicted.
  assert.equal(await probe("0000ffff-0000-7000-8000-000000000000"), "probe_refused");
  assert.equal(d.load.generations, BRIDGE_LIMITS.probeGenerations);
  // The spent epoch re-announced is probed under the SAME generation: its accounting persists.
  assert.equal(await probe(f.gen.epoch), "probe_failed");
  assert.equal(bindings.length, 1);
  // A second bridge cannot take over the policy (and so rebind its keys).
  assert.throws(() => new DecryptBridge({ ...({} as any), policy: (d as any).policy, credential: f.c, connect: async () => undefined, local: new Origin.Producer(), localPath: Path.from("m2") }));
  assert.equal(await d.close(), true);
  f.bc.close();
  empty.close();
});

test("V9 publisher: lifetime name cap before allocation; one pump per name; bounded copies", async () => {
  const w = await world({ tracks: {}, refreshMs: 60_000 });
  const { b } = await w.startPublisher();
  for (let i = 0; i < BRIDGE_LIMITS.publisherNames + 10; i++) {
    const t = w.plain.broadcast.createTrack(`n${i}`, { timescale: 1000 as Time.Timescale });
    await until(() => b.snapshot.has(`n${i}`) || w.pubEvents.some((e) => e.kind === "listing_refused" && e.track === `n${i}`), `n${i}`);
    t.abort(new Error("rotate"));
    await until(() => !b.snapshot.has(`n${i}`), `n${i} removed`);
  }
  assert.equal(b.load.names, BRIDGE_LIMITS.publisherNames);
  assert.equal(w.pubEvents.filter((e) => e.kind === "listing_refused" && e.reason === "name_limit").length, 10);
  // Many open groups on one track: concurrent copies plateau at the cap.
  const t = w.plain.broadcast.createTrack("n0", { timescale: 1000 as Time.Timescale });
  await until(() => b.snapshot.has("n0"), "n0 relisted");
  for (let i = 0; i < BRIDGE_LIMITS.publisherGroupsPerTrack + 20; i++) {
    const g = t.createGroup(BigInt(100_000 + i));
    g.writeFrame({ payload: enc.encode("x"), timestamp: ms(100_000 + i) });
  }
  await sleep(100);
  assert.ok(b.load.copies <= BRIDGE_LIMITS.publisherGroupsPerTrack, `copies ${b.load.copies}`);
  assert.equal(await b.retire(), true);
  assert.equal(b.load.copies, 0);
  await w.dec.close();
});

// ---------------------------------------------------------------- F5 encoder

test("V4 (R4 inverse) __proto__ is encoded and round-trips", () => {
  const bytes = encodeManifest(new Map([["__proto__", meta]]));
  assert.equal(new TextDecoder().decode(bytes), '{"__proto__":{"timescale":1000,"maxAgeMs":null,"priority":0}}');
  const r = parseManifest(bytes);
  assert.ok(r.ok && r.snapshot.get("__proto__")?.timescale === 1000);
});

// ---------------------------------------------------------------- round 3 (review 23db37c9)

test("W1 an epoch the connector never reached binds no generation; acceptance releases only below-mark generations; those epochs are never probed again", { timeout: 40_000 }, async () => {
  const w = await world();
  const low = (i: number) => `${i.toString(16).padStart(8, "0")}-0000-7000-8000-000000000000`;
  const probed = async (e: string, what: string) => {
    w.dec.announce(w.rel(e));
    await until(() => w.events.some((x) => (x.kind === "probe_timeout" || x.kind === "probe_ended") && x.epoch === e), `${what} ${e}`, 5000);
    w.dec.withdraw(w.rel(e));
  };
  // Paths nothing is announced at: the connector returns no remote. Until mjolnir-rurh.9.2.8 each
  // of them was bound a generation all the same, and this test expected three.
  const missed = [1, 2, 3].map(low);
  for (const e of missed) await probed(e, "missed");
  assert.equal(w.dec.load.generations, 0);
  // Epochs the reader reaches: a broadcast is announced at each path and has no manifest.
  const reached = [4, 5, 6].map(low);
  const routes = reached.map((e) => {
    const route = w.relay.route(w.abs(e), { hidden: true, instance: { id: Epoch.instance(e as Epoch.Valid), epoch: 0n } });
    route.announce();
    return route;
  });
  for (const e of reached) await probed(e, "reached");
  assert.equal(w.dec.load.generations, 3);
  const { b, epoch } = await w.startPublisher();
  w.dec.announce(w.rel(epoch));
  await until(() => w.events.some((x) => x.kind === "accepted" && x.epoch === epoch), "accepted", 6000);
  assert.equal(w.dec.load.generations, 0); // all three were below the new mark
  const n = w.events.length;
  for (const e of [...missed, ...reached]) w.dec.announce(w.rel(e));
  await sleep(400);
  assert.ok(!w.events.slice(n).some((x) => "epoch" in x && [...missed, ...reached].includes((x as any).epoch)), "below-mark epoch probed");
  for (const r of routes) r.withdraw();
  await b.retire();
  await w.dec.close();
});

/** A hand-driven publisher: manifest snapshots and video groups under the test's control. */
async function manual(w: Awaited<ReturnType<typeof world>>) {
  const gen = w.c.produce();
  const route = w.relay.route(w.abs(gen.epoch), { hidden: true, instance: { id: Epoch.instance(gen.epoch), epoch: 0n } });
  const bc = new Broadcast.Producer(route.broadcast, gen);
  const manifest = await bc.createTrack("bridge.tracks", { timescale: Time.Timescale.MILLI });
  const video = await bc.createTrack("video", { timescale: Time.Timescale.MILLI });
  route.announce();
  let n = 100;
  const snapshot = async (on: boolean) => {
    const at = n++;
    const g = manifest.createGroup(BigInt(at));
    await g.writeFrame(ms(at), encodeManifest(new Map(on ? [["video", meta]] : [])));
    g.finish();
    await until(() => w.dec.applied(gen.epoch) === BigInt(at), `snapshot ${at}`);
  };
  return { gen, route, bc, manifest, video, snapshot, close: () => (bc.close(), route.withdraw()) };
}
const text = (f: any) => new TextDecoder().decode(f.payload);

test("W2 (Q3 inverse) parking keeps the actual mirror: the same mirror group continues after re-listing", async () => {
  const w = await world({ tracks: {} });
  const m = await manual(w);
  w.dec.announce(w.rel(m.gen.epoch));
  await m.snapshot(true);
  const old = await w.mirrored("video");
  const group = m.video.createGroup(7000n);
  await group.writeFrame(ms(7000), enc.encode("frame0"));
  const og = (await old.recvGroup())!;
  assert.equal(text(await og.readFrame()), "frame0");
  await m.snapshot(false);
  await until(() => w.events.some((e) => e.kind === "track_parked"), "parked");
  await m.snapshot(true);
  await until(() => w.events.some((e) => e.kind === "track_reopened"), "reopened");
  await group.writeFrame(ms(7001), enc.encode("frame1"));
  // The consumer holding the ORIGINAL mirror group receives the continuation.
  const f1 = await Promise.race([og.readFrame(), sleep(2000).then(() => "timeout")]);
  assert.equal(typeof f1 === "string" ? f1 : text(f1), "frame1");
  assert.deepEqual(w.dec.policy.inspect().tracks.find((t) => t.name === "video")!.mark, { group: 7000n, index: 1 });
  group.finish();
  old.close();
  await w.dec.close();
  m.close();
});

test("W2b park/re-add with failures: failures stay charged to C1; reopens are rate-bounded per epoch", async () => {
  const w = await world({ tracks: {} });
  const m = await manual(w);
  const physical = String(await w.c.consume(m.gen.epoch as any).name("video"));
  let corrupt = 0;
  w.setEdit((remote: any) =>
    editTrack(remote, () => physical, (f: any) => (f && corrupt > 0 ? (corrupt--, { ...f, index: f.index + 1 }) : f)),
  );
  w.dec.announce(w.rel(m.gen.epoch));
  await m.snapshot(true);
  const resubs = () => w.dec.policy.inspect().tracks.find((t) => t.name === "video")!.resubs;
  // 1. failure: one charged resubscription.
  corrupt = 1;
  const g1 = m.video.createGroup(8000n);
  await g1.writeFrame(ms(8000), enc.encode("a"));
  g1.finish();
  await until(() => w.events.some((e) => e.kind === "track_failed"), "failure 1");
  await until(() => resubs() === 1, "charged once");
  // 2. park + re-add: uncharged reopen of a live handle.
  await m.snapshot(false);
  await m.snapshot(true);
  await until(() => w.events.filter((e) => e.kind === "track_reopened").length === 1, "reopen 1");
  assert.equal(resubs(), 1);
  // 3. failure after reopen: charged again (no bypass).
  corrupt = 1;
  const g2 = m.video.createGroup(9000n);
  await g2.writeFrame(ms(9000), enc.encode("b"));
  g2.finish();
  await until(() => resubs() === 2, "charged twice");
  // 4. reopens beyond 6 per minute are refused (C1 failure budget untouched).
  for (let i = 0; i < 6; i++) {
    await m.snapshot(false);
    await m.snapshot(true);
  }
  await until(() => w.events.some((e) => e.kind === "track_refused" && e.reason === "reopen_rate"), "reopen rate");
  assert.equal(w.events.filter((e) => e.kind === "track_reopened").length, BRIDGE_LIMITS.reopensPerWindow);
  assert.equal(resubs(), 2);
  await w.dec.close();
  m.close();
});

test("W3 (Q1 inverse) uncancellable connector: one outstanding call, no task growth, close settles, late remotes closed", async () => {
  const c = new Credential({ context: enc.encode("mjolnir-call/v1/test"), kid: 1, secret: new Uint8Array(32) });
  const opaque = String(await c.path("call"));
  let now = 0;
  let deadline: (() => void) | undefined;
  const releases: ((x: any) => void)[] = [];
  const events: BridgeEvent[] = [];
  const d = new DecryptBridge({
    credential: c,
    policy: new InstancePolicy({ profile: "moq-e2ee-01-wip", kid: 1, label: "alice", opaque }),
    local: new Origin.Producer(),
    localPath: Path.from("mirror"),
    now: () => now,
    connect: () => new Promise((r) => releases.push(r)), // ignores the signal
    timers: {
      set(fn, ms) {
        if (ms === LIMITS.probeDeadlineMs + 1) deadline = fn;
        return fn;
      },
      clear() {},
    },
    report: (e) => events.push(e),
  });
  for (let i = 1; i <= 20; i++) {
    const p = `alice/${opaque}/${i.toString(16).padStart(8, "0")}-0000-7000-8000-000000000000`;
    d.announce(p);
    now += 1501;
    deadline?.();
    deadline = undefined;
    d.withdraw(p);
    now += 60_000;
    await sleep(1);
  }
  assert.equal(releases.length, 1, "no second connector call while one is outstanding");
  assert.equal(d.load.connecting, 1);
  assert.ok(d.load.tasks <= 1, `tasks ${d.load.tasks}`);
  const closing = d.close();
  assert.equal(await Promise.race([closing, sleep(200).then(() => "pending")]), true);
  let closed = 0;
  releases[0]({ close: () => closed++ });
  await sleep(10);
  assert.equal(closed, 1, "late remote closed");
  assert.equal(d.load.connecting, 0);
  const after = events.length;
  await sleep(50);
  assert.equal(events.length, after, "no late callbacks");
});

test("W3b cancellable connector: deadline and close while connecting release the Following", async () => {
  const relay = new Origin.Producer();
  let follows = 0;
  let closes = 0;
  const counted = new Proxy(relay, {
    get(t, k) {
      if (k !== "follow") return bound(t, k);
      return (p: any, o?: any) => {
        follows++;
        const f = t.follow(p, o);
        return new Proxy(f, { get: (ft, fk) => (fk === "close" ? () => (closes++, ft.close()) : bound(ft, fk)) });
      };
    },
  });
  const c = new Credential({ context: enc.encode("mjolnir-call/v1/test"), kid: 1, secret: new Uint8Array(32) });
  const opaque = String(await c.path("call"));
  let now = 0;
  let deadline: (() => void) | undefined;
  const d = new DecryptBridge({
    credential: c,
    policy: new InstancePolicy({ profile: "moq-e2ee-01-wip", kid: 1, label: "alice", opaque }),
    local: new Origin.Producer(),
    localPath: Path.from("mirror"),
    now: () => now,
    connect: followConnector(counted as Origin.Producer, (e) => Path.from(`t/o/r/alice/${opaque}/${e}`)),
    timers: {
      set(fn, ms) {
        if (ms === LIMITS.probeDeadlineMs + 1) deadline = fn;
        return fn;
      },
      clear() {},
    },
  });
  const e1 = "00000001-0000-7000-8000-000000000000";
  d.announce(`alice/${opaque}/${e1}`);
  await until(() => follows === 1, "following");
  now += 1501;
  deadline!();
  await until(() => closes === 1, "deadline closed the following");
  await until(() => d.load.connecting === 0, "connection slot released");
  d.withdraw(`alice/${opaque}/${e1}`);
  now += 60_000;
  const e2 = "00000002-0000-7000-8000-000000000000";
  d.announce(`alice/${opaque}/${e2}`);
  await until(() => follows === 2, "second following");
  assert.equal(await d.close(), true);
  assert.equal(closes, 2, "close released the pending following");
});

test("W4 (Q2 inverse) manifest refreshes coalesce behind a held seal; retire clears the pending write", async () => {
  const w = await world({ tracks: {} });
  const generation = w.c.produce();
  let tick: (() => void) | undefined;
  const b = new EncryptBridge({ local: w.pubLocal, localPath: Path.from("local/cam"), relay: w.relay, path: w.abs(generation.epoch), generation, timers: { set(fn) { tick = fn; return fn; }, clear() {} } });
  await b.start();
  await sleep(30);
  await countingCrypto(async (c) => {
    let release!: () => void;
    c.gate = new Promise<void>((r) => (release = r));
    tick!();
    await until(() => c.seals === 1, "held manifest seal");
    for (let i = 0; i < 200; i++) tick!();
    assert.ok(b.load.tasks <= 2, `tasks ${b.load.tasks}`);
    assert.equal(c.seals, 1);
    release();
    await until(() => c.seals === 2, "one coalesced write");
    await sleep(50);
    assert.equal(c.seals, 2, `exactly one coalesced write for 200 ticks (seals ${c.seals})`);
    // Retire while a write is held and another pending: no new seal, settles.
    c.gate = new Promise<void>((r) => (release = r));
    tick!();
    await until(() => c.seals === 3, "held again");
    tick!();
    const retired = b.retire();
    release();
    assert.equal(await retired, true);
    await sleep(30);
    assert.equal(c.seals, 3);
  });
  await w.dec.close();
});

test("W4b media copies (active + draining) stay bounded behind a held seal", async () => {
  const w = await world({ tracks: { video: 1000 }, refreshMs: 60_000 });
  const { b } = await w.startPublisher();
  await until(() => b.snapshot.has("video"), "video");
  await countingCrypto(async (c) => {
    let release!: () => void;
    c.gate = new Promise<void>((r) => (release = r));
    // Paced so the local subscriber delivers every group (it skips to the newest when behind).
    for (let i = 0; i < 100; i++) {
      const g = w.local.video.createGroup(BigInt(200_000 + i));
      g.writeFrame({ payload: enc.encode("x"), timestamp: ms(200_000 + i) });
      await sleep(2);
      assert.ok(b.load.copies <= BRIDGE_LIMITS.publisherGroupsPerTrack, `copies ${b.load.copies} at ${i}`);
    }
    await sleep(50);
    assert.ok(b.load.copies <= BRIDGE_LIMITS.publisherGroupsPerTrack, `copies ${b.load.copies}`);
    assert.ok(b.load.tasks <= BRIDGE_LIMITS.publisherGroupsPerTrack + 4, `tasks ${b.load.tasks}`);
    assert.ok(w.pubEvents.some((e) => e.kind === "group_refused" && e.error === "pending_limit"));
    assert.equal(c.seals, 1);
    const retired = b.retire();
    release();
    assert.equal(await retired, true);
  });
  await w.dec.close();
});

// ---------------------------------------------------------------- round 4 (review 111ef5cd)

test("W5 (P1 inverse) track replacement behind a held seal: unsettled copies stay at the cap across pumps", { timeout: 30_000 }, async () => {
  const w = await world({ tracks: { video: 1000 }, refreshMs: 60_000 });
  const pub = await w.startPublisher();
  const { b } = pub;
  await until(() => b.snapshot.has("video"), "listed");
  await sleep(30);
  const cap = BRIDGE_LIMITS.publisherGroupsPerTrack;
  let maxCopies = 0;
  let maxTasks = 0;
  await countingCrypto(async (c) => {
    let release!: () => void;
    c.gate = new Promise<void>((r) => (release = r));
    for (let i = 0; i < 80; i++) {
      const g = w.local.video.createGroup(BigInt(200_000 + i));
      g.writeFrame({ payload: enc.encode("held"), timestamp: ms(200_000 + i) });
      await sleep(5);
      w.plain.broadcast.removeTrack("video");
      await until(() => !b.snapshot.has("video"), "removed");
      w.local.video = w.plain.broadcast.createTrack("video", { timescale: Time.Timescale.MILLI });
      await until(() => b.snapshot.has("video"), "relisted");
      maxCopies = Math.max(maxCopies, b.load.copies);
      maxTasks = Math.max(maxTasks, b.load.tasks);
      assert.ok(b.load.copies <= cap, `copies ${b.load.copies} at ${i}`);
      // copies + current pump loop + listing + at most one manifest write (+1 replaced pump ending)
      assert.ok(b.load.tasks <= cap + 4, `tasks ${b.load.tasks} at ${i}`);
    }
    assert.equal(maxCopies, cap, "the cap was actually reached");
    assert.ok(w.pubEvents.some((e) => e.kind === "group_refused" && e.error === "pending_limit"), "excess refused");
    // Release: every held/queued copy settles and its permit is returned.
    release();
    await until(() => b.load.copies === 0, "permits returned");
    await until(() => b.load.tasks <= 2, `tasks drained (${b.load.tasks})`); // listing + current pump
    // Capacity is usable again: a new group is admitted and sealed.
    const sealsBefore = c.seals;
    const g = w.local.video.createGroup(400_000n);
    g.writeFrame({ payload: enc.encode("after"), timestamp: ms(400_000) });
    g.finish();
    await until(() => c.seals > sealsBefore, "new group sealed after capacity freed");
    const retired = b.retire();
    assert.equal(await retired, true);
    assert.equal(b.load.tasks, 0);
    assert.equal(b.load.copies, 0);
  });
  console.log(`W5 max copies ${maxCopies}, max tasks ${maxTasks}`);
  await w.dec.close();
});

test("W5b retire while replaced copies are still draining: no new seal, all permits and tasks settle", async () => {
  const w = await world({ tracks: { video: 1000 }, refreshMs: 60_000 });
  const { b } = await w.startPublisher();
  await until(() => b.snapshot.has("video"), "listed");
  await sleep(30);
  await countingCrypto(async (c) => {
    let release!: () => void;
    c.gate = new Promise<void>((r) => (release = r));
    for (let i = 0; i < 10; i++) {
      const g = w.local.video.createGroup(BigInt(300_000 + i));
      g.writeFrame({ payload: enc.encode("held"), timestamp: ms(300_000 + i) });
      await sleep(5);
      w.plain.broadcast.removeTrack("video");
      await until(() => !b.snapshot.has("video"), "removed");
      w.local.video = w.plain.broadcast.createTrack("video", { timescale: Time.Timescale.MILLI });
      await until(() => b.snapshot.has("video"), "relisted");
    }
    assert.ok(b.load.copies >= 1 && b.load.active === 0, JSON.stringify(b.load)); // all draining
    const seals = c.seals;
    const retired = b.retire();
    release();
    assert.equal(await retired, true);
    await sleep(30);
    assert.equal(c.seals, seals, "no seal started after retire");
    assert.deepEqual({ copies: b.load.copies, tasks: b.load.tasks }, { copies: 0, tasks: 0 });
  });
  await w.dec.close();
});
