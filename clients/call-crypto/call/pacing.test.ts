// Retry pacing, the clock only (reconnect r3 §4.8 P1–P5; §6 T11 and T15; gate F2).
//
// No timer and no randomness: the clock and the jitter are variables the test sets. Times in the
// assertions are seconds. Each test's name says what it holds; `pacing.mutants.test.mjs` lists, for
// each, the change to pacing.ts under which it fails, and runs it.
import { test } from "node:test";
import assert from "node:assert/strict";
import {
  Pacing,
  ADDRESSES_MAX,
  AUTOMATIC_ROUNDS_PER_DAY_MAX,
  AUTOMATIC_ROUNDS_PER_HALF_HOUR_MAX,
  AUTOMATIC_ROUNDS_PER_WINDOW_MAX,
  AUTO_STOP_MS,
  BUDGET_REFILL_MS,
  BUDGET_TOKENS,
  CLOCK_MAX_MS,
  OPENS_PER_DIAL_MAX,
  ROUNDS_PER_WINDOW_MAX,
} from "./pacing.ts";
import type { Hint, PacingState, Round } from "./pacing.ts";
import { RELAYS_MAX } from "./relay-config.ts";

const S = 1000;
const STOP = AUTO_STOP_MS;
const range = (from: number, to: number, step: number) => Array.from({ length: Math.floor((to - from) / step) + 1 }, (_, i) => from + i * step);
/** P4: every round failing at once, minimum jitter, the earliest hints. 27 fast and 56 slow. */
const CANONICAL = [0, 2, 4, 6, 8, 12, ...range(17, 117, 5), ...range(147, 1797, 30)];

/** A discrete-event driver: it moves the clock to the next thing that can happen and never sleeps. */
class Sim {
  t = 0;
  j = 0.5;
  /** Jitter values the module drew. */
  draws = 0;
  /** Pause steps `run` performed as the owner would. */
  pauseSteps = 0;
  readonly p: Pacing;
  readonly starts: Round[] = [];
  #q: { at: number; n: number; fn: () => void }[] = [];
  #n = 0;
  constructor(addresses?: number) {
    this.p = new Pacing({ now: () => this.t, jitter: () => (this.draws++, this.j), addresses });
  }
  at(ms: number, fn: () => void): void {
    this.#q.push({ at: ms, n: this.#n++, fn });
  }
  after(ms: number, fn: () => void): void {
    this.at(this.t + ms, fn);
  }
  every(ms: number, fn: () => void, from = 0): void {
    const tick = (at: number) => this.at(at, () => (fn(), tick(at + ms)));
    tick(from);
  }
  /** Begin every round the moment it may start, until `until` (exclusive). */
  run(until: number, onRound: (r: Round) => void): void {
    for (let guard = 0; ; guard++) {
      assert.ok(guard < 1e6, "the driver did not advance");
      const b = this.p.begin();
      if (b.ok) {
        this.starts.push(b.round);
        onRound(b.round);
        continue;
      }
      if (b.why === "pause_unhandled") {
        // The owner's pause step (P5, M6), then its acknowledgement.
        this.pauseSteps++;
        assert.equal(this.p.pauseHandled(), true);
        continue;
      }
      this.#q.sort((a, b) => a.at - b.at || a.n - b.n);
      const due = this.#q[0];
      if (due !== undefined && due.at <= this.t) {
        this.#q.shift();
        due.fn();
        continue;
      }
      const next = Math.min(this.p.view().wakeAt ?? Infinity, due?.at ?? Infinity);
      if (next >= until) break;
      assert.ok(next > this.t, "a wake in the past");
      this.t = next;
    }
    this.t = until;
  }
  get seconds(): number[] {
    return this.starts.map((r) => r.startedAt / S);
  }
}
const failAtOnce = (sim: Sim) => (r: Round) => void sim.p.fail(r.id);
const flapAtOnce = (sim: Sim) => (r: Round) => {
  assert.equal(sim.p.install(r.id), true);
  assert.equal(sim.p.lost(r.id, "lost"), true);
};
class Stop extends Error {}
/** Run until the round after `fails` failures has started; it is left outstanding. */
function outstandingAfter(fails: number): { sim: Sim; round: Round } {
  const sim = new Sim();
  sim.p.join();
  sim.every(S, () => sim.p.request("online"));
  let n = 0;
  try {
    sim.run(STOP, (r) => {
      if (n++ < fails) sim.p.fail(r.id);
      else throw new Stop();
    });
  } catch (e) {
    if (!(e instanceof Stop)) throw e;
  }
  const round = sim.starts.at(-1);
  assert.ok(round);
  return { sim, round };
}
/** `fails` rounds failed at once at the canonical times; the clock is at the last one and no round is out. */
function failed(fails: number): Sim {
  const { sim, round } = outstandingAfter(fails - 1);
  sim.p.fail(round.id);
  return sim;
}
function begun(sim: Sim): Round {
  const b = sim.p.begin();
  assert.ok(b.ok, `begin refused: ${JSON.stringify(b)}`);
  return b.round;
}

// ---- T11: the table of §4.8, exact times ----

test("T11 every round fails at once, minimum jitter, one hint per second: rounds start at 0, 2, 4, 6, 8, 12, 17…117, 147…1797 s, 83 in the window", () => {
  const sim = new Sim();
  sim.p.join();
  sim.every(S, () => sim.p.request("online"));
  sim.run(STOP + 1, failAtOnce(sim));
  assert.deepEqual(sim.seconds, CANONICAL);
  assert.equal(CANONICAL.length, AUTOMATIC_ROUNDS_PER_WINDOW_MAX);
  assert.ok(sim.starts.every((r) => r.automatic && !r.handoff));
  assert.deepEqual(sim.starts.slice(0, 7).map((r) => r.trigger), ["join", "timer", "timer", "timer", "timer", "timer", "hint"]);
  const v = sim.p.view();
  assert.equal(v.state, "paused");
  assert.deepEqual(v.counts.window, { automaticRounds: 83, clickRounds: 0 });
  assert.equal(v.failures, 83);
});

test("T11 every round installs and the connection drops at once (the flap that gave 116): the count grows on each drop and the schedule is the failing one, 83", () => {
  const sim = new Sim();
  sim.p.join();
  sim.every(S, () => sim.p.request("online"));
  sim.run(STOP + 1, flapAtOnce(sim));
  assert.equal(sim.starts.length, 83, "automatic rounds in the window");
  assert.deepEqual(sim.seconds, CANONICAL);
  const v = sim.p.view();
  assert.equal(v.failures, 83);
  assert.equal(v.outageStartedAt, 0, "a flap never ended the outage");
  assert.equal(v.state, "paused");
});

test("T11 flaps of any length under 30 s, with and without hints and at either jitter, stay within 83 automatic rounds and never restart the outage", () => {
  for (const hold of [1, 500, 1_999, 2_000, 4_999, 15_000, 29_999]) {
    for (const j of [0.5, 1]) {
      for (const hints of [true, false]) {
        const sim = new Sim();
        sim.j = j;
        sim.p.join();
        // `online` and not `visible`: becoming visible after the stop would start a new window (T15).
        if (hints) sim.every(S, () => sim.p.request("online"));
        sim.run(STOP + 40 * S, (r) => {
          sim.p.install(r.id);
          sim.after(hold, () => assert.equal(sim.p.lost(r.id, "lost"), true));
        });
        const label = `hold ${hold} j ${j} hints ${hints}`;
        assert.ok(sim.starts.length <= 83, `${label}: ${sim.starts.length} rounds`);
        assert.ok(sim.starts.every((r) => r.startedAt < STOP), label);
        const v = sim.p.view();
        assert.equal(v.state, "paused", label);
        assert.equal(v.outageStartedAt, 0, label);
        // Every drop is a charge (P3), the one after the stop too: it is counted and pauses.
        assert.equal(v.failures, sim.starts.length, label);
        const last = sim.starts.at(-1);
        assert.ok(last);
        assert.equal(v.pauses, 1, label);
        assert.equal(sim.draws, sim.starts.length - (last.startedAt + hold >= STOP ? 1 : 0), `${label}: no jitter is drawn for a loss after the stop`);
      }
    }
  }
});

test("T11 timer alone, minimum jitter: 0, 2, 4, 6, 8, 12, then every 7.5 s to 117, then every 30 s", () => {
  const sim = new Sim();
  sim.p.join();
  sim.run(STOP + 1, failAtOnce(sim));
  assert.deepEqual(sim.seconds, [0, 2, 4, 6, 8, 12, ...range(19.5, 117, 7.5), ...range(147, 1797, 30)]);
  assert.ok(sim.starts.slice(1).every((r) => r.trigger === "timer"));
});

test("T11 timer alone, maximum jitter: 0, 2, 4, 6, 10, 18, then every 15 s to 108, then every 60 s", () => {
  const sim = new Sim();
  sim.j = 1;
  sim.p.join();
  sim.run(STOP + 1, failAtOnce(sim));
  assert.deepEqual(sim.seconds, [0, 2, 4, 6, 10, 18, ...range(33, 108, 15), ...range(168, 1788, 60)]);
});

test("T11 the jitter is held to [½, 1]: a function that returns 0, a negative, NaN, 7 or Infinity cannot shorten or stretch a delay past the table", () => {
  const schedule = (j: number) => {
    const sim = new Sim();
    sim.j = j;
    sim.p.join();
    sim.run(200 * S, failAtOnce(sim));
    return sim.seconds;
  };
  const low = schedule(0.5);
  const high = schedule(1);
  for (const j of [0, -3, 0.49, -Infinity]) assert.deepEqual(schedule(j), low, `jitter ${j}`);
  for (const j of [7, 1.01, Infinity, NaN]) assert.deepEqual(schedule(j), high, `jitter ${j}`);
});

