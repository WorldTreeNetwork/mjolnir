// Relay-hop check for mjolnir-rurh.9.2 (not product code, not committed as product).
// The product EncryptBridge / DecryptBridge in a real browser over WebTransport to the relay harness.
// Roles (query `role`): pub | sub. Counters are wraps of the pin's wire messages, the same in the
// bundle built from HEAD ("before") and from the working tree ("after").
import { Connection, Origin, Path, Time, Track } from "@moq/net";
import { Duration } from "@moq/clock";
import { Credential } from "@moq/e2ee";
import { Publisher } from "./node_modules/@moq/net/src/lite/publisher.ts";
import { Subscriber as WireSubscriber } from "./node_modules/@moq/net/src/lite/subscriber.ts";
import { Subscribe, SubscribeStart } from "./node_modules/@moq/net/src/lite/subscribe.ts";
import { Fetch } from "./node_modules/@moq/net/src/lite/fetch.ts";
import { DecryptBridge, EncryptBridge, followConnector, type BridgeEvent } from "./bridge.ts";
import { InstancePolicy } from "./reader-policy.ts";

const q = new URLSearchParams(location.search);
const w = window as any;
const enc = new TextEncoder();
const LABEL = "alice";
const t0 = performance.now();
const now = () => Math.round(performance.now() - t0);
const sleep = (n: number) => new Promise((r) => setTimeout(r, n));
const js = (v: unknown) => JSON.stringify(v, (_, x) => (typeof x === "bigint" ? String(x) : x));
const MICRO = Time.Timescale.MICRO;
const MILLI = Time.Timescale.MILLI;
const SCALE = { "catalog.json": MILLI, video: MICRO, audio: MICRO } as const;
type Name = keyof typeof SCALE;
const LOGICAL = [...Object.keys(SCALE), "bridge.tracks"];
w.errors = [];
addEventListener("unhandledrejection", (e) => w.errors.push(`unhandled: ${String((e as any).reason)}`));
addEventListener("error", (e) => w.errors.push(`error: ${e.message}`));

const cred = () => new Credential({ context: enc.encode(`mjolnir-call/v1/fixture/room/${LABEL}`), kid: 1, secret: new Uint8Array(32).fill(17) });

async function session(opts: { publish?: Origin.Producer; consume?: Origin.Producer }) {
  const url = new URL(q.get("relay")!);
  url.searchParams.set("jwt", q.get("jwt")!);
  const s = await Connection.connect({
    url,
    webtransport: { serverCertificateHashes: [{ value: q.get("hash")! }] } as any,
    websocket: { enabled: false },
    versions: ["moq-lite-06"],
    publish: opts.publish?.consume(),
    consume: opts.consume,
  } as any);
  return s as any;
}

async function names(c: Credential, epoch: string) {
  const out: Record<string, string> = {};
  for (const n of LOGICAL) out[String(await c.consume(epoch as any).name(n))] = n;
  return out;
}

async function pub() {
  const received: Record<string, number> = {};
  const save = Publisher.prototype.runFetch;
  Publisher.prototype.runFetch = async function (this: Publisher, msg: any, stream: any) {
    received[msg.track] = (received[msg.track] ?? 0) + 1;
    return save.call(this, msg, stream);
  } as any;
  const relay = new Origin.Producer();
  w.session = await session({ publish: relay });
  const local = new Origin.Producer();
  const LOCAL = Path.from("local");
  const plain = local.route(LOCAL, { hidden: true });
  const tracks = Object.fromEntries(
    Object.entries(SCALE).map(([n, timescale]) => [n, plain.broadcast.createTrack(n, { timescale, maxAge: Duration.millis(30_000) })]),
  ) as Record<Name, Track.Producer>;
  plain.announce();
  const c = cred();
  const generation = c.produce();
  const epoch = String(generation.epoch);
  const opaque = String(await c.path("call"));
  const physical = await names(c, epoch);
  const pubEvents: BridgeEvent[] = [];
  const bridge = new EncryptBridge({ local, localPath: LOCAL, relay, path: Path.from(`${LABEL}/${opaque}/${epoch}`), generation, refreshMs: 60_000, report: (e) => pubEvents.push(e) });
  await bridge.start();
  // One group per track at 300 ms, 1300 ms, ... of the publisher's own time: the keys of c4-sm-prep.
  // Media tracks carry the same instants in microseconds.
  const written: number[] = [];
  const write = (at: number) => {
    for (const [n, scale] of Object.entries(SCALE) as [Name, any][]) {
      const g = tracks[n].createGroup(BigInt(scale === MICRO ? at * 1000 : at));
      g.writeFrame({ payload: enc.encode(`${n}:${at}`), timestamp: Time.Timestamp.fromMillis(at) });
      g.finish();
    }
    written.push(at);
  };
  const started = performance.now();
  const plan = q.get("plan") ?? "steady";
  // steady: every second. quiet: two groups, 38 s of nothing, then every second again.
  // quiet2: five groups (the reader joins after two, so it takes three of them live), then the same.
  const before = plan === "quiet" ? 2 : plan === "quiet2" ? 5 : Infinity;
  const due = (i: number) => (i >= before ? (before - 1) * 1000 + 38_000 + (i - before) * 1000 : i * 1000);
  let i = 0;
  const tick = () => {
    while (performance.now() - started >= due(i)) write(300 + due(i++));
    setTimeout(tick, 20);
  };
  tick();
  w.info = () => ({ epoch, opaque, written: [...written], received: Object.fromEntries(Object.entries(received).map(([k, v]) => [physical[k] ?? k, v])), pubEvents: pubEvents.length });
  w.ready = true;
}

