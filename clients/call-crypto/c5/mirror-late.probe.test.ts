// PROBE (source/probe only, no product code): does a live pinned moq-net subscriber receive an
// OLDER in-window group created after it already read a newer one? Isolates the mirror-type
// track (local Origin route, broadcast.createTrack) from the bridge and the relay.
import { test } from "node:test";
import assert from "node:assert/strict";
import { Origin, Path, Time } from "@moq/net";
import { Duration } from "@moq/clock";

const enc = new TextEncoder();
const ms = (x: number) => Time.Timestamp.fromMillis(x);
const sleep = (n: number) => new Promise((r) => setTimeout(r, n));

async function follow(origin: Origin.Producer, path: Path.Valid) {
  const req = origin.follow(path);
  for (let i = 0; i < 100; i++) {
    const f = req.active.peek();
    if (f) return f;
    await Promise.race([req.active.changed(), sleep(20)]);
  }
  throw new Error("not announced");
}

async function collect(sub: any, into: bigint[], ms_: number) {
  const end = Date.now() + ms_;
  while (Date.now() < end) {
    const g = await Promise.race([sub.recvGroup(), sleep(end - Date.now()).then(() => null)]);
    if (g === null) return;
    if (!g) return;
    into.push(g.start);
  }
}

type Case = { name: string; via: "origin" | "producer"; sub: any; older: { key: bigint; ts: number }[]; finishTopFirst: boolean; fresh?: boolean; maxAge?: any; lateMs?: number };
const T = 1_000_000n;
const cases: Case[] = [
  { name: "origin hop, delay.max 60 s, older 1..120 ticks behind", via: "origin", sub: { delay: { max: Duration.millis(60_000) } }, older: [{ key: T - 120n, ts: 49_880 }, { key: T - 1n, ts: 49_999 }], finishTopFirst: true },
  { name: "origin hop, default subscription (delay 0)", via: "origin", sub: undefined, older: [{ key: T - 1n, ts: 49_999 }], finishTopFirst: true },
  { name: "direct producer.subscribe, delay.max 60 s", via: "producer", sub: { delay: { max: Duration.millis(60_000) } }, older: [{ key: T - 1n, ts: 49_999 }], finishTopFirst: true },
  { name: "origin hop, delay.max 60 s, top still open", via: "origin", sub: { delay: { max: Duration.millis(60_000) } }, older: [{ key: T - 1n, ts: 49_999 }], finishTopFirst: false },
  { name: "origin hop, delay.min 120 ms + max 60 s (jitter buffer)", via: "origin", sub: { delay: { min: Duration.millis(120), max: Duration.millis(60_000) } }, older: [{ key: T - 1n, ts: 49_999 }], finishTopFirst: true },
  { name: "control: a FRESH subscriber opened after the older group exists", via: "origin", sub: { delay: { max: Duration.millis(60_000) } }, older: [{ key: T - 1n, ts: 49_999 }], finishTopFirst: true, fresh: true },
  { name: "PUBLISHER maxAge 500 ms, origin hop, delay.max 60 s", via: "origin", sub: { delay: { max: Duration.millis(60_000) } }, older: [{ key: T - 120n, ts: 49_880 }, { key: T - 1n, ts: 49_999 }], finishTopFirst: true, maxAge: Duration.millis(500) },
  { name: "PUBLISHER maxAge null, origin hop, delay.max 60 s", via: "origin", sub: { delay: { max: Duration.millis(60_000) } }, older: [{ key: T - 1n, ts: 49_999 }], finishTopFirst: true, maxAge: null },
  { name: "PUBLISHER maxAge 500 ms, default subscription (delay 0)", via: "origin", sub: undefined, older: [{ key: T - 1n, ts: 49_999 }], finishTopFirst: true, maxAge: Duration.millis(500) },
  { name: "PUBLISHER maxAge 500 ms, delay.max 120 ms, older 120 ms behind", via: "origin", sub: { delay: { max: Duration.millis(120) } }, older: [{ key: T - 120n, ts: 49_880 }], finishTopFirst: true, maxAge: Duration.millis(500) },
  { name: "PUBLISHER maxAge 500 ms, delay.max 100 ms, older 120 ms behind", via: "origin", sub: { delay: { max: Duration.millis(100) } }, older: [{ key: T - 120n, ts: 49_880 }], finishTopFirst: true, maxAge: Duration.millis(500) },
  { name: "PUBLISHER maxAge 500 ms, only T-1, delay.max 60 s", via: "origin", sub: { delay: { max: Duration.millis(60_000) } }, older: [{ key: T - 1n, ts: 49_999 }], finishTopFirst: true, maxAge: Duration.millis(500) },
  { name: "PUBLISHER maxAge 500 ms, delay.max 120 ms, older 1 ms behind arriving ~40 ms late", via: "origin", sub: { delay: { max: Duration.millis(120) } }, older: [{ key: T - 1n, ts: 49_999 }], finishTopFirst: true, maxAge: Duration.millis(500), lateMs: 40 },
  { name: "PUBLISHER maxAge 500 ms, delay.max 120 ms, older 100 ms behind arriving ~40 ms late", via: "origin", sub: { delay: { max: Duration.millis(120) } }, older: [{ key: T - 100n, ts: 49_900 }], finishTopFirst: true, maxAge: Duration.millis(500), lateMs: 40 },
  { name: "PUBLISHER maxAge 500 ms, delay.max 120 ms, older 1 ms behind arriving ~200 ms late", via: "origin", sub: { delay: { max: Duration.millis(120) } }, older: [{ key: T - 1n, ts: 49_999 }], finishTopFirst: true, maxAge: Duration.millis(500), lateMs: 200 },
  { name: "TWO late groups, newer-first creation (T-1 then T-120), maxAge 500, delay.max 60 s", via: "origin", sub: { delay: { max: Duration.millis(60_000) } }, older: [{ key: T - 1n, ts: 49_999 }, { key: T - 120n, ts: 49_880 }], finishTopFirst: true, maxAge: Duration.millis(500), lateMs: 40 },
  { name: "TWO late groups, older-first creation (T-120 then T-1), maxAge 500, delay.max 60 s, ~40 ms late", via: "origin", sub: { delay: { max: Duration.millis(60_000) } }, older: [{ key: T - 120n, ts: 49_880 }, { key: T - 1n, ts: 49_999 }], finishTopFirst: true, maxAge: Duration.millis(500), lateMs: 40 },
  { name: "origin hop, delay.max 100 ms, older 120 ms behind", via: "origin", sub: { delay: { max: Duration.millis(100) } }, older: [{ key: T - 120n, ts: 49_880 }], finishTopFirst: true },
];