test("T11 a connection lost after 29 s increments the count and keeps the tier; after 31 s both reset and the first round starts at once", () => {
  for (const [held, reset] of [[29 * S, false], [29_999, false], [30 * S, true], [31 * S, true]] as const) {
    const { sim, round } = outstandingAfter(3);
    assert.equal(round.startedAt, 6 * S);
    sim.p.answer(round.id, "refused");
    assert.equal(sim.p.install(round.id), true);
    assert.deepEqual([sim.p.view().failures, sim.p.view().tier], [3, "slow"]);
    sim.t += held;
    assert.equal(sim.p.lost(round.id, "lost"), true);
    const v = sim.p.view();
    if (reset) {
      assert.deepEqual([v.failures, v.tier, v.outageStartedAt, v.eligibleAt], [0, "fast", sim.t, sim.t], `held ${held}`);
      assert.equal(begun(sim).trigger, "loss");
    } else {
      assert.deepEqual([v.failures, v.tier, v.outageStartedAt], [4, "slow", 0], `held ${held}`);
      assert.equal(v.eligibleAt, sim.t + 30 * S, "the slow timer, from the loss");
    }
  }
});

test("T11 a connection is stable from 30 s on without any call in between, and the outage is then over", () => {
  const { sim, round } = outstandingAfter(2);
  sim.p.install(round.id);
  sim.t += 30 * S - 1;
  assert.deepEqual([sim.p.view().stable, sim.p.view().outageStartedAt, sim.p.view().failures], [false, 0, 2]);
  sim.t += 1;
  const v = sim.p.view();
  assert.deepEqual([v.stable, v.outageStartedAt, v.failures, v.windowEndsAt, v.wakeAt], [true, null, 0, null, null]);
});

test("T11 round ids, port calls per address and transport constructors are three separate counts; click-advanced rounds a fourth", () => {
  const sim = new Sim(4);
  sim.p.join();
  sim.every(S, () => sim.p.request("online"));
  sim.run(STOP + 1, (r) => {
    for (let a = 0; a < 4; a++) {
      assert.equal(sim.p.dial(r.id, a), true);
      for (let h = 0; h < OPENS_PER_DIAL_MAX; h++) sim.p.opened(r.id, a);
      sim.p.answer(r.id, "lost");
    }
    sim.p.fail(r.id);
  });
  const c = sim.p.view().counts;
  assert.equal(c.rounds, 83);
  assert.equal(c.automaticRounds, 83);
  assert.equal(c.clickRounds, 0);
  assert.deepEqual(c.portCalls, [83, 83, 83, 83]);
  assert.equal(c.opens, 664, "the ceiling: 83 rounds × 4 addresses × one hedge each");
  assert.equal(c.unaccountedOpens, 0);
  assert.equal(sim.starts.at(-1)?.id, 83);
});

test("T11 a click every second on top of the hints: rounds the clicks advanced are counted apart, automatic ones stay within 83 and all within 228", () => {
  const sim = new Sim();
  sim.p.join();
  sim.every(S, () => (sim.p.request("online"), sim.p.click()));
  // Up to the stop and not past it: a click after the stop would start a new window (T15).
  sim.run(STOP, failAtOnce(sim));
  assert.equal(sim.p.view().state, "paused");
  const c = sim.p.view().counts;
  // Fast: the timer or the click at 2 s each time while 2ⁿ is small, then a click every 2 s to 118 s.
  // Slow: a click every 10 s from 128 s to 1798 s.
  assert.deepEqual(sim.seconds, [...range(0, 118, 2), ...range(128, 1798, 10)]);
  assert.equal(c.rounds, ROUNDS_PER_WINDOW_MAX);
  assert.equal(c.automaticRounds + c.clickRounds, c.rounds);
  assert.deepEqual(sim.starts.filter((r) => r.automatic).map((r) => r.startedAt / S), [0, 2, 4, 6, 8]);
  assert.equal(c.clickRounds, 223);
  assert.deepEqual(c.window, { automaticRounds: 5, clickRounds: 223 });
});

test("T11 a round dials each configured address at most once, in order; anything else is refused and not counted", () => {
  const sim = new Sim(3);
  sim.p.join();
  const r = begun(sim);
  assert.equal(sim.p.dial(r.id, 0), true);
  assert.equal(sim.p.dial(r.id, 0), false, "the same address twice");
  assert.equal(sim.p.dial(r.id, 2), true, "skipping is allowed");
  assert.equal(sim.p.dial(r.id, 1), false, "backwards");
  assert.equal(sim.p.dial(r.id, 3), false, "beyond the configured relays");
  assert.equal(sim.p.dial(r.id, 0.5), false);
  assert.equal(sim.p.dial(r.id + 1, 2), false, "another round");
  sim.p.opened(r.id, 0);
  sim.p.opened(r.id, 0);
  assert.equal(sim.p.view().counts.unaccountedOpens, 0);
  sim.p.opened(r.id, 0);
  sim.p.opened(r.id, 1);
  sim.p.fail(r.id);
  assert.equal(sim.p.dial(r.id, 1), false, "after the round ended");
  sim.p.opened(r.id, 2);
  const c = sim.p.view().counts;
  assert.deepEqual(c.portCalls, [1, 0, 1]);
  assert.equal(c.opens, 5, "every constructor is counted");
  assert.equal(c.unaccountedOpens, 3, "a third for one dial, one for an address not dialed, one after the round");
  assert.equal(ADDRESSES_MAX, RELAYS_MAX);
  assert.throws(() => new Pacing({ now: () => 0, jitter: () => 1, addresses: 5 }), RangeError);
  assert.throws(() => new Pacing({ now: () => 0, jitter: () => 1, addresses: 0 }), RangeError);
});

// ---- P1: one round, one time, floors nothing lowers ----

test("P1 a hint moves the round down to 5 s since the last start and no further, however many arrive; a click to 2 s", () => {
  const sim = failed(6);
  assert.deepEqual(sim.seconds, [0, 2, 4, 6, 8, 12]);
  sim.t = 12 * S;
  assert.equal(sim.p.view().eligibleAt, 19.5 * S, "the timer");
  for (const hint of ["online", "visible", "admission"] as const) {
    for (let i = 0; i < 100; i++) sim.p.request(hint);
    assert.equal(sim.p.view().eligibleAt, 17 * S);
  }
  assert.deepEqual(sim.p.begin(), { ok: false, why: "not_before", at: 17 * S });
  sim.t = 13 * S;
  sim.p.click();
  assert.equal(sim.p.view().eligibleAt, 14 * S);
  for (let i = 0; i < 100; i++) sim.p.click();
  sim.t = 14 * S - 1;
  assert.deepEqual(sim.p.begin(), { ok: false, why: "not_before", at: 14 * S });
  sim.t = 14 * S;
  const r = begun(sim);
  assert.deepEqual([r.trigger, r.automatic], ["click", false]);
  assert.equal(sim.p.view().counts.clickRounds, 1);
});

test("P1 a hint or a click never moves the round later, and a click that the timer already beats is not a click-advanced round", () => {
  const sim = failed(2);
  sim.t = 2 * S + 1;
  assert.equal(sim.p.view().eligibleAt, 4 * S);
  sim.p.request("online");
  assert.equal(sim.p.view().eligibleAt, 4 * S, "the hint floor is at 7 s; the timer stays");
  sim.p.click();
  assert.equal(sim.p.view().eligibleAt, 4 * S);
  sim.t = 4 * S;
  const r = begun(sim);
  assert.deepEqual([r.trigger, r.automatic], ["timer", true]);
  assert.deepEqual(sim.p.view().counts.clickRounds, 0);
});

test("P1 hints and clicks never change the failure count or the tier, in either tier", () => {
  for (const fails of [4, 40]) {
    const sim = failed(fails);
    const before = sim.p.view();
    for (let i = 0; i < 50; i++) {
      sim.t += 100;
      sim.p.request("online");
      sim.p.request("visible");
      sim.p.request("admission");
      sim.p.click();
      const v = sim.p.view();
      assert.deepEqual([v.failures, v.tier, v.outageStartedAt, v.windowEndsAt], [before.failures, before.tier, 0, STOP]);
    }
  }
});

test("P1 while a round is outstanding a hint or a click starts nothing and is not remembered", () => {
  const { sim, round } = outstandingAfter(6);
  assert.equal(round.startedAt, 17 * S);
  sim.t += 9 * S;
  sim.p.click();
  sim.p.request("online");
  assert.deepEqual(sim.p.begin(), { ok: false, why: "round_outstanding" });
  assert.equal(sim.p.view().counts.rounds, 7);
  sim.p.fail(round.id);
  assert.equal(sim.p.view().eligibleAt, sim.t + 7.5 * S, "the timer from the failure; the click during the round is gone");
});

test("P1 in the slow tier a hint cannot start a round before 30 s since the last start, nor a click before 10 s", () => {
  const sim = failed(28);
  assert.equal(sim.seconds.at(-1), 147);
  sim.j = 1;
  const r = (sim.t = 177 * S, begun(sim));
  sim.t += 2 * S;
  sim.p.fail(r.id);
  assert.equal(sim.p.view().eligibleAt, 239 * S, "j × 60 s after the round ended");
  sim.p.request("visible");
  assert.equal(sim.p.view().eligibleAt, 207 * S);
  sim.p.click();
  assert.equal(sim.p.view().eligibleAt, 187 * S);
  sim.t = 187 * S - 1;
  assert.equal(sim.p.begin().ok, false);
  sim.t = 187 * S;
  assert.equal(begun(sim).trigger, "click");
});

test("P1 a clock that steps back, or stops being a number, changes nothing: no round comes forward and a stable connection stays stable", () => {
  const c = healthy();
  c.sim.t = 20 * S;
  assert.equal(c.sim.p.view().stable, true, "it was stable at 100 s");
  c.sim.p.lost(c.a.id, "lost");
  assert.deepEqual([c.sim.p.view().failures, c.sim.p.view().outageStartedAt, c.sim.p.view().eligibleAt], [0, 100 * S, 100 * S], "the loss of a stable connection, at the latest time seen");

  const sim = failed(6);
  sim.t = 13 * S;
  assert.equal(sim.p.view().eligibleAt, 19.5 * S);
  for (const t of [0, -1e9, NaN, -Infinity, Infinity]) {
    sim.t = t;
    assert.equal(sim.p.view().eligibleAt, 19.5 * S);
    assert.deepEqual(sim.p.begin(), { ok: false, why: "not_before", at: 19.5 * S });
  }
  sim.p.request("online");
  sim.p.click();
  assert.equal(sim.p.view().eligibleAt, 14 * S, "the floors are still measured from 12 s, and now is still 13 s");
  assert.deepEqual(sim.p.begin(), { ok: false, why: "not_before", at: 14 * S });
});

