// Regressions for C2 product review c17cba40 (mjolnir-rurh.9.6), findings F1–F5. Each V test is
// the inverse of the review's retained observation R2–R6 plus the cases its "finite next proof"
// lists. Real pinned @moq/e2ee/@moq/net (moq 4a6f522); in-process origins; Bun.
import { test } from "node:test";
import assert from "node:assert/strict";
import { Broadcast as NetBroadcast, Origin, Path, Time } from "@moq/net";
import { Duration } from "@moq/clock";
import { Broadcast, Credential, Epoch } from "@moq/e2ee";
import * as bridge from "./bridge.ts";
import { DecryptBridge, EncryptBridge, type BridgeEvent } from "./bridge.ts";
// Read through the namespace so these regressions also run (red) against the reviewed commit.
const BRIDGE_LIMITS = (bridge as any).BRIDGE_LIMITS ?? { probeGenerations: 256, publisherNames: 128, publisherGroupsPerTrack: 32 };
import { encodeManifest, parseManifest } from "./manifest.ts";
import { ProtectedReader } from "./owned-reader.ts";
import { InstancePolicy, LIMITS } from "./reader-policy.ts";
import { enc, follow, ms, sleep, until, world } from "./pinned-support.ts";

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
    const g = w.write("video", 3000, 5); // one seal starts and is held; four writes queue behind it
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
  assert.deepEqual(w.dec.load, { epochs: 0, generations: 0, media: 0, meta: 0, mirrors: 0, tasks: 0 });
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
    assert.ok(load.mirrors <= 32, `live mirrors ${load.mirrors}`);
  }
  assert.equal(w.dec.policy.inspect().tracks.length, LIMITS.tracksPerInstance);
  assert.equal(w.dec.load.meta, LIMITS.tracksPerInstance - 1);
  const refused = w.events.filter((e) => e.kind === "track_refused" && e.reason === "track_limit").length;
  assert.equal(refused, 320 - (LIMITS.tracksPerInstance - 1));
  // Live mirror tracks are only the current snapshot's admitted names (all refused here: 0).
  const mirror = (await follow(w.subLocal, w.mirrorPath))!;
  const listing = mirror.tracks();
  let live = 0;
  for (let e = await listing.next(); e && e.kind !== "synced"; e = await listing.next()) if (e.kind === "added") live++;
  assert.equal(live, 0);
  listing.close();
  await w.dec.close();
  bc.close();
  route.withdraw();
});

test("V2b removed tracks are parked (transport and mirror closed) and reopen with marks kept", async () => {
  const w = await world({ tracks: { video: 1000, audio: 1000 } });
  const { b, epoch } = await w.startPublisher();
  w.dec.announce(w.rel(epoch));
  await until(() => w.events.some((e) => e.kind === "manifest_applied" && e.names.length === 2), "both tracks");
  const v = await w.mirrored("video");
  w.write("video", 7000, 1).finish();
  const { readFrames } = await import("./pinned-support.ts");
  await readFrames(v, 1);
  const markBefore = w.dec.policy.inspect().tracks.find((t) => t.name === "video")!.mark;
  w.local.video.abort(new Error("camera off"));
  await until(() => w.events.some((e) => e.kind === "track_parked" && e.track === "video"), "parked");
  assert.equal(w.dec.load.mirrors, 1); // only audio's mirror stays live
  w.local.video = w.plain.broadcast.createTrack("video", { timescale: 1000 as Time.Timescale });
  await until(() => w.events.some((e) => e.kind === "track_reopened" && e.track === "video"), "reopened");
  assert.deepEqual(w.dec.policy.inspect().tracks.find((t) => t.name === "video")!.mark, markBefore);
  const v2 = await w.mirrored("video");
  w.write("video", 8000, 1).finish();
  assert.ok((await readFrames(v2, 1))[0].includes(":video:8000:0:"));
  assert.equal(w.dec.policy.inspect().tracks.find((t) => t.name === "video")!.resubs, 0);
  await b.retire();
  await w.dec.close();
});

test("V8 probe generations stay bounded over many distinct failed epochs", async () => {
  const f = await protectedFixture("unrelated");
  const opaque = String(await f.c.path("call"));
  let now = 0;
  const events: BridgeEvent[] = [];
  const d = new DecryptBridge({
    credential: f.c,
    policy: new InstancePolicy({ profile: "moq-e2ee-01-wip", kid: 1, label: "alice", opaque }),
    local: new Origin.Producer(),
    localPath: Path.from("mirror"),
    connect: async () => f.net.consume(), // no manifest track: every probe ends
    now: () => now,
    timers: { set: () => undefined, clear() {} },
    report: (e) => events.push(e),
  });
  const N = BRIDGE_LIMITS.probeGenerations + 40;
  for (let i = 1; i <= N; i++) {
    const epoch = `${i.toString(16).padStart(8, "0")}-0000-7000-8000-000000000000`;
    d.announce(`alice/${opaque}/${epoch}`);
    await until(() => events.some((e) => (e.kind === "probe_ended" || e.kind === "probe_failed") && e.epoch === epoch), `probe ${i}`);
    d.withdraw(`alice/${opaque}/${epoch}`); // the relay retracts it; its generation stays remembered
    assert.ok(d.load.generations <= BRIDGE_LIMITS.probeGenerations);
    now += 5_100; // stay inside 12 probes per rolling minute
  }
  assert.equal(d.load.generations, BRIDGE_LIMITS.probeGenerations);
  assert.equal(d.load.epochs, 0);
  assert.equal(await d.close(), true);
  f.bc.close();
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
