// Pinned-adapter tests: real @moq/e2ee + @moq/net at moq 4a6f522 (scripts/pinned-deps.sh). Bun only.
import { test } from "node:test";
import assert from "node:assert/strict";
import { Broadcast as NetBroadcast, Time } from "@moq/net";
import { Duration } from "@moq/clock";
import { Credential, Failure } from "@moq/e2ee";
import { OwnedGroup, ProtectedReader } from "./owned-reader.ts";

const ms = (x: number) => Time.Timestamp.fromMillis(x);
const SUB = { delay: { max: Duration.millis(120000) } };
const cred = () =>
  new Credential({ context: new TextEncoder().encode("mjolnir-call/v1/fixture/r1/alice"), kid: 1, secret: new Uint8Array(32).fill(17) });
const code = (m: string) => (e: any) => e?.code === m;
const bound = (t: any, k: PropertyKey) => {
  const v = Reflect.get(t, k, t);
  return typeof v === "function" ? v.bind(t) : v;
};

/** A publisher with groups at `starts`, each with `n` frames [start/1000, i]; plus its net broadcast. */
async function fixture(starts = [2000], n = 5, finish = true) {
  const c = cred();
  const gen = c.produce();
  const net = new NetBroadcast.Producer();
  const physical = await gen.name("video");
  const raw = net.createTrack(physical, { timescale: Time.Timescale.MILLI, maxAge: null });
  const w = await gen.produce(raw, "video");
  const outs = [];
  for (const s of starts) {
    const o = w.appendGroup(ms(s));
    for (let i = 0; i < n; i++) await o.writeFrame(ms(s + i), new Uint8Array([s / 1000, i]));
    if (finish) o.finish();
    outs.push(o);
  }
  return { c, gen, net, w, outs, consuming: c.consume(gen.epoch) };
}
/** Wrap a net broadcast consumer so its groups' readFrameIndex goes through `edit` (transport model). */
function transport(remote: any, edit: (f: any, g: any) => any) {
  return new Proxy(remote, {
    get(t, k) {
      if (k !== "track") return bound(t, k);
      return (name: string) =>
        new Proxy(t.track(name), {
          get(tt, kk) {
            if (kk !== "subscribe") return bound(tt, kk);
            return (s: any) =>
              new Proxy(tt.subscribe(s), {
                get(st, sk) {
                  if (sk !== "recvGroup") return bound(st, sk);
                  return async () => {
                    const g = await st.recvGroup();
                    if (!g) return g;
                    return new Proxy(g, {
                      get(gt, gk) {
                        if (gk !== "readFrameIndex") return bound(gt, gk);
                        return async (...a: any[]) => edit(await gt.readFrameIndex(...a), g);
                      },
                    });
                  };
                },
              });
          },
        });
    },
  });
}
const readAll = async (g: any, n: number) => {
  const out = [];
  for (let i = 0; i < n; i++) out.push((await g.read())!.index);
  return out;
};

test("P01 full group yields authenticated indices 0..4, then end", async () => {
  const s = await fixture();
  const r = new ProtectedReader(s.net.consume(), s.consuming);
  const t = await r.open("video", SUB);
  const g = (await t.recvGroup())!;
  assert.deepEqual(await readAll(g, 5), [0, 1, 2, 3, 4]);
  assert.equal(await g.read(), undefined);
  r.close();
});

test("P02 resumed group yields original indices 2..4, never renumbered", async () => {
  const s = await fixture();
  const remote = transport(s.net.consume(), (f) => f);
  // Model a relay resuming above 0: drain two frames from each raw group before the consumer reads.
  const resumed = new Proxy(remote, {
    get(t, k) {
      if (k !== "track") return bound(t, k);
      return (name: string) =>
        new Proxy(t.track(name), {
          get(tt, kk) {
            if (kk !== "subscribe") return bound(tt, kk);
            return (x: any) =>
              new Proxy(tt.subscribe(x), {
                get(st, sk) {
                  if (sk !== "recvGroup") return bound(st, sk);
                  return async () => {
                    const g = await st.recvGroup();
                    for (let i = 0; i < 2; i++) assert.ok(g.tryReadFrame());
                    return g;
                  };
                },
              });
          },
        });
    },
  });
  const r = new ProtectedReader(resumed, s.consuming);
  const g = (await (await r.open("video", SUB)).recvGroup())!;
  for (const want of [2, 3, 4]) {
    const f = (await g.read())!;
    assert.equal(f.index, want);
    assert.equal(f.plaintext[1], want);
  }
  r.close();
});