async function sub() {
  const epoch = q.get("epoch")!;
  const hold = q.get("hold") === "1";
  const c = cred();
  const opaque = String(await c.path("call"));
  const physical = await names(c, epoch);
  const logical = (track: string) => physical[track] ?? track;

  const sent: { t: number; track: string; group: bigint }[] = [];
  const subscribes: { t: number; id: string; track: string }[] = [];
  const firstGroup = new Map<string, { t: number; key: string }>();
  const starts: { t: number; starts: string }[] = [];
  const gated: { track: string; called: number; resolved?: number }[] = [];
  let startGate: Promise<void> | undefined;
  const beat = new Set<string>();

  const fetchEncode = Fetch.prototype.encode;
  Fetch.prototype.encode = function (this: Fetch, ...a: any[]) {
    sent.push({ t: now(), track: logical(this.track), group: this.group });
    return (fetchEncode as any).apply(this, a);
  } as any;
  const subEncode = Subscribe.prototype.encode;
  Subscribe.prototype.encode = function (this: Subscribe, ...a: any[]) {
    subscribes.push({ t: now(), id: String(this.id), track: logical(this.track) });
    return (subEncode as any).apply(this, a);
  } as any;
  const runGroup = WireSubscriber.prototype.runGroup;
  WireSubscriber.prototype.runGroup = async function (this: WireSubscriber, group: any, stream: any) {
    const id = String(group.subscribe);
    if (!firstGroup.has(id)) firstGroup.set(id, { t: now(), key: String(group.key) });
    if (startGate) beat.add(id);
    return runGroup.call(this, group, stream);
  } as any;
  const decode = SubscribeStart.decode;
  SubscribeStart.decode = (async (r: any, v: any) => {
    const s = await decode.call(SubscribeStart, r, v);
    starts.push({ t: now(), starts: js(s.starts) });
    const g = startGate;
    if (g) await g;
    return s;
  }) as any;
  // Called by the fixed product only. Observation: nothing is changed.
  const start = Track.Subscriber.prototype.start;
  Track.Subscriber.prototype.start = function (this: Track.Subscriber) {
    const row: (typeof gated)[number] = { track: logical(this.name), called: now() };
    gated.push(row);
    const p = start.call(this);
    void p.then(() => (row.resolved = now()), () => (row.resolved = now()));
    return p;
  } as any;

  const relay = new Origin.Producer();
  w.session = await session({ consume: relay });
  const connected = now();
  const events: (BridgeEvent & { t: number })[] = [];
  const subLocal = new Origin.Producer();
  const MIRROR = Path.from("mirror/alice");
  const dec = new DecryptBridge({
    policy: new InstancePolicy({ profile: "moq-e2ee-01-wip", kid: 1, label: LABEL, opaque }),
    credential: c,
    connect: followConnector(relay, (e) => Path.from(`${LABEL}/${opaque}/${e}`)),
    local: subLocal,
    localPath: MIRROR,
    report: (e) => events.push({ ...e, t: now() }),
  });

  // What the local player would be given: the group keys of each mirror track, in order.
  const delivered: Record<string, string[]> = {};
  void (async () => {
    const f = subLocal.follow(MIRROR);
    while (f.active.peek() === undefined) await Promise.race([f.active.changed(), sleep(20)]);
    for (const n of Object.keys(SCALE)) {
      const list = (delivered[n] = [] as string[]);
      const s = f.active.peek()!.track(n).subscribe({ delay: { max: Duration.millis(60_000) } });
      void (async () => {
        // "key:frames". A group whose frame C1 refused is opened on the mirror and holds none.
        for (let g = await s.recvGroup(); g; g = await s.recvGroup()) {
          let n = 0;
          try {
            for (let f = await g.readFrame(); f; f = await g.readFrame()) n++;
          } catch {}
          list.push(`${g.start}:${n}`);
        }
      })().catch((e) => w.errors.push(`mirror ${n}: ${String(e)}`));
    }
  })().catch((e) => w.errors.push(`mirror: ${String(e)}`));

  // hold=1: every SUBSCRIBE_START is kept back at the reader until a group of its subscription has
  // arrived (the manifest first, then the three tracks). Released by those arrivals, never by a delay.
  let receipt = "not held";
  let release: (() => void) | undefined;
  const shut = () => (startGate = new Promise<void>((r) => (release = r)));
  const until = async (cond: () => boolean, limit: number) => {
    const end = performance.now() + limit;
    while (!cond()) {
      if (performance.now() > end) return false;
      await sleep(5);
    }
    return true;
  };
  if (hold) shut();
  const announced = now();
  dec.announce(`${LABEL}/${opaque}/${epoch}`);
  if (hold) {
    const first = await until(() => beat.size >= 1, 8000);
    await sleep(40);
    const before = release!;
    shut();
    before();
    const all = await until(() => beat.size >= 4, 8000);
    await sleep(40);
    startGate = undefined;
    release!();
    receipt = first && all ? "held until a group of each of 4 subscriptions arrived" : `incomplete: ${beat.size} of 4`;
  }

  w.result = () => {
    const per = (list: typeof sent) =>
      Object.fromEntries(
        LOGICAL.map((n) => {
          const l = list.filter((f) => f.track === n);
          return [n, l.length ? { fetches: l.length, first: String(l[0]!.group), last: String(l.at(-1)!.group), from: l[0]!.t, to: l.at(-1)!.t } : { fetches: 0 }];
        }),
      );
    const kinds: Record<string, number> = {};
    for (const e of events) kinds[e.kind] = (kinds[e.kind] ?? 0) + 1;
    // A subscription whose first group reached the reader before its START was processed.
    const raced = gated.map((g) => {
      const ids = subscribes.filter((s) => s.track === g.track).map((s) => s.id);
      const first = ids.map((id) => firstGroup.get(id)).filter(Boolean).sort((a, b) => a!.t - b!.t)[0];
      return { track: g.track, called: g.called, resolved: g.resolved, firstGroupAt: first?.t, groupFirst: first !== undefined && g.resolved !== undefined && first.t < g.resolved };
    });
    return js({
      connected, announced, now: now(), hold: receipt,
      fetchSent: sent.length, perTrack: per(sent),
      // FETCHes after `since` ms of page time (the quiet plan's resumption), by track.
      since: (t: number) => per(sent.filter((f) => f.t >= t)),
      subscribes, firstGroup: Object.fromEntries(firstGroup), starts, gated: raced,
      marks: (() => { try { return Object.fromEntries(dec.policy.inspect().tracks.map((t: any) => [t.name, t.mark ? String(t.mark.group) : null])); } catch { return null; } })(),
      delivered: Object.fromEntries(Object.entries(delivered).map(([k, v]) => [k, v.slice(0, 60)])),
      events: kinds, refused: events.filter((e) => e.kind === "frame_refused" || e.kind === "track_failed" || e.kind === "group_ended").slice(0, 20),
      errors: w.errors,
    });
  };
  w.after = (t: number) => js(Object.fromEntries(LOGICAL.map((n) => [n, sent.filter((f) => f.track === n && f.t >= t).length])));
  w.clock = () => now();
  w.close = async () => {
    await dec.close();
    w.session.close();
  };
  w.ready = true;
}

(q.get("role") === "pub" ? pub() : sub()).catch((e) => {
  w.errors.push(`fatal: ${String(e?.stack ?? e)}`);
  w.fatal = String(e?.stack ?? e);
});
