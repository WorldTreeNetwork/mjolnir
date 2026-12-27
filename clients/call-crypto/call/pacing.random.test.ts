// Seeded, state-directed randomized check of retry pacing (reconnect r3 §4.8, gate F2).
//
// The generator issues every call the module has, in every state it knows: Join, hints of each
// kind, Reconnect clicks, rounds that fail, are cancelled or install, relay answers of each cause,
// port calls and transport opens, losses of the current and of replaced connections, stale ids,
// Leave, and clock moves from 0 ms to past the 30-minute stop, aimed at the boundaries (the next
// eligible instant and the millisecond before it, 30 s of stability, 120 s into the outage, the
// stop), with fractions of a millisecond, and now and then backwards or not a number.
//
// The oracle is written the other way round from the module. The module computes the EARLIEST time
// a round may start; the oracle answers, from the table of §4.8 in its own literal numbers, whether
// a round may start AT a given instant and by which trigger. After every step:
//   - `begin()` succeeded exactly when the oracle permits that instant, with that trigger;
//   - `view()` equals the oracle's state, tier, failure count, outage, window, round, hold and counts;
//   - the advertised `eligibleAt` is permitted, the millisecond before it and sampled earlier
//     instants are not, and a wait is never longer than 60 s;
//   - a hint or a click changed neither the failure count nor the tier, started no round, and moved
//     the next round earlier or not at all;
//   - a connection the module accepted is still current until it is lost, whatever the clock says;
//   - any two rounds started at least 2 s apart; at most 83 automatic and 228 rounds in a window.
//
// A failure prints `seed`, `step` and the operation; replay with RANDOM_SEED=<seed>. Reach counters
// are printed and each has an asserted minimum, so a shallower generator fails.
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

// §4.8, restated. Nothing here is imported from the module.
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
const jitterOf = (x: number) => (x >= 0.5 && x <= 1 ? x : x < 0.5 ? 0.5 : 1);

interface MOutage {
  start: number;
  charges: number;
  slow: boolean;
  winEnd: number;
  cut: boolean;
  paused: boolean;
  automatic: number;
  click: number;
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
  /** The last charge, until a round starts. */
  charge: { at: number; n: number; j: number } | null = null;
  first: "join" | "loss" | null = null;
  asked = { hint: false, click: false };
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

  /** Time alone, in whole milliseconds: the stop, then stability. */
  pass(raw: number): void {
    const read = Math.floor(raw);
    if (Number.isFinite(read) && read > this.now) this.now = read;
    const o = this.outage;
    if (o === null) return;
    const stableAt = this.conn ? this.conn.at + STABLE : Infinity;
    if (!o.cut && this.now >= o.winEnd && o.winEnd < stableAt) {
      o.cut = true;
      this.round = null;
      this.charge = null;
      this.first = null;
      this.asked = { hint: false, click: false };
      if (!this.conn) o.paused = true;
    }
    if (this.now >= stableAt) this.outage = null;
  }

  tier(t: number): Tier {
    const o = this.outage;
    return o !== null && (o.slow || t - o.start >= SLOW_AFTER) ? "slow" : "fast";
  }