test("P03 interleaved groups keep exact frame/index association", async () => {
  const s = await fixture([2000, 4000]);
  const r = new ProtectedReader(s.net.consume(), s.consuming);
  const t = await r.open("video", SUB);
  const A = (await t.recvGroup())!;
  const B = (await t.recvGroup())!;
  assert.deepEqual(await readAll(B, 2), [0, 1]);
  const [a, b] = await Promise.all([A.read(), B.read()]);
  assert.deepEqual([a!.group, a!.index, a!.plaintext[1], b!.group, b!.index, b!.plaintext[1]], [2000n, 0, 0, 4000n, 2, 2]);
  const [a2, b2, busy] = await Promise.all([A.read(), B.read(), A.read().catch((e) => e.code)]);
  assert.equal(busy, "busy");
  assert.deepEqual([a2!.index, b2!.index], [1, 3]);
  assert.equal((await A.read())!.index, 2); // the refused read consumed nothing
  r.close();
});

test("P04 two subscriptions on two tracks do not share slots; overlapping open is busy", async () => {
  const s = await fixture([2000]);
  const audioRaw = s.net.createTrack(await s.gen.name("audio"), { timescale: Time.Timescale.MILLI, maxAge: null });
  const aw = await s.gen.produce(audioRaw, "audio");
  const ag = aw.appendGroup(ms(2000));
  for (let i = 0; i < 3; i++) await ag.writeFrame(ms(2000 + i), new Uint8Array([9, i]));
  ag.finish();
  const r = new ProtectedReader(s.net.consume(), s.consuming);
  const [v, busy] = await Promise.all([r.open("video", SUB), r.open("audio", SUB).catch((e) => e.code)]);
  assert.equal(busy, "busy");
  const a = await r.open("audio", SUB);
  const vg = (await v.recvGroup())!;
  const agp = (await a.recvGroup())!;
  await vg.read();
  const [x, y] = await Promise.all([agp.read(), vg.read()]);
  assert.deepEqual([x!.index, x!.plaintext[0], y!.index, y!.plaintext[0]], [0, 9, 1, 2]);
  r.close();
});

test("P05 cancel while raw read waits: no late frame, slot released", async () => {
  const s = await fixture([2000], 1, false);
  const r = new ProtectedReader(s.net.consume(), s.consuming);
  const t = await r.open("video", SUB);
  const g = (await t.recvGroup())!;
  assert.equal((await g.read())!.index, 0);
  const pending = g.read().then((v) => ({ v }), (e) => ({ e: e.code }));
  g.close();
  await s.outs[0].writeFrame(ms(2001), new Uint8Array([2, 1]));
  assert.deepEqual(await pending, { e: "cancelled" });
  assert.equal(t.live.size, 0);
  await assert.rejects(g.read(), code("closed"));
  r.close();
});

test("P06 cancel after index observed and while decrypt is pending: cancelled, no tuple", async () => {
  // (a) after observation: close queued from the transport's resolution, before the consumer opens.
  {
    const s = await fixture();
    let grp: any;
    const remote = transport(s.net.consume(), (f) => (f && queueMicrotask(() => grp.close()), f));
    const r = new ProtectedReader(remote, s.consuming);
    grp = (await (await r.open("video", SUB)).recvGroup())!;
    assert.deepEqual(await grp.read().then((v: any) => ({ v }), (e: any) => ({ e: e.code })), { e: "cancelled" });
    r.close();
  }
  // (b) while decrypt is pending: hold WebCrypto decrypt on a gate, close, then release it.
  {
    const s = await fixture();
    const subtle = globalThis.crypto.subtle as any;
    const real = subtle.decrypt;
    let entered!: () => void;
    const inDecrypt = new Promise<void>((res) => (entered = res));
    let release!: () => void;
    const gate = new Promise<void>((res) => (release = res));
    subtle.decrypt = async (...a: any[]) => {
      entered();
      await gate;
      return real.apply(subtle, a);
    };
    try {
      const r = new ProtectedReader(s.net.consume(), s.consuming);
      const g = (await (await r.open("video", SUB)).recvGroup())!;
      const pending = g.read().then((v) => ({ v }), (e) => ({ e: e.code }));
      await inDecrypt;
      g.close();
      release();
      assert.deepEqual(await pending, { e: "cancelled" });
      r.close();
    } finally {
      subtle.decrypt = real;
    }
  }
});

