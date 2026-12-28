// Seeded, state-directed randomized check of retry pacing (reconnect r3 §4.8 as amended, gate F2).
//
// The generator issues every call the module has, in every state it knows: Join, hints of each
// kind, Reconnect clicks, rounds that fail, are cancelled or install, relay answers of each cause,
// port calls and transport opens, losses of the current and of replaced connections, with a cause,
// without one and with one that is heard later, stale ids,
// the pause acknowledgement, Leave, and clock moves from 0 ms to past the 30-minute stop, aimed at
// the boundaries (the next eligible instant and the millisecond before it, 30 s of stability, 120 s
// into the outage, the stop, and the instant 30 s before the stop so that the two coincide), with
// fractions of a millisecond, and now and then backwards, not a number, a numeric string or beyond
// the accepted range. About half of the clock moves are SILENT: nothing reads the view after them,
// so the next call is the first one after the sleep, whatever it is.
//
// The oracle is built from the specification, not from the module, in three ways.
//   1. The module computes the EARLIEST time a round may start. The oracle answers whether a round
//      may start AT a given instant and by which trigger, from the table of §4.8 in its own literal
//      numbers. Its earliest time is that predicate evaluated at every breakpoint of the table.
//   2. The module keeps a failure count and a pending retry and updates them in each handler. The
//      oracle keeps a LOG of what happened in the outage and derives both: the count is the number
//      of charges logged (P3: every failed round with no connection current, every loss before
//      30 s, the stop notwithstanding), and the timer is armed by the latest charge unless a round
//      has started, been cancelled or installed since, or the stop was in force (P5).
//   3. The module keeps the budget as credit that grows with time. The oracle keeps the time the
//      bucket would be full again and moves it 30 s per automatic start; a start is paid for when
//      that time is at most 23 × 30 s ahead.
// After every step that reads the view:
//   - `begin()` succeeded exactly when the oracle permits that instant, with that trigger;
//   - `view()` equals the oracle's state, tier, failure count, outage, window, round, hold, pauses,
//     budget and counts; `eligibleAt` and `wakeAt` equal the oracle's, in every state;
//   - sampled instants before `eligibleAt` are not permitted, and a wait is never longer than 60 s;
//   - a hint or a click changed neither the failure count nor the tier, started no round, and moved
//     the next round earlier or not at all;
//   - any two rounds started at least 2 s apart; at most 83 automatic and 228 rounds in a window,
//     and in an outage's first window the k-th automatic round never before P4's k-th time, clicks
//     or not; at most 83 automatic rounds in any half-open half hour, whatever ended or restarted.
// Asserted without the oracle's bookkeeping, from the module's own views and the generator's record
// of when each connection was installed: a loss before 30 s raises the count by exactly one and a
// later one resets it; and a request pending on a connection has a wake no later than the first
// instant it could start.
//
// A failure prints `seed`, `step` and the operation; replay with RANDOM_SEED=<seed>. Reach counters
// are printed by the last of these tests and each has an asserted minimum, so a shallower generator
// fails.
import { test } from "node:test";
import assert from "node:assert/strict";
import { Pacing } from "./pacing.ts";
import type { Begin, Cause, Hint, PacingState, PacingView, Tier, Trigger } from "./pacing.ts";

const SEEDS = Number(process.env.RANDOM_SEEDS ?? 300);
const STEPS = Number(process.env.RANDOM_STEPS ?? 1500);
const ONLY = process.env.RANDOM_SEED;

