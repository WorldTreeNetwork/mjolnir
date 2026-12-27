// Probe capacity (bead mjolnir-rurh.9.2.8, reported as mjolnir-hfnd; gate B5 of
// openspec/changes/add-call-e2ee/proposal-2026-12-27-reconnect-r3.md section 3, finding F3 of
// reviews/2026-12-27-reconnect-r3-review.md).
//
// The reader keeps one consuming generation per probed epoch for the policy's life, at most
// BRIDGE_LIMITS.probeGenerations (256), so that an epoch is never rebound to fresh key accounting.
// An epoch the connector never reached has no key accounting to protect and must not hold a slot.
//
// Real pinned DecryptBridge, EncryptBridge, InstancePolicy and @moq/e2ee; in-process origins; the
// reader's clock is manual. No network, browser, relay or codec.
import { test } from "node:test";
import assert from "node:assert/strict";
import { Broadcast as NetBroadcast, Origin, Path, Time } from "@moq/net";
import { Broadcast, Epoch } from "@moq/e2ee";
import { BRIDGE_LIMITS, DecryptBridge, followConnector, type BridgeEvent, type DecryptOptions } from "./bridge.ts";
import { encodeManifest } from "./manifest.ts";
import { InstancePolicy, LIMITS } from "./reader-policy.ts";
import { LABEL, MARK, SUB, editTrack, follow, js, manualClock, ms, readFrames, sleep, until, world } from "./pinned-support.ts";

const CAP = BRIDGE_LIMITS.probeGenerations;
const MANIFEST = "bridge.tracks";
/** Between two probes: 12 probes fit in the policy's 60 s window. */
const GAP = 5_100;
type Connector = DecryptOptions["connect"];
type World = Awaited<ReturnType<typeof world>>;
type Clock = ReturnType<typeof manualClock>;
const bound = (t: any, k: PropertyKey) => ((v) => (typeof v === "function" ? v.bind(t) : v))(Reflect.get(t, k, t));

/**
 * Timers that are set on the manual clock and run only while `run` is true. A timer that is due and
 * not run is a page whose timers are late (a throttled tab, a busy main thread): the clock has
 * passed its time and its callback has not happened.
 */
function heldTimers(clock: Clock) {
  const due = new Set<{ at: number; fn: () => void }>();
  const h = {
    run: false,
    /** Delays of the timers set, in order. */
    delays: [] as number[],
    get pending() {
      return due.size;
    },
    timers: {
      set: (fn: () => void, n: number) => {
        h.delays.push(n);
        const t = { at: clock.now() + n, fn };
        due.add(t);
        return t as unknown;
      },
      clear: (t: unknown) => void due.delete(t as { at: number; fn: () => void }),
    },
    stop: () => clearInterval(poll),
  };
  const poll = setInterval(() => {
    if (h.run) for (const t of [...due]) if (t.at <= clock.now() && due.delete(t)) t.fn();
  }, 2);
  return h;
}

/** A reader whose connector is chosen per epoch, with every binding and connector call counted. */
function reader(w: World, clock: Clock, timers: Clock["timers"] = clock.timers) {
  const events: BridgeEvent[] = [];
  /** Epochs a consuming generation was bound for, in order: one entry per `credential.consume`. */
  const bindings: string[] = [];
  /** Epochs the connector was called for, in order. */
  const calls: string[] = [];
  const plan = new Map<string, Connector>();
  const real = followConnector(w.relay, w.abs);
  const policy = new InstancePolicy({ profile: "moq-e2ee-01-wip", kid: 1, label: LABEL, opaque: w.opaque });
  /** Every method the bridge (or the test) called on the policy, by name, in order. */
  const policyCalls: string[] = [];
  for (const k of Object.getOwnPropertyNames(InstancePolicy.prototype)) {
    const d = Object.getOwnPropertyDescriptor(InstancePolicy.prototype, k)!;
    if (k === "constructor" || k === "inspect" || typeof d.value !== "function") continue;
    Object.defineProperty(policy, k, { value: function (this: InstancePolicy, ...a: unknown[]) { policyCalls.push(k); return d.value.apply(this, a); } });
  }
  /** Run on every report, after it is recorded. */
  const hook: { fn?: (e: BridgeEvent) => void } = {};
  const local = new Origin.Producer();
  const localPath = Path.from("mirror/capacity");
  /** A subscription to one name of this reader's local mirror. */
  const mirrored = async (name: string) => {
    const m = await follow(local, localPath);
    assert.ok(m, "mirror announced");
    return m!.track(name).subscribe(SUB);
  };
  const d = new DecryptBridge({
    policy,
    credential: new Proxy(w.c, {
      get(t, k) {
        if (k !== "consume") return bound(t, k);
        return (epoch: any) => (bindings.push(String(epoch)), t.consume(epoch));
      },
    }),
    connect: (epoch, signal) => (calls.push(epoch), (plan.get(epoch) ?? real)(epoch, signal)),
    local,
    localPath,
    now: clock.now,
    timers,
    report: (e) => (events.push(e), hook.fn?.(e)),
  });
  return { d, policy, policyCalls, hook, events, bindings, calls, plan, real, mirrored, mirror: () => follow(local, localPath, 100), listed: [] as string[] };
}
type Reader = ReturnType<typeof reader>;