test("P07 authentication failure (renumbering transport): Failure, no tuple; slot cleared", async () => {
  const s = await fixture();
  const r = new ProtectedReader(transport(s.net.consume(), (f) => f && { ...f, index: f.index + 1 }), s.consuming);
  const g = (await (await r.open("video", SUB)).recvGroup())!;
  await assert.rejects(g.read(), (e: any) => e instanceof Failure && e.code === "authentication");
  await assert.rejects(g.read(), (e: any) => e instanceof Failure && e.code === "authentication");
  r.close();
});

test("P08 identity (index past 32 bits), oversize and network errors expose no tuple", async () => {
  const cases: [string, (f: any) => any, (e: any) => boolean][] = [
    ["identity", (f) => f && { ...f, index: 2 ** 32 }, (e) => e instanceof Failure && (e.code === "identity" || e.code === "authentication")],
    ["oversize", (f) => f && { ...f, payload: new Uint8Array(5) }, (e) => e instanceof Failure && e.code === "oversize"],
    ["network", () => { throw new Error("net reset"); }, (e) => e.message === "net reset"],
  ];
  for (const [name, edit, check] of cases) {
    const s = await fixture();
    const r = new ProtectedReader(transport(s.net.consume(), edit), s.consuming);
    const g = (await (await r.open("video", SUB)).recvGroup())!;
    await assert.rejects(g.read(), check, name);
    r.close();
  }
});

test("P09 transport pulling two raw frames per read: the opened frame keeps its own index", async () => {
  // Double read: the transport model makes one consumer read pull two raw frames.
  {
    const s = await fixture();
    const r = new ProtectedReader(
      transport(s.net.consume(), async (f, g) => f && (await g.readFrameIndex())),
      s.consuming,
    );
    const g = (await (await r.open("video", SUB)).recvGroup())!;
    // The second raw frame (index 1) is opened under nonce 1 and authenticates, but the observing
    // slot saw a single call returning it: association holds. Assert the exported index is 1, the
    // frame actually opened, never 0 or a later frame's index.
    const f = (await g.read())!;
    assert.equal(f.index, 1);
    assert.equal(f.plaintext[1], 1);
    r.close();
  }
});

test("P09b slot mutants fail closed: zero, two, missing or invalid observations", async () => {
  const mutants: [string, (slot: any) => void][] = [
    ["no observation", () => {}],
    ["two observations", (slot) => { slot.reads += 2; slot.index = 3; }],
    ["observed EOF", (slot) => { slot.reads += 1; }],
    ["negative", (slot) => { slot.reads += 1; slot.index = -1; }],
    ["past u32", (slot) => { slot.reads += 1; slot.index = 2 ** 32; }],
    ["fraction", (slot) => { slot.reads += 1; slot.index = 1.5; }],
  ];
  for (const [name, observe] of mutants) {
    const slot = { reads: 0, index: undefined };
    const owner = { release() {} } as any;
    const fake = { start: 7n, close() {}, readFrame: async () => (observe(slot), { timestamp: 0, plaintext: new Uint8Array([1]) }) };
    const g = new OwnedGroup(fake as any, slot, owner);
    await assert.rejects(g.read(), code("fail_closed"), name);
    assert.deepEqual(slot, { reads: 0, index: undefined }, name);
  }
  // EOF with an observed index is also inconsistent.
  const slot = { reads: 0, index: undefined as number | undefined };
  const fake = { start: 7n, close() {}, readFrame: async () => ((slot.reads = 1), (slot.index = 0), undefined) };
  await assert.rejects(new OwnedGroup(fake as any, slot, { release() {} } as any).read(), code("fail_closed"));
});