test("P1 times are whole milliseconds: a fractional clock is rounded down and a jittered delay up, so a round is never early", () => {
  const sim = new Sim();
  sim.t = 0.9;
  sim.p.join();
  sim.j = 0.50001;
  for (const [fails, at] of [[1, 2_000], [2, 4_000], [3, 6_000], [4, 8_001], [5, 12_002], [6, 19_503]] as const) {
    const r = begun(sim);
    assert.equal(r.startedAt, Math.floor(sim.t));
    sim.p.fail(r.id);
    assert.deepEqual([sim.p.view().failures, sim.p.view().eligibleAt], [fails, at], "0.50001 × the step, rounded up");
    sim.t = at - 0.001;
    assert.deepEqual(sim.p.begin(), { ok: false, why: "not_before", at });
    sim.t = at + 0.999;
  }
});

// ---- P1, P2: the tier ----

test("P2 the slow tier begins at exactly 120 s into the outage: a round that would start at 119.999 s is fast, at 120 s slow", () => {
  for (const [ended, at, tier] of [[119_499, 119_999, "fast"], [119_500, 179_500, "slow"]] as const) {
    const sim = new Sim();
    sim.j = 1;
    sim.p.join();
    const r = begun(sim);
    sim.t = ended;
    sim.p.fail(r.id);
    assert.equal(sim.p.view().tier, "fast", "the tier is not latched before its time");
    assert.equal(sim.p.view().eligibleAt, at, `a round that ended at ${ended}`);
    if (tier === "fast") {
      sim.t = at;
      assert.equal(begun(sim).trigger, "timer");
      assert.equal(sim.p.view().tier, "fast");
    }
    sim.t = 120 * S;
    assert.equal(sim.p.view().tier, "slow", "at 120 s the outage is slow");
  }
});

test("P1 a fast timer that was due at 119.999 s and is first looked at 120 s is a slow timer: the floor is the one in force when it fires", () => {
  const sim = new Sim();
  sim.j = 1;
  sim.p.join();
  const r = begun(sim);
  sim.t = 119_499;
  sim.p.fail(r.id);
  assert.equal(sim.p.view().wakeAt, 119_999);
  sim.t = 120 * S;
  assert.deepEqual(sim.p.begin(), { ok: false, why: "not_before", at: 179_499 });
});

test("P1 a fast timer that would fire after 120 s obeys the slow tier, and so do a hint and a click made before it", () => {
  const { sim, round } = outstandingAfter(25);
  assert.equal(round.startedAt, 112 * S);
  sim.j = 1;
  sim.t = 113 * S;
  sim.p.fail(round.id);
  assert.equal(sim.p.view().tier, "fast");
  assert.equal(sim.p.view().eligibleAt, 173 * S, "113 + 15 is past 120, so 113 + 60");
  sim.p.request("online");
  assert.equal(sim.p.view().eligibleAt, 117 * S, "the fast hint floor still lands before 120 s");
  const r = (sim.t = 117 * S, begun(sim));
  sim.t = 118 * S;
  sim.p.fail(r.id);
  sim.p.request("online");
  assert.equal(sim.p.view().eligibleAt, 147 * S, "117 + 5 is past 120: the slow hint floor");
  sim.p.click();
  assert.equal(sim.p.view().eligibleAt, 119 * S, "117 + 2 is before 120: the fast click floor");
  sim.t = 119 * S + 1;
  const late = begun(sim);
  sim.p.fail(late.id);
  sim.p.click();
  assert.equal(sim.p.view().eligibleAt, 129 * S + 1, "119.001 + 2 is past 120: the slow click floor");
});

for (const cause of ["refused", "incompatible"] as const) {
  test(`P2 a relay answering ${cause} puts the outage on the slow tier at once, kept for the round when a later relay merely failed`, () => {
    const sim = new Sim(3);
    sim.p.join();
    const r = begun(sim);
    sim.p.dial(r.id, 0);
    sim.p.answer(r.id, "lost");
    assert.equal(sim.p.view().tier, "fast");
    sim.p.dial(r.id, 1);
    sim.p.answer(r.id, cause);
    sim.p.dial(r.id, 2);
    sim.t = 1 * S;
    sim.p.answer(r.id, "lost");
    sim.p.fail(r.id);
    const v = sim.p.view();
    assert.deepEqual([v.tier, v.failures, v.eligibleAt], ["slow", 1, 31 * S]);
    sim.p.request("online");
    assert.equal(sim.p.view().eligibleAt, 30 * S, "the slow hint floor, from the round's start");
    sim.p.click();
    assert.equal(sim.p.view().eligibleAt, 10 * S);
  });
}

test("P2 the slow tier ends only with the outage: a later ordinary failure, an install and a drop under 30 s all keep it", () => {
  const sim = new Sim();
  sim.p.join();
  let r = begun(sim);
  sim.p.answer(r.id, "refused");
  sim.p.fail(r.id);
  sim.t = 30 * S;
  r = begun(sim);
  sim.p.answer(r.id, "lost");
  sim.p.fail(r.id);
  assert.deepEqual([sim.p.view().tier, sim.p.view().eligibleAt], ["slow", 60 * S]);
  sim.t = 60 * S;
  r = begun(sim);
  sim.p.install(r.id);
  assert.equal(sim.p.view().tier, "slow");
  sim.t = 80 * S;
  sim.p.lost(r.id, "lost");
  assert.deepEqual([sim.p.view().tier, sim.p.view().failures, sim.p.view().eligibleAt], ["slow", 3, 110 * S]);
  sim.t = 110 * S;
  r = begun(sim);
  sim.p.install(r.id);
  sim.t = 140 * S;
  assert.deepEqual([sim.p.view().tier, sim.p.view().failures, sim.p.view().outageStartedAt], ["fast", 0, null]);
});

test("P2 a stable connection closed with a typed refusal: the first round starts at once and the outage is slow from the start", () => {
  const sim = new Sim();
  sim.p.join();
  const a = begun(sim);
  sim.p.install(a.id);
  sim.t = 100 * S;
  sim.p.lost(a.id, "refused");
  assert.deepEqual([sim.p.view().tier, sim.p.view().failures, sim.p.view().eligibleAt], ["slow", 0, 100 * S]);
  const r = begun(sim);
  assert.equal(r.trigger, "loss");
  sim.p.fail(r.id);
  assert.equal(sim.p.view().eligibleAt, 130 * S);
});

test("P2 busy holds the timer, a hint and a click for 5 s from the reply, not from the end of the round", () => {
  const sim = new Sim(2);
  sim.p.join();
  const r = begun(sim);
  sim.t = 1 * S;
  sim.p.dial(r.id, 0);
  sim.p.answer(r.id, "busy");
  sim.t = 3 * S;
  sim.p.dial(r.id, 1);
  sim.p.answer(r.id, "lost");
  sim.p.fail(r.id);
  assert.deepEqual([sim.p.view().eligibleAt, sim.p.view().holdUntil], [6 * S, 6 * S], "the timer alone would be 3.25 s");
  sim.p.request("online");
  sim.p.click();
  assert.equal(sim.p.view().eligibleAt, 6 * S, "a click's floor is 2 s; the hold stays");
  assert.equal(sim.p.view().tier, "fast");
  sim.t = 6 * S - 1;
  assert.deepEqual(sim.p.begin(), { ok: false, why: "not_before", at: 6 * S });
  sim.t = 6 * S;
  assert.equal(begun(sim).trigger, "timer");
  assert.equal(sim.p.view().holdUntil, null);
});

test("P2 a second busy reply during a hold moves it to 5 s from the later reply; an earlier end is never restored", () => {
  const sim = new Sim(3);
  sim.p.join();
  const r = begun(sim);
  sim.t = 1 * S;
  sim.p.answer(r.id, "busy");
  assert.equal(sim.p.view().holdUntil, 6 * S);
  sim.t = 4 * S;
  sim.p.answer(r.id, "busy");
  assert.equal(sim.p.view().holdUntil, 9 * S, "from the later reply");
  sim.p.fail(r.id);
  sim.p.click();
  assert.deepEqual([sim.p.view().eligibleAt, sim.p.view().holdUntil], [9 * S, 9 * S]);
  sim.t = 9 * S - 1;
  assert.equal(sim.p.begin().ok, false);
  sim.t = 9 * S;
  assert.equal(begun(sim).trigger, "timer");
});

test("P2 a stable connection closed as busy: the round that would start at once waits 5 s, whatever is clicked", () => {
  const sim = new Sim();
  sim.p.join();
  const a = begun(sim);
  sim.p.install(a.id);
  sim.t = 50 * S;
  sim.p.lost(a.id, "busy");
  sim.p.click();
  sim.p.request("visible");
  assert.equal(sim.p.view().eligibleAt, 55 * S);
  sim.t = 55 * S;
  assert.equal(begun(sim).trigger, "loss");
});

// ---- rounds that end without a charge ----

test("a round the owner cancelled is not charged and is re-armed at the hint floor, 5 s fast and 30 s slow, never sooner", () => {
  const sim = new Sim();
  sim.p.join();
  let r = begun(sim);
  sim.t = 1 * S;
  assert.equal(sim.p.abandon(r.id), true);
  assert.deepEqual([sim.p.view().state, sim.p.view().failures, sim.p.view().eligibleAt], ["waiting", 0, 5 * S]);
  sim.t = 5 * S;
  r = begun(sim);
  assert.equal(r.trigger, "hint");
  sim.p.answer(r.id, "refused");
  sim.p.abandon(r.id);
  assert.deepEqual([sim.p.view().tier, sim.p.view().failures, sim.p.view().eligibleAt], ["slow", 0, 35 * S], "the relay's answer stands");
  assert.equal(sim.p.abandon(r.id), false, "once");
});

test("a result for a round that is not outstanding changes nothing", () => {
  const { sim, round } = outstandingAfter(3);
  sim.p.fail(round.id);
  const before = sim.p.view();
  for (const id of [round.id, round.id - 1, round.id + 1, 0, -1, NaN]) {
    assert.equal(sim.p.fail(id), false);
    assert.equal(sim.p.abandon(id), false);
    assert.equal(sim.p.install(id), false);
    assert.equal(sim.p.answer(id, "refused"), false);
    assert.equal(sim.p.answer(id, "busy"), false);
    assert.equal(sim.p.lost(id, "refused"), false);
    assert.equal(sim.p.current(id), false);
  }
  assert.deepEqual(sim.p.view(), before);
});

