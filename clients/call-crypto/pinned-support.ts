// Shared fixtures for the pinned C2 bridge tests (not a test file).
// C2 bridge integration on the actual pinned adapter: real @moq/e2ee/@moq/net (moq 4a6f522),
// in-process origins standing in for local pages and the relay. No network, browser or codec.
import assert from "node:assert/strict";
import { Origin, Path, Time } from "@moq/net";
import { Duration } from "@moq/clock";
import { Broadcast, Credential, Epoch } from "@moq/e2ee";
import { DecryptBridge, EncryptBridge, followConnector, type BridgeEvent } from "./bridge.ts";
import { InstancePolicy } from "./reader-policy.ts";

export const enc = new TextEncoder();
export const ms = (x: number) => Time.Timestamp.fromMillis(x);
export const SUB = { delay: { max: Duration.millis(60_000) } };
export const ROOM = Path.from("t/owner/room");
export const LABEL = "alice";
export const MARK = "PLAINTEXT-MARKER";
export const sleep = (n: number) => new Promise((r) => setTimeout(r, n));
export async function until(cond: () => boolean | Promise<boolean>, what: string, limit = 4000) {
  const end = Date.now() + limit;
  while (!(await cond())) {
    if (Date.now() > end) throw new Error(`timeout: ${what}`);
    await sleep(10);
  }
}
export const cred = (secret = 17) =>
  new Credential({ context: enc.encode(`mjolnir-call/v1/fixture/room/${LABEL}`), kid: 1, secret: new Uint8Array(32).fill(secret) });
export async function follow(origin: Origin.Producer, path: Path.Valid, limit = 2000) {
  const req = origin.follow(path);
  const end = Date.now() + limit;
  for (;;) {
    const f = req.active.peek();
    if (f) return f;
    if (Date.now() > end) return undefined;
    await Promise.race([req.active.changed(), sleep(20)]);
  }
}

/**
 * A reader clock that moves only by `jump`, with the bridge timers that fall due on it fired from
 * a real 2 ms poll. Everything else (the pin, the publisher) stays on real time.
 */
export function manualClock(start = 1_000_000) {
  let at = start;
  /** The delay of every timer set, in order. */
  const delays: number[] = [];
  const due = new Set<{ at: number; fn: () => void }>();
  const poll = setInterval(() => {
    for (const t of [...due]) if (t.at <= at && due.delete(t)) t.fn();
  }, 2);
  return {
    now: () => at,
    jump: (n: number) => void (at += n),
    delays,
    timers: {
      set: (fn: () => void, n: number) => {
        delays.push(n);
        const t = { at: at + n, fn };
        due.add(t);
        return t as unknown;
      },
      clear: (t: unknown) => void due.delete(t as { at: number; fn: () => void }),
    },
    stop: () => clearInterval(poll),
  };
}