test("P10 live-group cap and concurrent recvGroup are refused without dropping groups", async () => {
  const s = await fixture([2000, 4000, 6000]);
  const r = new ProtectedReader(s.net.consume(), s.consuming, 2);
  const t = await r.open("video", SUB);
  const [x, y] = await Promise.all([t.recvGroup(), t.recvGroup().catch((e) => e.code)]);
  assert.ok(x);
  assert.equal(y, "busy");
  assert.ok(await t.recvGroup());
  await assert.rejects(t.recvGroup(), code("cap"));
  assert.equal(t.live.size, 2);
  x!.close();
  assert.equal(t.live.size, 1);
  r.close();
});

test("P10b room(): open below the live-group cap, pending at it, opened by a released group and by close", async () => {
  const s = await fixture([2000, 4000, 6000]);
  const r = new ProtectedReader(s.net.consume(), s.consuming, 2);
  const t = await r.open("video", SUB);
  const state = (p: Promise<void>) => Promise.race([p.then(() => "open"), new Promise((res) => setTimeout(() => res("pending"), 20))]);
  assert.equal(await state(t.room()), "open");
  const x = (await t.recvGroup())!;
  assert.equal(await state(t.room()), "open");
  const y = (await t.recvGroup())!;
  const full = t.room();
  assert.equal(t.room(), full, "one wait, however often it is asked");
  assert.equal(await state(full), "pending");
  x.close();
  assert.equal(await state(full), "open");
  // The third group was never dropped: it is received once there is room.
  const z = (await t.recvGroup())!;
  assert.equal(z.start, 6000n);
  const again = t.room();
  assert.equal(await state(again), "pending");
  t.close();
  assert.equal(await state(again), "open", "close ends the wait");
  assert.equal(await state(t.room()), "open");
  assert.ok(y.closed && z.closed);
  r.close();
});

test("P10c known: false until arrived() has seen a group, without a read; a track that ends with no group stays unknown", async () => {
  const s = await fixture([]);
  const r = new ProtectedReader(s.net.consume(), s.consuming);
  const t = await r.open("video", SUB);
  const seen = t.arrived();
  await new Promise((res) => setTimeout(res, 20));
  assert.equal(t.known, false, "no group yet");
  const o = s.w.appendGroup(ms(2000));
  await o.writeFrame(ms(2000), new Uint8Array([2, 0]));
  o.finish();
  await seen;
  assert.equal(t.known, true);
  assert.equal(t.live.size, 0, "nothing was received for it");
  assert.equal((await t.recvGroup())!.start, 2000n, "the group is still there to be received");
  // A track with no group that closes: arrived() resolves, and it stays unknown.
  const empty = await fixture([]);
  const r2 = new ProtectedReader(empty.net.consume(), empty.consuming);
  const t2 = await r2.open("video", SUB);
  const ended = t2.arrived();
  t2.close();
  await ended;
  assert.equal(t2.known, false);
  r.close();
  r2.close();
});

test("P11 same consuming generation across close and resubscribe; old handles stay dead", async () => {
  const s = await fixture();
  const r1 = new ProtectedReader(s.net.consume(), s.consuming);
  const t1 = await r1.open("video", SUB);
  const g1 = (await t1.recvGroup())!;
  assert.deepEqual(await readAll(g1, 2), [0, 1]);
  t1.close();
  await assert.rejects(g1.read(), code("closed"));
  await assert.rejects(t1.recvGroup(), code("closed"));
  const r2 = new ProtectedReader(s.net.consume(), s.consuming);
  assert.equal(r2.generation, r1.generation);
  const g2 = (await (await r2.open("video", SUB)).recvGroup())!;
  // The relay re-offers from 0; C1's tracker (not the adapter) refuses indices <= its saved mark.
  assert.deepEqual(await readAll(g2, 5), [0, 1, 2, 3, 4]);
  r1.close();
  r2.close();
});