for (const c of cases)
  test(`PROBE ${c.name}`, async () => {
    const origin = new Origin.Producer();
    const path = Path.from("mirror/alice");
    const route = origin.route(path, { hidden: true });
    const track = route.broadcast.createTrack("video", { timescale: Time.Timescale.MILLI, ...(c.maxAge !== undefined ? { maxAge: c.maxAge } : {}) });
    route.announce();
    const sub = c.via === "origin" ? (await follow(origin, path)).track("video").subscribe(c.sub) : track.subscribe(c.sub);
    const got: bigint[] = [];
    const top = track.createGroup(T);
    top.writeFrame({ payload: enc.encode("top"), timestamp: ms(50_000) });
    if (c.finishTopFirst) top.finish();
    await collect(sub, got, c.lateMs ?? 300); // the reader has consumed the newest group
    for (const o of c.older) {
      const g = track.createGroup(o.key);
      g.writeFrame({ payload: enc.encode(`older ${o.key}`), timestamp: ms(o.ts) });
      g.finish();
    }
    if (!c.finishTopFirst) top.finish();
    await collect(sub, got, 600);
    if (c.fresh) {
      const late: bigint[] = [];
      await collect((await follow(origin, path)).track("video").subscribe(c.sub), late, 400);
      console.log(`PROBE-RESULT ${JSON.stringify({ case: c.name + " (fresh subscriber)", received: late.map(String) })}`);
    }
    console.log(`PROBE-RESULT ${JSON.stringify({ case: c.name, received: got.map(String) })}`);
    assert.equal(got[0], T);
  });

test("PROBE key-ordered cursor (Subscriber.ordered) with delay.max 60 s: older group created after newest read", async () => {
  const origin = new Origin.Producer();
  const path = Path.from("mirror/alice");
  const route = origin.route(path, { hidden: true });
  const track = route.broadcast.createTrack("video", { timescale: Time.Timescale.MILLI });
  route.announce();
  const ord = (await follow(origin, path)).track("video").subscribe({ delay: { max: Duration.millis(60_000) } }).ordered();
  const got: bigint[] = [];
  const top = track.createGroup(T);
  top.writeFrame({ payload: enc.encode("top"), timestamp: ms(50_000) });
  top.finish();
  const read = async (n: number) => { const end = Date.now() + n; while (Date.now() < end) { const g = await Promise.race([ord.nextGroup(), sleep(end - Date.now()).then(() => null)]); if (!g) return; got.push(g.start); } };
  await read(300);
  const g = track.createGroup(T - 1n);
  g.writeFrame({ payload: enc.encode("older"), timestamp: ms(49_999) });
  g.finish();
  await read(600);
  console.log(`PROBE-RESULT ${JSON.stringify({ case: "ordered cursor", received: got.map(String) })}`);
});
