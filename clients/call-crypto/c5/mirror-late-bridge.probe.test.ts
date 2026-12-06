// PROBE (source/probe only, no product code): through the ACTUAL DecryptBridge and real pinned
// crypto, does a live mirror subscriber receive an older in-window group that arrives after the
// newest one? Varies only the publisher's track maxAge (Hang media declares 30 s,
// `@moq/hang` container `MAX_AGE`; moq-net's default is 0, which the C5 O2 fixture used).
// Part A writes the older groups AFTER the newest at the source: EncryptBridge drops them
// (`bridge.ts` #pump: start <= newest is closed, no event), so an honest publisher never sends late.
// Part B is the realistic case: an honest in-order publisher, with the relay model from
// c5-order.pinned.test.ts (copied verbatim) holding the older groups back and releasing them after
// the newest, as racing QUIC group streams can.
import { test } from "node:test";
import { Duration } from "@moq/clock";
import { Time } from "@moq/net";
import assert from "node:assert/strict";
import { enc, js, ms, sleep, until, world } from "../pinned-support.ts";

const bound = (t: any, k: PropertyKey) => {
  const v = Reflect.get(t, k, t);
  return typeof v === "function" ? v.bind(t) : v;
};
const markOf = (w: any, name: string) => w.dec.policy.inspect().tracks.find((t: any) => t.name === name);
const refused = (events: BridgeEvent[], track: string, result?: string) =>
  events.filter((e) => e.kind === "frame_refused" && e.track === track && (result === undefined || (e as any).result === result)) as any[];

/**
 * A relay model over one physical track, on real ciphertext only (no byte is changed):
 *  - records every raw frame as forwarded, per group start;
 *  - `armed.start`: present the NEXT raw group as that recorded group (its start and recorded frames,
 *    byte for byte; the real group is dropped): a replay;
 *  - `hold(starts)` / `release()`: keep those real groups back and deliver them after later groups,
 *    as racing QUIC group streams can. The pinned subscription itself only moves forward, so an
 *    honest in-process relay never presents an older group after a newer one.
 */
function relayModel(physical: () => string) {
  const seen = new Map<bigint, any[]>();
  const armed: { start?: bigint } = {};
  const holding = new Set<bigint>();
  const held: any[] = [];
  let released = false;
  let wake: () => void = () => {};
  const record = (g: any) => {
    const start: bigint = g.start;
    if (!seen.has(start)) seen.set(start, []);
    return new Proxy(g, {
      get(gt, gk) {
        if (gk !== "readFrameIndex") return bound(gt, gk);
        return async (...a: any[]) => {
          const f = await gt.readFrameIndex(...a);
          if (f) seen.get(start)!.push(f);
          return f;
        };
      },
    });
  };
  const edit = (remote: any) =>
    new Proxy(remote, {
      get(t, k) {
        if (k !== "track") return bound(t, k);
        return (n: string) => {
          const tr = t.track(n);
          if (n !== physical()) return tr;
          return new Proxy(tr, {
            get(tt, kk) {
              if (kk !== "subscribe") return bound(tt, kk);
              return (x: any) => {
                const st = tt.subscribe(x);
                let pending: Promise<any> | undefined;
                return new Proxy(st, {
                  get(_, sk) {
                    if (sk !== "recvGroup") return bound(st, sk);
                    return async () => {
                      for (;;) {
                        if (released && held.length) return record(held.shift());
                        const next: Promise<any> = (pending ??= st.recvGroup());
                        const woke = new Promise<null>((r) => (wake = () => r(null)));
                        const r = await Promise.race([next.then((g: any) => ({ g })), woke]);
                        if (r === null) continue;
                        pending = undefined;
                        const g = r.g;
                        if (!g) return g;
                        if (holding.has(g.start)) {
                          held.push(g);
                          continue;
                        }
                        const replay = armed.start;
                        if (replay === undefined) return record(g);
                        armed.start = undefined;
                        const frames = [...(seen.get(replay) ?? [])];
                        assert.ok(frames.length > 0, `nothing recorded for ${replay}`);
                        return new Proxy(g, {
                          get(gt, gk) {
                            if (gk === "start") return replay;
                            if (gk === "readFrameIndex") return async () => frames.shift();
                            return bound(gt, gk);
                          },
                        });
                      }
                    };
                  },
                });
              };
            },
          });
        };
      },
    });
  return {
    edit,
    seen,
    armed,
    held,
    hold: (starts: bigint[]) => starts.forEach((x) => holding.add(x)),
    release: () => {
      released = true;
      wake();
    },
  };
}



const T = 1_000_000n; // timescale 1000: keys and timestamps are both milliseconds