// ---- the handoff (§4.4): rounds while a connection is current ----

function healthy(): { sim: Sim; a: Round } {
  const sim = new Sim();
  sim.p.join();
  const a = begun(sim);
  sim.p.install(a.id);
  sim.t = 100 * S;
  assert.deepEqual([sim.p.view().state, sim.p.view().stable, sim.p.view().eligibleAt, sim.p.view().wakeAt], ["connected", true, null, null]);
  return { sim, a };
}

test("handoff: a click while connected asks for one round; a failure keeps the connection, charges nothing and schedules nothing", () => {
  const { sim, a } = healthy();
  sim.p.click();
  assert.equal(sim.p.view().eligibleAt, 100 * S);
  const b = begun(sim);
  assert.deepEqual([b.handoff, b.trigger, sim.p.view().state], [true, "click", "handoff"]);
  sim.p.click();
  sim.p.request("admission");
  assert.deepEqual(sim.p.begin(), { ok: false, why: "round_outstanding" });
  sim.p.answer(b.id, "refused");
  sim.p.fail(b.id);
  const v = sim.p.view();
  assert.deepEqual([v.state, v.failures, v.tier, v.outageStartedAt, v.eligibleAt, v.wakeAt], ["connected", 0, "fast", null, null, null]);
  assert.deepEqual(sim.p.begin(), { ok: false, why: "nothing_wanted" });
  sim.p.click();
  assert.equal(sim.p.view().eligibleAt, 102 * S, "a second click is still 2 s after the last round started");
  assert.equal(sim.p.lost(a.id, "lost"), true, "A is still the current connection");
});

test("handoff: while an outage is still open, a failed handoff round keeps the connection and is not charged", () => {
  const { sim, round } = outstandingAfter(3);
  sim.p.install(round.id);
  sim.t = 10 * S;
  sim.p.click();
  const b = begun(sim);
  assert.deepEqual([b.handoff, b.startedAt], [true, 10 * S]);
  sim.p.fail(b.id);
  const v = sim.p.view();
  assert.deepEqual([v.state, v.failures, v.eligibleAt, v.outageStartedAt], ["connected", 3, null, 0]);
});

test("handoff: only an admission request acts while connected, at the hint floor; online and visible do nothing", () => {
  const { sim } = healthy();
  sim.p.request("online");
  sim.p.request("visible");
  assert.deepEqual(sim.p.begin(), { ok: false, why: "nothing_wanted" });
  sim.p.request("admission");
  const b = begun(sim);
  assert.deepEqual([b.handoff, b.trigger, b.automatic], [true, "hint", true]);
  sim.p.fail(b.id);
  sim.p.request("admission");
  assert.equal(sim.p.view().eligibleAt, 105 * S);
});

test("handoff: A ends while B is pending: B is the outage's first round, no second round starts beside it, and B's failure is charge 0", () => {
  const { sim, a } = healthy();
  sim.p.click();
  const b = begun(sim);
  sim.t = 101 * S;
  assert.equal(sim.p.lost(a.id, "lost"), true);
  const v = sim.p.view();
  assert.deepEqual([v.state, v.outageStartedAt, v.failures, v.round?.id], ["dialing", 101 * S, 0, b.id]);
  assert.deepEqual(sim.p.begin(), { ok: false, why: "round_outstanding" });
  sim.t = 103 * S;
  sim.p.fail(b.id);
  assert.deepEqual([sim.p.view().failures, sim.p.view().eligibleAt], [1, 103_250]);
});

test("handoff: a refusal B received before A ended is kept for the round: the outage A's loss opens is slow at once", () => {
  const { sim, a } = healthy();
  sim.p.click();
  const b = begun(sim);
  sim.p.answer(b.id, "incompatible");
  assert.equal(sim.p.view().tier, "fast", "no outage is open yet");
  sim.t = 101 * S;
  sim.p.lost(a.id, "lost");
  assert.equal(sim.p.view().tier, "slow");
  sim.p.fail(b.id);
  assert.deepEqual([sim.p.view().tier, sim.p.view().failures, sim.p.view().eligibleAt], ["slow", 1, 131 * S]);
});

test("handoff: A ends and nobody says why, B is refused, and then A's cause is heard: the count, the tier and the next round are those of a loss whose cause was known at once", () => {
  for (const cause of ["lost", "refused", "incompatible", "expired"] as const) {
    const after = [true, false].map((atOnce) => {
      const { sim, a } = healthy();
      sim.p.click();
      const b = begun(sim);
      sim.t = 101 * S;
      assert.equal(sim.p.lost(a.id, atOnce ? cause : undefined), true);
      assert.deepEqual([sim.p.view().state, sim.p.view().round?.id], ["dialing", b.id], "B is the outage's round from the loss on");
      sim.t += 50;
      sim.p.answer(b.id, "refused");
      sim.p.fail(b.id);
      sim.t += 50;
      assert.equal(sim.p.explain(a.id, cause), !atOnce);
      const v = sim.p.view();
      return [v.failures, v.tier, v.outageStartedAt, v.eligibleAt];
    });
    assert.deepEqual(after, [[1, "slow", 101 * S, 131_050], [1, "slow", 101 * S, 131_050]], cause);
  }
});

test("a cause heard after the loss: a refusal is slow and busy holds 5 s from that reply, nothing is charged again; it is taken once, for that connection, and not after another was installed", () => {
  const { sim, a } = healthy();
  sim.p.lost(a.id);
  assert.deepEqual([sim.p.view().tier, sim.p.view().failures, sim.p.view().eligibleAt], ["fast", 0, sim.t]);
  assert.equal(sim.p.explain(a.id + 1, "refused"), false, "another connection's");
  sim.t += 60;
  assert.equal(sim.p.explain(a.id, "busy"), true);
  assert.equal(sim.p.view().holdUntil, sim.t + 5 * S);
  assert.equal(sim.p.explain(a.id, "refused"), false, "once");
  assert.deepEqual([sim.p.view().tier, sim.p.view().failures], ["fast", 0]);
  sim.t += 5 * S;
  const b = begun(sim);
  sim.p.install(b.id);
  sim.p.lost(b.id);
  assert.equal(sim.p.explain(b.id, "incompatible"), true);
  assert.deepEqual([sim.p.view().tier, sim.p.view().failures], ["slow", 1]);
  // A loss that had its cause takes no second one.
  const typed = healthy();
  typed.sim.p.lost(typed.a.id, "lost");
  assert.equal(typed.sim.p.explain(typed.a.id, "refused"), false);
  // Nor one whose replacement is already in.
  const late = healthy();
  late.sim.p.click();
  const next = begun(late.sim);
  late.sim.p.lost(late.a.id);
  late.sim.p.install(next.id);
  assert.equal(late.sim.p.explain(late.a.id, "refused"), false);
  assert.equal(late.sim.p.view().tier, "fast");
});

test("handoff: B replaces A; A's late close is ignored; B lost before 30 s is a charge even though no outage was open", () => {
  const { sim, a } = healthy();
  sim.p.click();
  const b = begun(sim);
  assert.equal(sim.p.install(b.id), true);
  assert.deepEqual([sim.p.view().state, sim.p.view().stable], ["connected", false]);
  assert.equal(sim.p.lost(a.id, "refused"), false);
  assert.equal(sim.p.view().state, "connected");
  sim.t = 101 * S;
  assert.equal(sim.p.lost(b.id, "lost"), true);
  const v = sim.p.view();
  assert.deepEqual([v.state, v.failures, v.outageStartedAt, v.eligibleAt], ["waiting", 1, 101 * S, 102 * S]);
  assert.equal(begun((sim.t = 102 * S, sim)).trigger, "timer");
});

test("handoff: a first round after a loss still starts at least 2 s after a handoff round that just failed", () => {
  const { sim, a } = healthy();
  sim.p.click();
  const b = begun(sim);
  sim.p.fail(b.id);
  sim.t = 100 * S + 300;
  sim.p.lost(a.id, "lost");
  assert.deepEqual([sim.p.view().failures, sim.p.view().eligibleAt], [0, 102 * S]);
});

// ---- T15: the 30-minute stop (P5) ----

test("T15 at 30 minutes: no timer, the outstanding round cancelled, a late install refused, online and a changed admission ignored", () => {
  const { sim, round } = outstandingAfter(82);
  assert.equal(round.startedAt, 1797 * S);
  assert.equal(sim.p.view().wakeAt, STOP, "the stop is the only wake while the round is out");
  sim.t = STOP - 1;
  assert.equal(sim.p.current(round.id), true);
  sim.t = STOP;
  let v = sim.p.view();
  assert.deepEqual([v.state, v.round, v.eligibleAt, v.wakeAt, v.windowExpired], ["paused", null, null, null, false]);
  assert.equal(sim.p.current(round.id), false);
  assert.equal(sim.p.install(round.id), false, "a late install");
  assert.equal(sim.p.fail(round.id), false, "a cancelled round is not charged");
  for (const t of [STOP, STOP + 100 * S, STOP + 3600 * S]) {
    sim.t = t;
    for (const hint of ["online", "admission"] as const) {
      sim.p.request(hint);
      v = sim.p.view();
      assert.deepEqual([v.state, v.failures, v.windowEndsAt, v.eligibleAt, v.wakeAt], ["paused", 82, STOP, null, null], `${hint} at ${t}`);
    }
  }
  assert.deepEqual(sim.p.begin(), { ok: false, why: "paused" });
  assert.equal(v.counts.rounds, 83);
});

test("T15 the window is half-open: an install one millisecond before the stop is kept, at the stop it is refused", () => {
  for (const [at, kept] of [[STOP - 1, true], [STOP, false]] as const) {
    const { sim, round } = outstandingAfter(82);
    sim.t = at;
    assert.equal(sim.p.install(round.id), kept);
    assert.equal(sim.p.view().state, kept ? "connected" : "paused");
  }
});

