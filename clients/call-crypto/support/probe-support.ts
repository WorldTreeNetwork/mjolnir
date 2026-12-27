// Fixtures of the probe tests (probe-capacity.pinned.test.ts, offline.pinned.test.ts): one reader in
// one in-process world, with a connector chosen per epoch and every binding, connector call, policy
// call and timer counted. Real pinned DecryptBridge, EncryptBridge, InstancePolicy and @moq/e2ee.
// Not a test file: importing it registers no test. It is in this directory, not beside
// pinned-support.ts, because scripts/check-page.py hashes every other non-test .ts of the package
// root into the page's source identity, and a test fixture is not a source of the page.
import assert from "node:assert/strict";
import { Broadcast as NetBroadcast, Origin, Path, Time } from "@moq/net";
import { Broadcast, Epoch } from "@moq/e2ee";
import { BRIDGE_LIMITS, DecryptBridge, followConnector, type BridgeEvent, type DecryptOptions } from "../bridge.ts";
import { encodeManifest } from "../manifest.ts";
import { InstancePolicy, LIMITS } from "../reader-policy.ts";
import { LABEL, SUB, editTrack, follow, js, manualClock, ms, sleep, until, world } from "../pinned-support.ts";

export const CAP = BRIDGE_LIMITS.probeGenerations;
export const MANIFEST = "bridge.tracks";
/** Between two probes: 12 probes fit in the policy's 60 s window. */
export const GAP = 5_100;
export type Connector = DecryptOptions["connect"];
export type World = Awaited<ReturnType<typeof world>>;
export type Clock = ReturnType<typeof manualClock>;
export const bound = (t: any, k: PropertyKey) => ((v) => (typeof v === "function" ? v.bind(t) : v))(Reflect.get(t, k, t));

/**
 * Timers that are set on the manual clock and run only while `run` is true. A timer that is due and
 * not run is a page whose timers are late (a throttled tab, a busy main thread): the clock has
 * passed its time and its callback has not happened.
 */
export function heldTimers(clock: Clock) {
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
export function reader(w: World, clock: Clock, timers: Clock["timers"] = clock.timers) {
  const events: BridgeEvent[] = [];
  /** Epochs a consuming generation was bound for, in order: one entry per `credential.consume`. */
  const bindings: string[] = [];
  /** Epochs the connector was called for, in order. */
  const calls: string[] = [];
  const plan = new Map<string, Connector>();
  const real = followConnector(w.relay, w.abs);
  const policy = new InstancePolicy({ profile: "moq-e2ee-01-wip", kid: 1, label: LABEL, opaque: w.opaque });
  /**
   * Every call the bridge (or the test) made on the policy, by method name, in order, and what each
   * returned. A call one policy method makes on another (`endInstance` ticks) is not listed.
   */
  const policyCalls: string[] = [];
  const policyReturns: unknown[] = [];
  let depth = 0;
  for (const k of Object.getOwnPropertyNames(InstancePolicy.prototype)) {
    const d = Object.getOwnPropertyDescriptor(InstancePolicy.prototype, k)!;
    if (k === "constructor" || k === "inspect" || typeof d.value !== "function") continue;
    Object.defineProperty(policy, k, {
      value: function (this: InstancePolicy, ...a: unknown[]) {
        const at = depth++ === 0 ? policyCalls.push(k) - 1 : -1;
        try {
          const ret = d.value.apply(this, a);
          if (at >= 0) policyReturns[at] = ret;
          return ret;
        } finally {
          depth--;
        }
      },
    });
  }
  /** Run on every report, after it is recorded. */
  const hook: { fn?: (e: BridgeEvent) => void } = {};
  const local = new Origin.Producer();
  const localPath = Path.from("mirror/capacity");
  /**
   * Routes the bridge made on its local origin (a route exists before it is announced), and how
   * many it withdrew. While `failing`, a route withdraws for real and then throws.
   */
  const routes = { made: 0, withdrawn: 0, failing: false };
  const route = local.route.bind(local);
  local.route = ((...a: Parameters<typeof route>) => {
    routes.made++;
    return new Proxy(route(...a), {
      get: (t, k) =>
        k !== "withdraw"
          ? bound(t, k)
          : () => {
              t.withdraw();
              routes.withdrawn++;
              if (routes.failing) throw new Error("the route failed to withdraw");
            },
    });
  }) as typeof local.route;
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
  return { d, policy, policyCalls, policyReturns, hook, events, bindings, calls, plan, real, mirrored, routes, mirror: () => follow(local, localPath, 100), listed: [] as string[] };
}
export type Reader = ReturnType<typeof reader>;

/** A call, so that one assertion on it does not narrow the type the next one sees. */
export const capacity = (r: Reader) => r.d.capacity;
export const OUTCOMES = ["probe_ended", "probe_refused", "probe_failed", "probe_timeout", "accepted"];
export const outcomeOf = (r: Reader, from: number, epoch: string) => r.events.slice(from).find((e) => OUTCOMES.includes(e.kind) && (e as any).epoch === epoch);
export const list = (r: Reader, w: World, ...extra: string[]) => r.d.reconcile([...r.listed, ...extra].map(w.rel));

/** The ways a probe ends without the reader ever holding a remote for its epoch. */
export const MISSES = ["none", "throws", "aborted", "rejects", "late", "stuck"] as const;
export type Miss = (typeof MISSES)[number];

/** A remote that only records being closed. */
export function spyRemote() {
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
export async function miss(r: Reader, w: World, clock: Clock, epoch: string, kind: Miss) {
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
export async function spentEpoch(w: World, r: Reader) {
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
export async function offer(r: Reader, w: World, clock: Clock, epoch: string, gap = GAP) {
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
export async function bare(w: World) {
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
export async function scenario(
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
export const fresh = (w: World) => w.c.produce().epoch as string;
/** `DecryptBridge.load` of a reader that retains nothing. */
export const EMPTY = { epochs: 0, generations: 0, media: 0, meta: 0, mirrors: 0, tasks: 0, connecting: 0 };