async function drain(sub: any, limit: number) {
  const keys: string[] = [];
  const end = Date.now() + limit;
  while (Date.now() < end) {
    const g = await Promise.race([sub.recvGroup(), sleep(Math.max(1, end - Date.now())).then(() => null)]);
    if (!g) break;
    keys.push(String(g.start));
  }
  return keys;
}

for (const variant of [
  { name: "publisher maxAge 0 (moq-net default; the C5 O2 fixture)", maxAge: undefined },
  { name: "publisher maxAge 30 s (Hang media default)", maxAge: Duration.millis(30_000) },
] as const)
  for (const older of [[T - 1n], [T - 120n], [T - 121n, T - 120n, T - 1n]] as const)
    test(`PROBE A source-late: ${variant.name}; older ${older.map(String).join(",")}`, { timeout: 20_000 }, async () => {
      const w = await world({ tracks: { video: 1000 }, ...(variant.maxAge ? { maxAge: { video: variant.maxAge } } : {}) });
      const { b, epoch } = await w.startPublisher();
      try {
        w.dec.announce(w.rel(epoch));
        await until(() => w.dec.trackWindow("video") !== undefined, "admitted");
        const sub = await w.mirrored("video");
        const write = (key: bigint) => {
          const g = w.local.video.createGroup(key);
          g.writeFrame({ payload: enc.encode(`late-probe:${key}`), timestamp: ms(Number(key)) });
          g.finish();
        };
        write(T);
        await until(() => markOf(w, "video")?.mark?.group === T, "newest marked");
        const t0 = Date.now();
        for (const k of older) write(k);
        await sleep(400);
        const keys = await drain(sub, 800);
        const refusals = w.events.filter((e: any) => e.kind === "frame_refused").map((e: any) => `${e.group}:${e.result}`);
        console.log(
          `PROBE-RESULT ${js({
            variant: variant.name,
            older: older.map(String),
            writtenAfterNewestMs: Date.now() - t0,
            mirrorKeysReceived: keys,
            refusals,
            mark: markOf(w, "video")?.mark,
            remembered: markOf(w, "video")?.remembered,
            track_failed: w.events.filter((e: any) => e.kind === "track_failed").length,
            pub: w.pubEvents.filter((e: any) => e.kind !== "manifest_published").map((e: any) => `${e.kind}:${e.track ?? ""}:${e.start ?? e.group ?? ""}:${e.error ?? e.reason ?? ""}`),
          })}`,
        );
      } finally {
        await w.dec.close();
        await b.retire();
      }
    });

for (const variant of [
  { name: "publisher maxAge 0 (moq-net default; the C5 O2 fixture)", maxAge: undefined },
  { name: "publisher maxAge 30 s (Hang media default)", maxAge: Duration.millis(30_000) },
] as const)
  test(`PROBE B relay-reordered: ${variant.name}`, { timeout: 20_000 }, async () => {
    const w = await world({ tracks: { video: 1000 }, ...(variant.maxAge ? { maxAge: { video: variant.maxAge } } : {}) });
    const { b, epoch, generation } = await w.startPublisher();
    const physical = String(await generation.name("video"));
    const r = relayModel(() => physical);
    w.setEdit(r.edit);
    const [outside, boundary, inside] = [T - 121n, T - 120n, T - 1n];
    const write = (key: bigint) => {
      const g = w.local.video.createGroup(key);
      g.writeFrame({ payload: enc.encode(`late-probe:${key}`), timestamp: ms(Number(key)) });
      g.finish();
    };
    try {
      w.dec.announce(w.rel(epoch));
      await until(() => w.dec.trackWindow("video") !== undefined, "admitted");
      const sub = await w.mirrored("video");
      r.hold([outside, boundary, inside]);
      write(outside);
      await until(() => r.held.length === 1, "outside held");
      write(boundary);
      await until(() => r.held.length === 2, "boundary held");
      write(inside);
      await until(() => r.held.length === 3, "inside held");
      write(T);
      await until(() => markOf(w, "video")?.mark?.group === T, "newest marked");
      const t0 = Date.now();
      r.release();
      await until(() => (markOf(w, "video")?.remembered ?? 0) >= 3, "released groups gated").catch(() => {});
      const keys = await drain(sub, 1200);
      const refusals = w.events.filter((e: any) => e.kind === "frame_refused").map((e: any) => `${e.group}:${e.result}`);
      console.log(`PROBE-RESULT ${js({ part: "B", variant: variant.name, releasedAfterNewestMs: t0 ? Date.now() - t0 : 0, mirrorKeysReceived: keys, refusals, mark: markOf(w, "video")?.mark, remembered: markOf(w, "video")?.remembered })}`);
    } finally {
      await w.dec.close();
      await b.retire();
    }
  });