  /** May a round start at `t` (at or after now, nothing else happening first), and by what? */
  permitted(t: number): Trigger | null {
    if (this.closed || !this.joined || this.round !== null) return null;
    let o = this.outage;
    if (o !== null) {
      const stableAt = this.conn !== null ? this.conn.at + STABLE : Infinity;
      if (o.cut || (t >= o.winEnd && o.winEnd < stableAt)) return null; // stopped, now or by then
      if (t >= stableAt) o = null; // stable by then: the outage is over
    }
    if (t < this.hold || t - this.lastStart < GAP) return null;
    const tier: Tier = o !== null && (o.slow || t - o.start >= SLOW_AFTER) ? "slow" : "fast";
    if (this.conn === null) {
      if (this.first !== null) return this.first;
      const c = this.charge;
      if (c !== null && t - c.at >= Math.ceil(c.j * (tier === "slow" ? SLOW_STEP : STEP(c.n)))) return "timer";
    }
    if (this.asked.hint && t - this.lastStart >= HINT[tier]) return "hint";
    if (this.asked.click && t - this.lastStart >= CLICK[tier]) return "click";
    return null;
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
    return { start: this.now, charges: 0, slow: false, winEnd: this.now + STOP, cut: false, paused: false, automatic: 0, click: 0 };
  }
  charged(o: MOutage, j: number): void {
    this.charge = { at: this.now, n: o.charges, j: jitterOf(j) };
    this.first = null; // a handoff round that became the outage's first round has now failed
    o.charges++;
  }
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
    this.first = "join";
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
    this.charge = null;
    this.first = null;
    this.asked = { hint: false, click: false };
    const o = this.outage;
    if (trigger === "click") {
      this.clicks++;
      if (o !== null) o.click++;
    } else {
      this.automatic++;
      if (o !== null) o.automatic++;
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
    if (o !== null && this.conn === null) {
      if (r.refused) o.slow = true;
      this.charged(o, j);
    }
    return true;
  }
  abandon(id: number): boolean {
    const r = this.round;
    if (r === null || r.id !== id) return false;
    this.round = null;
    if (this.outage !== null && this.conn === null) this.asked.hint = true;
    return true;
  }
  install(id: number): boolean {
    const r = this.round;
    if (r === null || r.id !== id) return false;
    this.round = null;
    this.conn = { id, at: this.now };
    this.charge = null;
    this.first = null;
    this.asked = { hint: false, click: false };
    return true;
  }
  lost(id: number, cause: Cause, j: number): boolean {
    const c = this.conn;
    if (this.closed || c === null || c.id !== id) return false;
    const stable = this.now - c.at >= STABLE;
    this.conn = null;
    let o = this.outage;
    if (o === null) {
      o = this.outage = this.open();
      if (stable) this.first = "loss";
      else this.charged(o, j);
    } else if (o.cut) {
      o.paused = true;
      this.round = null;
      this.charge = null;
      this.first = null;
      this.asked = { hint: false, click: false };
    } else this.charged(o, j);
    if (cause === "busy") this.hold = Math.max(this.hold, this.now + BUSY);
    if (cause === "refused" || cause === "incompatible" || (this.round !== null && this.round.refused)) o.slow = true;
    return true;
  }
  close(): void {
    this.closed = true;
    this.outage = null;
    this.conn = null;
    this.round = null;
    this.charge = null;
    this.first = null;
    this.asked = { hint: false, click: false };
  }
}

const reach: Record<string, number> = {};
const hit = (k: string, n = 1) => (reach[k] = (reach[k] ?? 0) + n);
let maxWindowAutomatic = 0;
let maxWindowRounds = 0;