/** A call, so that one assertion on it does not narrow the type the next one sees. */
const capacity = (r: Reader) => r.d.capacity;
const OUTCOMES = ["probe_ended", "probe_refused", "probe_failed", "probe_timeout", "accepted"];
const outcomeOf = (r: Reader, from: number, epoch: string) => r.events.slice(from).find((e) => OUTCOMES.includes(e.kind) && (e as any).epoch === epoch);
const list = (r: Reader, w: World, ...extra: string[]) => r.d.reconcile([...r.listed, ...extra].map(w.rel));

/** The ways a probe ends without the reader ever holding a remote for its epoch. */
const MISSES = ["none", "throws", "aborted", "rejects", "late", "stuck"] as const;
type Miss = (typeof MISSES)[number];

/** A remote that only records being closed. */
function spyRemote() {
  const net = new NetBroadcast.Producer();
  const state = { closed: 0 };
  const remote = new Proxy(net.consume(), {
    get: (t, k) => (k === "close" ? () => (state.closed++, t.close()) : bound(t, k)),
  });
  return { remote, state, net };
}

/**
 * Offer one epoch the reader never reaches, in the way `kind` says, take it away again and let the
 * probe budget recover. Asserts that the miss bound nothing, during or after it.
 */
async function miss(r: Reader, w: World, clock: Clock, epoch: string, kind: Miss) {
  const bindings = r.bindings.length;
  const held = r.d.load.generations;
  let release: (() => void) | undefined;
  const spy = kind === "late" ? spyRemote() : undefined;
  const onAbort = (signal: AbortSignal, fn: () => void) => (signal.aborted ? fn() : signal.addEventListener("abort", fn, { once: true }));
  r.plan.set(
    epoch,
    {
      // The page's connector with no current connection (page/ports.ts): no remote, at once.
      none: async () => undefined,
      throws: async () => { throw new Error("connector failed"); },
      // A connector that honours the signal, resolving or rejecting when the probe's deadline aborts it.
      aborted: (_e: string, signal: AbortSignal) => new Promise<undefined>((res) => onAbort(signal, () => res(undefined))),
      rejects: (_e: string, signal: AbortSignal) => new Promise<undefined>((_res, rej) => onAbort(signal, () => rej(new DOMException("aborted", "AbortError")))),
      // Connectors that ignore the signal: one yields a remote after the deadline, one nothing.
      late: () => new Promise<NetBroadcast.Consumer>((res) => (release = () => res(spy!.remote))),
      stuck: () => new Promise<undefined>((res) => (release = () => res(undefined))),
    }[kind] as Connector,
  );
  const from = r.events.length;
  const called = r.calls.length;
  list(r, w, epoch);
  await until(() => r.calls.length > called, `connector called for a ${kind} miss`);
  assert.equal(r.calls.at(-1), epoch);
  if (kind !== "none" && kind !== "throws") {
    await sleep(5);
    assert.equal(outcomeOf(r, from, epoch), undefined, `${kind}: no outcome before the deadline`);
    clock.jump(LIMITS.probeDeadlineMs + 2);
  }
  await until(() => outcomeOf(r, from, epoch) !== undefined, `outcome of a ${kind} miss`);
  const outcome = outcomeOf(r, from, epoch)!.kind;
  assert.equal(outcome, kind === "none" || kind === "throws" ? "probe_ended" : "probe_timeout", kind);
  if (release) {
    // The call is still outstanding. Its result comes after the probe was given up.
    assert.equal(r.d.load.connecting, 1, `${kind}: the connector call is still outstanding`);
    const state = js(r.policy.inspect());
    const reports = r.events.length;
    release();
    await until(() => r.d.load.connecting === 0, `${kind}: the connector call settled`);
    await sleep(5);
    if (spy) assert.equal(spy.state.closed, 1, "a remote that comes late is closed, once");
    assert.equal(js(r.policy.inspect()), state, `${kind}: the late result changes nothing in the policy`);
    assert.equal(r.events.length, reports, `${kind}: and is not reported`);
  }
  assert.equal(r.bindings.length, bindings, `a ${kind} miss binds no generation`);
  assert.equal(r.d.load.generations, held, `a ${kind} miss holds no generation`);
  list(r, w);
  r.plan.delete(epoch);
  clock.jump(GAP);
  return outcome;
}

/**
 * An epoch that is reached and spent. A real generation of the world's credential seals one manifest
 * frame; the connector returns that broadcast with one byte of the ciphertext flipped, so the open
 * the reader attempts with this epoch's keys fails authentication (as V8 of c2-review does).
 */