export async function world(opts: { tracks?: Record<string, number | null>; refreshMs?: number; maxAge?: Record<string, Duration | null>; clock?: ReturnType<typeof manualClock> } = {}) {
  const relay = new Origin.Producer();
  const pubLocal = new Origin.Producer();
  const subLocal = new Origin.Producer();
  const c = cred();
  const opaque = String(await c.path("call"));
  const rel = (epoch: string) => `${LABEL}/${opaque}/${epoch}`;
  const abs = (epoch: string) => Path.join(ROOM, Path.from(rel(epoch)));
  const localPath = Path.from("local/cam");
  const plain = pubLocal.route(localPath, { hidden: true });
  const local: Record<string, any> = {};
  const scales: Record<string, number | null> = { ...(opts.tracks ?? { video: 1000, "catalog.json": 1000 }) };
  for (const [n, ts] of Object.entries(opts.tracks ?? { video: 1000, "catalog.json": 1000 }))
    local[n] = plain.broadcast.createTrack(n, { timescale: ts as Time.Timescale | null, ...(opts.maxAge && n in opts.maxAge ? { maxAge: opts.maxAge[n] } : {}) });
  plain.announce();
  const pubEvents: BridgeEvent[] = [];
  const startPublisher = async (credential = c, refreshMs = opts.refreshMs ?? 50) => {
    const generation = credential.produce();
    const b = new EncryptBridge({ local: pubLocal, localPath, relay, path: abs(generation.epoch), generation, refreshMs, report: (e) => pubEvents.push(e) });
    await b.start();
    return { b, generation, epoch: generation.epoch as string };
  };
  const events: BridgeEvent[] = [];
  const mirrorPath = Path.from("mirror/alice");
  let connectEdit: ((remote: any, epoch: string) => any) | undefined;
  const dec = new DecryptBridge({
    policy: new InstancePolicy({ profile: "moq-e2ee-01-wip", kid: 1, label: LABEL, opaque }),
    credential: c,
    connect: async (epoch, signal) => {
      const r = await followConnector(relay, abs)(epoch, signal);
      return r && connectEdit ? connectEdit(r, epoch) : r;
    },
    local: subLocal,
    localPath: mirrorPath,
    report: (e) => events.push(e),
    ...(opts.clock ? { now: opts.clock.now, timers: opts.clock.timers } : {}),
  });
  let seq = 0;
  const write = (name: string, start: number, frames: number, tag = MARK) => {
    const g = local[name].createGroup(BigInt(start));
    for (let i = 0; i < frames; i++) g.writeFrame({ payload: enc.encode(`${tag}:${name}:${start}:${i}:${seq++}`), timestamp: local[name].info?.timescale === null || scales[name] === null ? Time.Timestamp.unscaled(start) : ms(start + i) });
    return g;
  };
  const mirrored = async (name: string) => {
    const m = await follow(subLocal, mirrorPath);
    assert.ok(m, "mirror announced");
    return m!.track(name).subscribe(SUB);
  };
  return { relay, pubLocal, subLocal, c, opaque, rel, abs, plain, local, startPublisher, dec, events, pubEvents, write, mirrored, mirrorPath, setEdit: (f: any) => (connectEdit = f) };
}
export const dec = new TextDecoder();
export const js = (v: unknown) => JSON.stringify(v, (_, x) => (typeof x === "bigint" ? String(x) : x));
export async function readFrames(sub: any, n: number, limit = 3000) {
  const out: string[] = [];
  const end = Date.now() + limit;
  while (out.length < n) {
    if (Date.now() > end) throw new Error(`mirror read timeout after ${out.length}/${n}: ${out.join(" | ")}`);
    const g = await Promise.race([sub.recvGroup(), sleep(limit).then(() => undefined)]);
    if (!g) throw new Error(`mirror track ended after ${out.length}`);
    for (let f = await g.readFrame(); f; f = await g.readFrame()) out.push(dec.decode(f.payload));
  }
  return out;
}

/** Transport model under the reader: rewrite frames of one physical track via `edit`. */
export function editTrack(remote: any, physical: () => string, edit: (f: any) => any, endAfterGroups?: { n: number }) {
  const b = (t: any, k: PropertyKey) => ((v) => (typeof v === "function" ? v.bind(t) : v))(Reflect.get(t, k, t));
  return new Proxy(remote, {
    get(t, k) {
      if (k !== "track") return b(t, k);
      return (name: string) => {
        const tr = t.track(name);
        if (name !== physical()) return tr;
        return new Proxy(tr, {
          get(tt, kk) {
            if (kk !== "subscribe") return b(tt, kk);
            return (x: any) =>
              new Proxy(tt.subscribe(x), {
                get(st, sk) {
                  if (sk !== "recvGroup") return b(st, sk);
                  return async () => {
                    if (endAfterGroups && endAfterGroups.n-- <= 0) return undefined;
                    const g = await st.recvGroup();
                    if (!g) return g;
                    return new Proxy(g, {
                      get(gt, gk) {
                        if (gk !== "readFrameIndex") return b(gt, gk);
                        return async (...a: any[]) => edit(await gt.readFrameIndex(...a));
                      },
                    });
                  };
                },
              });
          },
        });
      };
    },
  });
}