test("T15 an installed but unstable call is kept at the stop, and pauses at once if it then fails before it is stable", () => {
  const { sim, round } = outstandingAfter(82);
  sim.t = STOP - 1;
  assert.equal(sim.p.install(round.id), true);
  for (const t of [STOP, STOP + 1, STOP + 20 * S]) {
    sim.t = t;
    const v = sim.p.view();
    assert.deepEqual([v.state, v.windowExpired, v.stable, v.wakeAt], ["connected", true, false, null], `at ${t}`);
    sim.p.request("visible");
    sim.p.request("online");
    sim.p.request("admission");
    assert.deepEqual(sim.p.begin(), { ok: false, why: "nothing_wanted" });
  }
  assert.equal(sim.p.lost(round.id, "lost"), true);
  const v = sim.p.view();
  assert.deepEqual([v.state, v.eligibleAt, v.wakeAt, v.failures], ["paused", null, null, 83], "the loss is the 83rd failure of the outage");
  assert.deepEqual(sim.p.begin(), { ok: false, why: "paused" });
});

test("T15 a call installed before the stop that reaches 30 s is an ordinary call: the outage is over and a later loss redials at once", () => {
  const { sim, round } = outstandingAfter(82);
  sim.t = STOP - 1;
  sim.p.install(round.id);
  sim.t = STOP - 1 + 30 * S;
  let v = sim.p.view();
  assert.deepEqual([v.state, v.stable, v.windowExpired, v.outageStartedAt, v.tier], ["connected", true, false, null, "fast"]);
  sim.t += 500 * S;
  sim.p.lost(round.id, "lost");
  v = sim.p.view();
  assert.deepEqual([v.state, v.eligibleAt, v.failures, v.windowEndsAt], ["waiting", sim.t, 0, sim.t + STOP]);
});

test("T15 the stop is applied before any work on a wake, even when its timer slept: nothing a late caller does starts or charges anything", () => {
  const late: [string, (sim: Sim, r: Round) => unknown][] = [
    ["begin", (sim) => assert.deepEqual(sim.p.begin(), { ok: false, why: "paused" })],
    ["install", (sim, r) => assert.equal(sim.p.install(r.id), false)],
    ["fail", (sim, r) => assert.equal(sim.p.fail(r.id), false)],
    ["abandon", (sim, r) => assert.equal(sim.p.abandon(r.id), false)],
    ["answer", (sim, r) => assert.equal(sim.p.answer(r.id, "busy"), false)],
    ["dial", (sim, r) => assert.equal(sim.p.dial(r.id, 0), false)],
    ["online", (sim) => sim.p.request("online")],
    ["admission", (sim) => sim.p.request("admission")],
    ["view", () => undefined],
  ];
  for (const outstanding of [true, false]) {
    for (const [name, call] of late) {
      const { sim, round } = outstandingAfter(10);
      if (!outstanding) sim.p.fail(round.id);
      const failures = sim.p.view().failures;
      sim.t = 5000 * S;
      call(sim, round);
      const v = sim.p.view();
      assert.deepEqual([v.state, v.round, v.failures, v.eligibleAt, v.wakeAt, v.holdUntil], ["paused", null, failures, null, null, null], `${name}, outstanding ${outstanding}`);
      assert.equal(v.counts.rounds, 11, name);
    }
  }
});

test("T15 a click after the stop starts a new 30-minute window; its first round still waits 10 s since the last start; tier and count are the outage's", () => {
  const { sim, round } = outstandingAfter(82);
  sim.t = STOP;
  assert.equal(sim.p.view().state, "paused");
  sim.p.click();
  let v = sim.p.view();
  assert.deepEqual([v.state, v.eligibleAt, v.windowEndsAt, v.tier, v.failures], ["waiting", 1807 * S, 2 * STOP, "slow", 82]);
  assert.deepEqual(v.counts.window, { automaticRounds: 0, clickRounds: 0 });
  assert.equal(sim.p.install(round.id), false, "the round the stop cancelled stays cancelled");
  sim.t = 1807 * S;
  assert.equal(sim.p.pauseHandled(), true);
  const r = begun(sim);
  assert.deepEqual([r.trigger, r.automatic], ["click", false]);
  sim.p.fail(r.id);
  v = sim.p.view();
  assert.deepEqual([v.failures, v.eligibleAt], [83, 1837 * S]);
});

test("T15 the tab becoming visible after the stop starts a new window; its first round still waits 30 s since the last start, or starts now when that has passed", () => {
  const a = outstandingAfter(82).sim;
  a.t = STOP;
  a.p.request("visible");
  assert.deepEqual([a.p.view().state, a.p.view().eligibleAt, a.p.view().windowEndsAt], ["waiting", 1827 * S, 2 * STOP]);
  const b = outstandingAfter(82).sim;
  b.t = 4000 * S;
  b.p.request("visible");
  assert.deepEqual([b.p.view().state, b.p.view().eligibleAt, b.p.view().windowEndsAt], ["waiting", 4000 * S, 4000 * S + STOP]);
  assert.equal(b.p.pauseHandled(), true);
  assert.equal(begun(b).trigger, "hint");
});

test("T15 a new window is slow throughout: at most 60 automatic rounds with a hint every second, then the stop again", () => {
  const { sim } = outstandingAfter(82);
  sim.t = 4000 * S;
  sim.p.request("visible");
  sim.starts.length = 0;
  sim.every(S, () => sim.p.request("online"), 4000 * S);
  sim.run(4000 * S + STOP + 1, failAtOnce(sim));
  assert.deepEqual(sim.seconds, range(4000, 5770, 30));
  assert.equal(sim.starts.length, 60);
  assert.equal(sim.p.view().state, "paused");
  assert.deepEqual(sim.p.view().counts.window, { automaticRounds: 60, clickRounds: 0 });
  assert.deepEqual([sim.p.view().pauses, sim.pauseSteps], [2, 1], "the first stop's pause step was done before the window's first round");
});

test("T15 a click on a call the stop kept starts a new window for its handoff, and a later failure of that call is then retried, not paused", () => {
  const { sim, round } = outstandingAfter(82);
  sim.t = STOP - 1;
  sim.p.install(round.id);
  sim.t = STOP + 5 * S;
  assert.equal(sim.p.view().windowExpired, true);
  sim.p.click();
  let v = sim.p.view();
  assert.deepEqual([v.state, v.windowExpired, v.windowEndsAt, v.eligibleAt], ["connected", false, sim.t + STOP, 1807 * S]);
  sim.t = 1810 * S;
  sim.p.lost(round.id, "lost");
  v = sim.p.view();
  assert.deepEqual([v.state, v.failures, v.tier], ["waiting", 83, "slow"]);
});

test("T15 Leave: nothing starts afterwards, no wake is owed, and the counts stay readable", () => {
  const { sim, round } = outstandingAfter(5);
  sim.p.close();
  const v = sim.p.view();
  assert.deepEqual([v.state, v.round, v.eligibleAt, v.wakeAt, v.counts.rounds], ["closed", null, null, null, 6]);
  sim.p.click();
  sim.p.request("visible");
  assert.equal(sim.p.join(), false);
  assert.equal(sim.p.install(round.id), false);
  assert.equal(sim.p.fail(round.id), false);
  assert.deepEqual(sim.p.begin(), { ok: false, why: "closed" });
  sim.t = 10_000 * S;
  // The budget is the one thing time still moves; nothing can spend it.
  assert.deepEqual({ ...sim.p.view(), budget: null }, { ...v, budget: null });
  assert.deepEqual([v.pauses, v.pauseUnhandled], [0, false]);
});

// ---- the Reconnect button and each hint, in every state this module knows ----

interface Case {
  name: string;
  state: PacingState;
  make: () => Sim;
  /** Seconds at which a round may start after the action; null: no round is wanted. */
  click: number | null;
  online: number | null;
  visible: number | null;
  admission: number | null;
}
const CASES: Case[] = [
  { name: "before Join", state: "new", make: () => new Sim(), click: null, online: null, visible: null, admission: null },
  { name: "dialing", state: "dialing", make: () => outstandingAfter(6).sim, click: null, online: null, visible: null, admission: null },
  { name: "waiting, fast", state: "waiting", make: () => failed(6), click: 14, online: 17, visible: 17, admission: 17 },
  { name: "waiting, slow", state: "waiting", make: () => failed(28), click: 157, online: 177, visible: 177, admission: 177 },
  {
    name: "waiting, busy",
    state: "waiting",
    make: () => {
      const { sim, round } = outstandingAfter(6);
      sim.p.answer(round.id, "busy");
      sim.p.fail(round.id);
      return sim;
    },
    click: 22,
    online: 22,
    visible: 22,
    admission: 22,
  },
  // No token: a hint cannot beat the budget (150 s is where the timer already waits), a click can.
  { name: "waiting, budget empty", state: "waiting", make: () => drained(), click: 149, online: 150, visible: 150, admission: 150 },
  { name: "connected, stable", state: "connected", make: () => healthy().sim, click: 100, online: null, visible: null, admission: 100 },
  {
    name: "connected, not yet stable",
    state: "connected",
    make: () => {
      const { sim, round } = outstandingAfter(6);
      sim.p.install(round.id);
      sim.t = 18 * S;
      return sim;
    },
    click: 19,
    online: null,
    visible: null,
    admission: 22,
  },
  {
    name: "connected, kept by the stop",
    state: "connected",
    make: () => {
      const { sim, round } = outstandingAfter(82);
      sim.t = STOP - 1;
      sim.p.install(round.id);
      sim.t = STOP + 20 * S;
      return sim;
    },
    click: 1820,
    online: null,
    visible: null,
    admission: null,
  },
  {
    name: "handoff pending",
    state: "handoff",
    make: () => {
      const { sim } = healthy();
      sim.p.click();
      begun(sim);
      return sim;
    },
    click: null,
    online: null,
    visible: null,
    admission: null,
  },
  {
    name: "paused",
    state: "paused",
    make: () => {
      const { sim } = outstandingAfter(82);
      sim.t = STOP;
      return sim;
    },
    click: 1807,
    online: null,
    visible: 1827,
    admission: null,
  },
  {
    name: "closed",
    state: "closed",
    make: () => {
      const sim = failed(6);
      sim.p.close();
      return sim;
    },
    click: null,
    online: null,
    visible: null,
    admission: null,
  },
];