async function spentEpoch(w: World, r: Reader) {
  const gen = w.c.produce();
  const net = new NetBroadcast.Producer();
  const bc = new Broadcast.Producer(net, gen);
  const out = await bc.createTrack(MANIFEST, { timescale: Time.Timescale.MILLI });
  const g = out.createGroup(10n);
  await g.writeFrame(ms(10), encodeManifest(new Map()));
  g.finish();
  const physical = String(await gen.name(MANIFEST));
  const flip = (f: any) => {
    if (!f) return f;
    const payload = f.payload.slice();
    payload[0] ^= 1;
    return { ...f, payload };
  };
  const epoch = gen.epoch as string;
  r.plan.set(epoch, async () => editTrack(net.consume(), () => physical, flip));
  /** From now on the connector returns the broadcast as it was sealed: the epoch can be accepted. */
  const heal = () => void r.plan.set(epoch, async () => net.consume());
  return { epoch, close: () => bc.close(), heal };
}

/** Offer one epoch, wait for the probe's outcome, take it away again unless it was accepted. */
async function offer(r: Reader, w: World, clock: Clock, epoch: string, gap = GAP) {
  const from = r.events.length;
  list(r, w, epoch);
  await until(() => outcomeOf(r, from, epoch) !== undefined, `outcome for ${epoch}`, 6000);
  const kind = outcomeOf(r, from, epoch)!.kind;
  if (kind === "accepted") r.listed.push(epoch);
  else list(r, w);
  clock.jump(gap);
  return kind;
}

/** A publisher of the world's credential that writes one empty manifest snapshot and nothing else. */
async function bare(w: World) {
  const gen = w.c.produce();
  const route = w.relay.route(w.abs(gen.epoch), { hidden: true, instance: { id: Epoch.instance(gen.epoch), epoch: 0n } });
  const bc = new Broadcast.Producer(route.broadcast, gen);
  const manifest = await bc.createTrack(MANIFEST, { timescale: Time.Timescale.MILLI });
  const g = manifest.createGroup(100n);
  await g.writeFrame(ms(100), encodeManifest(new Map()));
  g.finish();
  route.announce();
  return { epoch: gen.epoch as string, close: () => (bc.close(), route.withdraw()) };
}

/**
 * One reader in one world. `after` collects what the scenario has to close; all of it is closed
 * whether the scenario passes or not, so a failing one leaves nothing running under the next.
 */
async function scenario(
  fn: (x: { clock: Clock; w: World; r: Reader; after: (() => unknown)[]; held: ReturnType<typeof heldTimers> }) => Promise<void>,
  o: { held?: boolean } = {},
) {
  const clock = manualClock();
  const w = await world({ clock });
  const held = heldTimers(clock);
  const r = reader(w, clock, o.held ? held.timers : clock.timers);
  const after: (() => unknown)[] = [];
  try {
    await fn({ clock, w, r, after, held });
  } finally {
    for (const c of after) await Promise.resolve().then(c).catch(() => {});
    await r.d.close();
    await w.dec.close();
    held.stop();
    clock.stop();
  }
}
const fresh = (w: World) => w.c.produce().epoch as string;

test(`K1 ${CAP + 1} epochs the reader never reached, in six ways: none binds a generation, and a healthy publisher is then accepted at once`, { timeout: 180_000 }, () => scenario(async ({ clock, w, r, after }) => {
  const kinds: Record<string, number> = {};
  for (let i = 0; i <= CAP; i++) {
    const k = await miss(r, w, clock, fresh(w), MISSES[i % MISSES.length]!);
    kinds[k] = (kinds[k] ?? 0) + 1;
  }
  console.log(`K1 misses: ${JSON.stringify(kinds)}; generations held: ${r.d.load.generations}; bindings: ${r.bindings.length}; connector calls: ${r.calls.length}`);
  assert.equal(r.calls.length, CAP + 1, "every miss was a real probe that called the connector");
  assert.deepEqual(r.bindings, []);
  assert.equal(r.d.load.generations, 0);
  const { b, epoch } = await w.startPublisher();
  after.push(() => b.retire());
  assert.equal(await offer(r, w, clock, epoch, 0), "accepted", "the first offer of a healthy publisher");
  assert.deepEqual(r.bindings, [epoch], "bound once the connector returned its remote");
  assert.equal(r.events.filter((e) => e.kind === "probe_refused").length, 0);
  // Not only the manifest: media of that publisher reaches this reader's mirror.
  await until(() => r.events.some((e) => e.kind === "manifest_applied"), "manifest applied");
  const video = await r.mirrored("video");
  w.write("video", 10_000, 3).finish();
  const got = await readFrames(video, 3);
  assert.ok(got.every((x, i) => x.startsWith(`${MARK}:video:10000:${i}:`)), got.join());
}));