test("P12 a subscription to a different physical name than the open is an association failure", async () => {
  const s = await fixture();
  let swapped = false;
  const remote = new Proxy(s.net.consume(), {
    get(t, k) {
      if (k !== "track") return bound(t, k);
      return (name: string) => {
        if (swapped) return t.track(name);
        swapped = true;
        return new Proxy(t.track(name), {
          get(tt, kk) {
            if (kk !== "subscribe") return bound(tt, kk);
            return (x: any) => {
              const sub = tt.subscribe(x);
              return new Proxy(sub, { get: (st, sk) => (sk === "name" ? "forged" : bound(st, sk)) });
            };
          },
        });
      };
    },
  });
  const r = new ProtectedReader(remote, s.consuming);
  await assert.rejects(r.open("video", SUB), code("association"));
  r.close();
});

// mjolnir-rurh.9.2.9. The remote, its subscriptions and its groups are the connector's code.
test("P13 a remote whose broadcast, subscription and group each throw from close() after closing: every close of the reader takes all its steps and throws nothing", async () => {
  const s = await fixture([2000, 3000], 2, false);
  const closed = { broadcast: 0, subscription: 0, group: 0 };
  const after = <T extends object>(x: T, what: keyof typeof closed, rest?: (t: any, k: PropertyKey) => unknown): T =>
    new Proxy(x, {
      get(t, k) {
        if (k === "close")
          return () => {
            (t as any).close();
            closed[what]++;
            throw new Error(`${what} failed to close`);
          };
        return rest ? rest(t, k) : bound(t, k);
      },
    });
  const remote = () =>
    after(s.net.consume(), "broadcast", (t, k) =>
      k !== "track"
        ? bound(t, k)
        : (name: string) =>
            new Proxy(t.track(name), {
              get: (tt, kk) =>
                kk !== "subscribe"
                  ? bound(tt, kk)
                  : (x: any) =>
                      after(tt.subscribe(x), "subscription", (st, sk) =>
                        sk !== "recvGroup" ? bound(st, sk) : async () => ((g) => g && after(g, "group"))(await st.recvGroup()),
                      ),
            }),
    );
  // The reader's close, with a track, two live groups and a read pending.
  const r = new ProtectedReader(remote(), s.consuming);
  const t = await r.open("video", SUB);
  const g1 = (await t.recvGroup())!;
  const g2 = (await t.recvGroup())!;
  assert.equal((await g1.read())!.index, 0);
  assert.equal((await g1.read())!.index, 1);
  const pending = g1.read().then((v) => ({ v }), (e) => ({ e: e.code }));
  assert.doesNotThrow(() => r.close());
  // The subscription is closed through the protected track and as the raw one: two calls, as ever.
  assert.deepEqual(closed, { broadcast: 1, subscription: 2, group: 2 }, "everything was closed although each close threw");
  assert.deepEqual(await pending, { e: "cancelled" });
  assert.equal(r.tracks, 0);
  assert.equal(t.closed && g1.closed && g2.closed, true);
  assert.equal(t.live.size, 0);
  // A group's own close, then its track's: the reader still counts what is left.
  const r2 = new ProtectedReader(remote(), s.consuming);
  const t2 = await r2.open("video", SUB);
  const h1 = (await t2.recvGroup())!;
  const h2 = (await t2.recvGroup())!;
  assert.doesNotThrow(() => h1.close());
  assert.equal(t2.live.size, 1, "the group was released from its track");
  assert.doesNotThrow(() => t2.close());
  assert.equal(h2.closed, true);
  assert.equal(r2.tracks, 0, "the track was released from its reader");
  assert.deepEqual(closed, { broadcast: 1, subscription: 4, group: 4 });
  assert.doesNotThrow(() => r2.close());
  assert.equal(closed.broadcast, 2);
  // An open under way when the reader is closed: its raw subscription is released, the broadcast
  // after it, and the open rejects `closed`, not with what a close threw.
  let r3!: ProtectedReader;
  let armed = true;
  const base = remote();
  const closingAtSubscribe = new Proxy(base, {
    get: (t, k) =>
      k !== "track"
        ? bound(t, k)
        : (name: string) =>
            new Proxy((t as any).track(name), {
              get: (tt, kk) =>
                kk !== "subscribe"
                  ? bound(tt, kk)
                  : (x: any) => {
                      // After the subscription is handed over and before the open has it.
                      if (armed) queueMicrotask(() => r3.close());
                      armed = false;
                      return tt.subscribe(x);
                    },
            }),
  });
  const at = { ...closed };
  r3 = new ProtectedReader(closingAtSubscribe, s.consuming);
  await assert.rejects(r3.open("video", SUB), code("closed"));
  assert.equal(closed.broadcast, at.broadcast + 1, "the broadcast was closed although the raw subscription's close threw before it");
  assert.ok(closed.subscription > at.subscription);
  assert.equal(r3.tracks, 0);
  // A refusal at the live-group cap is the refusal, whatever the refused group's close throws.
  const r4 = new ProtectedReader(remote(), s.consuming, 1);
  const t4 = await r4.open("video", SUB);
  assert.ok(await t4.recvGroup());
  const groups = closed.group;
  await assert.rejects(t4.recvGroup(), code("cap"));
  assert.equal(closed.group, groups + 1);
  r4.close();
});

