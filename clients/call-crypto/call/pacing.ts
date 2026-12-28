// SPDX-License-Identifier: AGPL-3.0-or-later
// Retry pacing for automatic reconnect (reconnect r3 §4.8 P1–P5, gate F2; commit S1).
//
// Pure: no timer, no I/O, no import. The owner (the supervisor of S6) injects a monotonic clock in
// milliseconds and a jitter function, reports what happened, and asks when a round may start. Nothing
// here is reachable from the page yet.
//
// One round at a time. A round is one pass over the configured relays in order; `begin()` is the only
// way to start one and it refuses while another is outstanding or before the earliest permitted time.
// That time is never stored: it is derived, at every call, from the last round's start, the last
// charge, the jitter drawn with it, and which triggers asked since. So a hint or a click can add a
// candidate to a minimum and nothing else: it cannot lower a floor, the tier or the failure count
// (P1), and the tier that applies is the one in force at the instant the round would start.
//
//   Trigger          fast tier                                        slow tier          after busy
//   timer            max(2 s since the last start,                    j × 60 s after     5 s from
//                        j × min(15 s, 0.5 s × 2ⁿ) after the charge)  the charge         the reply
//   hint             5 s since the last start                         30 s               "
//   Reconnect click  2 s since the last start                         10 s               "
//
// A CHARGE is a round that failed with no connection current, or a connection lost before it had
// been installed for 30 s, the stop notwithstanding: a loss after the stop is counted and schedules
// nothing. `n` is the number of earlier charges in the outage: 0 for the first delay.
// The slow tier holds from 120 s into the outage (a round that would start at exactly 120 s is slow),
// or at once on `refused` or `incompatible`, and ends only with the outage. An outage begins at Join
// or at a loss and ends when a connection has been installed for 30 s (at exactly 30 s it is stable).
//
// The automatic stop (P5): 30 minutes after the outage began, or after the last explicit restart, no
// round starts, the outstanding round is cancelled and a late install is refused. The window is
// half-open: an install at 1 799 999 ms is kept, at 1 800 000 ms refused. A connection that is
// installed at that instant is kept; this module never asks for a connection to be dropped. If it is
// then lost before it is stable, the state is `paused` at once. Every call applies the passage of
// time first, so a timer that slept changes nothing. Only a click, or the tab becoming visible while
// paused, starts a new window; the first round of that window still obeys its floor. When the stop
// and a connection's 30 s fall on the same millisecond the stop is applied first: the pending round
// is cancelled, the connection is kept, and the outage then ends as stable.
//
// THE PAUSE STEP. Each time the stop leaves the page without a connection, `pauses` grows by one and
// `pauseUnhandled` is set, and no round begins until the owner calls `pauseHandled()`. That holds
// when the call that found the stop was itself the click or the `visible` that starts the new
// window, where the state goes straight to `waiting` and `paused` is never seen. The owner releases
// what a pause releases (P5, M6) when it sees the flag, then acknowledges; it fences anything it
// awaits across a wake on `pauses`.
//
// THE BUDGET, per call and across outages, windows and handoffs: 24 tokens at the start, one more
// every 30 s up to 24, one spent by every automatic start. With none left an automatic round waits
// for the next token on top of its floor, at most 30 s. A round a click advanced spends nothing and
// keeps its own floors and the busy hold. The schedule of P4 never runs out: before its k-th start
// at t the credit is 24 + t / 30 s - (k - 1), at least 1.9 from the 27th on.
//
// Times are whole milliseconds. A clock reading is rounded down and a jittered delay up, so a round is
// never early and `t - start >= floor` is exact arithmetic in clock ticks; in real time a gap can be
// short by less than 1 ms. A reading that is not a number, is below the latest one, or is above
// CLOCK_MAX_MS is ignored: the clock is expected to be a monotonic count from zero or above, such as
// performance.now(), and every sum made from an accepted reading is an exact integer.
//
// What can be proved (the tests drive each; `pacing.mutants.test.mjs` shows each test can fail):
//   - any two rounds start at least 2 s apart, and none starts inside a busy hold;
//   - at most AUTOMATIC_ROUNDS_PER_WINDOW_MAX (83) rounds start without a click in one window, for
//     any order of failures, flaps, hints, clicks and wake-ups and any jitter, because every charge
//     has its own exponent: the gaps before automatic rounds dominate 2, 2, 2, 2, 4, 5, 5, … s for
//     120 s and 30 s afterwards. Counting clicks, at most ROUNDS_PER_WINDOW_MAX (228);
//   - in ANY half-open interval of L ms of one call, whatever ends or restarts in it, at most
//     24 + floor((L - 1) / 30 000) rounds start without a click: the credit before the last of them
//     was at least one token, it was at most 24 when the interval began, and it grew by less than
//     L / 30 000. That is AUTOMATIC_ROUNDS_PER_HALF_HOUR_MAX (83) and AUTOMATIC_ROUNDS_PER_DAY_MAX
//     (2 903);
//   - a round makes at most one port call per configured address, in order, so port calls are at
//     most rounds × addresses. Transport constructors are reported by the adapter and counted apart;
//     more than OPENS_PER_DIAL_MAX for one port call is counted as unaccounted, never dropped.
// Not bounded by the budget: rounds a click advanced. Each needs a click of its own that no round
// was outstanding for, 2 s after the last start (10 s on the slow tier): 228 with the automatic ones
// in one window, and never more than one round per 2 s.