test(`K2 an accepted epoch and a spent epoch above it, then ${CAP + 1} misses: the spent epoch keeps its one generation and its bar, the accepted one its session, and a greater healthy epoch is accepted`, { timeout: 180_000 }, () => scenario(async ({ clock, w, r, after }) => {
  const low = await bare(w);
  after.push(low.close);
  assert.equal(await offer(r, w, clock, low.epoch), "accepted");
  // Reached and spent: a remote was returned and an open with this epoch's keys failed.
  const s = await spentEpoch(w, r);
  after.push(s.close);
  const spent = s.epoch;
  assert.equal(await offer(r, w, clock, spent), "probe_failed");
  assert.deepEqual(r.bindings, [low.epoch, spent]);
  assert.deepEqual(r.d.load.generations, 1, "the accepted epoch's generation is its session's; the spent one is held");
  for (let i = 0; i <= CAP; i++) await miss(r, w, clock, fresh(w), MISSES[i % MISSES.length]!);
  assert.deepEqual(r.bindings, [low.epoch, spent], "no miss bound anything");
  assert.equal(r.d.load.generations, 1);
  // Offered again above the mark: probed under the generation it was first bound to.
  clock.jump(LIMITS.windowMs + 1_000);
  const calls = r.calls.filter((e) => e === spent).length;
  assert.equal(await offer(r, w, clock, spent, 1_000), "probe_failed");
  assert.equal(r.calls.filter((e) => e === spent).length, calls + 1, "it was probed, not refused");
  assert.deepEqual(r.bindings, [low.epoch, spent], "and not bound a second time");
  // Its bar is the policy's, 60 s from that failure, and misses in between do not move it.
  const bar = () => r.policy.inspect().bars.find((x) => x.epoch === spent);
  const barred = bar();
  assert.equal(barred?.until, clock.now() - 1_000 + LIMITS.barMs);
  for (const kind of ["none", "late", "aborted"] as const) await miss(r, w, clock, fresh(w), kind);
  assert.deepEqual(bar(), barred);
  const before = r.calls.length;
  list(r, w, spent);
  clock.jump(1_000);
  await sleep(60);
  assert.equal(r.calls.length, before, "a barred epoch is not probed");
  list(r, w);
  // The accepted epoch below went on through all of it.
  assert.equal(r.policy.acceptedEpoch, low.epoch);
  assert.equal(r.policy.mark, low.epoch);
  assert.equal(r.d.load.epochs, 1);
  assert.deepEqual(r.events.filter((e) => e.kind === "accepted" || e.kind === "instance_ended").map((e) => e.kind), ["accepted"]);
  assert.equal(r.events.filter((e) => e.kind === "probe_refused").length, 0);
  // A greater healthy epoch is accepted, and what is below the new mark is released.
  clock.jump(LIMITS.windowMs + 1_000);
  const { b, epoch } = await w.startPublisher();
  after.push(() => b.retire());
  assert.equal(await offer(r, w, clock, epoch, 0), "accepted");
  assert.deepEqual(r.bindings, [low.epoch, spent, epoch]);
  assert.equal(r.d.load.generations, 0);
  assert.equal(r.d.load.epochs, 1);
}));

test(`K3 ${CAP} epochs that were reached and spent still fill the cache: a new epoch is refused before any transport, now, 61 s later and an hour later, each report saying how long the run has lasted; a spent epoch is still probed under its own generation; and when a held epoch is accepted the run ends and the new epoch is accepted`, { timeout: 180_000 }, () => scenario(async ({ clock, w, r, after }) => {
  const spent: string[] = [];
  const heal: (() => void)[] = [];
  for (let i = 0; i < CAP; i++) {
    const s = await spentEpoch(w, r);
    spent.push(s.epoch);
    heal.push(s.heal);
    after.push(s.close);
    assert.equal(await offer(r, w, clock, s.epoch), "probe_failed", `spent epoch ${i}`);
  }
  assert.deepEqual(r.bindings, spent);
  assert.equal(r.d.load.generations, CAP);
  assert.deepEqual(capacity(r), { limit: CAP, held: CAP, refusedSince: undefined, refusals: 0, sustained: false }, "full, and nothing refused yet");
  const { b, epoch } = await w.startPublisher();
  after.push(() => b.retire());
  const calls = r.calls.length;
  const refused: string[] = [];
  const since = clock.now();
  // The first refusal is a moment; the same run 61 s later is sustained; neither is called final.
  const runs = [
    { gap: 61_000, refusals: 1, sustained: false },
    { gap: 3_600_000, refusals: 2, sustained: true },
    { gap: GAP, refusals: 3, sustained: true },
  ];
  for (const x of runs) {
    refused.push(await offer(r, w, clock, epoch, x.gap));
    assert.deepEqual(
      r.events.at(-1),
      { kind: "probe_refused", epoch, reason: "generation_limit", since, refusals: x.refusals, sustained: x.sustained },
      "the limit is its own report, and says how long it has been refusing",
    );
  }
  assert.deepEqual(refused, ["probe_refused", "probe_refused", "probe_refused"]);
  assert.equal(r.calls.length, calls, "refused before the connector is called");
  assert.deepEqual(r.bindings, spent, "nothing was evicted to make room");
  assert.equal(r.d.load.generations, CAP);
  assert.deepEqual(capacity(r), { limit: CAP, held: CAP, refusedSince: since, refusals: 3, sustained: true });
  // The first and the last spent epoch, offered again: probed, each under the generation it has.
  for (const e of [spent[0]!, spent.at(-1)!]) assert.equal(await offer(r, w, clock, e), "probe_failed");
  assert.equal(r.calls.length, calls + 2);
  assert.deepEqual(r.bindings, spent);
  assert.equal(capacity(r).refusedSince, since, "a held epoch that fails again does not end the run");
  // Exhaustion is not final. The lowest held epoch now authenticates, under the generation it has:
  // it leaves the cache, the run ends, and the new epoch is probed and accepted.
  clock.jump(LIMITS.barMs + 1_000);
  heal[0]!();
  const from = r.events.length;
  assert.equal(await offer(r, w, clock, spent[0]!, 0), "accepted", "a held epoch is accepted without a new binding");
  assert.deepEqual(r.bindings, spent);
  assert.deepEqual(r.events.slice(from).filter((e) => e.kind === "capacity_restored"), [{ kind: "capacity_restored", since, refusals: 3 }]);
  assert.deepEqual(capacity(r), { limit: CAP, held: CAP - 1, refusedSince: undefined, refusals: 0, sustained: false });
  assert.equal(await offer(r, w, clock, epoch, 0), "accepted", "the epoch that was refused three times");
  assert.deepEqual(r.bindings, [...spent, epoch]);
  assert.equal(r.d.load.generations, 0, "everything below the new mark is released");
  assert.equal(r.events.filter((e) => e.kind === "probe_refused").length, 3);
  assert.equal(r.events.filter((e) => e.kind === "capacity_restored").length, 1);
}));