// mjolnir-rurh.9.2.11. A closed reader forwards neither `track()` nor `subscribe()` to its remote.
/** `remote` counting the calls it is forwarded, with `on.track` run after its `track()` got the track. */
function counted(remote: any, on: { track?: () => void } = {}) {
  const n = { tracks: 0, subscribes: 0 };
  const tapped = new Proxy(remote, {
    get(t, k) {
      if (k !== "track") return bound(t, k);
      return (name: string) => {
        n.tracks++;
        const track = t.track(name);
        on.track?.();
        return new Proxy(track, {
          get: (tt, kk) => (kk !== "subscribe" ? bound(tt, kk) : (x: any) => (n.subscribes++, tt.subscribe(x))),
        });
      };
    },
  });
  return { remote: tapped, n };
}
test("P14 a remote that closes the reader from its track(): subscribe() is not forwarded to it and the open rejects closed", async () => {
  const s = await fixture();
  let r!: ProtectedReader;
  const c = counted(s.net.consume(), { track: () => r.close() });
  r = new ProtectedReader(c.remote, s.consuming);
  await assert.rejects(r.open("video", SUB), code("closed"));
  assert.deepEqual(c.n, { tracks: 1, subscribes: 0 });
  assert.equal(r.tracks, 0);
});
test("P15 a reader closed during its own name lookup, and during the pin's: neither track() nor subscribe() is forwarded to the remote, and the open rejects closed", async () => {
  // The first lookup of an open is the reader's, the second the pinned consumer's. The reader is
  // closed as lookup `at` resolves, ahead of whoever awaits it.
  for (const at of [1, 2, 0]) {
    const s = await fixture();
    const c = counted(s.net.consume());
    let r!: ProtectedReader;
    let lookups = 0;
    const generation = new Proxy(s.consuming, {
      get: (t, k) =>
        k !== "name"
          ? bound(t, k)
          : (semantic: string) => {
              const mine = ++lookups;
              return t.name(semantic).then((v: unknown) => (mine === at && r.close(), v));
            },
    });
    r = new ProtectedReader(c.remote, generation);
    const how = await r.open("video", SUB).then((t) => (t.close(), "opened"), (e) => e.code as string);
    if (at === 0) {
      assert.deepEqual({ how, lookups, ...c.n }, { how: "opened", lookups: 2, tracks: 1, subscribes: 1 }, "the control: two lookups, then the remote");
      r.close();
      continue;
    }
    assert.deepEqual({ how, ...c.n }, { how: "closed", tracks: 0, subscribes: 0 }, `closed as lookup ${at} resolved`);
    assert.equal(lookups, at);
    assert.equal(r.tracks, 0);
  }
});
