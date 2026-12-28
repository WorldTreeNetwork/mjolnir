// Reconnect r3 step S6: call/supervised.ts with deferred fakes (§6 T1, T3, T7, T10, T11, T13, T14,
// T16, T18; §7a F5's recheck and F9's expiry as far as the transport goes). Every test says what
// must make it fail; call/supervised.mutants.test.mjs makes each of those changes and checks it.
//
// The pacing, the feed, the readers' owner and `usable` are the real modules. The dial, the
// transports, the reader each label gets and the admission are fakes the test settles by hand, and
// both clocks are one manual clock. Generations, sources and the self reader are S7's: nothing here
// asserts them. The real adapter and the real reader are in supervised.pinned.test.ts.
import { test } from "node:test";
import assert from "node:assert/strict";
import { ATTEMPT_MS, CAUSE_WAIT_MS, SupervisedCore, type AdmissionSnapshot, type AdmissionSource, type CoreView } from "./supervised.ts";
import type { Cause } from "./pacing.ts";
import type { DialOptions, Dialed, Transport } from "./dial.ts";
import type { FeedReader } from "./feed.ts";
import type { Announcement } from "./session.ts";

const S = 1000;
const TOKEN = "SENTINEL-TOKEN";
const REASON = "SENTINEL-REASON";
const opaqueOf = (label: string) => `${label}${"0".repeat(22)}`.slice(0, 22);
const E = (n: number) => `0190${n.toString(16).padStart(4, "0")}-0000-7000-8000-000000000000`;
const P = (label: string, n: number) => `${label}/${opaqueOf(label)}/${E(n)}`;
const range = (from: number, to: number, step: number) => Array.from({ length: Math.floor((to - from) / step) + 1 }, (_, i) => from + i * step);
/** Let every promise continuation that is ready run. */
const settle = () => new Promise<void>((r) => setImmediate(r));

type End = { id: number; closed: number };
type Ends = { input: End; output: End; close(): void };