test("K4 a connector result that comes after its probe was given up: a remote is closed and binds nothing, the policy is not told, and the next healthy epoch is accepted", { timeout: 60_000 }, () => scenario(async ({ clock, w, r, after }) => {
  assert.equal(await miss(r, w, clock, fresh(w), "late"), "probe_timeout");
  assert.equal(await miss(r, w, clock, fresh(w), "stuck"), "probe_timeout");
  assert.deepEqual(r.bindings, []);
  const { b, epoch } = await w.startPublisher();
  after.push(() => b.retire());
  assert.equal(await offer(r, w, clock, epoch, 0), "accepted");
  assert.deepEqual(r.bindings, [epoch]);
}));

test("K5 a remote whose manifest track is open and silent is a reached epoch: it holds one generation while the subscription is open and however often it is probed, and each probe ends at its deadline (the stated limit: such epochs can still fill the cache)", { timeout: 60_000 }, () => scenario(async ({ clock, w, r, after }) => {
  // A real generation with a real manifest track that never carries a group.
  const gen = w.c.produce();
  const silent = gen.epoch as string;
  const net = new NetBroadcast.Producer();
  const bc = new Broadcast.Producer(net, gen);
  await bc.createTrack(MANIFEST, { timescale: Time.Timescale.MILLI });
  after.push(() => bc.close());
  const closes: number[] = [];
  /** `load.generations` at each raw subscription the reader made on a returned remote. */
  const heldAtSubscribe: number[] = [];
  r.plan.set(silent, async () => {
    const i = closes.push(0) - 1;
    return new Proxy(net.consume(), {
      get: (t, k) =>
        k === "close" ? () => (closes[i]!++, t.close()) : k === "track" ? (name: string) => (heldAtSubscribe.push(r.d.load.generations), t.track(name)) : bound(t, k),
    });
  });
  for (let i = 0; i < 3; i++) {
    const from = r.events.length;
    list(r, w, silent);
    await until(() => closes.length === i + 1, "the connector returned a remote");
    await until(() => heldAtSubscribe.length === i + 1, "the reader subscribed to the manifest track");
    await sleep(40);
    assert.equal(outcomeOf(r, from, silent), undefined, "open and silent: no outcome before the deadline");
    assert.equal(r.d.load.generations, 1, "held while the subscription is open");
    clock.jump(LIMITS.probeDeadlineMs + 2);
    await until(() => outcomeOf(r, from, silent) !== undefined, "the silent probe's outcome");
    assert.equal(outcomeOf(r, from, silent)!.kind, "probe_timeout");
    list(r, w);
    assert.deepEqual(r.bindings, [silent], `probe ${i + 1}: bound once`);
    assert.equal(r.d.load.generations, 1);
    assert.equal(closes[i]! >= 1, true, "the remote of an ended probe is closed");
    // Past the backoff of a timed-out probe (3 s doubling) and the probe window.
    clock.jump(LIMITS.windowMs + 1_000);
  }
  assert.deepEqual(heldAtSubscribe, [1, 1, 1], "the binding is in the cache at every raw subscription");
}));