test("every state: the Reconnect button and each hint give a round at the stated time or nothing, and never a second round", () => {
  const actions: ["click" | Hint, (sim: Sim) => void][] = [
    ["click", (sim) => sim.p.click()],
    ["online", (sim) => sim.p.request("online")],
    ["visible", (sim) => sim.p.request("visible")],
    ["admission", (sim) => sim.p.request("admission")],
  ];
  const seen = new Set<PacingState>();
  for (const c of CASES) {
    for (const [name, act] of actions) {
      const sim = c.make();
      const label = `${c.name}, ${name}`;
      const before = sim.p.view();
      assert.equal(before.state, c.state, label);
      seen.add(before.state);
      // What would have happened without the action.
      const quiet = before.eligibleAt;
      for (let i = 0; i < 3; i++) act(sim);
      const after = sim.p.view();
      const want = c[name];
      const expected = want === null ? quiet : Math.min(want * S, quiet ?? Infinity);
      assert.equal(after.eligibleAt, expected, label);
      assert.equal(after.round?.id, before.round?.id, `${label}: the outstanding round`);
      assert.equal(after.counts.rounds, before.counts.rounds, `${label}: no round started by the action itself`);
      assert.deepEqual([after.failures, after.tier], [before.failures, before.tier], label);
      if (expected === null) {
        assert.equal(sim.p.begin().ok, false, label);
        continue;
      }
      if (expected > sim.t) {
        sim.t = expected - 1;
        assert.equal(sim.p.begin().ok, false, `${label}: one millisecond early`);
        sim.t = expected;
      }
      if (c.state === "paused") {
        assert.deepEqual(sim.p.begin(), { ok: false, why: "pause_unhandled" }, label);
        assert.equal(sim.p.pauseHandled(), true, label);
      }
      begun(sim);
      act(sim);
      assert.deepEqual(sim.p.begin(), { ok: false, why: "round_outstanding" }, label);
      assert.equal(sim.p.view().counts.rounds, before.counts.rounds + 1, label);
    }
  }
  assert.deepEqual([...seen].sort(), ["closed", "connected", "dialing", "handoff", "new", "paused", "waiting"]);
});

test("Join opens the outage and its first round starts at once; Join is once", () => {
  const sim = new Sim();
  sim.t = 777;
  assert.deepEqual(sim.p.begin(), { ok: false, why: "not_joined" });
  sim.p.click();
  sim.p.request("visible");
  assert.deepEqual([sim.p.view().state, sim.p.view().wakeAt], ["new", null]);
  assert.equal(sim.p.join(), true);
  assert.equal(sim.p.join(), false);
  const v = sim.p.view();
  assert.deepEqual([v.state, v.outageStartedAt, v.eligibleAt, v.wakeAt, v.windowEndsAt, v.failures], ["waiting", 777, 777, 777, 777 + STOP, 0]);
  const r = begun(sim);
  assert.deepEqual([r.id, r.trigger, r.startedAt, r.automatic, r.handoff], [1, "join", 777, true, false]);
  assert.deepEqual([sim.p.view().state, sim.p.view().wakeAt], ["dialing", 777 + STOP]);
});

// ---- a call the stop kept, lost before it is stable (review of 7c63afd5, P1) ----

test("T15 a call the stop kept and then lost before 30 s is counted, once, without a jitter draw or a retry, and the count survives both ways of restarting", () => {
  for (const restart of ["visible", "click"] as const) {
    for (const earlier of [0, 82]) {
      const label = `${earlier} earlier failures, restart by ${restart}`;
      const { sim, round } = outstandingAfter(earlier);
      sim.t = STOP - 1;
      assert.equal(sim.p.install(round.id), true, label);
      sim.t = STOP + 1;
      const draws = sim.draws;
      assert.equal(sim.p.lost(round.id, "lost"), true, label);
      let v = sim.p.view();
      assert.deepEqual([v.state, v.failures, v.eligibleAt, v.wakeAt, v.pauses, v.pauseUnhandled], ["paused", earlier + 1, null, null, 1, true], label);
      assert.equal(sim.draws, draws, `${label}: nothing is scheduled, so no jitter is drawn`);
      assert.equal(sim.p.lost(round.id, "lost"), false, `${label}: a second report of the same loss`);
      assert.equal(sim.p.view().failures, earlier + 1, label);
      if (restart === "visible") sim.p.request("visible");
      else sim.p.click();
      v = sim.p.view();
      assert.deepEqual([v.state, v.failures, v.tier, v.outageStartedAt], ["waiting", earlier + 1, "slow", 0], `${label}: the same outage, 30 minutes in`);
      assert.equal(sim.p.lost(round.id, "lost"), false, label);
      assert.equal(sim.p.pauseHandled(), true, label);
      sim.t = v.eligibleAt ?? NaN;
      const r = begun(sim);
      sim.p.fail(r.id);
      assert.equal(sim.p.view().failures, earlier + 2, `${label}: the next failure counts on from it`);
    }
  }
});

// ---- the pause step is owed even when no view ever showed `paused` (review P1) ----

test("T15 visibility or a click as the first call after the stop slept: the old round is fenced, the pause is recorded, and no round begins until the owner has handled it", () => {
  for (const first of ["visible", "click"] as const) {
    const { sim, round } = outstandingAfter(82);
    assert.equal(round.startedAt, 1797 * S);
    // The owner awaits a permission prompt across the sleep and fences its result on `pauses`.
    const pausesWhenAsked = sim.p.view().pauses;
    assert.deepEqual([pausesWhenAsked, sim.p.view().pauseUnhandled], [0, false]);
    sim.t = 1801 * S;
    if (first === "visible") sim.p.request("visible");
    else sim.p.click();
    const v = sim.p.view();
    const floor = first === "visible" ? 1827 * S : 1807 * S;
    assert.deepEqual(
      [v.state, v.round, v.windowEndsAt, v.failures, v.eligibleAt, v.wakeAt],
      ["waiting", null, 1801 * S + STOP, 82, floor, floor],
      `${first}: the new window is already open; no view showed paused`,
    );
    assert.deepEqual([v.pauses, v.pauseUnhandled], [1, true], `${first}: yet the stop was passed without a connection`);
    assert.equal(v.budget.tokens, 1, `${first}: a new window brings no new credit: 0.9 tokens after the round at 1797 s, and 4 s since`);
    assert.notEqual(v.pauses, pausesWhenAsked, `${first}: the permission result is from before the pause and is dropped`);
    assert.equal(sim.p.current(round.id), false, first);
    assert.equal(sim.p.install(round.id), false, `${first}: the old candidate`);
    sim.t = floor;
    assert.deepEqual(sim.p.begin(), { ok: false, why: "pause_unhandled" }, first);
    assert.equal(sim.p.view().counts.rounds, 83, first);
    assert.equal(sim.p.pauseHandled(), true, first);
    assert.equal(sim.p.pauseHandled(), false, `${first}: once`);
    const r = begun(sim);
    assert.deepEqual([r.trigger, r.startedAt], [first === "visible" ? "hint" : "click", floor], first);
    assert.deepEqual([sim.p.view().pauses, sim.p.view().pauseUnhandled], [1, false], first);
  }
});

test("T15 a call the stop kept owes no pause step, also when a click is the first call after the sleep; losing it before 30 s owes one", () => {
  const kept = () => {
    const { sim, round } = outstandingAfter(82);
    sim.t = STOP - 1;
    assert.equal(sim.p.install(round.id), true);
    sim.t = STOP + 1 * S;
    return { sim, round };
  };
  const a = kept();
  a.sim.p.click();
  let v = a.sim.p.view();
  assert.deepEqual([v.state, v.windowExpired, v.pauses, v.pauseUnhandled, v.eligibleAt], ["connected", false, 0, false, 1807 * S]);
  a.sim.t = 1807 * S;
  assert.equal(begun(a.sim).handoff, true, "the handoff needs no acknowledgement: nothing was released");

  const b = kept();
  assert.equal(b.sim.p.lost(b.round.id, "lost"), true);
  b.sim.p.request("visible");
  v = b.sim.p.view();
  assert.deepEqual([v.state, v.pauses, v.pauseUnhandled, v.failures], ["waiting", 1, true, 83]);
  b.sim.t = v.eligibleAt ?? NaN;
  assert.deepEqual(b.sim.p.begin(), { ok: false, why: "pause_unhandled" });
});

test("T15 a pause is owed from the moment any call finds the stop, is acknowledged once, and each later stop owes another", () => {
  const { sim } = outstandingAfter(82);
  sim.t = STOP;
  assert.deepEqual([sim.p.view().state, sim.p.view().pauses, sim.p.view().pauseUnhandled], ["paused", 1, true]);
  assert.deepEqual(sim.p.begin(), { ok: false, why: "paused" }, "paused is said first");
  assert.equal(sim.p.pauseHandled(), true, "handled while still paused: the usual order");
  sim.p.click();
  assert.deepEqual([sim.p.view().state, sim.p.view().pauseUnhandled], ["waiting", false]);
  sim.starts.length = 0;
  sim.run(STOP + STOP + 1, failAtOnce(sim));
  assert.ok(sim.starts.length > 0);
  assert.deepEqual([sim.p.view().state, sim.p.view().pauses, sim.p.view().pauseUnhandled, sim.pauseSteps], ["paused", 2, true, 0]);
  sim.p.close();
  assert.deepEqual([sim.p.view().pauses, sim.p.view().pauseUnhandled], [2, false], "Leave owes nothing");
});

// ---- the stop and stability on the same millisecond (review P2, decided: the stop is first) ----