/** The announcement stream and session of one fake connection. */
class FakeTransport implements Transport {
  readonly closed: Promise<Cause>;
  /** What the relay said; set by `end`. */
  said: Cause | undefined;
  closes = 0;
  isSetup = false;
  discovery = true;
  isSynced = false;
  streamClosed = false;
  settleClosed!: (cause: Cause) => void;
  #listeners = new Set<() => void>();
  #synced = new Set<() => void>();
  #events: Announcement[] = [];
  #owed = false;
  #over: "ended" | "failed" | undefined;
  #waiting: { res: (a: Announcement | undefined) => void; rej: (e: unknown) => void } | undefined;
  readonly id: number;
  readonly log: string[];
  constructor(id: number, log: string[]) {
    this.id = id;
    this.log = log;
    this.closed = new Promise((r) => (this.settleClosed = r));
  }
  close() {
    this.closes++;
    if (this.closes === 1) this.log.push(`close t${this.id}`);
    this.#listeners.clear();
    this.settleClosed(this.said ?? "lost");
  }
  ended(): Cause | undefined {
    return this.said ?? (this.closes > 0 ? "lost" : undefined);
  }
  setup() {
    return this.isSetup;
  }
  discovering() {
    return this.discovery;
  }
  onChange(fn: () => void) {
    this.#listeners.add(fn);
    return () => void this.#listeners.delete(fn);
  }
  changed() {
    for (const fn of [...this.#listeners]) fn();
  }
  /** The relay ends the session. `quietly`: only `ended()` says so. */
  end(cause: Cause, how: "told" | "promise" | "quietly" = "told") {
    this.said = cause;
    if (how !== "quietly") this.settleClosed(cause);
    if (how === "told") this.changed();
  }
  offer(path: string, active = true) {
    this.#push({ kind: active ? "available" : "unavailable", prefix: path });
  }
  #push(a: Announcement) {
    const w = this.#waiting;
    this.#waiting = undefined;
    if (w) w.res(a);
    else this.#events.push(a);
  }
  endFeed(how: "ended" | "failed") {
    this.#over = how;
    const w = this.#waiting;
    this.#waiting = undefined;
    if (w) how === "ended" ? w.res(undefined) : w.rej(new Error(REASON));
  }
  /** The initial set is complete: synced as the pin has it, once every event before it was read. */
  sync() {
    if (!this.#waiting) return void (this.#owed = true);
    this.#owed = false;
    this.isSynced = true;
    for (const fn of [...this.#synced]) fn();
  }
  /** Everything D3 asks for. */
  ready(...paths: string[]) {
    for (const p of paths) this.offer(p);
    this.isSetup = true;
    this.sync();
    this.changed();
  }
  announcements() {
    return {
      next: (): Promise<Announcement | undefined> => {
        const a = this.#events.shift();
        if (a) return Promise.resolve(a);
        if (this.#over === "ended") return Promise.resolve(undefined);
        if (this.#over === "failed") return Promise.reject(new Error(REASON));
        const next = new Promise<Announcement | undefined>((res, rej) => (this.#waiting = { res, rej }));
        if (this.#owed) this.sync();
        return next;
      },
      synced: () => this.isSynced,
      onSynced: (fn: () => void) => (this.#synced.add(fn), () => void this.#synced.delete(fn)),
      close: () => {
        this.streamClosed = true;
        this.endFeed("ended");
      },
    };
  }
}

/** The injected admission: what a pasted token and the relay's answers do to it is the test's. */
class FakeAdmission implements AdmissionSource {
  callEndsAt: number | null = null;
  active: AdmissionSnapshot["active"] = null;
  candidate: AdmissionSnapshot["candidate"] = null;
  unusable: AdmissionSnapshot["unusable"];
  listeners = new Set<() => void>();
  admissions: number[] = [];
  /** The expiry of every revision that was offered, which a newer paste or a withdrawal keeps. */
  offered = new Map<number, number>();
  reads = 0;
  snapshot(): AdmissionSnapshot {
    this.reads++;
    if (this.candidate) this.offered.set(this.candidate.rev, this.candidate.expiresAt);
    return { callEndsAt: this.callEndsAt, active: this.active, candidate: this.candidate, unusable: this.unusable };
  }
  onChange(fn: () => void) {
    this.listeners.add(fn);
    return () => void this.listeners.delete(fn);
  }
  admitted(rev: number) {
    this.admissions.push(rev);
    const expiresAt = this.offered.get(rev);
    assert.ok(expiresAt !== undefined, `revision ${rev} was offered`);
    this.active = { rev, expiresAt };
    this.changed();
  }
  changed() {
    for (const fn of [...this.listeners]) fn();
  }
  /** A pasted revision. */
  paste(rev: number, expiresAt: number) {
    this.candidate = { rev, token: `${TOKEN}-${rev}`, expiresAt };
    this.changed();
  }
}

type Dial = {
  n: number;
  at: number;
  url: URL;
  rev: number;
  ends: Ends;
  signal: AbortSignal;
  timeoutMs: number;
  opened: () => void;
  settled: boolean;
  ok(): FakeTransport;
  fail(cause: Cause): void;
};
type W = ReturnType<typeof world>;

function world(o: { relays?: number; jitter?: number; auto?: (d: Dial, w: W) => void; expiresAt?: number; join?: boolean } = {}) {
  let now = 0;
  let seq = 0;
  const due = new Map<number, { at: number; fn: () => void }>();
  const log: string[] = [];
  const dials: Dial[] = [];
  const transports: FakeTransport[] = [];
  const views: CoreView[] = [];
  const admission = new FakeAdmission();
  admission.candidate = { rev: 1, token: `${TOKEN}-1`, expiresAt: o.expiresAt ?? 1e6 };
  const readers = new Map<string, { sets: string[][]; offline: number; line: () => FakeTransport | undefined; lines: (number | undefined)[]; onReconcile?: () => void; onOffline?: () => void }>();
  const built: string[] = [];
  const ends: Ends[] = [];
  let onView: ((v: CoreView) => void) | undefined;
  const w = {
    log,
    dials,
    transports,
    views,
    admission,
    readers,
    built,
    ends,
    get now() {
      return now;
    },
    get timers() {
      return due.size;
    },
    set onView(fn: ((v: CoreView) => void) | undefined) {
      onView = fn;
    },
    core: undefined as unknown as SupervisedCore<End, End, FakeTransport>,
    get last() {
      const d = dials.at(-1);
      assert.ok(d, "a dial");
      return d;
    },
    get states() {
      return views.map((v) => v.state);
    },
    /** Move the clocks and dispatch nothing: a suspended tab, a timer that slept. */
    jump(ms: number) {
      now += ms;
    },
    /** Dispatch what is due, letting promises run after each. */
    async advance(ms: number) {
      const end = now + ms;
      await settle();
      for (let still = 0, from = now; ; still = now === from ? still + 1 : 0, from = now) {
        assert.ok(still < 100, "timers fire and the clock does not move: the core is spinning");
        let next: [number, { at: number; fn: () => void }] | undefined;
        for (const e of due) if (e[1].at <= end && (!next || e[1].at < next[1].at)) next = e;
        if (!next) break;
        now = Math.max(now, next[1].at);
        due.delete(next[0]);
        next[1].fn();
        await settle();
      }
      now = end;
    },
    /** The outstanding dial resolves, and its connection becomes usable with `paths`. */
    async up(...paths: string[]) {
      const t = w.last.ok();
      await settle();
      t.ready(...paths);
      await settle();
      await w.advance(0);
      return t;
    },
  };
  w.core = new SupervisedCore<End, End, FakeTransport>(
    { label: "me", removed: (label) => label === "gone", relays: Array.from({ length: o.relays ?? 1 }, (_, i) => `https://r${i}.example:443`), admission },
    {
      timers: { set: (fn, ms) => (due.set(++seq, { at: now + ms, fn }), seq), clear: (id) => void due.delete(id as number) },
      now: () => now,
      nowSec: () => now / 1000,
      jitter: () => o.jitter ?? 0.5,
      ends: () => {
        const n = ends.length + 1;
        const e: Ends = { input: { id: n, closed: 0 }, output: { id: n, closed: 0 }, close: () => (e.input.closed++, e.output.closed++, log.push(`ends ${n}`)) };
        ends.push(e);
        return e;
      },
      dial: (url: string, opt: DialOptions<End, End>) =>
        new Promise<Dialed<FakeTransport>>((res) => {
          const n = dials.length + 1;
          const d: Dial = {
            n,
            at: now,
            url: new URL(url),
            rev: Number(new URL(url).searchParams.get("jwt")!.split("-").at(-1)),
            ends: ends.find((e) => e.input === opt.input && e.output === opt.output)!,
            signal: opt.signal,
            timeoutMs: opt.timeoutMs,
            opened: opt.opened!,
            settled: false,
            ok: () => {
              const t = new FakeTransport(n, log);
              transports.push(t);
              d.settled = true;
              res({ ok: true, transport: t });
              return t;
            },
            fail: (cause) => {
              d.settled = true;
              res({ ok: false, cause });
            },
          };
          log.push(`dial ${n}`);
          dials.push(d);
          o.auto?.(d, w);
        }),
      reader: async (label, line): Promise<FeedReader> => {
        built.push(label);
        const r = { sets: [] as string[][], offline: 0, line, lines: [] as (number | undefined)[] } as NonNullable<ReturnType<typeof readers.get>>;
        readers.set(label, r);
        return {
          reconcile: (set) => {
            r.sets.push([...set]);
            r.lines.push(line()?.id);
            log.push(`reconcile ${label} t${line()?.id} [${set.map((p) => parseInt(p.split("/")[2]!.slice(4, 8), 16))}]`);
            r.onReconcile?.();
            return "complete";
          },
          offline: () => {
            r.offline++;
            log.push(`offline ${label}`);
            r.onOffline?.();
          },
          release: () => void log.push(`release ${label}`),
        };
      },
      opaque: async (label) => opaqueOf(label),
    },
    (v) => {
      views.push(v);
      onView?.(v);
    },
  );
  if (o.join !== false) w.core.join();
  return w;
}
/** The attempt or connection held nothing afterwards: its session, its input and its output. */
const letGo = (d: Dial, t?: FakeTransport) => {
  assert.ok(d.signal.aborted, "its signal is aborted");
  assert.ok(d.ends.input.closed > 0 && d.ends.output.closed > 0, "its input and output are closed");
  if (t) assert.ok(t.closes > 0, "its session is closed");
};
const nothingLeft = (w: W) => {
  assert.equal(w.timers, 0, "no timer is left");
  assert.equal(w.admission.listeners.size, 0, "no listener is left");
  for (const d of w.dials) assert.ok(d.ends.input.closed > 0 && d.ends.output.closed > 0, `dial ${d.n}: input and output closed`);
  for (const t of w.transports) assert.ok(t.closes > 0, `t${t.id} closed`);
};

// ---- T1: a dead connection is never installed ----

test("T1 a transport whose end is already set when the dial resolves is not installed: never connected, one failure charged with its cause, its input and output closed", async () => {
  const w = world();
  assert.equal(w.core.view().state, "connecting");
  const d = w.last;
  const t = d.ok();
  t.end("busy", "quietly");
  // All else reads as usable, in the step in which the dial resolves.
  t.isSetup = true;
  t.isSynced = true;
  await settle();
  const v = w.core.view();
  assert.equal(v.state, "waiting");
  assert.equal(v.connection, 0);
  assert.equal(v.cause, "busy");
  assert.ok(!w.states.includes("connected"));
  assert.equal(v.pacing.failures, 1, "one outcome");
  letGo(d, t);
  t.settleClosed("busy");
  t.changed();
  await settle();
  assert.equal(w.core.view().pacing.failures, 1, "its later close is no second one");
  assert.deepEqual(w.admission.admissions, [], "nothing was admitted");
});

test("T1 the end is read again in the step that would install: a candidate that ended, without a word, just before it became usable is not installed", async () => {
  const w = world();
  const t = w.last.ok();
  await settle();
  t.end("refused", "quietly");
  t.ready(P("alice", 1));
  await settle();
  assert.ok(!w.states.includes("connected"));
  assert.equal(w.core.view().cause, "refused");
  assert.equal(w.core.view().pacing.tier, "slow");
  letGo(w.dials[0]!, t);
});

// ---- usable (D3) ----

test("D3 a candidate is installed at the change that completes the five conditions and not before, whichever comes last; it announces and reconciles nothing until then", async () => {
  const facts: Record<string, [(t: FakeTransport) => void, (t: FakeTransport) => void]> = {
    setup: [(t) => (t.isSetup = false), (t) => ((t.isSetup = true), t.changed())],
    discovery: [(t) => (t.discovery = false), (t) => ((t.discovery = true), t.changed())],
    synced: [(t) => (t.isSynced = false), (t) => t.sync()],
  };
  for (const [name, [without, complete]] of Object.entries(facts)) {
    const w = world();
    const t = w.last.ok();
    t.isSetup = t.discovery = t.isSynced = true;
    without(t);
    t.offer(P("alice", 1));
    await settle();
    t.changed();
    await w.advance(3 * S);
    assert.equal(w.core.view().state, "connecting", `${name} is missing`);
    assert.deepEqual(w.built, [], name);
    complete(t);
    await settle();
    assert.equal(w.core.view().state, "connected", name);
    assert.equal(w.core.view().connection, 1);
    await w.advance(0);
    assert.deepEqual(w.readers.get("alice")!.sets, [[P("alice", 1)]], name);
    w.core.leave();
    nothingLeft(w);
  }
});

// ---- T3 ----

test("T3 a drop is dialed again by itself: 250 ms after the loss of a connection that was not yet stable, and at once after a stable one", async () => {
  const w = world();
  const t = await w.up();
  await w.advance(10 * S);
  t.end("lost");
  await settle();
  assert.equal(w.core.view().state, "waiting");
  assert.equal(w.core.view().retryAt, 10_250);
  await w.advance(500);
  assert.equal(w.dials.length, 2, "a second dial with no outside call");
  assert.equal(w.dials[1]!.at, 10_250);
  assert.equal(w.core.view().state, "reconnecting");
  const second = await w.up();
  await w.advance(31 * S);
  second.end("lost");
  await settle();
  assert.equal(w.dials.length, 3);
  assert.equal(w.dials[2]!.at, w.now, "at once");
  assert.notEqual(w.dials[2]!.ends, w.dials[1]!.ends, "with an input and an output of its own");
});

// ---- T7, the transport rows ----

test("T7 a handoff that fails, is refused or passes its limit leaves the connection, its readers and its feed as they were, and says it was kept; nothing is charged", async () => {
  for (const how of ["fail", "refused", "expired", "limit", "ended", "feed"] as const) {
    const w = world();
    const a = await w.up(P("alice", 1));
    await w.advance(40 * S);
    w.log.length = 0;
    w.core.reconnect();
    assert.equal(w.dials.length, 2, how);
    let v = w.core.view();
    assert.deepEqual([v.state, v.handoff, v.connection], ["connected", true, 1], how);
    w.core.reconnect();
    assert.equal(w.dials.length, 2, "a click folds into the outstanding round");
    const b = w.last;
    if (how === "fail" || how === "refused" || how === "expired") b.fail(how === "fail" ? "lost" : how);
    else if (how !== "limit") {
      const t = b.ok();
      await settle();
      if (how === "ended") t.end("lost");
      else t.endFeed("failed");
    }
    await w.advance(ATTEMPT_MS);
    v = w.core.view();
    assert.deepEqual([v.state, v.handoff, v.connection, v.kept], ["connected", false, 1, true], how);
    assert.equal(v.cause, how === "refused" || how === "expired" ? how : "lost", how);
    assert.equal(v.pacing.failures, 0, how);
    letGo(b);
    assert.equal(a.closes, 0, how);
    assert.equal(w.dials[0]!.ends.output.closed, 0, how);
    assert.ok(!w.log.some((x) => x.startsWith("offline")), `${how}: ${w.log}`);
    // A's feed is still the readers'.
    a.offer(P("alice", 2));
    await settle();
    assert.deepEqual(w.readers.get("alice")!.sets.at(-1), [P("alice", 1), P("alice", 2)], how);
    await w.advance(60 * S);
    w.core.hint("online"); // a step, in which everything is read again
    assert.equal(w.core.view().connection, 1, how);
    assert.equal(w.dials.length, 2, `${how}: no round follows by itself`);
    w.core.leave();
    nothingLeft(w);
  }
});

test("T7 a handoff that succeeds: the readers go offline once, are reconciled from the new connection's set and ask the new line; only then is the old connection closed, and its close is no loss", async () => {
  const w = world();
  const a = await w.up(P("alice", 1), P("bob", 1));
  await w.advance(40 * S);
  w.core.reconnect();
  const t = w.last.ok();
  await settle();
  w.log.length = 0;
  // Bob is not on the new connection; carol is new.
  t.ready(P("alice", 2), P("carol", 1));
  await w.advance(0);
  // Alice's segment is known to the session; carol's is derived first, and her reader built.
  assert.deepEqual(w.log, ["offline alice", "offline bob", "reconcile alice t2 [2]", "reconcile bob t2 []", "close t1", "ends 1", "reconcile carol t2 [1]"]);
  assert.deepEqual(w.readers.get("alice")!.sets.at(-1), [P("alice", 2)]);
  assert.equal(w.readers.get("alice")!.offline, 1);
  assert.equal(w.readers.get("bob")!.offline, 1);
  const v = w.core.view();
  assert.deepEqual([v.state, v.connection, v.handoff, v.kept, v.pacing.failures], ["connected", 2, false, false, 0]);
  letGo(w.dials[0]!, a);
  // The old connection's late close, and a set of its feed.
  a.end("refused");
  a.offer(P("alice", 9));
  await w.advance(60 * S);
  assert.equal(w.core.view().connection, 2);
  assert.equal(w.core.view().pacing.outageStartedAt, null, "no outage was opened");
  assert.deepEqual(w.readers.get("alice")!.sets.at(-1), [P("alice", 2)]);
  assert.equal(w.dials.length, 2);
});

test("T7 the connection ends while its replacement is pending: one loss step, no second round, and the replacement installs as the outage's first round", async () => {
  const w = world();
  const a = await w.up(P("alice", 1));
  await w.advance(40 * S);
  w.core.reconnect();
  const b = w.last;
  a.end("lost");
  await w.advance(5 * S);
  const v = w.core.view();
  assert.deepEqual([v.state, v.connection, v.pacing.round?.id], ["reconnecting", 0, 2]);
  assert.equal(w.readers.get("alice")!.offline, 1);
  a.settleClosed("lost");
  a.changed();
  await w.advance(1 * S);
  assert.equal(w.readers.get("alice")!.offline, 1, "the loss step ran once");
  assert.equal(w.dials.length, 2, "no second round beside it");
  assert.ok(!b.signal.aborted);
  const t = await w.up(P("alice", 2));
  assert.equal(w.core.view().connection, 2);
  assert.equal(w.core.view().pacing.failures, 0);
  assert.equal(t.closes, 0);
  assert.equal(w.readers.get("alice")!.offline, 1);
});

// ---- T10 and the loss step ----

test("T10 on a loss every reader goes offline exactly once, in the step in which the connection goes and before the next dial; nothing of the dead connection reaches a reader afterwards", async () => {
  const w = world();
  const a = await w.up(P("alice", 1), P("bob", 1), P("me", 1));
  await w.advance(40 * S);
  assert.deepEqual(w.built.sort(), ["alice", "bob"], "the own label has no reader here");
  w.log.length = 0;
  const sets = () => [...w.readers.values()].map((r) => r.sets.length);
  const before = sets();
  a.end("lost", "quietly");
  a.changed(); // one synchronous step
  assert.deepEqual(w.log, ["close t1", "ends 1", "offline alice", "offline bob", "dial 2"]);
  assert.equal(w.readers.get("alice")!.line(), undefined, "a reader finds no line");
  a.offer(P("alice", 2));
  a.offer(P("alice", 1), false);
  a.settleClosed("lost");
  a.changed();
  a.endFeed("failed");
  await w.advance(9 * S);
  assert.deepEqual(sets(), before);
  assert.deepEqual([...w.readers.values()].map((r) => r.offline), [1, 1]);
  assert.ok(a.streamClosed);
  // The same readers on the next connection.
  await w.up(P("alice", 3));
  assert.deepEqual(w.readers.get("alice")!.sets.at(-1), [P("alice", 3)]);
  assert.deepEqual(w.readers.get("bob")!.sets.at(-1), [], "an empty set is a set");
  assert.deepEqual(w.built.sort(), ["alice", "bob"]);
});

test("feed loss: a feed that ends, a feed that fails and discovery that is lost are each a loss of the connection though its session stays open; it is closed, and dialed again", async () => {
  for (const how of ["ended", "failed", "discovery"] as const) {
    const w = world();
    const a = await w.up(P("alice", 1));
    await w.advance(40 * S);
    if (how === "discovery") {
      a.discovery = false;
      a.changed();
    } else a.endFeed(how);
    await settle();
    let v = w.core.view();
    assert.deepEqual([v.state, v.connection], ["waiting", 0], how);
    assert.equal(w.readers.get("alice")!.offline, 1, `${how}: offline in that step`);
    assert.equal(a.closes, 0, `${how}: held, to hear why`);
    assert.equal(w.dials.length, 1, how);
    await w.advance(CAUSE_WAIT_MS - 1);
    assert.equal(a.closes, 0, how);
    await w.advance(1);
    letGo(w.dials[0]!, a);
    v = w.core.view();
    assert.deepEqual([v.state, v.cause, v.pacing.tier], ["reconnecting", "lost", "fast"], how);
    assert.equal(w.dials[1]!.at, 40 * S + CAUSE_WAIT_MS, how);
    assert.equal(w.readers.get("alice")!.offline, 1, how);
  }
});

test("feed loss: a typed close that follows within 100 ms is the cause, for a connection and for a candidate; a refusal then paces as one", async () => {
  const w = world();
  const a = await w.up(P("alice", 1));
  await w.advance(40 * S);
  a.discovery = false;
  a.changed();
  await w.advance(60);
  assert.deepEqual([w.core.view().pacing.outageStartedAt, w.core.view().pacing.tier, w.core.view().cause], [40 * S, "fast", undefined], "the loss is recorded, its cause is not known");
  assert.equal(w.core.view().retryAt, 40 * S + CAUSE_WAIT_MS, "the page is told when a round can start");
  w.core.reconnect();
  assert.equal(w.dials.length, 1, "no round starts before the loss is settled");
  a.end("refused");
  await settle();
  let v = w.core.view();
  assert.deepEqual([v.cause, v.pacing.tier, v.pacing.failures], ["refused", "slow", 0]);
  assert.equal(w.dials.length, 2, "the first round after a stable loss");
  // The candidate of that round: its feed fails first, then busy.
  const t = w.last.ok();
  await settle();
  t.endFeed("failed");
  await w.advance(99);
  assert.equal(w.core.view().state, "reconnecting");
  t.end("busy");
  await settle();
  v = w.core.view();
  assert.deepEqual([v.state, v.cause], ["waiting", "busy"]);
  assert.equal(v.pacing.holdUntil, w.now + 5 * S);
});

test("feed loss: a replacement that becomes usable while the cause is awaited is installed at once, and the loss is settled first", async () => {
  const w = world();
  const a = await w.up(P("alice", 1));
  await w.advance(40 * S);
  w.core.reconnect();
  const t = w.last.ok();
  await settle();
  a.endFeed("ended");
  await settle();
  assert.equal(w.core.view().connection, 0);
  t.ready(P("alice", 2));
  await settle();
  const v = w.core.view();
  assert.deepEqual([v.state, v.connection, v.pacing.failures, v.cause], ["connected", 2, 0, undefined]);
  letGo(w.dials[0]!, a);
  assert.equal(w.readers.get("alice")!.offline, 1);
  await w.advance(1 * S);
  assert.equal(w.core.view().connection, 2, "the first connection's wait ended nothing");
});

/** Discovery is lost and the relay says nothing. */
const fallSilent = (t: FakeTransport) => ((t.discovery = false), t.changed());

test("the loss is paced from the instant it occurs: a slow connection that loses discovery after 29 950 ms has failed twice and stays slow, though its cause is given up on after 30 s; at 30 s it was stable", async () => {
  for (const held of [29_950, 30_000]) {
    const w = world();
    w.last.fail("refused");
    await w.advance(30 * S);
    const t = await w.up();
    assert.deepEqual([w.core.view().connection, w.core.view().pacing.tier], [2, "slow"]);
    await w.advance(held);
    fallSilent(t);
    const p = () => [w.core.view().pacing.failures, w.core.view().pacing.tier];
    const want = held < 30_000 ? [2, "slow"] : [0, "fast"];
    assert.deepEqual(p(), want, "in the step of the loss");
    await w.advance(CAUSE_WAIT_MS);
    letGo(w.dials[1]!, t);
    assert.deepEqual(p(), want, "and once the wait is over");
    await w.advance(100 * S);
    assert.equal(w.dials[2]!.at, held < 30_000 ? 30 * S + held + 30 * S : 60 * S + CAUSE_WAIT_MS, String(held));
  }
});

test("the loss is paced from the instant it occurs: installed at 1 770 000 ms and silent at 1 799 950, the call pauses at 1 800 000 and nothing is dialed", async () => {
  const w = world({ auto: (d) => d.at < 1_767 * S && d.fail("lost") });
  await seconds(w, 1_770 * S, () => w.core.hint("online"));
  assert.equal(w.last.at, 1_767 * S);
  const t = await w.up();
  await w.advance(29_950);
  const n = w.dials.length;
  fallSilent(t);
  assert.deepEqual([w.core.view().state, w.core.view().retryAt], ["waiting", null], "the stop comes before any round");
  await w.advance(49);
  assert.equal(w.core.view().state, "waiting");
  await w.advance(1);
  assert.equal(w.now, 1_800 * S);
  assert.equal(w.states.at(-1), "paused", "told at the stop, by the core's timer");
  await w.advance(600 * S);
  assert.equal(w.dials.length, n, "no automatic dial");
  assert.equal(w.core.view().state, "paused");
  assert.equal(w.core.view().pacing.pauses, 1);
  letGo(w.dials.at(-1)!, t);
});

test("the loss is paced from the instant it occurs: the retry's delay runs from it, not from the end of the wait; a busy heard in the wait holds from that reply", async () => {
  const w = world();
  const t = await w.up();
  await w.advance(10 * S);
  fallSilent(t);
  assert.equal(w.core.view().retryAt, 10_250);
  await w.advance(1 * S);
  assert.equal(w.dials[1]!.at, 10_250);
  const x = world();
  const y = await x.up();
  await x.advance(40 * S);
  fallSilent(y);
  await x.advance(60);
  y.end("busy");
  await settle();
  assert.deepEqual([x.core.view().cause, x.core.view().retryAt, x.dials.length], ["busy", 45_060, 1]);
});

test("§4.4 the connection is lost while its replacement is out, and the replacement fails before anybody says why: its failure and its tier are the outage's, exactly as when the cause was known at once", async () => {
  // The cause A ends with, and how B fails: 2 s into the handoff A goes, 50 ms later B.
  for (const cause of ["lost", "refused", "incompatible", "expired"] as const)
    for (const answer of ["lost", "refused", "busy"] as const) {
      const run = async (atOnce: boolean) => {
        const w = world();
        const a = await w.up(P("alice", 1));
        w.admission.paste(2, 1e6);
        await w.advance(40 * S);
        w.core.reconnect();
        assert.equal(w.dials.length, 2);
        await w.advance(2 * S);
        if (atOnce) a.end(cause);
        else fallSilent(a);
        await settle();
        assert.deepEqual([w.core.view().state, w.core.view().pacing.round?.id], ["reconnecting", 2], "B is the outage's round");
        await w.advance(50);
        w.last.fail(answer);
        await settle();
        assert.deepEqual([w.core.view().pacing.failures, w.core.view().cause, w.core.view().kept], [1, answer, false]);
        // "lost" is what nobody says: the wait expires.
        await w.advance(40);
        if (!atOnce && cause !== "lost") a.end(cause);
        await w.advance(10);
        letGo(w.dials[0]!, a);
        const v = w.core.view();
        const then = [v.state, v.cause, v.pacing.failures, v.pacing.tier, v.pacing.outageStartedAt, v.retryAt, w.dials.length];
        await w.advance(100 * S);
        return [then, w.dials.map((d) => [d.at, d.rev])];
      };
      const late = await run(false);
      assert.deepEqual(late, await run(true), `${cause}, then ${answer}`);
      const slow = answer === "refused" || cause === "refused" || cause === "incompatible";
      const next = slow ? 72_050 : answer === "busy" ? 47_050 : 42_300;
      assert.deepEqual(late[0], ["waiting", answer, 1, slow ? "slow" : "fast", 42 * S, next, 2], `${cause}, then ${answer}`);
      assert.equal((late[1] as number[][])[2]![0], next);
    }
});

test("§4.4 the replacement's refusal is dispatched before the connection's own end, which had come: it is the outage's all the same", async () => {
  for (const how of ["ended", "discovery"] as const) {
    const w = world();
    const a = await w.up();
    await w.advance(40 * S);
    w.core.reconnect();
    await w.advance(1 * S);
    // Nothing is told of A: the first step after it is the one B's answer starts.
    if (how === "ended") a.end("lost", "quietly");
    else a.discovery = false;
    w.last.fail("refused");
    await settle();
    const v = w.core.view();
    assert.deepEqual([v.state, v.cause, v.kept, v.pacing.failures, v.pacing.tier, v.pacing.outageStartedAt], ["waiting", "refused", false, 1, "slow", 41 * S], how);
    await w.advance(29 * S);
    assert.equal(w.dials.length, 2, how);
  }
});

test("P7 a handoff fails while the lost connection's cause is awaited, and that cause is expired: the next relay is not asked with that revision, whichever is dispatched first; a newer one is still presented there", async () => {
  for (const paste of ["never", "before the handoff", "during it"] as const)
    for (const first of ["the connection's end", "the handoff's refusal"] as const) {
      const which = `${paste}, ${first}`;
      const w = world({ relays: 2 });
      const a = await w.up();
      await w.advance(40 * S);
      if (paste === "before the handoff") w.admission.paste(2, 1e6);
      w.core.reconnect();
      if (paste === "during it") w.admission.paste(2, 1e6);
      await w.advance(2 * S);
      fallSilent(a);
      await w.advance(50);
      // Both have happened before the core hears of either.
      const b = w.last;
      b.fail("refused");
      a.end("expired", first === "the connection's end" ? "told" : "quietly");
      await settle();
      // The late notification of an end that was read already.
      a.settleClosed("expired");
      a.changed();
      await settle();
      const own = paste === "before the handoff" ? 2 : 1;
      const want = [[0, 1, "r0.example"], [40 * S, own, "r0.example"]];
      if (paste !== "never") want.push([42_050, 2, "r1.example"]);
      const dials = () => w.dials.map((d) => [d.at, d.rev, d.url.hostname]);
      assert.deepEqual(dials(), want, which);
      letGo(w.dials[0]!, a);
      letGo(b);
      if (paste !== "never") {
        assert.ok(!w.last.signal.aborted, `${which}: the newer revision's dial goes on`);
        await w.up();
        assert.deepEqual([w.core.view().state, w.admission.active?.rev], ["connected", 2], which);
        continue;
      }
      assert.deepEqual([w.core.view().state, w.core.view().unusable], ["no_admission", "expired"], which);
      await w.advance(600 * S);
      w.core.reconnect();
      assert.deepEqual(dials(), want, `${which}: nor later`);
    }
});

test("a loss whose cause is awaited does not show the cause of an earlier handoff", async () => {
  const w = world();
  const a = await w.up();
  await w.advance(40 * S);
  w.core.reconnect();
  w.last.fail("refused");
  await settle();
  assert.deepEqual([w.core.view().kept, w.core.view().cause], [true, "refused"]);
  await w.advance(10 * S);
  fallSilent(a);
  assert.equal(w.core.view().cause, undefined);
  await w.advance(CAUSE_WAIT_MS);
  assert.equal(w.core.view().cause, "lost");
});

// ---- T11 on the real supervisor ----

/** Run until `until`, with `each` called every second from 0. */
async function seconds(w: W, until: number, each: () => void) {
  while (w.now < until) {
    each();
    await w.advance(Math.min(S, until - w.now));
  }
}
const CANONICAL = [0, 2, 4, 6, 8, 12, ...range(17, 117, 5), ...range(147, 1797, 30)];

test("T11 every dial fails at once, minimum jitter, one hint a second for 30 minutes: rounds start at 0, 2, 4, 6, 8, 12, 17…117, 147…1797 s, 83 in all, then nothing", async () => {
  const w = world({ auto: (d) => d.fail("lost") });
  await seconds(w, 1_900 * S, () => w.core.hint("online"));
  assert.deepEqual(w.dials.map((d) => d.at / S), CANONICAL);
  const v = w.core.view();
  assert.equal(v.state, "paused");
  assert.equal(v.pacing.pauseUnhandled, false, "the pause step was taken");
  assert.equal(w.timers, 1, "what is waited for is the admission's expiry");
  await w.advance(7_200 * S);
  assert.equal(w.dials.length, 83, "nothing dials while paused");
  assert.deepEqual(new Set(w.dials.map((d) => d.ends)).size, 83, "an input and an output for each");
  // The tab becoming visible starts a new window.
  w.core.hint("visible");
  assert.equal(w.dials.length, 84);
});

test("T11 with no hint at all the core's own timer starts every round: maximum jitter, 0, 2, 4, 6, 10, 18, 33…108, 168…1788 s", async () => {
  const w = world({ jitter: 1, auto: (d) => d.fail("lost") });
  await w.advance(1_900 * S);
  assert.deepEqual(w.dials.map((d) => d.at / S), [0, 2, 4, 6, 10, 18, ...range(33, 108, 15), ...range(168, 1788, 60)]);
  assert.equal(w.core.view().state, "paused");
  assert.equal(w.states.at(-1), "paused", "told at the stop, by the timer");
});

test("T11 every connection installs and drops at once: the count grows on each, the same 83 times", async () => {
  const w = world({
    auto: (d) => {
      const t = d.ok();
      t.ready();
      void settle().then(() => t.end("lost"));
    },
  });
  await seconds(w, 1_810 * S, () => w.core.hint("online"));
  assert.deepEqual(w.dials.map((d) => Math.round(d.at / S)), CANONICAL);
  assert.ok(w.states.filter((s) => s === "connected").length >= 83);
  assert.equal(w.core.view().pacing.outageStartedAt, 0, "a flap never ended the outage");
});

test("T11 round ids, port calls per address and transport constructors are three counts, and rounds a click advanced a fourth", async () => {
  const w = world({ relays: 2, auto: (d) => (d.opened(), d.n % 2 === 1 && d.opened(), d.fail("lost")) });
  await settle();
  assert.deepEqual(w.dials.map((d) => d.url.host), ["r0.example", "r1.example"].map((h) => new URL(`https://${h}:443`).host), "in the configured order");
  // Rounds at 0, 2, 4, 6, 8 s; a click at 10 s is before the timer's 12 s.
  await w.advance(10 * S);
  w.core.reconnect();
  await settle();
  const c = w.core.view().pacing.counts;
  assert.deepEqual([c.rounds, c.automaticRounds, c.clickRounds], [6, 5, 1]);
  assert.deepEqual([...c.portCalls], [6, 6]);
  assert.deepEqual([c.opens, c.unaccountedOpens], [18, 0]);
  assert.equal(w.dials.length, 12);
  w.core.leave();
  w.dials[0]!.opened();
  assert.equal(w.core.view().pacing.counts.unaccountedOpens, 1, "one that comes after Leave is counted, apart");
});

test("T11 a connection lost after 29 s adds to the count and keeps the slow tier; after 31 s both are reset and the round starts at once", async () => {
  for (const held of [29, 31]) {
    const w = world();
    w.last.fail("refused");
    await w.advance(30 * S);
    assert.deepEqual([w.core.view().pacing.failures, w.core.view().pacing.tier], [1, "slow"]);
    const t = await w.up();
    await w.advance(held * S);
    const n = w.dials.length;
    t.end("lost");
    await settle();
    const p = w.core.view().pacing;
    assert.deepEqual([p.failures, p.tier, w.dials.length - n], held === 29 ? [2, "slow", 0] : [0, "fast", 1], `${held} s`);
  }
});

test("T11 a round tries each relay once, in order, and a refusal by the first is kept for the round when the second merely failed", async () => {
  const w = world({ relays: 3 });
  w.last.fail("refused");
  await settle();
  w.last.fail("lost");
  await settle();
  assert.deepEqual(w.dials.map((d) => d.url.hostname), ["r0.example", "r1.example", "r2.example"]);
  assert.equal(w.core.view().state, "connecting", "the round is outstanding");
  w.last.fail("lost");
  await settle();
  assert.equal(w.dials.length, 3);
  assert.deepEqual([w.core.view().state, w.core.view().pacing.tier, w.core.view().pacing.failures], ["waiting", "slow", 1]);
});

test("the stop: an attempt outstanding at 30 minutes is cancelled and its late success closed; a click starts a new window", async () => {
  for (const asleep of [false, true]) {
    const w = world({ auto: (d) => d.at < 1_797 * S && d.fail("lost") });
    await seconds(w, 1_798 * S, () => w.core.hint("online"));
    const d = w.last;
    assert.equal(d.at, 1_797 * S);
    let t: FakeTransport;
    if (asleep) {
      // The timer sleeps past the stop, and the first thing that runs is the usable candidate.
      t = d.ok();
      t.isSetup = t.isSynced = true;
      w.jump(3 * S);
      await settle();
    } else {
      await w.advance(2 * S);
      assert.ok(d.signal.aborted, "at the stop, by its own timer");
      t = d.ok();
      t.isSetup = t.isSynced = true;
      await settle();
    }
    assert.deepEqual([w.core.view().state, w.core.view().connection], ["paused", 0]);
    letGo(d, t);
    w.core.hint("online");
    await w.advance(100 * S);
    assert.equal(w.core.view().state, "paused");
    const n = w.dials.length;
    w.core.reconnect();
    assert.equal(w.dials.length, n + 1);
  }
});

// ---- T13 ----

test("T13 a dial unresolved at 10 s: its signal is aborted, its input and output closed, the next round scheduled; its late success is closed and changes nothing", async () => {
  const w = world();
  const d = w.last;
  assert.equal(d.timeoutMs, ATTEMPT_MS);
  await w.advance(ATTEMPT_MS - 1);
  assert.equal(d.signal.aborted, false);
  assert.equal(w.core.view().state, "connecting");
  await w.advance(1);
  letGo(d);
  const v = w.core.view();
  assert.deepEqual([v.state, v.cause, v.pacing.failures], ["waiting", "lost", 1]);
  const views = w.views.length;
  const t = d.ok();
  t.isSetup = t.isSynced = true;
  await settle();
  assert.equal(t.closes, 1);
  assert.equal(w.core.view().connection, 0);
  assert.equal(w.views.length, views, "nobody was told");
  assert.equal(w.core.view().pacing.failures, 1);
});

test("T13 a candidate that is not usable at 10 s fails as lost; one usable at 9 999 ms is installed; a late one is refused also when no timer was dispatched", async () => {
  for (const at of [ATTEMPT_MS - 1, ATTEMPT_MS]) {
    const w = world();
    const t = w.last.ok();
    await settle();
    w.jump(at);
    t.ready();
    assert.equal(w.core.view().state, at < ATTEMPT_MS ? "connected" : "waiting", String(at));
    if (at < ATTEMPT_MS) continue;
    letGo(w.dials[0]!, t);
    assert.equal(w.core.view().cause, "lost");
  }
  const w = world();
  const t = w.last.ok();
  await w.advance(ATTEMPT_MS);
  letGo(w.dials[0]!, t);
  assert.equal(w.core.view().state, "waiting");
});

// ---- T14, with the injected admission ----

test("T14 the call's end passes during a pending dial, by a clock jump that dispatched nothing: its result is not installed, no dial follows, and everything is let go of", async () => {
  for (const when of ["dialing", "candidate", "waiting", "connected"] as const) {
    const w = world();
    w.admission.callEndsAt = 60;
    let t: FakeTransport | undefined;
    if (when === "candidate") t = w.last.ok();
    if (when === "connected") t = await w.up(P("alice", 1));
    if (when === "waiting") w.last.fail("lost");
    await settle();
    w.jump(60 * S);
    if (when === "dialing") {
      t = w.last.ok();
      t.isSetup = t.isSynced = true;
      await settle();
    } else if (when === "candidate") t!.ready();
    else w.core.reconnect();
    assert.equal(w.core.view().state, "ended", when);
    assert.equal(w.dials.length, 1, when);
    await w.advance(100 * S);
    w.admission.paste(2, 1e6);
    w.core.reconnect();
    w.core.hint("visible");
    await w.advance(100 * S);
    assert.equal(w.dials.length, 1, `${when}: an ended call is not resurrected`);
    assert.equal(w.views.at(-1)!.state, "ended");
    nothingLeft(w);
  }
  // And by its own timer.
  const w = world();
  w.admission.callEndsAt = 60;
  await w.up();
  await w.advance(60 * S - 1);
  assert.equal(w.core.view().state, "connected");
  await w.advance(1);
  assert.equal(w.states.at(-1), "ended");
});

test("T14 an attempt stands on its own revision: that revision's expiry gives it up uncharged, a newer paste does not touch it, and the next dial presents the newer one", async () => {
  // Expired while pending, the timer asleep.
  const w = world({ expiresAt: 5 });
  const t = w.last.ok();
  await settle();
  w.jump(5 * S);
  t.ready();
  await settle();
  let v = w.core.view();
  assert.deepEqual([v.state, v.unusable, v.pacing.failures, v.retryAt], ["no_admission", "expired", 0, null]);
  letGo(w.dials[0]!, t);
  w.core.reconnect();
  await w.advance(120 * S);
  assert.equal(w.dials.length, 1, "neither time nor a click dials an expired revision");
  assert.equal(w.core.view().pacing.counts.rounds, 1, "and no round is spent on it");
  w.admission.paste(2, 1e6);
  await w.advance(0);
  assert.deepEqual(w.dials.map((d) => d.rev), [1, 2]);
  // A newer paste beside a pending attempt.
  const x = world();
  x.admission.paste(2, 1e6);
  await x.up();
  v = x.core.view();
  assert.deepEqual([v.state, x.dials.length], ["connected", 1]);
  assert.deepEqual(x.admission.admissions, [1], "what was admitted is what it presented");
});

test("T14 an install makes the grant that was presented the active one, with its own expiry: pasted over or withdrawn while it was dialed, kept across a loss, and replaced only by the next install", async () => {
  const w = world({ expiresAt: 100 });
  const active = () => w.admission.snapshot().active;
  w.admission.paste(2, 1e6);
  assert.equal(active(), null, "nothing is admitted while dialing");
  await w.up(P("alice", 1));
  assert.deepEqual(active(), { rev: 1, expiresAt: 100 }, "the revision in flight, not the newer paste");
  assert.equal(w.admission.snapshot().candidate!.rev, 2, "which stays what the next dial presents");
  // Its expiry is what ends the connection, and a loss keeps it.
  await w.advance(100 * S);
  assert.deepEqual([w.core.view().state, w.core.view().cause], ["reconnecting", "expired"]);
  assert.deepEqual(active(), { rev: 1, expiresAt: 100 });
  // Revision 2 is in flight: pasted over, and then withdrawn.
  assert.equal(w.last.rev, 2);
  w.admission.paste(3, 2e6);
  w.admission.candidate = null;
  w.admission.unusable = "none";
  w.admission.changed();
  await w.up(P("alice", 2));
  assert.deepEqual(active(), { rev: 2, expiresAt: 1e6 });
  assert.deepEqual(w.admission.admissions, [1, 2]);
  // A handoff that is refused promotes nothing.
  w.admission.paste(4, 3e6);
  await w.advance(40 * S);
  w.core.reconnect();
  assert.equal(w.last.rev, 4);
  w.last.fail("refused");
  await settle();
  assert.deepEqual([active(), w.admission.admissions], [{ rev: 2, expiresAt: 1e6 }, [1, 2]]);
});

test("T14 a relay that says expired rejects the revision presented and no other: no relay is asked with it again, and a newer one is", async () => {
  const w = world({ relays: 2 });
  w.last.fail("expired");
  await settle();
  assert.equal(w.dials.length, 1, "the second relay is not asked with it");
  assert.deepEqual([w.core.view().state, w.core.view().unusable, w.core.view().cause], ["no_admission", "expired", "expired"]);
  await w.advance(600 * S);
  w.core.reconnect();
  w.core.hint("online");
  assert.equal(w.dials.length, 1);
  w.admission.paste(2, 1e6);
  assert.deepEqual(w.dials.map((d) => d.rev), [1, 2]);
  // With the newer one there already, the round goes on with it.
  const x = world({ relays: 2 });
  x.admission.paste(2, 1e6);
  x.last.fail("expired");
  await settle();
  assert.deepEqual(x.dials.map((d) => [d.rev, d.url.hostname]), [[1, "r0.example"], [2, "r1.example"]]);
});

test("T14 the connection's own revision expires: the loss step with that cause, though a newer one was pasted; the redial presents the newer, and a late Expired of the old connection does not reject it", async () => {
  for (const by of ["clock", "relay"] as const) {
    const w = world({ expiresAt: 100 });
    const a = await w.up(P("alice", 1));
    assert.deepEqual(w.admission.active, { rev: 1, expiresAt: 100 });
    w.admission.paste(2, 1e6);
    await w.advance(50 * S);
    assert.equal(w.dials.length, 1, "a paste while healthy dials nothing here");
    if (by === "relay") a.end("expired");
    else await w.advance(50 * S);
    await settle();
    assert.equal(w.readers.get("alice")!.offline, 1, by);
    assert.equal(w.core.view().cause, "expired", by);
    assert.deepEqual(w.dials.map((d) => d.rev), [1, 2], by);
    a.end("expired");
    await w.up(P("alice", 2));
    assert.equal(w.core.view().state, "connected", by);
    assert.deepEqual(w.admission.admissions, [1, 2]);
  }
});

test("T14 the candidate is read for each relay, and one that is withdrawn between two of them ends the round", async () => {
  const w = world({ relays: 3 });
  w.admission.paste(2, 1e6);
  w.last.fail("lost");
  await settle();
  assert.deepEqual(w.dials.map((d) => d.rev), [1, 2]);
  w.admission.candidate = null;
  w.admission.unusable = "none";
  w.last.fail("lost");
  await settle();
  assert.equal(w.dials.length, 2);
  assert.deepEqual([w.core.view().state, w.core.view().unusable, w.core.view().pacing.failures], ["no_admission", "none", 1]);
});

test("T14 a new revision while disconnected is a hint; any other change of the admission is not", async () => {
  const w = world({ jitter: 1 });
  for (let n = 0; n < 5; n++) {
    w.last.fail("lost");
    await settle();
    await w.advance(w.core.view().retryAt! - w.now);
  }
  w.last.fail("lost");
  await settle();
  const timer = w.core.view().retryAt!;
  const last = w.last.at;
  assert.ok(timer > last + 5 * S, "the timer is later than a hint would be");
  w.admission.changed();
  assert.equal(w.core.view().retryAt, timer);
  w.admission.paste(2, 1e6);
  assert.equal(w.core.view().retryAt, last + 5 * S);
});

test("T14 with no usable replacement a click on a healthy connection does nothing, then or after a later paste", async () => {
  const w = world();
  await w.up();
  await w.advance(40 * S);
  w.admission.candidate = null;
  w.admission.unusable = "none";
  w.core.reconnect();
  assert.deepEqual([w.core.view().state, w.core.view().unusable], ["connected", "none"]);
  w.admission.paste(2, 1e6);
  await w.advance(100 * S);
  assert.equal(w.dials.length, 1);
  w.core.reconnect();
  assert.deepEqual(w.dials.map((d) => d.rev), [1, 2]);
});

// ---- T16 ----

test("T16 Leave during a dial, a wait, a candidate, a connection, a handoff and a wait for a cause: all is let go of in that step, and nothing dials, installs or reports afterwards", async () => {
  const at: Record<string, (w: W) => Promise<unknown>> = {
    dial: async () => {},
    wait: async (w) => w.last.fail("lost"),
    candidate: async (w) => w.last.ok(),
    connection: (w) => w.up(P("alice", 1)),
    handoff: async (w) => (await w.up(P("alice", 1)), await w.advance(40 * S), w.core.reconnect(), w.last.ok()),
    cause: async (w) => (await w.up(P("alice", 1))).endFeed("failed"),
  };
  for (const [name, reach] of Object.entries(at)) {
    const w = world();
    await reach(w);
    await settle();
    w.core.leave();
    assert.equal(w.core.view().state, "left", name);
    assert.equal(w.timers, 0, name);
    assert.ok(w.dials.every((d) => d.signal.aborted), `${name}: every dial is aborted in the step`);
    nothingLeft(w);
    const views = w.views.length;
    const n = w.dials.length;
    const sets = w.readers.get("alice")?.sets.length;
    if (!w.dials.at(-1)!.settled) w.last.ok().isSetup = true;
    for (const t of w.transports) (t.isSynced = true), t.ready(P("alice", 7)), t.end("lost");
    w.core.reconnect();
    w.core.hint("visible");
    w.core.join();
    w.core.leave();
    w.admission.paste(3, 1e6);
    await w.advance(3_600 * S);
    assert.equal(w.dials.length, n, name);
    assert.equal(w.views.length, views, `${name}: nothing is reported`);
    assert.equal(w.readers.get("alice")?.sets.length, sets, name);
    for (const t of w.transports) assert.ok(t.closes > 0, `${name}: a late session is closed`);
    if (sets !== undefined) assert.equal(w.log.filter((x) => x === "release alice").length, 1, name);
  }
});

test("T16 Leave from inside an install, by a reader's report, and from the page's own listener: the step ends left, connected is never reported after it, and nothing is held", async () => {
  for (const from of ["offline", "reconcile", "listener"] as const) {
    const w = world();
    await w.up(P("alice", 1), P("bob", 1));
    await w.advance(40 * S);
    const alice = w.readers.get("alice")!;
    if (from === "offline") alice.onOffline = () => w.core.leave();
    if (from === "reconcile") alice.onReconcile = () => w.core.leave();
    w.core.reconnect();
    if (from === "listener") w.onView = (v) => void (v.connection === 2 && w.core.leave());
    await w.up(P("alice", 2));
    assert.equal(w.states.at(-1), "left", from);
    if (from !== "listener") assert.ok(!w.views.some((v) => v.connection === 2), `${from}: the install was never told`);
    nothingLeft(w);
    await w.advance(100 * S);
    assert.equal(w.dials.length, 2, from);
  }
});

test("T16 a listener or a reader that throws, and a call back into the core from inside a step, leave the step whole", async () => {
  const w = world();
  w.onView = () => {
    throw new Error(REASON);
  };
  const a = await w.up(P("alice", 1));
  w.readers.get("alice")!.onOffline = () => {
    w.core.reconnect(); // from inside the loss step
    w.core.hint("online");
    throw new Error(REASON);
  };
  await w.advance(40 * S);
  a.end("lost");
  await settle();
  assert.equal(w.dials.length, 2, "one round, whatever asked for it");
  assert.equal(w.core.view().state, "reconnecting");
});

test("nothing happens before Join: no dial, no timer, no listener, no reading of the admission; Join is once", async () => {
  const w = world({ join: false });
  assert.deepEqual([w.dials.length, w.timers, w.admission.listeners.size, w.admission.reads], [0, 0, 0, 0]);
  w.core.reconnect();
  w.core.hint("online");
  await w.advance(100 * S);
  assert.equal(w.dials.length, 0);
  w.core.join();
  w.core.join();
  assert.equal(w.dials.length, 1);
  assert.equal(w.admission.listeners.size, 1);
  const x = world({ join: false });
  x.core.leave();
  x.core.join();
  assert.deepEqual([x.core.view().state, x.dials.length, x.admission.listeners.size, x.timers], ["left", 0, 0, 0], "a session that was left is not joined");
});

// ---- T18 ----

test("T18 no state, cause, count or thing the core throws or prints holds the token, an address or a relay's text", async () => {
  const printed: unknown[] = [];
  const real = { ...console };
  for (const k of ["log", "info", "warn", "error", "debug"] as const) console[k] = (...a: unknown[]) => void printed.push(a);
  const w = world({ relays: 2 });
  try {
    for (const cause of ["lost", "refused", "busy", "incompatible"] as const) {
      w.last.fail(cause);
      await settle();
    }
    await w.advance(200 * S);
    const t = await w.up(P("alice", 1));
    t.endFeed("failed"); // rejects with the relay's text
    await w.advance(100 * S);
    w.last.fail("expired");
    await settle();
    w.core.leave();
  } finally {
    Object.assign(console, real);
  }
  assert.ok(w.dials.every((d) => d.url.searchParams.get("jwt")!.startsWith(TOKEN)), "the token was in every address");
  const text = JSON.stringify([w.views, w.core.view(), w.core, printed]);
  assert.ok(w.views.length > 5);
  for (const secret of [TOKEN, REASON, "example", "https", "jwt"]) assert.ok(!text.includes(secret), secret);
  assert.deepEqual(printed, []);
});