export const MIN_ROUND_GAP_MS = 2_000;
export const RETRY_BASE_MS = 500;
export const RETRY_MAX_MS = 15_000;
export const SLOW_RETRY_MS = 60_000;
export const SLOW_AFTER_MS = 120_000;
export const STABLE_MS = 30_000;
export const BUSY_HOLD_MS = 5_000;
export const AUTO_STOP_MS = 1_800_000;
export const HINT_FLOOR_MS = { fast: 5_000, slow: 30_000 } as const;
export const CLICK_FLOOR_MS = { fast: 2_000, slow: 10_000 } as const;
export const JITTER_MIN = 0.5;
export const JITTER_MAX = 1;
/** Equal to RELAYS_MAX of relay-config.ts (asserted by the tests; this file imports nothing). */
export const ADDRESSES_MAX = 4;
/** The pin may start one second transport per address when the first has not opened in time. */
export const OPENS_PER_DIAL_MAX = 2;
export const AUTOMATIC_ROUNDS_PER_WINDOW_MAX = 83;
export const ROUNDS_PER_WINDOW_MAX = 228;
/** The budget: tokens at the start and at most, and the time one takes to come back. */
export const BUDGET_TOKENS = 24;
export const BUDGET_REFILL_MS = 30_000;
/** Automatic rounds in any half-open 30 minutes, and any 24 hours, of one call: 24 + floor((L - 1) / 30 000). */
export const AUTOMATIC_ROUNDS_PER_HALF_HOUR_MAX = 83;
export const AUTOMATIC_ROUNDS_PER_DAY_MAX = 2_903;
/** The largest clock reading accepted. Every time computed from one is then an exact integer. */
export const CLOCK_MAX_MS = Number.MAX_SAFE_INTEGER - AUTO_STOP_MS;

/** Why a dial failed or a connection ended (§4.2). Only `busy`, `refused` and `incompatible` change pacing. */
export type Cause = "lost" | "refused" | "expired" | "busy" | "incompatible";
export type Hint = "online" | "visible" | "admission";
export type Tier = "fast" | "slow";
/** What let a round start. `join` and `loss` are the first round of an outage. Only `click` is not automatic. */
export type Trigger = "join" | "loss" | "timer" | "hint" | "click";
export type PacingState = "new" | "dialing" | "waiting" | "connected" | "handoff" | "paused" | "closed";

export interface Round {
  /** Never reused. Also the identity of the connection this round installs. */
  readonly id: number;
  readonly startedAt: number;
  readonly trigger: Trigger;
  readonly automatic: boolean;
  /** Started while a connection was current (§4.4). */
  readonly handoff: boolean;
}

export type Begin =
  | { readonly ok: true; readonly round: Round }
  | { readonly ok: false; readonly why: "closed" | "not_joined" | "paused" | "pause_unhandled" | "round_outstanding" | "nothing_wanted" }
  | { readonly ok: false; readonly why: "not_before"; readonly at: number };