test("T15 the stop and a connection's 30 s on the same millisecond: the stop is first, so the pending round is cancelled, the connection is kept and the outage is then over; a millisecond either side is as before", () => {
  // A is installed 30 s before the stop, give or take 1 ms. B is a handoff round outstanding across it.
  for (const late of [false, true]) {
    for (const d of [-1, 0, 1]) {
      const label = `A stable at the stop ${d >= 0 ? "+" : ""}${d} ms, ${late ? "found by a late wake" : "on time"}`;
      const { sim, round: a } = outstandingAfter(81);
      assert.equal(a.startedAt, 1767 * S);
      sim.t = STOP - 30 * S + d;
      assert.equal(sim.p.install(a.id), true, label);
      sim.t = 1799 * S;
      sim.p.click();
      const b = begun(sim);
      assert.deepEqual([b.handoff, sim.p.view().wakeAt], [true, d < 0 ? null : STOP], `${label}: the stop is a wake only if it will be applied`);
      if (!late) {
        sim.t = STOP - 1;
        assert.equal(sim.p.current(b.id), true, label);
      }
      // The first call at or after the stop is B's install.
      sim.t = late ? STOP + 500 * S : STOP;
      const installed = sim.p.install(b.id);
      const v = sim.p.view();
      if (d < 0) {
        assert.equal(installed, true, `${label}: A was stable and the outage over before the stop; B is an ordinary handoff`);
        assert.deepEqual([v.state, v.outageStartedAt, v.windowExpired, v.pauses], ["connected", null, false, 0], label);
        continue;
      }
      assert.equal(installed, false, `${label}: B was outstanding in the window that ended`);
      assert.deepEqual([v.state, v.round, v.pauses], ["connected", null, 0], `${label}: A is kept`);
      if (d === 0 || late) {
        assert.deepEqual([v.stable, v.outageStartedAt, v.windowExpired, v.failures], [true, null, false, 0], `${label}: and the outage is over`);
      } else {
        assert.deepEqual([v.stable, v.outageStartedAt, v.windowExpired], [false, 0, true], label);
        sim.t = STOP + 1;
        assert.deepEqual([sim.p.view().stable, sim.p.view().outageStartedAt], [true, null], label);
      }
      // A is an ordinary stable call now: its loss redials at once.
      sim.t += 1 * S;
      assert.equal(sim.p.lost(a.id, "lost"), true, label);
      assert.deepEqual([sim.p.view().state, sim.p.view().failures, sim.p.view().eligibleAt], ["waiting", 0, sim.t], label);
    }
  }
});

// ---- a request queued on a connection that is not yet stable (review P1) ----

/** Start a round at every advertised wake and nothing else; returns it, or null when no wake is advertised. */
function atWake(sim: Sim): Round | null {
  const wake = sim.p.view().wakeAt;
  if (wake === null) return null;
  assert.ok(wake >= sim.t, "a wake in the past");
  sim.t = wake;
  return begun(sim);
}

test("handoff: a click the slow floor holds past the stop is offered at the instant the connection becomes stable, when that comes first, and the advertised wake alone starts it", () => {
  const { sim, round: a } = outstandingAfter(81);
  sim.t = 1769 * S;
  assert.equal(sim.p.install(a.id), true);
  sim.t = 1796 * S;
  sim.p.click();
  const b = begun(sim);
  sim.p.fail(b.id);
  sim.p.click();
  const v = sim.p.view();
  assert.deepEqual([v.state, v.tier, v.windowEndsAt], ["connected", "slow", STOP]);
  assert.deepEqual([v.eligibleAt, v.wakeAt], [1799 * S, 1799 * S], "not 1806 s, the slow click floor, which the stop would have dropped");
  assert.deepEqual(sim.p.begin(), { ok: false, why: "not_before", at: 1799 * S });
  const r = atWake(sim);
  assert.ok(r);
  assert.deepEqual([r.startedAt, r.trigger, r.handoff], [1799 * S, "click", true]);
  assert.deepEqual([sim.p.view().outageStartedAt, sim.p.view().stable], [null, true]);
});

test("handoff: the same click when the stop comes before stability is not offered: no wake, and the stop drops it", () => {
  const { sim, round: a } = outstandingAfter(81);
  sim.t = 1771 * S;
  assert.equal(sim.p.install(a.id), true);
  sim.t = 1796 * S;
  sim.p.click();
  sim.p.fail(begun(sim).id);
  sim.p.click();
  assert.deepEqual([sim.p.view().eligibleAt, sim.p.view().wakeAt], [null, null], "1806 s is past the stop and A is not stable until 1801 s");
  assert.equal(atWake(sim), null);
  sim.t = 1801 * S;
  assert.deepEqual([sim.p.view().stable, sim.p.view().outageStartedAt], [true, null]);
  assert.deepEqual(sim.p.begin(), { ok: false, why: "nothing_wanted" });
});

test("handoff: a click whose fast floor lands after the old window's end is still offered when stability ends the outage first", () => {
  const { sim, round: a } = outstandingAfter(81);
  sim.t = 1769 * S;
  assert.equal(sim.p.install(a.id), true);
  sim.t = 1798_500;
  sim.p.click();
  sim.p.fail(begun(sim).id);
  sim.p.click();
  assert.deepEqual([sim.p.view().eligibleAt, sim.p.view().wakeAt], [1800_500, 1800_500], "2 s after the last start; the window that would have ended at 1800 s ended with the outage at 1799 s");
  const r = atWake(sim);
  assert.ok(r);
  assert.deepEqual([r.startedAt, r.trigger, sim.p.view().windowEndsAt, sim.p.view().pauses], [1800_500, "click", null, 0]);
});

test("handoff: an admission request the slow tier holds to 58 s is offered at 33 s, the fast floor, because the connection is stable at 30 s; a busy hold still applies", () => {
  for (const busy of [false, true]) {
    const sim = new Sim(2);
    sim.p.join();
    const a = begun(sim);
    sim.p.dial(a.id, 0);
    sim.p.answer(a.id, "refused");
    sim.p.dial(a.id, 1);
    assert.equal(sim.p.install(a.id), true);
    sim.t = 28 * S;
    sim.p.click();
    const b = begun(sim);
    if (busy) sim.p.answer(b.id, "busy");
    sim.p.fail(b.id);
    sim.p.request("admission");
    const v = sim.p.view();
    assert.deepEqual([v.state, v.tier, v.stable], ["connected", "slow", false]);
    // Busy at 28 s holds to 33 s as well: the same instant.
    const at = 33 * S;
    assert.deepEqual([v.eligibleAt, v.wakeAt, v.holdUntil], [at, at, busy ? at : null], "not 58 s");
    sim.t = 29 * S;
    assert.deepEqual(sim.p.begin(), { ok: false, why: "not_before", at });
    const r = atWake(sim);
    assert.ok(r);
    assert.deepEqual([r.startedAt, r.trigger, r.automatic, r.handoff], [at, "hint", true, true]);
  }
  // The hold outlasts both stability and the floor.
  const sim = new Sim();
  sim.p.join();
  const a = begun(sim);
  sim.p.answer(a.id, "refused");
  sim.p.install(a.id);
  sim.t = 25 * S;
  sim.p.click();
  const b = begun(sim);
  sim.t = 29 * S;
  sim.p.answer(b.id, "busy");
  sim.p.fail(b.id);
  sim.p.request("admission");
  assert.deepEqual([sim.p.view().eligibleAt, sim.p.view().holdUntil], [34 * S, 34 * S], "stable at 30 s, the floor at 30 s, the hold to 34 s");
});

// ---- a handoff round cancelled after the connection ended (review P1) ----

test("handoff: A ends while B is pending and B is then cancelled: the retry A's loss armed is dropped and the next round waits for the hint floor from B's start, 60 s slow and 10 s fast; A's charge, the refusal and a busy hold stay", () => {
  // Stable A, B refused by the first relay: the outage A's loss opens is slow.
  const s1 = new Sim(2);
  s1.p.join();
  const a1 = begun(s1);
  s1.p.install(a1.id);
  s1.t = 30 * S;
  s1.p.click();
  const b1 = begun(s1);
  s1.p.dial(b1.id, 0);
  s1.p.answer(b1.id, "refused");
  s1.p.dial(b1.id, 1);
  s1.t = 30_001;
  assert.equal(s1.p.lost(a1.id, "lost"), true);
  assert.equal(s1.p.abandon(b1.id), true);
  let v = s1.p.view();
  assert.deepEqual([v.state, v.tier, v.failures, v.outageStartedAt], ["waiting", "slow", 0, 30_001]);
  assert.equal(v.eligibleAt, 60 * S, "not 32 s: B was this outage's first round, and cancelling it is not a retry");
  s1.t = 60 * S - 1;
  assert.deepEqual(s1.p.begin(), { ok: false, why: "not_before", at: 60 * S });
  s1.t = 60 * S;
  assert.equal(begun(s1).trigger, "hint");

  // A not yet stable: its loss is a charge, which stays; its timer does not.
  for (const cause of ["lost", "busy"] as const) {
    const s2 = new Sim();
    s2.p.join();
    const a2 = begun(s2);
    s2.p.install(a2.id);
    s2.t = 5 * S;
    s2.p.request("admission");
    const b2 = begun(s2);
    assert.deepEqual([b2.handoff, b2.trigger], [true, "hint"]);
    s2.t = 5_001;
    assert.equal(s2.p.lost(a2.id, cause), true);
    assert.equal(s2.p.view().failures, 1);
    assert.equal(s2.p.abandon(b2.id), true);
    v = s2.p.view();
    const at = cause === "busy" ? 10_001 : 10 * S;
    assert.deepEqual([v.state, v.tier, v.failures, v.eligibleAt, v.holdUntil], ["waiting", "fast", 1, at, cause === "busy" ? 10_001 : null], `${cause}: not 7 s`);
    s2.t = at - 1;
    assert.equal(s2.p.begin().ok, false, cause);
    s2.t = at;
    assert.equal(begun(s2).trigger, "hint", cause);
  }
});

// ---- the budget (review P2, adopted): per call, across outages, windows and handoffs ----

/** The reviewer's trace: each outage, 26 rounds fail at once, the 27th installs, stays exactly 30 s and is lost. */
function holdsThirtySeconds(sim: Sim, until: number, onStart?: (r: Round) => void): { outages: number } {
  const out = { outages: 1 };
  let n = 0;
  sim.p.join();
  sim.every(S, () => sim.p.request("online"));
  sim.run(until, (r) => {
    onStart?.(r);
    if (++n < 27) return void sim.p.fail(r.id);
    n = 0;
    sim.p.install(r.id);
    sim.after(30 * S, () => (out.outages++, assert.equal(sim.p.lost(r.id, "lost"), true)));
  });
  return out;
}
/** That trace stopped right after its 28th round, the first of the second outage, has failed: 147 s, no token. */
function drained(): Sim {
  const sim = new Sim();
  try {
    holdsThirtySeconds(sim, STOP, (r) => {
      if (r.id < 28) return;
      sim.p.fail(r.id);
      throw new Stop();
    });
  } catch (e) {
    if (!(e instanceof Stop)) throw e;
  }
  assert.deepEqual([sim.t, sim.p.view().state, sim.p.view().budget.tokens], [147 * S, "waiting", 0]);
  return sim;
}