test("K6 a connector call that never settles: nothing is bound for its epoch, and no other epoch is probed until it settles (the call `offline()` will have to detach)", { timeout: 60_000 }, () => scenario(async ({ clock, w, r, after }) => {
  const stuck = fresh(w);
  let settle!: () => void;
  r.plan.set(stuck, () => new Promise<undefined>((res) => (settle = () => res(undefined))));
  const from = r.events.length;
  list(r, w, stuck);
  await until(() => r.calls.length === 1, "the connector called");
  clock.jump(LIMITS.probeDeadlineMs + 2);
  await until(() => outcomeOf(r, from, stuck)?.kind === "probe_timeout", "the probe given up at its deadline");
  const { b, epoch } = await w.startPublisher();
  after.push(() => b.retire(), () => settle());
  const at = r.events.length;
  list(r, w, epoch);
  for (let i = 0; i < 5; i++) {
    clock.jump(GAP);
    await sleep(20);
  }
  assert.deepEqual(r.calls, [stuck], "the healthy epoch is not tried while the old call is outstanding");
  assert.equal(r.d.load.connecting, 1);
  assert.deepEqual(r.bindings, []);
  assert.equal(r.d.load.generations, 0);
  settle();
  await until(() => outcomeOf(r, at, epoch)?.kind === "accepted", "accepted once the old call settled");
  assert.deepEqual(r.bindings, [epoch]);
}));

test("K7 the bridge is closed while a connector call is outstanding: the policy hears nothing after `close()` returns, a remote that still comes is closed, and nothing is bound", { timeout: 60_000 }, () => scenario(async ({ w, r }) => {
  const epoch = fresh(w);
  const spy = spyRemote();
  let settle!: () => void;
  r.plan.set(epoch, () => new Promise<NetBroadcast.Consumer>((res) => (settle = () => res(spy.remote))));
  list(r, w, epoch);
  await until(() => r.calls.length === 1, "the connector called");
  const closed = r.d.close();
  // Taken in the step `close()` returned in: whatever the probe's own continuation does comes later.
  const state = js(r.policy.inspect());
  const reports = r.events.length;
  await closed;
  await sleep(20);
  assert.equal(js(r.policy.inspect()), state, "no policy call after close() returned");
  settle();
  await sleep(20);
  assert.equal(spy.state.closed, 1, "the remote that came after the close is closed, once");
  assert.equal(js(r.policy.inspect()), state);
  assert.equal(r.events.length, reports);
  assert.deepEqual(r.bindings, []);
}));

// mjolnir-wk4s. C1 ends a probe by its clock, LIMITS.probeDeadlineMs after the subscription. The
// bridge's own timer is asked for one millisecond later and runs when the page gets to it. A remote
// the connector returns in between is too late to be accepted and must not be opened: opening it
// would bind a generation for a probe that can no longer succeed.
for (const c of [
  { name: `exactly ${LIMITS.probeDeadlineMs} ms after the subscription`, at: LIMITS.probeDeadlineMs, tick: false, late: true },
  { name: `${LIMITS.probeDeadlineMs + 100} ms after it`, at: LIMITS.probeDeadlineMs + 100, tick: false, late: true },
  { name: "after a policy tick already ended the probe at its deadline", at: LIMITS.probeDeadlineMs, tick: true, late: true },
  { name: `one millisecond before the deadline (the control: it is accepted)`, at: LIMITS.probeDeadlineMs - 1, tick: false, late: false },
])
  test(`K8 a working remote returned ${c.name}, with the bridge's timers not run: ${c.late ? "nothing is bound, it is closed, and the probe ends as one timeout" : "bound and accepted"}`, { timeout: 60_000 }, () => scenario(async ({ clock, w, r, after, held }) => {
    const { b, epoch } = await w.startPublisher();
    after.push(() => b.retire());
    let closed = 0;
    let release!: () => void;
    const gate = new Promise<void>((res) => (release = res));
    r.plan.set(epoch, async (e, signal) => {
      await gate;
      const remote = await r.real(e, signal);
      return remote && new Proxy(remote, { get: (t, k) => (k === "close" ? () => (closed++, t.close()) : bound(t, k)) });
    });
    const started = clock.now();
    list(r, w, epoch);
    await until(() => r.calls.length === 1, "the connector called");
    assert.equal(r.policy.inspect().probe, epoch);
    clock.jump(c.at);
    if (c.tick) {
      r.policy.tick(clock.now());
      assert.equal(r.policy.inspect().probe, undefined, "the policy ended the probe by its clock");
    }
    release();
    if (!c.late) {
      await until(() => outcomeOf(r, 0, epoch) !== undefined, "the probe's outcome");
      assert.equal(outcomeOf(r, 0, epoch)!.kind, "accepted");
      assert.deepEqual(r.bindings, [epoch]);
      assert.equal(closed, 0);
      return;
    }
    await until(() => outcomeOf(r, 0, epoch) !== undefined, "the probe's outcome");
    await sleep(20);
    assert.deepEqual(r.events.filter((e) => OUTCOMES.includes(e.kind)), [{ kind: "probe_timeout", epoch }], "one timeout, and nothing else");
    assert.deepEqual(r.bindings, [], "nothing bound for a remote that came after the deadline");
    assert.equal(r.d.load.generations, 0);
    assert.equal(closed, 1, "the remote is closed, once");
    // The timeout is applied once, from the deadline: 3 s of backoff, one attempt charged.
    const state = r.policy.inspect();
    assert.equal(state.probe, undefined);
    assert.equal(state.candidates.find((x) => x.epoch === epoch)?.retryAt, started + LIMITS.probeDeadlineMs + LIMITS.backoffBaseMs);
    assert.equal(r.policy.attemptCount, 1);
    // The bridge's own timer, when it does run, finds the probe finished.
    const before = js(state);
    const reports = r.events.length;
    held.run = true;
    await sleep(30);
    assert.equal(r.events.length, reports, "the late timer reports nothing");
    assert.equal(js({ ...r.policy.inspect(), now: 0 }), js({ ...JSON.parse(before), now: 0 }), "and changes nothing but the policy's clock");
    assert.equal(r.calls.length, 1);
  }, { held: true }));