export interface PacingCounts {
  /** Round ids issued. */
  readonly rounds: number;
  readonly automaticRounds: number;
  /** Rounds that started earlier than they would have without a click. */
  readonly clickRounds: number;
  /** Port calls, per address index. */
  readonly portCalls: readonly number[];
  /** Transport constructors the adapter reported. */
  readonly opens: number;
  /** Of those: for a round that is not outstanding, an address it did not dial, or beyond the hedge. */
  readonly unaccountedOpens: number;
  /** Rounds started in the current window of the open outage; zeros when no outage is open. */
  readonly window: { readonly automaticRounds: number; readonly clickRounds: number };
}

export interface PacingBudget {
  /** Whole automatic starts the call can pay for now, 0 to BUDGET_TOKENS. */
  readonly tokens: number;
  /** When the next automatic start is paid for; null while one is paid for now. */
  readonly nextTokenAt: number | null;
  /**
   * A round is wanted and the budget is what holds it: with a token it would start sooner, or in
   * this window at all. The page says that automatic retries are being spaced out; a Reconnect
   * click is not held by the budget.
   */
  readonly limiting: boolean;
}

export interface PacingView {
  readonly state: PacingState;
  /** A connection is installed and has been for STABLE_MS. */
  readonly stable: boolean;
  readonly tier: Tier;
  /** Charges in the open outage. */
  readonly failures: number;
  readonly outageStartedAt: number | null;
  readonly windowEndsAt: number | null;
  /** The stop passed while a connection was installed. It is kept; its loss before stability pauses. */
  readonly windowExpired: boolean;
  readonly round: Round | null;
  /** The end of a busy hold that is still ahead. */
  readonly holdUntil: number | null;
  /**
   * The earliest time the next round may start; null when none is wanted, or the stop comes first.
   * It allows for what time alone will change by then: the slow tier, the next token, and a
   * connection becoming stable, which ends the outage and its slow floors.
   */
  readonly eligibleAt: number | null;
  /** When the owner must call again if nothing else happens: `eligibleAt`, or the stop. */
  readonly wakeAt: number | null;
  /** Times the stop left the page without a connection, in this call. Never reset. */
  readonly pauses: number;
  /** One of those has not been acknowledged with `pauseHandled()`: no round begins until it is. */
  readonly pauseUnhandled: boolean;
  readonly budget: PacingBudget;
  readonly counts: PacingCounts;
}

interface Outage {
  startedAt: number;
  windowEndsAt: number;
  slow: boolean;
  failures: number;
  /** The stop has been applied to this window. */
  cut: boolean;
  paused: boolean;
  automatic: number;
  click: number;
}
type Retry = { first: "join" | "loss"; from: number } | { first: null; from: number; j: number; exp: number };
interface Live {
  round: Round;
  slow: boolean;
  lastAddress: number;
  opens: number[];
}

export class Pacing {
  readonly #clock: () => number;
  readonly #jitter: () => number;
  readonly #addresses: number;
  #now = 0;
  #joined = false;
  #closed = false;
  #seq = 0;
  #outage: Outage | null = null;
  #conn: { id: number; installedAt: number } | null = null;
  #live: Live | null = null;
  #lastStart = -Infinity;
  #retry: Retry | null = null;
  #want = { hint: false, click: false };
  /** The connection whose loss was given without a cause, until one is or another is installed. */
  #unexplained: number | null = null;
  #holdUntil = -Infinity;
  /** The budget, in milliseconds of refill: BUDGET_REFILL_MS is one token. */
  #credit = BUDGET_TOKENS * BUDGET_REFILL_MS;
  #pauses = 0;
  #pauseOwed = false;
  #rounds = 0;
  #automatic = 0;
  #click = 0;
  #portCalls: number[];
  #opens = 0;
  #unaccounted = 0;

  constructor(o: { now: () => number; jitter: () => number; addresses?: number }) {
    const addresses = o.addresses ?? 1;
    if (!Number.isInteger(addresses) || addresses < 1 || addresses > ADDRESSES_MAX) throw new RangeError("addresses");
    this.#clock = o.now;
    this.#jitter = o.jitter;
    this.#addresses = addresses;
    this.#portCalls = new Array<number>(addresses).fill(0);
  }