function runSeed(seed: number): void {
  const rnd = mulberry32(seed);
  const int = (n: number) => Math.floor(rnd() * n);
  const pick = <T>(xs: readonly T[]): T => xs[int(xs.length)];
  const addresses = 1 + int(4);
  // Profiles: 0 churn in milliseconds, 1 an outage driven to the stop, 2 connections and handoffs, 3 everything.
  const profile = seed % 4;
  let clock = int(3) === 0 ? 0 : int(1e7);
  let j = 0.5;
  const p = new Pacing({ now: () => clock, jitter: () => j, addresses });
  const m = new Oracle(addresses);
  const starts: number[] = [];
  /** A round the stop cancelled while it was outstanding: its late results must do nothing. */
  let cancelled: number | null = null;
  let step = 0;
  let op = "";
  const where = () => `seed ${seed} step ${step} op ${op}`;
  const eq = (a: unknown, b: unknown, what: string) => assert.deepEqual(a, b, `${what}: ${where()}`);
  const ok = (c: unknown, what: string) => assert.ok(c, `${what}: ${where()}`);

  const dump = () => JSON.stringify({ now: m.now, lastStart: m.lastStart, hold: m.hold, first: m.first, charge: m.charge, asked: m.asked, conn: m.conn, round: m.round?.id, outage: m.outage });
  const check = (): PacingView => {
    const v = p.view();
    m.pass(clock);
    const o = m.outage;
    eq(v.state, m.state(), "state");
    eq(v.failures, o ? o.charges : 0, "failures");
    eq(v.tier, m.tier(m.now), "tier");
    eq(v.outageStartedAt, o ? o.start : null, "outage start");
    eq(v.windowEndsAt, o ? o.winEnd : null, "window end");
    eq(v.windowExpired, o !== null && o.cut && !o.paused, "window expired");
    eq(v.round ? v.round.id : null, m.round ? m.round.id : null, "round");
    eq(v.stable, m.conn !== null && m.now - m.conn.at >= STABLE, "stable");
    eq(v.holdUntil, m.hold > m.now ? m.hold : null, "hold");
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
    // The advertised time against the oracle's permission at instants.
    const E = v.eligibleAt;
    if (E !== null) {
      ok(E >= m.now && E - m.now <= SLOW_STEP, `eligibleAt ${E} at ${m.now}`);
      ok(m.permitted(E) !== null, `eligibleAt ${E} is not permitted (${dump()})`);
      eq(v.wakeAt, E, "wake");
      if (v.state === "waiting" && E > m.now) {
        ok(m.permitted(E - 1) === null, `one millisecond before eligibleAt ${E} is permitted (${dump()})`);
        for (let i = 0; i < 3; i++) {
          const t = m.now + Math.floor(rnd() * (E - m.now));
          ok(m.permitted(t) === null, `${t}, before eligibleAt ${E}, is permitted`);
        }
      }
    } else {
      ok(m.permitted(m.now) === null, "no eligibleAt, yet now is permitted");
      if (v.state === "waiting") {
        // Only the stop can leave a waiting page without a next round.
        ok(o !== null && !o.cut, "waiting with nothing scheduled");
        if (o) for (let i = 0; i < 3; i++) ok(m.permitted(m.now + Math.floor(rnd() * (o.winEnd - m.now))) === null, "a round before the stop that was not advertised");
      }
      eq(v.wakeAt, o !== null && !o.cut && (m.conn === null || m.round !== null) ? o.winEnd : null, "wake");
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
      const id = m.began(b.round.trigger);
      eq([b.round.id, b.round.startedAt, b.round.automatic, b.round.handoff], [id, m.now, want !== "click", handoff], "round");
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
      else if (b.why === "nothing_wanted") ok(state === "connected" && !m.wants(), `nothing wanted in ${state}`);
      else if (b.why === "not_before") {
        ok(m.wants(), "not_before, although no round is asked for");
        // The time is the table's, even when the stop will come first.
        const o = m.outage;
        ok(b.at > m.now && b.at - m.now <= SLOW_STEP && (m.permitted(b.at) !== null || (o !== null && b.at >= o.winEnd)), `not_before ${b.at}`);
      }
    }
    return b;
  };

  const causes: Cause[] = ["lost", "lost", "lost", "expired", "refused", "busy", "incompatible"];
  const hints: Hint[] = ["online", "visible", "admission"];
  const someId = () => (int(4) === 0 ? pick([0, -1, m.rounds + 1, 1 + int(m.rounds + 1), NaN]) : (m.round?.id ?? m.conn?.id ?? m.rounds));
  // Weights: [a few ms, the next eligible instant, a boundary, tens of seconds, past a stop, backwards].
  const MOVES = [
    [60, 20, 8, 8, 1, 3],
    [6, 84, 3, 5, 0.3, 1.7],
    [20, 30, 30, 15, 2, 3],
    [25, 25, 25, 15, 7, 3],
  ][profile];
  const weighted = (ws: readonly number[]) => {
    let x = rnd() * ws.reduce((a, b) => a + b, 0);
    for (let i = 0; i < ws.length; i++) if ((x -= ws[i]) < 0) return i;
    return ws.length - 1;
  };
  const move = (v: PacingView) => {
    const o = m.outage;
    const kind = weighted(MOVES);
    if (kind === 5) {
      clock = pick([m.now - 1 - int(1e6), NaN, -Infinity, Infinity, 0, -5]);
      return hit("clock:back");
    }
    if (kind === 1 && v.eligibleAt !== null) return void (clock = int(8) === 0 ? v.eligibleAt - 1 : v.eligibleAt);
    if (kind === 2) {
      const targets: number[] = [];
      if (v.wakeAt !== null) targets.push(v.wakeAt);
      if (m.conn) targets.push(m.conn.at + STABLE - 1, m.conn.at + STABLE, m.conn.at + STABLE + 1 + int(60_000));
      if (o) targets.push(o.start + SLOW_AFTER - 1, o.start + SLOW_AFTER);
      if (o && (profile === 3 || int(6) === 0)) targets.push(o.winEnd - 1, o.winEnd, o.winEnd + 1);
      if (m.hold > m.now) targets.push(m.hold - 1, m.hold);
      const ahead = targets.filter((t) => t > m.now);
      if (ahead.length > 0) return void (clock = pick(ahead));
    }
    if (kind === 4) return void (clock = m.now + 600_000 + int(1_800_000));
    // Fractions of a millisecond too, as performance.now() gives.
    clock = m.now + (kind === 3 ? int(40_000) : pick([0, 1, int(50), int(3_000), int(3_000)])) + pick([0, 0, rnd()]);
  };

  let v = check();
  for (step = 0; step < STEPS; step++) {
    const state = v.state;
    const before = v;
    j = pick([0.5, 0.5, 1, 0.5 + rnd() / 2, 0.5 + rnd() / 2, pick([0, -1, 2, NaN, Infinity])]);
    // Weights: [move, begin, hint, click, a result for a round, a loss, stale ids, Leave, Join].
    const greedy = profile === 1;
    const choice = weighted(
      state === "new"
        ? [15, 5, 5, 5, 0, 0, 5, 0, 60]
        : [
            state === "paused" ? 10 : 25,
            state === "waiting" || state === "connected" ? (greedy ? 45 : 25) : 6,
            state === "paused" ? 30 : 10,
            state === "paused" ? 30 : greedy ? 3 : 8,
            m.round !== null ? 45 : 0,
            m.conn !== null ? (greedy ? 30 : profile === 2 ? 8 : 14) : 0,
            3,
            seed % 8 === 0 && step > STEPS * 0.95 ? 2 : 0,
            1,
          ],
    );
    if (choice === 8) {
      op = "join";
      m.pass(clock);
      eq(p.join(), m.join(), "join");
    } else if (choice === 0) {
      op = "move";
      move(v);
    } else if (choice === 1) {
      op = "begin";
      begin();
    } else if (choice === 2) {
      const hint = pick(hints);
      op = `request ${hint}`;
      m.pass(clock);
      const was = m.state();
      p.request(hint);
      m.request(hint);
      const after = check();
      // P1: nothing but the next round's time may change, and only towards now.
      eq([after.failures, after.tier, after.round, after.counts.rounds], [before.failures, before.tier, before.round, before.counts.rounds], "a hint changed more than the time");
      if (was === "waiting" && before.eligibleAt !== null) ok(after.eligibleAt !== null && after.eligibleAt <= before.eligibleAt, "a hint moved the round later");
      if (was === "paused") hit(after.state === "paused" ? `paused:${hint} ignored` : `paused:${hint} restarts`);
      if (was === "connected" && before.windowExpired) ok(after.windowExpired && after.eligibleAt === null, "a hint acted on a call the stop kept");
    } else if (choice === 3) {
      op = "click";
      m.pass(clock);
      const was = m.state();
      p.click();
      m.click();
      const after = check();
      eq([after.failures, after.tier, after.round, after.counts.rounds], [before.failures, before.tier, before.round, before.counts.rounds], "a click changed more than the time");
      if (before.eligibleAt !== null) ok(after.eligibleAt !== null && after.eligibleAt <= before.eligibleAt, "a click moved the round later");
      if (was === "paused") hit("paused:click restarts");
      if (was === "connected" && before.windowExpired) hit("kept:click restarts");
    } else if (choice === 4 && m.round !== null) {
      const id = someId();
      // Profile 1 mostly fails its rounds, profile 2 mostly installs them.
      const k = greedy && int(3) > 0 ? 99 : int(profile === 2 ? 60 : 100);
      m.pass(clock);
      if (k < 12) {
        const a = pick([0, 1, 2, 3, m.round.last + 1, m.round.last, -1, 4, 0.5]);
        op = `dial ${id} ${a}`;
        eq(p.dial(id, a), m.dial(id, a), "dial");
      } else if (k < 22) {
        const a = pick([m.round.last, m.round.last, m.round.last, 0, 1, 2, 3, 7]);
        op = `opened ${id} ${a}`;
        p.opened(id, a);
        m.opened(id, a);
      } else if (k < 34) {
        const cause = pick(causes);
        op = `answer ${id} ${cause}`;
        const was = m.tier(m.now);
        eq(p.answer(id, cause), m.answer(id, cause), "answer");
        if (was === "fast" && m.tier(m.now) === "slow") hit("slow:refused");
        if (cause === "busy" && m.round.id === id) hit("busy");
      } else if (k < 48) {
        op = `install ${id}`;
        const had = m.conn !== null;
        eq(p.install(id), m.install(id), "install");
        if (m.conn?.id === id && had) hit("install:handoff");
      } else if (k < 55) {
        op = `abandon ${id}`;
        if (m.round.id === id) hit("abandon");
        eq(p.abandon(id), m.abandon(id), "abandon");
      } else {
        op = `fail ${id}`;
        if (m.round.id === id) hit(m.conn !== null ? "fail:kept the connection" : "fail:charged");
        eq(p.fail(id), m.fail(id, j), "fail");
      }
    } else if (choice === 5 && m.conn !== null) {
      const id = int(5) === 0 ? someId() : m.conn.id;
      const cause = pick(causes);
      op = `lost ${id} ${cause}`;
      m.pass(clock);
      const c = m.conn;
      const stable = m.now - c.at >= STABLE;
      const kept = m.outage !== null && m.outage.cut;
      const pending = m.round !== null;
      eq(p.lost(id, cause), m.lost(id, cause, j), "lost");
      if (m.conn === null) {
        hit(kept ? "lost:after the stop, paused" : stable ? "lost:stable" : "lost:short");
        if (pending && m.round !== null) hit("lost:while a handoff is pending");
      } else hit("lost:stale id");
    } else if (choice === 6) {
      const id = cancelled !== null && int(2) === 0 ? cancelled : someId();
      const cause = pick(causes);
      op = `stale ${id}`;
      m.pass(clock);
      // Results for rounds that may or may not be outstanding: the oracle decides which.
      eq(p.current(id), m.round !== null && m.round.id === id, "current");
      if (m.round === null) {
        eq(p.fail(id), false, "stale fail");
        eq(p.install(id), false, "stale install");
        eq(p.abandon(id), false, "stale abandon");
        eq(p.answer(id, cause), false, "stale answer");
        eq(p.dial(id, 0), false, "stale dial");
        hit(id === cancelled ? "stop:late install refused" : "stale");
      }
    } else {
      op = "close";
      m.pass(clock);
      p.close();
      m.close();
      hit("close");
    }
    v = check();
    if (v.state === "paused" && before.state !== "paused") hit(op === "move" ? "paused:by the clock" : "paused:found by a call");
    if (op === "move" && before.round !== null && v.round === null) {
      cancelled = before.round.id;
      hit("stop:cancelled a round");
    }
    if (v.windowExpired && !before.windowExpired) hit("kept:installed at the stop");
    if (v.tier === "slow" && before.tier === "fast" && op === "move") hit("slow:120 s");
    if (before.outageStartedAt !== null && v.outageStartedAt === null && v.state !== "closed") hit("outage ended by stability");
    hit(`state:${v.state}`);
  }
}