// mjolnir-3a38. Three ways the retention rule could be broken that K1 to K7, W1 and V8 did not see.
test("K9 a lower epoch accepted between two probes of a spent higher epoch: the higher one keeps its one generation, its bar and its place above the mark, and is probed again under that generation", { timeout: 60_000 }, () => scenario(async ({ clock, w, r, after }) => {
  const low = await bare(w);
  after.push(low.close);
  const s = await spentEpoch(w, r);
  after.push(s.close);
  const spent = s.epoch;
  assert.ok(spent > low.epoch, "the spent epoch is the greater one");
  assert.equal(await offer(r, w, clock, spent), "probe_failed");
  assert.deepEqual(r.bindings, [spent]);
  assert.equal(r.d.load.generations, 1);
  const bar = () => r.policy.inspect().bars.find((x) => x.epoch === spent)?.until;
  const barred = bar();
  assert.equal(barred, clock.now() - GAP + LIMITS.barMs);
  // The lower epoch is accepted in between. Nothing above the new mark may be let go.
  assert.equal(await offer(r, w, clock, low.epoch), "accepted");
  assert.deepEqual(r.bindings, [spent, low.epoch]);
  assert.equal(r.d.load.generations, 1, "the spent higher epoch is still held after the acceptance below it");
  assert.equal(r.d.load.epochs, 1);
  assert.equal(bar(), barred, "and its bar is unchanged");
  // Offered again once its bar has passed: probed, and under the generation it was first bound to.
  clock.jump(LIMITS.windowMs + 1_000);
  assert.equal(await offer(r, w, clock, spent, 1_000), "probe_failed");
  assert.deepEqual(r.calls.filter((e) => e === spent).length, 2, "probed a second time, not refused");
  assert.deepEqual(r.bindings, [spent, low.epoch], "and never bound a second time");
  assert.equal(r.d.load.generations, 1);
  assert.equal(bar(), clock.now() - 1_000 + LIMITS.barMs, "the second failure sets the policy's bar again");
  // The accepted epoch below went on through all of it.
  assert.equal(r.policy.acceptedEpoch, low.epoch);
  assert.equal(r.policy.mark, low.epoch);
  assert.deepEqual(r.events.filter((e) => e.kind === "accepted" || e.kind === "instance_ended").map((e) => e.kind), ["accepted"]);
}));

test("K10 a healthy epoch is in the cache from the moment its remote is in hand: one generation is held at the raw manifest subscription, and none once it is accepted", { timeout: 60_000 }, () => scenario(async ({ clock, w, r, after }) => {
  const { b, epoch } = await w.startPublisher();
  after.push(() => b.retire());
  const heldAtSubscribe: number[] = [];
  r.plan.set(epoch, async (e, signal) => {
    const remote = await r.real(e, signal);
    return remote && new Proxy(remote, { get: (t, k) => (k === "track" ? (name: string) => (heldAtSubscribe.push(r.d.load.generations), t.track(name)) : bound(t, k)) });
  });
  assert.equal(await offer(r, w, clock, epoch, 0), "accepted");
  assert.equal(heldAtSubscribe[0], 1, "held while the manifest subscription is being made");
  assert.deepEqual(r.bindings, [epoch]);
  assert.equal(r.d.load.generations, 0, "the accepted epoch's generation is its session's");
  assert.equal(r.d.load.epochs, 1);
}));