  /** Join: an outage begins now and its first round may start at once. Once. */
  join(): boolean {
    const now = this.#advance();
    if (this.#closed || this.#joined) return false;
    this.#joined = true;
    this.#outage = this.#open(now);
    this.#retry = { first: "join", from: now };
    return true;
  }

  /**
   * `online`, the tab becoming visible, or a changed admission. With no connection it moves the next
   * round down to the hint floor. While a round is outstanding it does nothing. While paused only
   * `visible` acts: it starts a new window. With a connection only `admission` acts: it asks for a
   * handoff round (§4.4), which the owner requests when one is due and not on every change.
   * If this call is the first after the stop passed, the stop is applied first and `visible` then
   * starts the new window at once: read `pauseUnhandled` afterwards, `paused` was never shown.
   */
  request(hint: Hint): void {
    const now = this.#advance();
    if (this.#closed || !this.#joined || this.#live !== null) return;
    const o = this.#outage;
    if (this.#conn !== null) {
      if (hint === "admission" && !(o !== null && o.cut)) this.#want.hint = true;
      return;
    }
    if (o === null) return;
    if (o.paused) {
      if (hint !== "visible") return;
      this.#restart(o, now);
    }
    this.#want.hint = true;
  }

  /**
   * The Reconnect button. With no connection it moves the next round down to the click floor; with
   * one it asks for a handoff round. After the stop it starts a new window, also when this call is
   * the one that finds the stop: read `pauseUnhandled` afterwards. While a round is outstanding it
   * does nothing: the click folds into that round.
   */
  click(): void {
    const now = this.#advance();
    if (this.#closed || !this.#joined || this.#live !== null) return;
    const o = this.#outage;
    if (o !== null && o.cut) this.#restart(o, now);
    this.#want.click = true;
  }

  /** Start a round now, if one may start. The owner checks its admission first (§4.9 A1). */
  begin(): Begin {
    const now = this.#advance();
    if (this.#closed) return { ok: false, why: "closed" };
    if (!this.#joined) return { ok: false, why: "not_joined" };
    if (this.#live !== null) return { ok: false, why: "round_outstanding" };
    const o = this.#outage;
    if (o !== null && o.paused) return { ok: false, why: "paused" };
    if (this.#pauseOwed) return { ok: false, why: "pause_unhandled" };
    const at = this.#earliest(now, this.#want.hint, this.#want.click, true);
    if (at === Infinity) return { ok: false, why: "nothing_wanted" };
    if (at > now) return { ok: false, why: "not_before", at };
    // Automatic if the timer or a hint permits it now, which includes a token being there.
    let trigger: Trigger;
    const r = this.#retry;
    if (this.#earliest(now, false, false, true) <= now) trigger = r !== null && r.first !== null ? r.first : "timer";
    else if (this.#want.hint && this.#earliest(now, true, false, true) <= now) trigger = "hint";
    else trigger = "click";
    const automatic = trigger !== "click";
    const round: Round = Object.freeze({ id: ++this.#seq, startedAt: now, trigger, automatic, handoff: this.#conn !== null });
    this.#live = { round, slow: false, lastAddress: -1, opens: [] };
    this.#lastStart = now;
    this.#retry = null;
    this.#want = { hint: false, click: false };
    this.#rounds++;
    if (automatic) this.#automatic++;
    else this.#click++;
    if (automatic) this.#credit -= BUDGET_REFILL_MS;
    if (o !== null) {
      if (automatic) o.automatic++;
      else o.click++;
    }
    return { ok: true, round };
  }

  /** True while `round` is the outstanding round. False once it ended, or the stop cancelled it. */
  current(round: number): boolean {
    this.#advance();
    return this.#live !== null && this.#live.round.id === round;
  }

  /** A port call for `address` (an index into the configured relays). False: the owner must not dial. */
  dial(round: number, address: number): boolean {
    this.#advance();
    const l = this.#live;
    if (l === null || l.round.id !== round) return false;
    if (!Number.isInteger(address) || address <= l.lastAddress || address >= this.#addresses) return false;
    l.lastAddress = address;
    l.opens[address] = 0;
    this.#portCalls[address]++;
    return true;
  }

  /** A transport was constructed for that port call. Always counted. */
  opened(round: number, address: number): void {
    this.#advance();
    this.#opens++;
    const l = this.#live;
    const n = l !== null && l.round.id === round ? l.opens[address] : undefined;
    if (l === null || n === undefined || n >= OPENS_PER_DIAL_MAX) this.#unaccounted++;
    else l.opens[address] = n + 1;
  }

  /** A relay of the outstanding round answered with a failure, now. */
  answer(round: number, cause: Cause): boolean {
    const now = this.#advance();
    const l = this.#live;
    if (l === null || l.round.id !== round) return false;
    if (cause === "busy") this.#hold(now);
    if (cause === "refused" || cause === "incompatible") {
      l.slow = true;
      if (this.#outage !== null) this.#outage.slow = true;
    }
    return true;
  }

  /** The outstanding round ended and installed nothing. Charged unless a connection is current. */
  fail(round: number): boolean {
    const now = this.#advance();
    const l = this.#live;
    if (l === null || l.round.id !== round) return false;
    this.#live = null;
    const o = this.#outage;
    if (o !== null && this.#conn === null) {
      if (l.slow) o.slow = true;
      this.#charge(o, now);
    }
    return true;
  }

  /**
   * The owner cancelled the outstanding round itself (§4.2 D4). Not charged. With no connection,
   * whatever retry was pending is dropped and the next round is armed at the hint floor, 5 s or 30 s
   * after the cancelled round started: never sooner than a hint would have made it, though that can
   * be sooner than a long timer. A retry is pending here only when the connection ended while this
   * round was a handoff; its charge, a refusal and a busy hold all stay.
   */
  abandon(round: number): boolean {
    this.#advance();
    const l = this.#live;
    if (l === null || l.round.id !== round) return false;
    this.#live = null;
    if (this.#outage !== null && this.#conn === null) {
      this.#retry = null;
      this.#want.hint = true;
    }
    return true;
  }

  /**
   * The outstanding round's connection becomes the current one, now. False when the round is not
   * outstanding, which includes a round the stop cancelled: the owner discards the candidate.
   */
  install(round: number): boolean {
    const now = this.#advance();
    const l = this.#live;
    if (l === null || l.round.id !== round) return false;
    this.#live = null;
    this.#conn = { id: round, installedAt: now };
    this.#retry = null;
    this.#want = { hint: false, click: false };
    this.#unexplained = null;
    return true;
  }

  /**
   * The connection installed by `round` ended, now. False for any other, such as one already replaced.
   * Called at the instant the connection is known to be gone, whether or not it is known why: from
   * here it gathers no stability, and an outstanding round is the outage's. Without a cause it is an
   * ordinary loss until `explain` says otherwise.
   */
  lost(round: number, cause?: Cause): boolean {
    const now = this.#advance();
    const c = this.#conn;
    if (this.#closed || c === null || c.id !== round) return false;
    const stable = now - c.installedAt >= STABLE_MS;
    this.#conn = null;
    let o = this.#outage;
    if (o === null) {
      o = this.#outage = this.#open(now);
      if (stable) this.#retry = { first: "loss", from: now };
      else this.#charge(o, now);
    } else if (o.cut) {
      // After the stop: counted (P3), and nothing is scheduled (P5).
      o.failures++;
      this.#pause(o);
      this.#live = null;
      this.#retry = null;
      this.#want = { hint: false, click: false };
    } else {
      this.#charge(o, now);
    }
    if (cause === "busy") this.#hold(now);
    if (cause === "refused" || cause === "incompatible" || (this.#live !== null && this.#live.slow)) o.slow = true;
    if (cause === undefined) this.#unexplained = round;
    return true;
  }

  /**
   * Why the connection of `round` ended, when `lost` was called for it without a cause. Once, and
   * not after another connection was installed. It charges nothing and schedules nothing: it can
   * only put the outage on the slow tier, or hold the next round for 5 s from this reply.
   */
  explain(round: number, cause: Cause): boolean {
    const now = this.#advance();
    const o = this.#outage;
    if (o === null || this.#unexplained !== round) return false;
    this.#unexplained = null;
    if (cause === "busy") this.#hold(now);
    if (cause === "refused" || cause === "incompatible") o.slow = true;
    return true;
  }

  /** Leave or call end. Nothing starts afterwards; the counts stay readable. */
  close(): void {
    this.#advance();
    this.#closed = true;
    this.#outage = null;
    this.#conn = null;
    this.#live = null;
    this.#retry = null;
    this.#want = { hint: false, click: false };
    this.#pauseOwed = false;
  }

  /**
   * The owner has done what a pause requires: aborted the work of the window that ended and released
   * what P5 and M6 say is released. True when that was owed. Until then `begin()` refuses.
   */
  pauseHandled(): boolean {
    this.#advance();
    const owed = this.#pauseOwed;
    this.#pauseOwed = false;
    return owed;
  }

  view(): PacingView {
    const now = this.#advance();
    const o = this.#outage;
    const c = this.#conn;
    const l = this.#live;
    let state: PacingState;
    if (this.#closed) state = "closed";
    else if (!this.#joined) state = "new";
    else if (c !== null) state = l !== null ? "handoff" : "connected";
    else if (o !== null && o.paused) state = "paused";
    else state = l !== null ? "dialing" : "waiting";
    let eligibleAt: number | null = null;
    let wakeAt: number | null = null;
    let limiting = false;
    if (state === "waiting" || state === "connected") {
      eligibleAt = this.#offered(this.#earliest(now, this.#want.hint, this.#want.click, true));
      limiting = this.#offered(this.#earliest(now, this.#want.hint, this.#want.click, false)) !== eligibleAt;
      wakeAt = eligibleAt;
    }
    // The stop needs a wake of its own when it will be applied (the outage does not end first) and
    // has something to do: pause, or cancel a round.
    const stableAt = c !== null ? c.installedAt + STABLE_MS : Infinity;
    if (o !== null && !o.cut && o.windowEndsAt <= stableAt && (c === null || l !== null) && wakeAt === null) wakeAt = o.windowEndsAt;
    return Object.freeze({
      state,
      stable: c !== null && now - c.installedAt >= STABLE_MS,
      tier: o !== null && o.slow ? "slow" : "fast",
      failures: o !== null ? o.failures : 0,
      outageStartedAt: o !== null ? o.startedAt : null,
      windowEndsAt: o !== null ? o.windowEndsAt : null,
      windowExpired: o !== null && o.cut && !o.paused,
      round: l !== null ? l.round : null,
      holdUntil: this.#holdUntil > now ? this.#holdUntil : null,
      eligibleAt,
      wakeAt,
      pauses: this.#pauses,
      pauseUnhandled: this.#pauseOwed,
      budget: Object.freeze({
        tokens: Math.floor(this.#credit / BUDGET_REFILL_MS),
        nextTokenAt: this.#credit >= BUDGET_REFILL_MS ? null : now + (BUDGET_REFILL_MS - this.#credit),
        limiting,
      }),
      counts: Object.freeze({
        rounds: this.#rounds,
        automaticRounds: this.#automatic,
        clickRounds: this.#click,
        portCalls: Object.freeze([...this.#portCalls]),
        opens: this.#opens,
        unaccountedOpens: this.#unaccounted,
        window: Object.freeze({ automaticRounds: o !== null ? o.automatic : 0, clickRounds: o !== null ? o.click : 0 }),
      }),
    });
  }

  /**
   * Read the clock and apply what the passage of time alone decides, in the order it happened: the
   * stop, then stability, then the slow tier; the stop first when it and stability coincide. Whole
   * milliseconds, rounded down. A reading that steps back, is not a number (a numeric string is
   * not), or is above CLOCK_MAX_MS is held at the latest time seen.
   */
  #advance(): number {
    const raw: unknown = this.#clock();
    const read = typeof raw === "number" ? Math.floor(raw) : NaN;
    const now = read > this.#now && read <= CLOCK_MAX_MS ? read : this.#now;
    this.#credit = Math.min(BUDGET_TOKENS * BUDGET_REFILL_MS, this.#credit + (now - this.#now));
    this.#now = now;
    const o = this.#outage;
    if (o === null) return now;
    const stableAt = this.#conn !== null ? this.#conn.installedAt + STABLE_MS : Infinity;
    if (!o.cut && o.windowEndsAt <= now && o.windowEndsAt <= stableAt) {
      o.cut = true;
      this.#live = null;
      this.#retry = null;
      this.#want = { hint: false, click: false };
      if (this.#conn === null) this.#pause(o);
    }
    if (stableAt <= now) this.#outage = null;
    else if (!o.slow && now - o.startedAt >= SLOW_AFTER_MS) o.slow = true;
    return now;
  }

  #open(now: number): Outage {
    return { startedAt: now, windowEndsAt: now + AUTO_STOP_MS, slow: false, failures: 0, cut: false, paused: false, automatic: 0, click: 0 };
  }

  /** A new window in the same outage: the tier and the failure count are the outage's and stay. */
  #restart(o: Outage, now: number): void {
    o.cut = false;
    o.paused = false;
    o.windowEndsAt = now + AUTO_STOP_MS;
    o.automatic = 0;
    o.click = 0;
  }

  /** The stop found, or left, the page without a connection. The owner owes the pause step. */
  #pause(o: Outage): void {
    o.paused = true;
    this.#pauses++;
    this.#pauseOwed = true;
  }

  #charge(o: Outage, now: number): void {
    const drawn = this.#jitter();
    const j = drawn >= JITTER_MIN ? (drawn <= JITTER_MAX ? drawn : JITTER_MAX) : drawn < JITTER_MIN ? JITTER_MIN : JITTER_MAX;
    this.#retry = { first: null, from: now, j, exp: o.failures };
    o.failures++;
  }

  #hold(now: number): void {
    if (now + BUSY_HOLD_MS > this.#holdUntil) this.#holdUntil = now + BUSY_HOLD_MS;
  }

  #timerAt(tier: Tier): number {
    const r = this.#retry;
    if (r === null || this.#conn !== null) return Infinity;
    const gap = this.#lastStart + MIN_ROUND_GAP_MS;
    if (r.first !== null) return Math.max(gap, r.from);
    if (tier === "slow") return r.from + Math.ceil(r.j * SLOW_RETRY_MS);
    return Math.max(gap, r.from + Math.ceil(r.j * Math.min(RETRY_MAX_MS, RETRY_BASE_MS * 2 ** Math.min(r.exp, 30))));
  }

  /** `rationed`: an automatic round also waits for a token. A click-advanced one never does. */
  #at(tier: Tier, now: number, hint: boolean, click: boolean, rationed: boolean): number {
    let at = this.#timerAt(tier);
    if (hint) at = Math.min(at, this.#lastStart + HINT_FLOOR_MS[tier]);
    if (rationed) at = Math.max(at, now + Math.max(0, BUDGET_REFILL_MS - this.#credit));
    if (click) at = Math.min(at, this.#lastStart + CLICK_FLOOR_MS[tier]);
    return Math.max(at, this.#holdUntil, now);
  }

  /** The table of §4.8 for the outage as it is now, the tier being the one in force at the result. */
  #tabled(now: number, hint: boolean, click: boolean, rationed: boolean): number {
    const o = this.#outage;
    if (o !== null && o.slow) return this.#at("slow", now, hint, click, rationed);
    const fast = this.#at("fast", now, hint, click, rationed);
    if (o === null || fast < o.startedAt + SLOW_AFTER_MS) return fast;
    return this.#at("slow", now, hint, click, rationed);
  }

  /**
   * The earliest time at or after `now` a round may start; Infinity when nothing asks for one.
   * A connection that is not yet stable will be, if nothing else happens, and the outage is over
   * from that instant: a request that the outage's floors hold beyond it may start then, on the
   * fast floors, the busy hold and the budget still applying. Not when the stop comes first or at
   * the same instant: it drops the request.
   */
  #earliest(now: number, hint: boolean, click: boolean, rationed: boolean): number {
    const at = this.#tabled(now, hint, click, rationed);
    const o = this.#outage;
    const c = this.#conn;
    if (o === null || c === null) return at;
    const stableAt = c.installedAt + STABLE_MS;
    if (at >= stableAt && stableAt < o.windowEndsAt) return Math.max(stableAt, this.#at("fast", now, hint, click, rationed));
    return at;
  }

  /** `at` as the view offers it: null when nothing is wanted, or the stop is applied by then. */
  #offered(at: number): number | null {
    const o = this.#outage;
    if (at === Infinity) return null;
    if (o === null) return at;
    const stableAt = this.#conn !== null ? this.#conn.installedAt + STABLE_MS : Infinity;
    return o.windowEndsAt <= at && o.windowEndsAt <= stableAt ? null : at;
  }
}