function mulberry32(seed: number): () => number {
  let a = seed >>> 0;
  return () => {
    a = (a + 0x6d2b79f5) | 0;
    let t = Math.imul(a ^ (a >>> 15), 1 | a);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

// §4.8 and its amendments of 2026-12-26, restated. Nothing here is imported from the module.
const GAP = 2_000;
const STEP = (n: number) => Math.min(15_000, 500 * 2 ** n);
const SLOW_STEP = 60_000;
const SLOW_AFTER = 120_000;
const STABLE = 30_000;
const BUSY = 5_000;
const STOP = 1_800_000;
const HINT = { fast: 5_000, slow: 30_000 };
const CLICK = { fast: 2_000, slow: 10_000 };
const AUTOMATIC_MAX = 83;
const ROUNDS_MAX = 228;
const HEDGE = 2;
const TOKENS = 24;
const REFILL = 30_000;
const HALF_HOUR = 1_800_000;
const HALF_HOUR_MAX = 83;
const CLOCK_MAX = 2 ** 53 - 1 - 1_800_000;
/** P4's schedule in milliseconds: 0, 2, 4, 6, 8, 12 s, every 5 s to 117 s, every 30 s from 147 s. */
const P4 = [0, 2, 4, 6, 8, 12, ...Array.from({ length: 21 }, (_, i) => 17 + 5 * i), ...Array.from({ length: 56 }, (_, i) => 147 + 30 * i)].map((s) => s * 1000);
const jitterOf = (x: number) => (x >= 0.5 && x <= 1 ? x : x < 0.5 ? 0.5 : 1);

/** What happened in an outage, in order. The count and the timer are read off this. */
type Ev =
  | { k: "at-once"; first: "join" | "loss" } // P3: Join, or the loss of a stable connection
  | { k: "charge"; at: number; j: number; stopped: boolean } // P3: a failed round, or a loss before 30 s
  | { k: "start" }
  | { k: "cancelled" }
  | { k: "installed" }
  | { k: "stop" };

interface MOutage {
  start: number;
  slow: boolean;
  winEnd: number;
  cut: boolean;
  paused: boolean;
  automatic: number;
  click: number;
  log: Ev[];
}

class Oracle {
  now = 0;
  joined = false;
  closed = false;
  conn: { id: number; at: number } | null = null;
  round: { id: number; refused: boolean; last: number; opens: Map<number, number> } | null = null;
  outage: MOutage | null = null;
  lastStart = -Infinity;
  hold = -Infinity;
  asked = { hint: false, click: false };
  /** The budget: the time at which the bucket is full again. Full from the beginning. */
  fullAt = 0;
  pauses = 0;
  owed = false;
  /** The lost connection nobody has said the cause of. */
  unsaid: number | null = null;
  /** The round the stop cancelled last, and how often the stop and stability fell on one instant. */
  cancelledByStop: number | null = null;
  ties = 0;
  rounds = 0;
  automatic = 0;
  clicks = 0;
  opens = 0;
  unaccounted = 0;
  portCalls: number[];
  readonly addresses: number;
  constructor(addresses: number) {
    this.addresses = addresses;
    this.portCalls = new Array<number>(addresses).fill(0);
  }

  /** Time alone, in whole milliseconds. P5 as amended: the stop, unless the outage ended before that instant. */
  pass(raw: unknown): void {
    if (typeof raw === "number") {
      const read = Math.floor(raw);
      if (read > this.now && read <= CLOCK_MAX) this.now = read;
    }
    const o = this.outage;
    if (o === null) return;
    const stableAt = this.conn ? this.conn.at + STABLE : Infinity;
    if (!o.cut && this.now >= o.winEnd && !(stableAt < o.winEnd)) {
      o.cut = true;
      o.log.push({ k: "stop" });
      if (this.round !== null) this.cancelledByStop = this.round.id;
      this.round = null;
      this.asked = { hint: false, click: false };
      if (stableAt === o.winEnd) this.ties++;
      if (this.conn === null) this.pause(o);
    }
    if (this.now >= stableAt) this.outage = null;
  }
  pause(o: MOutage): void {
    o.paused = true;
    this.pauses++;
    this.owed = true;
  }

  tier(t: number): Tier {
    const o = this.outage;
    return o !== null && (o.slow || t - o.start >= SLOW_AFTER) ? "slow" : "fast";
  }
  /** P3: the failure count is every charge of the outage. Counted from the log; kept until the log grows. */
  #counted: { log: Ev[]; length: number; charges: number } | null = null;
  charges(): number {
    const o = this.outage;
    if (o === null) return 0;
    const c = this.#counted;
    if (c !== null && c.log === o.log && c.length === o.log.length) return c.charges;
    const charges = o.log.filter((e) => e.k === "charge").length;
    this.#counted = { log: o.log, length: o.log.length, charges };
    return charges;
  }
  /**
   * What lets a round start with no hint and no click: the latest "at once" or charge of the outage,
   * unless a round has started, been cancelled or installed since, or the stop was or came in force.
   * `n` is the number of charges before it.
   */
  armed(): { first: "join" | "loss" } | { first: null; at: number; j: number; n: number } | null {
    const o = this.outage;
    if (o === null) return null;
    for (let i = o.log.length - 1; i >= 0; i--) {
      const e = o.log[i];
      if (e.k === "at-once") return { first: e.first };
      if (e.k !== "charge") return null;
      if (e.stopped) return null;
      return { first: null, at: e.at, j: e.j, n: o.log.slice(0, i).filter((x) => x.k === "charge").length };
    }
    return null;
  }
  /** The budget pays for an automatic start at `t`. */
  funded(t: number): boolean {
    return t >= this.fullAt - (TOKENS - 1) * REFILL;
  }

  /**
   * May a round start at `t` (at or after now, nothing else happening first), and by what?
   * `rationed` false asks what the table alone says; `handled` true, what it says once the owner
   * has acknowledged a pause.
   */
  permitted(t: number, rationed = true, handled = false): Trigger | null {
    if (this.closed || !this.joined || this.round !== null) return null;
    if (this.owed && !handled) return null;
    let o = this.outage;
    if (o !== null) {
      const stableAt = this.conn !== null ? this.conn.at + STABLE : Infinity;
      if (o.cut || (t >= o.winEnd && !(stableAt < o.winEnd))) return null; // stopped, now or by then
      if (t >= stableAt) o = null; // stable by then: the outage is over
    }
    if (t < this.hold || t - this.lastStart < GAP) return null;
    const tier: Tier = o !== null && (o.slow || t - o.start >= SLOW_AFTER) ? "slow" : "fast";
    if (!rationed || this.funded(t)) {
      const a = this.conn === null ? this.armed() : null;
      if (a !== null && a.first !== null) return a.first;
      if (a !== null && t - a.at >= Math.ceil(a.j * (tier === "slow" ? SLOW_STEP : STEP(a.n)))) return "timer";
      if (this.asked.hint && t - this.lastStart >= HINT[tier]) return "hint";
    }
    if (this.asked.click && t - this.lastStart >= CLICK[tier]) return "click";
    return null;
  }
  /** Every instant at which `permitted` can change, from now on. */
  breakpoints(): number[] {
    const at = [this.now, this.hold, this.fullAt - (TOKENS - 1) * REFILL];
    for (const d of [GAP, HINT.fast, HINT.slow, CLICK.fast, CLICK.slow]) at.push(this.lastStart + d);
    const o = this.outage;
    if (o !== null) at.push(o.start + SLOW_AFTER, o.winEnd);
    if (this.conn !== null) at.push(this.conn.at + STABLE);
    const a = this.armed();
    if (a !== null && a.first === null) at.push(a.at + Math.ceil(a.j * STEP(a.n)), a.at + Math.ceil(a.j * SLOW_STEP));
    return [...new Set(at.filter((t) => Number.isFinite(t) && t >= this.now))].sort((x, y) => x - y);
  }
  /** The first instant a round may start if nothing else happens and any pause is handled; null: none. */
  earliest(rationed: boolean): number | null {
    for (const t of this.breakpoints()) if (this.permitted(t, rationed, true) !== null) return t;
    return null;
  }
  /** Will the stop be applied (the outage not ending first) and have something to do? */
  stopAhead(): number | null {
    const o = this.outage;
    if (o === null || o.cut) return null;
    const stableAt = this.conn !== null ? this.conn.at + STABLE : Infinity;
    if (stableAt < o.winEnd) return null;
    return this.conn === null || this.round !== null ? o.winEnd : null;
  }

  /** Is a round asked for at all, whenever it may start? */
  wants(): boolean {
    if (this.closed || !this.joined || this.round !== null) return false;
    const o = this.outage;
    if (this.conn === null) return o !== null && !o.paused;
    return (this.asked.hint || this.asked.click) && !(o !== null && o.cut);
  }

  state(): PacingState {
    if (this.closed) return "closed";
    if (!this.joined) return "new";
    if (this.conn !== null) return this.round !== null ? "handoff" : "connected";
    if (this.outage !== null && this.outage.paused) return "paused";
    return this.round !== null ? "dialing" : "waiting";
  }

  open(): MOutage {
    return { start: this.now, slow: false, winEnd: this.now + STOP, cut: false, paused: false, automatic: 0, click: 0, log: [] };
  }
  /** P5: a new 30-minute window of the same outage. */
  restart(o: MOutage): void {
    o.cut = false;
    o.paused = false;
    o.winEnd = this.now + STOP;
    o.automatic = 0;
    o.click = 0;
  }

  join(): boolean {
    if (this.closed || this.joined) return false;
    this.joined = true;
    this.outage = this.open();
    this.outage.log.push({ k: "at-once", first: "join" });
    return true;
  }
  request(hint: Hint): void {
    if (this.closed || !this.joined || this.round !== null) return;
    const o = this.outage;
    if (this.conn !== null) {
      if (hint === "admission" && !(o !== null && o.cut)) this.asked.hint = true;
      return;
    }
    if (o === null) return;
    if (o.paused) {
      if (hint !== "visible") return;
      this.restart(o);
    }
    this.asked.hint = true;
  }
  click(): void {
    if (this.closed || !this.joined || this.round !== null) return;
    const o = this.outage;
    if (o !== null && o.cut) this.restart(o);
    this.asked.click = true;
  }
  began(trigger: Trigger): number {
    const id = ++this.rounds;
    this.round = { id, refused: false, last: -1, opens: new Map() };
    this.lastStart = this.now;
    this.asked = { hint: false, click: false };
    const o = this.outage;
    if (o !== null) o.log.push({ k: "start" });
    if (trigger === "click") {
      this.clicks++;
      if (o !== null) o.click++;
    } else {
      this.automatic++;
      if (o !== null) o.automatic++;
      this.fullAt = Math.max(this.now, this.fullAt) + REFILL;
    }
    return id;
  }
  dial(id: number, address: number): boolean {
    const r = this.round;
    if (r === null || r.id !== id || !Number.isInteger(address) || address <= r.last || address >= this.addresses) return false;
    r.last = address;
    r.opens.set(address, 0);
    this.portCalls[address]++;
    return true;
  }
  /** Every constructor is counted, whatever the state: also after Leave. */
  opened(id: number, address: number): void {
    this.opens++;
    const r = this.round;
    const n = r !== null && r.id === id ? r.opens.get(address) : undefined;
    if (r === null || n === undefined || n >= HEDGE) this.unaccounted++;
    else r.opens.set(address, n + 1);
  }
  answer(id: number, cause: Cause): boolean {
    const r = this.round;
    if (r === null || r.id !== id) return false;
    if (cause === "busy") this.hold = Math.max(this.hold, this.now + BUSY);
    if (cause === "refused" || cause === "incompatible") {
      r.refused = true;
      if (this.outage !== null) this.outage.slow = true;
    }
    return true;
  }
  fail(id: number, j: number): boolean {
    const r = this.round;
    if (r === null || r.id !== id) return false;
    this.round = null;
    const o = this.outage;
    // §4.4: a round that fails while a connection is current keeps it and is no charge.
    if (o !== null && this.conn === null) {
      if (r.refused) o.slow = true;
      o.log.push({ k: "charge", at: this.now, j: jitterOf(j), stopped: false });
    }
    return true;
  }
  /** A round the owner cancels is no charge; nothing that was armed survives it; the next is asked for as a hint. */
  abandon(id: number): boolean {
    const r = this.round;
    if (r === null || r.id !== id) return false;
    this.round = null;
    const o = this.outage;
    if (o !== null && this.conn === null) {
      o.log.push({ k: "cancelled" });
      this.asked.hint = true;
    }
    return true;
  }
  install(id: number): boolean {
    const r = this.round;
    if (r === null || r.id !== id) return false;
    this.round = null;
    this.conn = { id, at: this.now };
    this.unsaid = null;
    if (this.outage !== null) this.outage.log.push({ k: "installed" });
    this.asked = { hint: false, click: false };
    return true;
  }
  lost(id: number, cause: Cause | undefined, j: number): boolean {
    const c = this.conn;
    if (this.closed || c === null || c.id !== id) return false;
    const short = this.now - c.at < STABLE;
    this.conn = null;
    // P3: an outage begins at the first loss; one that is still open continues.
    const o = (this.outage ??= this.open());
    // P3: a loss before 30 s is a charge whenever it happens. P5: after the stop it arms nothing.
    if (short) o.log.push({ k: "charge", at: this.now, j: jitterOf(j), stopped: o.cut });
    else o.log.push({ k: "at-once", first: "loss" });
    // P5: a call the stop kept that fails before it is stable pauses at once.
    if (o.cut) this.pause(o);
    if (cause === "busy") this.hold = Math.max(this.hold, this.now + BUSY);
    if (cause === "refused" || cause === "incompatible" || (this.round !== null && this.round.refused)) o.slow = true;
    if (cause === undefined) this.unsaid = id;
    return true;
  }
  /** The cause of a loss, heard after it: P2 applies from now on, and P3 has had its charge. */
  explain(id: number, cause: Cause): boolean {
    if (this.closed || this.unsaid !== id) return false;
    this.unsaid = null;
    if (cause === "busy") this.hold = Math.max(this.hold, this.now + BUSY);
    if ((cause === "refused" || cause === "incompatible") && this.outage !== null) this.outage.slow = true;
    return true;
  }
  pauseHandled(): boolean {
    const owed = this.owed;
    this.owed = false;
    return owed;
  }
  close(): void {
    this.closed = true;
    this.outage = null;
    this.conn = null;
    this.round = null;
    this.asked = { hint: false, click: false };
    this.owed = false;
  }
}

const reach: Record<string, number> = {};
const hit = (k: string, n = 1) => (reach[k] = (reach[k] ?? 0) + n);
let maxWindowAutomatic = 0;
let maxWindowRounds = 0;
let maxHalfHourAutomatic = 0;

function runSeed(seed: number): void {
  const rnd = mulberry32(seed);
  const int = (n: number) => Math.floor(rnd() * n);
  const pick = <T>(xs: readonly T[]): T => xs[int(xs.length)];
  const addresses = 1 + int(4);
  // Profiles: 0 churn in milliseconds, 1 an outage driven to the stop, 2 connections and handoffs, 3 everything,
  // 4 short outages one after another with hints and few clicks, which is what empties the budget.
  const profile = seed % 5;
  const draining = profile === 4;
  let clock: unknown = int(3) === 0 ? 0 : int(1e7);
  let j = 0.5;
  const p = new Pacing({ now: () => clock as number, jitter: () => j, addresses });
  const m = new Oracle(addresses);
  const starts: number[] = [];
  const autos: number[] = [];
  /** When the module accepted each install, by the generator's own record. */
  const installedAt = new Map<number, number>();
  let step = 0;
  let op = "";
  const where = () => `seed ${seed} step ${step} op ${op}`;
  const eq = (a: unknown, b: unknown, what: string) => assert.deepEqual(a, b, `${what}: ${where()}`);
  const ok = (c: unknown, what: string) => assert.ok(c, `${what}: ${where()}`);

  const dump = () => JSON.stringify({ now: m.now, lastStart: m.lastStart, hold: m.hold, armed: m.armed(), asked: m.asked, conn: m.conn, round: m.round?.id, fullAt: m.fullAt, owed: m.owed, outage: m.outage && { ...m.outage, log: m.outage.log.slice(-4) } });
  const check = (): PacingView => {
    const v = p.view();
    m.pass(clock);
    const o = m.outage;
    eq(v.state, m.state(), "state");
    eq(v.failures, m.charges(), "failures");
    eq(v.tier, m.tier(m.now), "tier");
    eq(v.outageStartedAt, o ? o.start : null, "outage start");
    eq(v.windowEndsAt, o ? o.winEnd : null, "window end");
    eq(v.windowExpired, o !== null && o.cut && !o.paused, "window expired");
    eq(v.round ? v.round.id : null, m.round ? m.round.id : null, "round");
    eq(v.stable, m.conn !== null && m.now - m.conn.at >= STABLE, "stable");
    eq(v.holdUntil, m.hold > m.now ? m.hold : null, "hold");
    eq([v.pauses, v.pauseUnhandled], [m.pauses, m.owed], "pauses");
    eq(
      v.counts,
      {
        rounds: m.rounds,
        automaticRounds: m.automatic,
        clickRounds: m.clicks,
        portCalls: m.portCalls,
        opens: m.opens,
        unaccountedOpens: m.unaccounted,
        window: { automaticRounds: o ? o.automatic : 0, clickRounds: o ? o.click : 0 },
      },
      "counts",
    );
    if (o) {
      ok(o.automatic <= AUTOMATIC_MAX, `automatic rounds in the window ${o.automatic}`);
      ok(o.automatic + o.click <= ROUNDS_MAX, `rounds in the window ${o.automatic + o.click}`);
      if (o.automatic > maxWindowAutomatic) maxWindowAutomatic = o.automatic;
      if (o.automatic + o.click > maxWindowRounds) maxWindowRounds = o.automatic + o.click;
    }
    // The advertised time against the oracle's: the first breakpoint of the table that is permitted.
    const E = m.earliest(true);
    const free = m.earliest(false);
    eq(v.eligibleAt, E, `eligibleAt (${dump()})`);
    eq(v.wakeAt, E ?? m.stopAhead(), `wake (${dump()})`);
    const tokenAt = m.fullAt - (TOKENS - 1) * REFILL;
    eq(
      v.budget,
      { tokens: Math.floor((TOKENS * REFILL - Math.max(0, m.fullAt - m.now)) / REFILL), nextTokenAt: tokenAt > m.now ? tokenAt : null, limiting: E !== free },
      `budget (${dump()})`,
    );
    if (E !== free) hit("budget:limiting");
    if (v.budget.tokens === 0) hit("budget:empty");
    if (E !== null) {
      ok(E >= m.now && E - m.now <= SLOW_STEP, `eligibleAt ${E} at ${m.now}`);
      ok(free !== null && free <= E, "the budget made a round earlier");
      // Between breakpoints nothing changes: sampled instants before E are not permitted.
      for (let i = 0; i < 3 && E > m.now; i++) {
        const t = m.now + Math.floor(rnd() * (E - m.now));
        ok(m.permitted(t, true, true) === null, `${t}, before eligibleAt ${E}, is permitted (${dump()})`);
      }
      if (m.conn !== null && o !== null && E >= m.conn.at + STABLE) hit("connected:offered at or after stability");
    } else if (v.state === "waiting") {
      // Only the stop can leave a waiting page without a next round.
      ok(o !== null && !o.cut, "waiting with nothing scheduled");
      if (o) for (let i = 0; i < 3; i++) ok(m.permitted(m.now + Math.floor(rnd() * (o.winEnd - m.now)), true, true) === null, "a round before the stop that was not advertised");
    }
    // Stated on its own: a request pending on a connection has a wake by the first instant it could start.
    if (v.state === "connected" && (m.asked.hint || m.asked.click)) {
      const first = m.breakpoints().find((t) => m.permitted(t, true, true) !== null);
      if (first !== undefined) {
        ok(v.wakeAt !== null && v.wakeAt <= first, `a request on a connection could start at ${first} with no wake by then (${dump()})`);
        hit("connected:pending request has its wake");
      } else hit("connected:pending request the stop will drop");
    }
    if (v.wakeAt !== null) ok(v.wakeAt >= m.now, "a wake in the past");
    return v;
  };

  const begin = (): Begin => {
    m.pass(clock);
    const want = m.permitted(m.now);
    const b = p.begin();
    if (b.ok) {
      ok(want !== null, `a round started that the table does not permit (${b.round.trigger})`);
      eq(b.round.trigger, want, "trigger");
      const last = starts.at(-1);
      ok(last === undefined || m.now - last >= GAP, `rounds ${m.now - (last ?? 0)} ms apart`);
      starts.push(m.now);
      const handoff = m.conn !== null;
      if (want === "click" && !m.funded(m.now)) hit("begin:click without a token");
      const id = m.began(b.round.trigger);
      eq([b.round.id, b.round.startedAt, b.round.automatic, b.round.handoff], [id, m.now, want !== "click", handoff], "round");
      const o = m.outage;
      if (b.round.automatic && o !== null && o.winEnd === o.start + STOP) {
        // The table's bound, clicks and all: in an outage's first window the k-th automatic round is
        // never before P4's k-th time.
        ok(m.now - o.start >= P4[o.automatic - 1], `automatic round ${o.automatic} of the window ${m.now - o.start} ms into the outage, before P4's ${P4[o.automatic - 1]}`);
        if (m.now - o.start === P4[o.automatic - 1] && o.automatic > 1) hit("begin:at P4's own time");
      }
      if (b.round.automatic) {
        // The bound of the budget, counted: this start and the automatic ones of the half hour before it.
        autos.push(m.now);
        let n = 0;
        for (let i = autos.length - 1; i >= 0 && m.now - autos[i] < HALF_HOUR; i--) n++;
        ok(n <= HALF_HOUR_MAX, `${n} automatic rounds in half an hour`);
        if (n > maxHalfHourAutomatic) maxHalfHourAutomatic = n;
      }
      hit(`begin:${b.round.trigger}`);
      if (handoff) hit("begin:handoff");
      if (m.tier(m.now) === "slow") hit("begin:slow");
    } else {
      ok(want === null, `refused (${b.why}) although the table permits ${want}`);
      const state = m.state();
      if (b.why === "closed") eq(state, "closed", "why");
      else if (b.why === "not_joined") eq(state, "new", "why");
      else if (b.why === "paused") eq(state, "paused", "why");
      else if (b.why === "round_outstanding") ok(m.round !== null, "why");
      else if (b.why === "pause_unhandled") {
        ok(m.owed && state !== "paused" && m.round === null, "why");
        hit("pause:begin refused until handled");
      } else if (b.why === "nothing_wanted") ok(state === "connected" && !m.wants() && !m.owed, `nothing wanted in ${state}`);
      else if (b.why === "not_before") {
        ok(m.wants() && !m.owed, "not_before, although no round is asked for");
        // The time is the table's, even when the stop will come first.
        const E = m.earliest(true);
        const o = m.outage;
        if (E !== null) eq(b.at, E, "not_before");
        else ok(o !== null && b.at >= o.winEnd && b.at - m.now <= SLOW_STEP, `not_before ${b.at}`);
        if (E !== m.earliest(false)) hit("budget:begin refused while the budget holds the round");
      }
    }
    return b;
  };

  const causes: Cause[] = ["lost", "lost", "lost", "expired", "refused", "busy", "incompatible"];
  const hints: Hint[] = ["online", "visible", "admission"];
  const someId = () => (int(4) === 0 ? pick([0, -1, m.rounds + 1, 1 + int(m.rounds + 1), NaN]) : (m.round?.id ?? m.conn?.id ?? m.rounds));
  // Weights: [a few ms, the next eligible instant, a boundary, tens of seconds, past a stop, not a time].
  const MOVES = [
    [60, 20, 8, 8, 1, 3],
    [6, 84, 3, 5, 0.3, 1.7],
    [20, 30, 30, 15, 2, 3],
    [25, 25, 25, 15, 7, 3],
    [4, 80, 12, 3, 0.2, 0.8],
  ][profile];
  const weighted = (ws: readonly number[]) => {
    let x = rnd() * ws.reduce((a, b) => a + b, 0);
    for (let i = 0; i < ws.length; i++) if ((x -= ws[i]) < 0) return i;
    return ws.length - 1;
  };
  const move = (v: PacingView, to: number | null) => {
    const o = m.outage;
    if (to !== null) return void (clock = to + pick([0, 0, rnd()]));
    const kind = weighted(MOVES);
    if (kind === 5) {
      clock = pick([m.now - 1 - int(1e6), NaN, -Infinity, Infinity, 0, -5, String(m.now + 60_000), null, 2 ** 66, CLOCK_MAX + 1]);
      return hit("clock:not a time");
    }
    if (kind === 1 && v.eligibleAt !== null && v.eligibleAt >= m.now) return void (clock = int(8) === 0 ? v.eligibleAt - 1 : v.eligibleAt);
    if (kind === 2) {
      const targets: number[] = [];
      if (v.wakeAt !== null) targets.push(v.wakeAt);
      if (m.conn) targets.push(m.conn.at + STABLE - 1, m.conn.at + STABLE, m.conn.at + STABLE + 1 + int(60_000));
      if (o) targets.push(o.start + SLOW_AFTER - 1, o.start + SLOW_AFTER);
      if (o && (profile === 3 || int(6) === 0)) targets.push(o.winEnd - 1, o.winEnd, o.winEnd + 1);
      // 30 s before the stop: a connection installed there is stable at the very instant of the stop.
      if (o && m.round !== null && (profile >= 2 || int(4) === 0)) targets.push(o.winEnd - STABLE, o.winEnd - STABLE, o.winEnd - STABLE + pick([-1, 1]));
      if (m.hold > m.now) targets.push(m.hold - 1, m.hold);
      const ahead = targets.filter((t) => t > m.now);
      if (ahead.length > 0) return void (clock = pick(ahead));
    }
    if (kind === 4) return void (clock = m.now + 600_000 + int(1_800_000));
    // Fractions of a millisecond too, as performance.now() gives.
    clock = m.now + (kind === 3 ? int(40_000) : pick([0, 1, int(50), int(3_000), int(3_000)])) + pick([0, 0, rnd()]);
  };
  /** Results for a round that is not outstanding: nothing may come of them. */
  const stale = (id: number, cause: Cause) => {
    eq(p.current(id), false, "current");
    eq(p.fail(id), false, "stale fail");
    eq(p.install(id), false, "stale install");
    eq(p.abandon(id), false, "stale abandon");
    eq(p.answer(id, cause), false, "stale answer");
    eq(p.dial(id, 0), false, "stale dial");
    if (id !== m.unsaid) eq(p.explain(id, cause), false, "stale explain");
    hit(id === m.cancelledByStop ? "stop:late install refused" : "stale");
  };

  let v = check();
  /** `v` was read after the last clock move: no time has passed that the module has not been shown. */
  let fresh = true;
  for (step = 0; step < STEPS; step++) {
    const state = v.state;
    const before = v;
    const wasFresh = fresh;
    const paused0 = m.state() === "paused";
    const cancelled0 = m.cancelledByStop;
    j = pick([0.5, 0.5, 1, 0.5 + rnd() / 2, 0.5 + rnd() / 2, pick([0, -1, 2, NaN, Infinity])]);
    // Weights: [move, begin, hint, click, a result for a round, a loss, stale ids, Leave, Join, the pause step].
    const greedy = profile === 1;
    // Profile 4 mostly does the next thing a busy call would: wait for the round, start it, fail it or
    // now and then install it, let the connection become stable, lose it, and begin again.
    let directed: number | null = null;
    let to: number | null = null;
    if (draining && int(8) > 0) {
      if (m.owed) directed = 9;
      else if (state === "paused") directed = 2;
      else if (m.round !== null) directed = 4;
      else if (state === "connected" && m.conn !== null) {
        if (v.stable) directed = 5;
        else [directed, to] = int(6) === 0 ? [2, null] : [0, m.conn.at + STABLE];
      } else if (state === "waiting") {
        // Held by the budget: now and then try anyway, or click, which the budget does not hold.
        if (fresh && v.budget.limiting && int(3) === 0) directed = pick([1, 3]);
        else if (fresh && v.eligibleAt !== null && v.eligibleAt > m.now) [directed, to] = int(5) === 0 ? [2, null] : [0, v.eligibleAt];
        else directed = 1;
      }
    }
    const choice = directed ?? weighted(
      state === "new"
        ? [15, 5, 5, 5, 0, 0, 5, 0, 60, 1]
        : [
            state === "paused" ? 10 : 25,
            state === "waiting" || state === "connected" ? (greedy || draining ? 45 : 25) : 6,
            // On a call the stop kept, hints are what must do nothing: ask often.
            state === "paused" || v.windowExpired ? 30 : draining ? 25 : 10,
            state === "paused" ? 30 : greedy ? 3 : draining ? 1.5 : 8,
            m.round !== null ? 45 : 0,
            // Profile 4 lets a connection become stable before it loses it, so the next outage is a new one.
            m.conn !== null ? (draining ? (v.stable ? 60 : 1) : greedy ? 30 : profile === 2 ? 8 : 14) : 0,
            3,
            seed % 8 === 0 && step > STEPS * 0.95 ? 2 : 0,
            1,
            m.owed ? (state === "paused" ? 12 : 30) : 1,
          ],
    );
    const explains = m.unsaid !== null && choice !== 0 && choice !== 5 && int(4) === 0;
    if (choice === 0) {
      op = "move";
      move(v, to);
      // Half the time nothing looks: the next call is the first after the sleep.
      if (int(2) === 0) {
        fresh = false;
        hit("clock:silent move");
        continue;
      }
    } else if (explains) {
      // The cause of an earlier loss, after whatever happened since; now and then for another round.
      const id = int(5) === 0 ? someId() : m.unsaid!;
      const cause = pick(causes);
      op = `explain ${id} ${cause}`;
      m.pass(clock);
      const was = m.tier(m.now);
      const charges = m.charges();
      const accepted = p.explain(id, cause);
      eq(accepted, m.explain(id, cause), "explain");
      eq(p.view().failures, charges, "a cause heard late is no charge");
      if (accepted) {
        hit("explained");
        if (charges > 0 && was === "fast" && m.tier(m.now) === "slow") hit("explained:slow after a charge");
        if (m.round !== null) hit("explained:while a round is outstanding");
        eq(p.explain(id, cause), false, "the same cause twice");
      }
    } else if (choice === 8) {
      op = "join";
      m.pass(clock);
      eq(p.join(), m.join(), "join");
    } else if (choice === 1) {
      op = "begin";
      begin();
    } else if (choice === 2) {
      const hint = directed !== null && state === "paused" ? "visible" : pick(hints);
      op = `request ${hint}`;
      m.pass(clock);
      const was = m.state();
      const kept = m.outage !== null && m.outage.cut && !m.outage.paused;
      p.request(hint);
      m.request(hint);
      const after = check();
      // P1: nothing but the next round's time may change, and only towards now. Against the module's
      // own view from before, when no time has passed since it was read.
      if (wasFresh) {
        eq([after.failures, after.tier, after.round, after.counts.rounds], [before.failures, before.tier, before.round, before.counts.rounds], "a hint changed more than the time");
        if (was === "waiting" && before.eligibleAt !== null) ok(after.eligibleAt !== null && after.eligibleAt <= before.eligibleAt, "a hint moved the round later");
      }
      if (was === "paused") {
        hit(after.state === "paused" ? `paused:${hint} ignored` : `paused:${hint} restarts`);
        if (!paused0 && after.state !== "paused") hit("pause:hidden by the restart of the first call after the stop");
      }
      if (was === "connected" && kept) ok(after.windowExpired && after.eligibleAt === null, "a hint acted on a call the stop kept");
    } else if (choice === 3) {
      op = "click";
      m.pass(clock);
      const was = m.state();
      const kept = m.outage !== null && m.outage.cut && !m.outage.paused;
      p.click();
      m.click();
      const after = check();
      if (wasFresh) {
        eq([after.failures, after.tier, after.round, after.counts.rounds], [before.failures, before.tier, before.round, before.counts.rounds], "a click changed more than the time");
        if (before.eligibleAt !== null) ok(after.eligibleAt !== null && after.eligibleAt <= before.eligibleAt, "a click moved the round later");
      }
      if (was === "paused") {
        hit("paused:click restarts");
        if (!paused0) hit("pause:hidden by the restart of the first call after the stop");
      }
      if (was === "connected" && kept) hit("kept:click restarts");
    } else if (choice === 4 && m.round !== null) {
      const id = someId();
      // Profile 1 mostly fails its rounds, profile 2 mostly installs them.
      // Profile 4 fails most and installs one in eight.
      const k = draining && int(10) > 0 ? (int(8) === 0 ? 40 : 99) : greedy && int(3) > 0 ? 99 : int(profile === 2 ? 60 : 100);
      m.pass(clock);
      const live = m.round;
      if (live === null) {
        // The stop cancelled it during a silent move: this is its late result.
        op = `late result ${id}`;
        stale(id, pick(causes));
      } else if (k < 12) {
        const a = pick([0, 1, 2, 3, live.last + 1, live.last, -1, 4, 0.5]);
        op = `dial ${id} ${a}`;
        eq(p.dial(id, a), m.dial(id, a), "dial");
      } else if (k < 22) {
        const a = pick([live.last, live.last, live.last, 0, 1, 2, 3, 7]);
        op = `opened ${id} ${a}`;
        // Now and then three for one port call: one more than the hedge.
        for (let i = int(4) === 0 ? 3 : 1; i > 0; i--) {
          p.opened(id, a);
          m.opened(id, a);
        }
      } else if (k < 34) {
        const cause = pick(causes);
        op = `answer ${id} ${cause}`;
        const was = m.tier(m.now);
        eq(p.answer(id, cause), m.answer(id, cause), "answer");
        if (was === "fast" && m.tier(m.now) === "slow") hit("slow:refused");
        if (cause === "busy" && live.id === id) hit("busy");
      } else if (k < 48) {
        op = `install ${id}`;
        const had = m.conn !== null;
        const unsaid = m.unsaid;
        const accepted = p.install(id);
        eq(accepted, m.install(id), "install");
        if (accepted && unsaid !== null) {
          eq(p.explain(unsaid, "refused"), false, "a cause after the replacement is in");
          hit("explained:too late");
        }
        if (accepted) installedAt.set(id, m.now);
        if (m.conn?.id === id && had) hit("install:handoff");
      } else if (k < 55) {
        op = `abandon ${id}`;
        if (live.id === id) {
          hit("abandon");
          if (m.conn === null && m.armed() !== null) hit("abandon:after the connection ended, its retry dropped");
        }
        eq(p.abandon(id), m.abandon(id), "abandon");
      } else {
        op = `fail ${id}`;
        if (live.id === id) hit(m.conn !== null ? "fail:kept the connection" : "fail:charged");
        eq(p.fail(id), m.fail(id, j), "fail");
      }
    } else if (choice === 5 && m.conn !== null) {
      const id = int(5) === 0 ? someId() : m.conn.id;
      const cause = pick([...causes, undefined, undefined, undefined]);
      op = `lost ${id} ${cause}`;
      m.pass(clock);
      const c = m.conn;
      const kept = m.outage !== null && m.outage.cut;
      const pending = m.round !== null;
      const accepted = p.lost(id, cause);
      eq(accepted, m.lost(id, cause, j), "lost");
      if (accepted) {
        // Without the oracle's count: the module's last view, and when this connection was installed.
        const at = installedAt.get(id);
        ok(at !== undefined && c.id === id, "a loss was accepted for a connection that was never installed");
        const short = m.now - (at ?? 0) < STABLE;
        const failures = p.view().failures;
        if (short) eq(failures, before.failures + 1, "a loss before 30 s did not raise the count by one");
        else eq(failures, 0, "a loss after 30 s did not reset the count");
        hit(kept ? "lost:after the stop, counted and paused" : short ? "lost:short" : "lost:stable");
        if (pending && m.round !== null) hit("lost:while a handoff is pending");
        eq(p.lost(id, cause), false, "the same loss twice");
      } else hit("lost:stale id");
    } else if (choice === 6) {
      const id = m.cancelledByStop !== null && int(2) === 0 ? m.cancelledByStop : someId();
      const cause = pick(causes);
      op = `stale ${id}`;
      m.pass(clock);
      // Results for rounds that may or may not be outstanding: the oracle decides which.
      eq(p.current(id), m.round !== null && m.round.id === id, "current");
      if (m.round === null) stale(id, cause);
      else if (int(3) === 0) {
        // A constructor for another round, or none, while one is outstanding: counted, unaccounted.
        p.opened(m.round.id + 1, 0);
        m.opened(m.round.id + 1, 0);
      }
    } else if (choice === 9) {
      op = "pauseHandled";
      m.pass(clock);
      const owed = m.owed;
      eq(p.pauseHandled(), m.pauseHandled(), "pauseHandled");
      if (owed) hit("pause:handled");
    } else {
      op = "close";
      m.pass(clock);
      p.close();
      m.close();
      // The adapter may still report a constructor: it is counted.
      p.opened(m.rounds, 0);
      m.opened(m.rounds, 0);
      hit("close");
    }
    v = check();
    fresh = true;
    if (v.state === "paused" && !paused0) hit(op === "move" ? "paused:by the clock" : "paused:found by a call");
    if (m.cancelledByStop !== cancelled0) hit("stop:cancelled a round");
    if (v.windowExpired && !before.windowExpired) hit("kept:installed at the stop");
    if (v.tier === "slow" && before.tier === "fast" && op === "move") hit("slow:120 s");
    if (before.outageStartedAt !== null && v.outageStartedAt === null && v.state !== "closed") hit("outage ended by stability");
    hit(`state:${v.state}`);
  }
  hit("stop:on the instant of stability", m.ties);
}

// One test per generator profile (seed mod 5), so that none runs for seconds; then the reach.
const PROFILES = ["churn in milliseconds", "an outage driven to the stop", "connections and handoffs", "everything", "short outages that empty the budget"];
const ALL_SEEDS = ONLY !== undefined ? [Number(ONLY)] : Array.from({ length: SEEDS }, (_, i) => i + 1);
PROFILES.forEach((name, profile) => {
  test(`pacing: random calls and clock moves agree with the table of §4.8 at every step, profile ${profile}: ${name}`, () => {
    for (const seed of ALL_SEEDS) if (seed % PROFILES.length === profile) runSeed(seed);
  });
});

test("pacing: random calls and clock moves reached every state, boundary and event often enough", () => {
  const seeds = ALL_SEEDS;
  console.log(`# pacing random: ${seeds.length} seeds × ${STEPS} steps; most automatic rounds in one window ${maxWindowAutomatic}, most rounds ${maxWindowRounds}; most automatic rounds in any half hour ${maxHalfHourAutomatic}`);
  console.log(`# reach ${JSON.stringify(Object.fromEntries(Object.entries(reach).sort()))}`);
  if (ONLY !== undefined || SEEDS < 300 || STEPS < 1500) return;
  const minimum: Record<string, number> = {
    "abandon": 1500,
    "abandon:after the connection ended, its retry dropped": 50,
    "begin:at P4's own time": 1500,
    "begin:click": 5000,
    "begin:click without a token": 350,
    "begin:handoff": 950,
    "begin:hint": 5500,
    "begin:join": 150,
    "begin:loss": 2000,
    "begin:slow": 19500,
    "begin:timer": 14000,
    "budget:begin refused while the budget holds the round": 100,
    "budget:empty": 9500,
    "budget:limiting": 2500,
    "busy": 400,
    "clock:not a time": 1500,
    "clock:silent move": 38000,
    "connected:offered at or after stability": 700,
    "connected:pending request has its wake": 9000,
    "connected:pending request the stop will drop": 150,
    "explained": 1200,
    "explained:slow after a charge": 60,
    "explained:too late": 60,
    "explained:while a round is outstanding": 350,
    "fail:charged": 19000,
    "fail:kept the connection": 200,
    "install:handoff": 250,
    "kept:click restarts": 20,
    "kept:installed at the stop": 60,
    "lost:after the stop, counted and paused": 30,
    "lost:short": 2000,
    "lost:stable": 2000,
    "lost:stale id": 250,
    "lost:while a handoff is pending": 300,
    "outage ended by stability": 2000,
    "pause:begin refused until handled": 2000,
    "pause:handled": 3500,
    "pause:hidden by the restart of the first call after the stop": 300,
    "paused:admission ignored": 900,
    "paused:by the clock": 2000,
    "paused:click restarts": 2500,
    "paused:found by a call": 1000,
    "paused:online ignored": 1000,
    "paused:visible restarts": 1000,
    "slow:120 s": 450,
    "slow:refused": 90,
    "stale": 3000,
    "state:connected": 21000,
    "state:dialing": 70000,
    "state:handoff": 3500,
    "state:paused": 7500,
    "state:waiting": 127500,
    "stop:cancelled a round": 1500,
    "stop:late install refused": 2500,
    "stop:on the instant of stability": 50,
  };

  for (const [k, n] of Object.entries(minimum)) assert.ok((reach[k] ?? 0) >= n, `the generator reached "${k}" ${reach[k] ?? 0} times, fewer than ${n}`);
  assert.ok(maxWindowAutomatic >= 40, `no window with many automatic rounds was reached: ${maxWindowAutomatic}`);
  assert.ok(maxHalfHourAutomatic >= 80, `the budget was never nearly spent over half an hour: ${maxHalfHourAutomatic}`);
});

// ---- adversaries against the bound ----

/**
 * One window of one outage, driven greedily: every round begins the instant it may, and ends the
 * way the adversary chooses. No clicks, so every round is automatic.
 */
function adversary(seed: number): { starts: number[]; policy: string } {
  const rnd = mulberry32(seed);
  const int = (n: number) => Math.floor(rnd() * n);
  const pick = <T>(xs: readonly T[]): T => xs[int(xs.length)];
  // Seed 0 is P4's case. The others mix outcomes, short connections, delays and hint spacing.
  const canonical = seed === 0;
  const pFlap = canonical ? 0 : pick([0, 0, 0.3, 0.7, 1]);
  const pAbandon = canonical ? 0 : pick([0, 0, 0.1, 0.5]);
  const pHandoff = canonical ? 0 : pick([0, 0, 0.3]);
  const delays = canonical ? [0] : pick([[0], [0], [0, 1], [0, 1, 40, 400], [0, 1_999, 2_000, 4_999]]);
  const hintEvery = canonical ? 1_000 : pick([100, 250, 1_000, 1_000, 3_000, 0]);
  const jitter = canonical ? [0.5] : pick([[0.5], [0.5], [0.5, 0.5, 1], [0.5, 0.75]]);
  const hint: Hint = canonical ? "online" : pick(["online", "admission"] as const);
  let t = 0;
  let j = 0.5;
  const p = new Pacing({ now: () => t, jitter: () => j });
  const starts: number[] = [];
  const queue: { at: number; n: number; fn: () => void }[] = [];
  let n = 0;
  const at = (ms: number, fn: () => void) => queue.push({ at: ms, n: n++, fn });
  let nextHint = hintEvery > 0 ? 0 : Infinity;
  p.join();
  for (let guard = 0; guard < 5e6; guard++) {
    const b = p.begin();
    if (b.ok) {
      const id = b.round.id;
      assert.ok(b.round.automatic);
      starts.push(t);
      j = pick(jitter);
      const d = pick(delays);
      const x = rnd();
      const flap = () => {
        if (!p.install(id)) return;
        // Under 30 s, so it never ends the outage. A changed admission may ask for a handoff meanwhile.
        const life = pick([0, 0, 1, d, 1_999, 29_999]);
        at(t + life, () => p.lost(id, "lost"));
        if (rnd() < pHandoff) at(t + Math.floor(life / 2), () => p.request("admission"));
      };
      if (b.round.handoff) at(t + d, () => (rnd() < 0.5 ? flap() : p.fail(id)));
      else if (x < pFlap) flap();
      else if (x < pFlap + pAbandon) at(t + d, () => p.abandon(id));
      else at(t + d, () => (p.answer(id, "lost"), p.fail(id)));
      continue;
    }
    queue.sort((a, b2) => a.at - b2.at || a.n - b2.n);
    const due = queue[0];
    if (due !== undefined && due.at <= t) {
      queue.shift();
      due.fn();
      continue;
    }
    if (nextHint <= t) {
      p.request(hint);
      nextHint += hintEvery;
      continue;
    }
    const next = Math.min(p.view().wakeAt ?? Infinity, due?.at ?? Infinity, nextHint);
    if (next >= STOP + 60_000) break;
    assert.ok(next > t);
    t = next;
  }
  return { starts, policy: JSON.stringify({ pFlap, pAbandon, pHandoff, delays, hintEvery, jitter, hint }) };
}

test("pacing: no adversary of failures, flaps, cancellations and hints gets more than 83 automatic rounds out of one window or its k-th round earlier than P4's schedule has it, and P4's gets exactly 83", () => {
  assert.equal(P4.length, AUTOMATIC_MAX);
  const seeds = ONLY !== undefined ? [Number(ONLY)] : Array.from({ length: Math.max(50, SEEDS) }, (_, i) => i);
  let best = 0;
  let bestPolicy = "";
  const histogram: Record<number, number> = {};
  for (const seed of seeds) {
    const { starts, policy } = adversary(seed);
    assert.ok(starts.length <= AUTOMATIC_MAX, `seed ${seed}: ${starts.length} automatic rounds with ${policy}`);
    assert.ok(starts.every((s) => s < STOP), `seed ${seed}: a round after the stop`);
    for (let i = 1; i < starts.length; i++) assert.ok(starts[i] - starts[i - 1] >= GAP, `seed ${seed}: rounds ${starts[i] - starts[i - 1]} ms apart`);
    // The table's own bound, which the budget does not give: a gap before an automatic round is 5 s
    // unless a charge shortens it, and the charges with exponents 0 to 4 shorten one gap each, by
    // 3, 3, 3, 3 and 1 s; from 120 s every gap is 30 s. So the k-th round is never before P4's k-th.
    for (let i = 0; i < starts.length; i++) assert.ok(starts[i] >= P4[i], `seed ${seed}: round ${i + 1} at ${starts[i]} ms, before P4's ${P4[i]} ms, with ${policy}`);
    const bucket = Math.floor(starts.length / 10) * 10;
    histogram[bucket] = (histogram[bucket] ?? 0) + 1;
    if (starts.length > best) [best, bestPolicy] = [starts.length, policy];
  }
  console.log(`# pacing adversaries: ${seeds.length} policies, most rounds ${best} with ${bestPolicy}; rounds per window by tens ${JSON.stringify(histogram)}`);
  if (ONLY === undefined) assert.equal(best, AUTOMATIC_MAX, "the bound is reached by P4's case and by nothing else more");
});

// ---- adversaries against the budget: across outages, windows and handoffs ----

/**
 * Hours of one call, driven greedily: every round begins the instant it may. Connections may last
 * past 30 s, so outages end and begin again; hints of every kind arrive, `visible` among them, so a
 * stop is followed by a new window; a changed admission asks for handoffs on a healthy call; clicks,
 * when the policy has them, advance rounds that are counted apart. Seed 0 is the reviewer's relay:
 * 26 rounds fail at once, the 27th installs, stays exactly 30 s and is lost.
 */
function rationed(seed: number, hours: number): { autos: number[]; all: number[]; pauses: number; policy: string } {
  const rnd = mulberry32(seed ^ 0x5eed);
  const int = (n: number) => Math.floor(rnd() * n);
  const pick = <T>(xs: readonly T[]): T => xs[int(xs.length)];
  const relay = seed === 0;
  const pInstall = relay ? 0 : pick([0.02, 0.05, 0.2, 0.5, 1]);
  const lives = relay ? [30_000] : pick([[30_000], [30_000, 30_001, 45_000], [0, 1_999, 29_999, 30_000, 120_000], [29_999, 30_000]]);
  const delays = relay ? [0] : pick([[0], [0], [0, 1], [0, 40, 400], [0, 1_999, 4_999]]);
  const hintEvery = relay ? 1_000 : pick([250, 1_000, 1_000, 5_000]);
  const hintKinds: readonly Hint[] = relay ? ["online"] : pick([["online"], ["online", "visible", "admission"], ["admission"], ["visible", "admission"]] as const);
  const clickEvery = relay ? 0 : pick([0, 0, 0, 7_000, 60_000]);
  const jitter = relay ? [0.5] : pick([[0.5], [0.5], [0.5, 1], [0.5, 0.75]]);
  let t = 0;
  let j = 0.5;
  const p = new Pacing({ now: () => t, jitter: () => j });
  const autos: number[] = [];
  const all: number[] = [];
  const queue: { at: number; n: number; fn: () => void }[] = [];
  let n = 0;
  const at = (ms: number, fn: () => void) => queue.push({ at: ms, n: n++, fn });
  let nextHint = 0;
  let nextClick = clickEvery > 0 ? clickEvery : Infinity;
  let failsLeft = 26;
  const end = hours * 3_600_000;
  p.join();
  for (let guard = 0; guard < 2e7; guard++) {
    const b = p.begin();
    if (b.ok) {
      const id = b.round.id;
      all.push(t);
      if (b.round.automatic) autos.push(t);
      j = pick(jitter);
      const install = relay ? failsLeft-- === 0 : rnd() < pInstall;
      if (install) {
        failsLeft = 26;
        at(t + pick(delays), () => {
          if (!p.install(id)) return;
          at(t + pick(lives), () => p.lost(id, "lost"));
        });
      } else at(t + pick(delays), () => (p.answer(id, "lost"), p.fail(id)));
      continue;
    }
    if (b.why === "pause_unhandled") {
      p.pauseHandled();
      continue;
    }
    queue.sort((a, b2) => a.at - b2.at || a.n - b2.n);
    const due = queue[0];
    if (due !== undefined && due.at <= t) {
      queue.shift();
      due.fn();
      continue;
    }
    if (nextHint <= t) {
      p.request(pick(hintKinds));
      nextHint += hintEvery;
      continue;
    }
    if (nextClick <= t) {
      p.click();
      nextClick += clickEvery;
      continue;
    }
    const next = Math.min(p.view().wakeAt ?? Infinity, due?.at ?? Infinity, nextHint, nextClick);
    if (next >= end) break;
    assert.ok(next > t);
    t = next;
  }
  return { autos, all, pauses: p.view().pauses, policy: JSON.stringify({ pInstall, lives, delays, hintEvery, hintKinds, clickEvery, jitter }) };
}

test("pacing: across outages, windows and handoffs no adversary gets more than 83 automatic rounds into any half-open half hour, nor more than 24 + one per 30 s into any stretch; the relay that holds 30 s gets exactly that", () => {
  const HOURS = 3;
  const seeds = ONLY !== undefined ? [Number(ONLY)] : Array.from({ length: Math.max(40, Math.floor(SEEDS / 3)) }, (_, i) => i);
  let best = 0;
  let bestPolicy = "";
  let stops = 0;
  let clicked = 0;
  for (const seed of seeds) {
    const { autos, all, pauses, policy } = rationed(seed, HOURS);
    stops += pauses;
    clicked += all.length - autos.length;
    for (let i = 1; i < all.length; i++) assert.ok(all[i] - all[i - 1] >= GAP, `seed ${seed}: rounds ${all[i] - all[i - 1]} ms apart`);
    // Every stretch that ends at an automatic start: N rounds in L ms need N <= 24 + floor((L - 1) / 30 000).
    for (let i = 0; i < autos.length; i++) {
      for (let lo = i; lo >= 0 && i - lo <= 400; lo--) {
        const span = autos[i] - autos[lo];
        const count = i - lo + 1;
        assert.ok(count <= TOKENS + Math.floor(span / REFILL), `seed ${seed}: ${count} automatic rounds within ${span} ms with ${policy}`);
      }
    }
    let most = 0;
    for (let i = 0, lo = 0; i < autos.length; i++) {
      while (autos[i] - autos[lo] >= HALF_HOUR) lo++;
      most = Math.max(most, i - lo + 1);
    }
    assert.ok(most <= HALF_HOUR_MAX, `seed ${seed}: ${most} automatic rounds in half an hour with ${policy}`);
    assert.ok(autos.length <= TOKENS + Math.floor((HOURS * 3_600_000 - 1) / REFILL), `seed ${seed}: ${autos.length} automatic rounds in ${HOURS} h`);
    if (seed === 0) assert.equal(autos.length, TOKENS + Math.floor((HOURS * 3_600_000 - 1) / REFILL), "the relay that holds 30 s reaches the bound");
    if (most > best) [best, bestPolicy] = [most, policy];
  }
  console.log(`# pacing budget adversaries: ${seeds.length} policies × ${HOURS} h, most automatic rounds in any half hour ${best} with ${bestPolicy}; ${stops} stops passed, ${clicked} rounds advanced by clicks`);
  if (ONLY === undefined) {
    assert.equal(best, HALF_HOUR_MAX, "the bound is reached and never passed");
    assert.ok(stops > 0 && clicked > 0, "no policy reached a stop, or none clicked");
  }
});