test("pacing: random calls and clock moves agree with the table of §4.8 at every step", () => {
  const seeds = ONLY !== undefined ? [Number(ONLY)] : Array.from({ length: SEEDS }, (_, i) => i + 1);
  for (const seed of seeds) runSeed(seed);
  console.log(`# pacing random: ${seeds.length} seeds × ${STEPS} steps; most automatic rounds in one window ${maxWindowAutomatic}, most rounds ${maxWindowRounds}`);
  console.log(`# reach ${JSON.stringify(Object.fromEntries(Object.entries(reach).sort()))}`);
  if (ONLY !== undefined || SEEDS < 300 || STEPS < 1500) return;
  const minimum: Record<string, number> = {
    "begin:join": 250,
    "begin:loss": 500,
    "begin:timer": 4000,
    "begin:hint": 3000,
    "begin:click": 4000,
    "begin:handoff": 700,
    "begin:slow": 10000,
    "fail:charged": 7000,
    "fail:kept the connection": 150,
    abandon: 1000,
    busy: 250,
    "slow:refused": 50,
    "slow:120 s": 400,
    "install:handoff": 200,
    "lost:short": 1400,
    "lost:stable": 700,
    "lost:stale id": 150,
    "lost:while a handoff is pending": 200,
    "lost:after the stop, paused": 15,
    "kept:installed at the stop": 30,
    "kept:click restarts": 8,
    "stop:cancelled a round": 100,
    "stop:late install refused": 50,
    "paused:by the clock": 3000,
    "paused:click restarts": 2500,
    "paused:visible restarts": 900,
    "paused:online ignored": 900,
    "paused:admission ignored": 900,
    "outage ended by stability": 800,
    "clock:back": 1000,
    stale: 3000,
    "state:dialing": 40000,
    "state:waiting": 80000,
    "state:connected": 15000,
    "state:handoff": 3000,
    "state:paused": 7000,
  };

  for (const [k, n] of Object.entries(minimum)) assert.ok((reach[k] ?? 0) >= n, `the generator reached "${k}" ${reach[k] ?? 0} times, fewer than ${n}`);
  assert.ok(maxWindowAutomatic >= 40, `no window with many automatic rounds was reached: ${maxWindowAutomatic}`);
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

test("pacing: no adversary of failures, flaps, cancellations and hints gets more than 83 automatic rounds out of one window, and P4's gets exactly 83", () => {
  const seeds = ONLY !== undefined ? [Number(ONLY)] : Array.from({ length: Math.max(50, SEEDS) }, (_, i) => i);
  let best = 0;
  let bestPolicy = "";
  const histogram: Record<number, number> = {};
  for (const seed of seeds) {
    const { starts, policy } = adversary(seed);
    assert.ok(starts.length <= AUTOMATIC_MAX, `seed ${seed}: ${starts.length} automatic rounds with ${policy}`);
    assert.ok(starts.every((s) => s < STOP), `seed ${seed}: a round after the stop`);
    for (let i = 1; i < starts.length; i++) assert.ok(starts[i] - starts[i - 1] >= GAP, `seed ${seed}: rounds ${starts[i] - starts[i - 1]} ms apart`);
    const bucket = Math.floor(starts.length / 10) * 10;
    histogram[bucket] = (histogram[bucket] ?? 0) + 1;
    if (starts.length > best) [best, bestPolicy] = [starts.length, policy];
  }
  console.log(`# pacing adversaries: ${seeds.length} policies, most rounds ${best} with ${bestPolicy}; rounds per window by tens ${JSON.stringify(histogram)}`);
  if (ONLY === undefined) assert.equal(best, AUTOMATIC_MAX, "the bound is reached by P4's case and by nothing else more");
});