for (const kind of ["none", "throws"] as const)
  test(`K11 a probe that finds no remote (${kind}) backs its epoch off at once: 3 s from that moment, then 6 s, and it is not probed in between`, { timeout: 60_000 }, () => scenario(async ({ clock, w, r }) => {
    const epoch = fresh(w);
    r.plan.set(epoch, kind === "none" ? async () => undefined : async () => { throw new Error("connector failed"); });
    const retryAt = () => r.policy.inspect().candidates.find((x) => x.epoch === epoch)?.retryAt;
    const t0 = clock.now();
    list(r, w, epoch);
    await until(() => outcomeOf(r, 0, epoch) !== undefined, "the first miss");
    assert.equal(outcomeOf(r, 0, epoch)!.kind, "probe_ended");
    assert.equal(clock.now(), t0, "the clock did not move");
    assert.equal(retryAt(), t0 + LIMITS.backoffBaseMs, "backed off 3 s from the miss, not from a later deadline");
    assert.equal(r.policy.inspect().probe, undefined, "and the policy's probe is over");
    clock.jump(LIMITS.backoffBaseMs - 1);
    list(r, w, epoch);
    await sleep(40);
    assert.equal(r.calls.length, 1, "not probed again before the backoff has passed");
    clock.jump(1);
    const t1 = clock.now();
    const from = r.events.length;
    list(r, w, epoch);
    await until(() => outcomeOf(r, from, epoch) !== undefined, "the second miss");
    assert.equal(r.calls.length, 2);
    assert.equal(retryAt(), t1 + 2 * LIMITS.backoffBaseMs);
    assert.deepEqual(r.bindings, []);
  }));

// mjolnir-lp2s. The connector's signal is aborted when a probe is over, also when it succeeded, and
// an abort listener is the connector's code: it may call back into the bridge. So may a report.
const EMPTY = { epochs: 0, generations: 0, media: 0, meta: 0, mirrors: 0, tasks: 0, connecting: 0 };
for (const from of ["the connector's abort listener", "the report of the acceptance"] as const)
  test(`K12 close() called from ${from} while a probe succeeds: the accepted instance is ended in the policy, nothing is retained, and no policy call, report or mirror follows`, { timeout: 60_000 }, () => scenario(async ({ w, r, after }) => {
    const { b, epoch } = await w.startPublisher();
    after.push(() => b.retire());
    let at: { calls: number; reports: number; state: string } | undefined;
    let closed: Promise<boolean> | undefined;
    const closeNow = () => {
      if (closed) return;
      closed = r.d.close();
      // Taken in the step `close()` returned in.
      at = { calls: r.policyCalls.length, reports: r.events.length, state: js(r.policy.inspect()) };
    };
    if (from === "the connector's abort listener")
      r.plan.set(epoch, (e, signal) => (signal.addEventListener("abort", closeNow), r.real(e, signal)));
    else r.hook.fn = (e) => void (e.kind === "accepted" && closeNow());
    list(r, w, epoch);
    await until(() => at !== undefined, "close() called from inside the acceptance");
    assert.equal(await closed, true, "every task of the bridge settled");
    await sleep(40);
    assert.equal(r.events.filter((e) => e.kind === "accepted").length, 1, "the probe did succeed");
    assert.equal(r.policy.acceptedEpoch, undefined, "the policy was told that the accepted instance ended");
    assert.equal(r.policy.inspect().probe, undefined);
    assert.deepEqual(r.d.load, EMPTY, "nothing retained");
    assert.deepEqual(r.policyCalls.slice(at!.calls), [], "no policy call after close() returned");
    assert.equal(js(r.policy.inspect()), at!.state);
    assert.equal(r.events.length, at!.reports, "no report after close() returned");
    assert.equal(await r.mirror(), undefined, "no mirror is announced");
    assert.deepEqual(r.bindings, [epoch], "bound once");
  }));

// mjolnir-zyuz. A refusal that only the order of two steps explained: the probe after an acceptance
// was started before the accepted epoch had left the cache.
test(`K13 ${CAP - 1} spent epochs, then a healthy epoch whose connector offers a greater healthy one: the first takes the last place and is accepted, the second is probed after that and accepted, and nothing is refused`, { timeout: 180_000 }, () => scenario(async ({ clock, w, r, after }) => {
  for (let i = 0; i < CAP - 1; i++) {
    const s = await spentEpoch(w, r);
    after.push(s.close);
    assert.equal(await offer(r, w, clock, s.epoch), "probe_failed", `spent epoch ${i}`);
  }
  assert.equal(r.d.load.generations, CAP - 1);
  clock.jump(LIMITS.windowMs + 1_000);
  const a = await bare(w);
  const b = await bare(w);
  after.push(a.close, b.close);
  assert.ok(b.epoch > a.epoch);
  // The greater epoch is offered from inside the connector call for the lower one.
  r.plan.set(a.epoch, (e, signal) => (r.d.announce(w.rel(b.epoch)), r.real(e, signal)));
  const from = r.events.length;
  r.d.announce(w.rel(a.epoch));
  await until(() => outcomeOf(r, from, b.epoch) !== undefined, "the outcome of the greater epoch");
  assert.deepEqual(
    r.events.slice(from).filter((e) => OUTCOMES.includes(e.kind) || e.kind === "capacity_restored").map((e) => [e.kind, (e as any).epoch]),
    [["accepted", a.epoch], ["accepted", b.epoch]],
  );
  assert.deepEqual(capacity(r), { limit: CAP, held: 0, refusedSince: undefined, refusals: 0, sustained: false });
  assert.equal(r.policy.acceptedEpoch, b.epoch);
}));