test("budget: P4's schedule never waits for a token: the same 83 times, at least 1.9 tokens before every start from the 27th on, and the view never says the budget is limiting", () => {
  const sim = new Sim();
  sim.p.join();
  const tokensAfter: number[] = [];
  sim.every(S, () => {
    sim.p.request("online");
    assert.equal(sim.p.view().budget.limiting, false, `at ${sim.t}`);
  });
  sim.run(STOP + 1, (r) => {
    const b = sim.p.view().budget;
    tokensAfter.push(b.tokens);
    // Before the k-th start at t the credit is 24 + t / 30 s - (k - 1) tokens.
    const before = BUDGET_TOKENS + r.startedAt / BUDGET_REFILL_MS - (r.id - 1);
    assert.equal(b.tokens, Math.floor(before - 1), `round ${r.id}`);
    if (r.id >= 27) assert.ok(before >= 1.9 - 1e-9 && before < 2, `round ${r.id}: ${before} tokens`);
    sim.p.fail(r.id);
  });
  assert.deepEqual(sim.seconds, CANONICAL);
  assert.deepEqual(tokensAfter.slice(0, 6), [23, 22, 21, 20, 19, 18]);
  assert.equal(tokensAfter.at(-1), 0);
  assert.deepEqual([BUDGET_TOKENS, BUDGET_REFILL_MS], [24, 30_000]);
});

test("budget: a relay that holds each connection 30 s and then fails 26 rounds, 334 rounds per half hour by the table alone, gets 83: the first 27 as before, then one per token", () => {
  const sim = new Sim();
  const { outages } = holdsThirtySeconds(sim, STOP);
  assert.equal(sim.starts.length, AUTOMATIC_ROUNDS_PER_HALF_HOUR_MAX);
  assert.equal(sim.starts.length, 83);
  assert.deepEqual(sim.seconds, [...CANONICAL.slice(0, 27), 147, ...range(150, 1770, 30)]);
  assert.ok(sim.starts.every((r) => r.automatic));
  assert.equal(outages, 4, "three connections were stable and lost: the outages still end and begin as P3 says");
  assert.equal(sim.p.view().counts.clickRounds, 0);
});

test("budget: the view says when the budget is what holds the next round, and when the next token comes; without one the first round after a stable loss waits too, at most 30 s", () => {
  const sim = drained();
  let v = sim.p.view();
  // The timer of the outage's first charge is due at 149 s (2 s after the last start); the token at 150 s.
  assert.deepEqual([v.eligibleAt, v.wakeAt, v.budget], [150 * S, 150 * S, { tokens: 0, nextTokenAt: 150 * S, limiting: true }]);
  sim.t = 149 * S;
  assert.deepEqual(sim.p.begin(), { ok: false, why: "not_before", at: 150 * S });
  sim.t = 150 * S;
  const r = begun(sim);
  assert.deepEqual([r.trigger, r.automatic], ["timer", true]);
  // It installs and is stable; lost at 180 s the token of 180 s is there: "at once" holds.
  sim.p.install(r.id);
  sim.t = 180 * S;
  sim.p.lost(r.id, "lost");
  v = sim.p.view();
  assert.deepEqual([v.failures, v.eligibleAt, v.budget.limiting], [0, 180 * S, false]);
  const first = begun(sim);
  assert.equal(first.trigger, "loss");
  // Installed again and lost 31 s later, 1 s after its token was spent on a handoff: the first round waits for the next.
  sim.p.install(first.id);
  sim.t = 210 * S;
  sim.p.request("admission");
  const h = begun(sim);
  assert.deepEqual([h.handoff, h.automatic], [true, true]);
  sim.p.fail(h.id);
  sim.t = 211 * S;
  sim.p.lost(first.id, "lost");
  v = sim.p.view();
  assert.deepEqual([v.state, v.failures, v.eligibleAt, v.budget], ["waiting", 0, 240 * S, { tokens: 0, nextTokenAt: 240 * S, limiting: true }], "not 212 s");
});

test("budget: a Reconnect click starts a round at its own floor when no token is left, is counted apart and spends nothing; the busy hold still applies; the next automatic round still waits", () => {
  const sim = drained();
  sim.p.click();
  let v = sim.p.view();
  assert.deepEqual([v.eligibleAt, v.budget.limiting, v.budget.tokens], [149 * S, false, 0], "the click floor, 2 s after the last start; the token would be 150 s");
  sim.t = 149 * S;
  const r = begun(sim);
  assert.deepEqual([r.trigger, r.automatic], ["click", false]);
  v = sim.p.view();
  assert.deepEqual([v.counts.clickRounds, v.counts.window.clickRounds, v.budget.tokens, v.budget.nextTokenAt], [1, 1, 0, 150 * S], "nothing was spent");
  sim.p.answer(r.id, "busy");
  sim.p.fail(r.id);
  sim.p.click();
  v = sim.p.view();
  assert.deepEqual([v.eligibleAt, v.holdUntil], [154 * S, 154 * S], "a click does not lower the hold");
  sim.t = 154 * S;
  const again = begun(sim);
  // The timer was due at 154 s too and a token came at 150 s: this one is automatic and spends it.
  assert.deepEqual([again.trigger, again.automatic, sim.p.view().budget.tokens], ["timer", true, 0]);
  sim.p.fail(again.id);
  v = sim.p.view();
  assert.deepEqual([v.eligibleAt, v.budget.nextTokenAt, v.budget.limiting], [180 * S, 180 * S, true]);
});

test("budget: requests for an automatic handoff every second on a healthy call, 360 rounds per half hour at the hint floor alone, get 83; the credit is never more than 24 however long the call was quiet", () => {
  const sim = new Sim();
  sim.p.join();
  const a = begun(sim);
  sim.p.install(a.id);
  const from = 10_000 * S;
  sim.t = from;
  assert.deepEqual(sim.p.view().budget, { tokens: 24, nextTokenAt: null, limiting: false });
  sim.starts.length = 0;
  sim.every(S, () => sim.p.request("admission"), from);
  sim.run(from + STOP, failAtOnce(sim));
  assert.equal(sim.starts.length, 83);
  assert.ok(sim.starts.every((r) => r.automatic && r.handoff));
  // 28 at the 5 s floor, then the k-th waits for 30 s × (k - 24).
  assert.deepEqual(sim.starts.map((r) => (r.startedAt - from) / S), [...range(0, 135, 5), ...range(150, 1770, 30)]);
  assert.equal(sim.p.view().state, "connected", "A was never touched");
});

test("budget: over 24 hours of that relay no half-open half hour holds more than 83 automatic rounds, and the day holds exactly the bound, 2 903", () => {
  const DAY = 86_400 * S;
  const sim = new Sim();
  holdsThirtySeconds(sim, DAY);
  const at = sim.starts.map((r) => r.startedAt);
  assert.ok(sim.starts.every((r) => r.automatic));
  assert.equal(at.length, AUTOMATIC_ROUNDS_PER_DAY_MAX);
  assert.equal(AUTOMATIC_ROUNDS_PER_DAY_MAX, BUDGET_TOKENS + Math.floor((DAY - 1) / BUDGET_REFILL_MS));
  assert.equal(AUTOMATIC_ROUNDS_PER_HALF_HOUR_MAX, BUDGET_TOKENS + Math.floor((STOP - 1) / BUDGET_REFILL_MS));
  let most = 0;
  for (let i = 0, lo = 0; i < at.length; i++) {
    while (at[i] - at[lo] >= STOP) lo++;
    most = Math.max(most, i - lo + 1);
  }
  assert.equal(most, 83, "the first half hour; every later one holds 60 or 61");
  assert.equal(sim.p.view().pauses, 0, "no outage of this trace reaches its stop");
});

// ---- clock readings (review P2) ----

test("P1 a clock reading that is not a number, or is beyond CLOCK_MAX_MS, is ignored: a numeric string is no wake, and 2**66, where adding a floor changes nothing, cannot start a second round", () => {
  const sim = failed(6);
  sim.t = 13 * S;
  assert.equal(sim.p.view().eligibleAt, 19.5 * S);
  for (const t of ["20000", "1e9", null, undefined, {}, [25_000], true, 2 ** 66, Number.MAX_VALUE, CLOCK_MAX_MS + 1, Number.MAX_SAFE_INTEGER] as unknown[]) {
    sim.t = t as number;
    assert.deepEqual(sim.p.begin(), { ok: false, why: "not_before", at: 19.5 * S }, `clock ${String(t)}`);
    assert.equal(sim.p.view().counts.rounds, 6);
  }
  // The reviewer's trace: 229 automatic rounds at the one instant 2**66.
  const big = new Sim();
  big.t = 2 ** 66;
  big.p.join();
  for (let i = 0; i < 300; i++) {
    const b = big.p.begin();
    if (b.ok) big.p.fail(b.round.id);
    big.p.request("online");
  }
  assert.equal(big.p.view().counts.rounds, 1, "time did not move, so no floor was passed");
  // The largest accepted reading: every time made from it is still an exact integer.
  const edge = new Sim();
  edge.t = CLOCK_MAX_MS;
  edge.p.join();
  const r = begun(edge);
  assert.equal(r.startedAt, CLOCK_MAX_MS);
  edge.p.fail(r.id);
  const v = edge.p.view();
  assert.deepEqual([v.windowEndsAt, v.eligibleAt], [Number.MAX_SAFE_INTEGER, CLOCK_MAX_MS + 2000]);
  assert.ok(Number.isSafeInteger(v.windowEndsAt) && Number.isSafeInteger(v.eligibleAt));
});

test("T11 a transport constructed after Leave is still counted, as unaccounted", () => {
  const sim = new Sim(2);
  sim.p.join();
  const r = begun(sim);
  sim.p.dial(r.id, 0);
  sim.p.opened(r.id, 0);
  sim.p.close();
  sim.p.opened(r.id, 0);
  sim.p.opened(r.id, 1);
  assert.deepEqual([sim.p.view().counts.opens, sim.p.view().counts.unaccountedOpens], [3, 2], "the adapter's hedge can fire after the page left; it is not hidden");
});
