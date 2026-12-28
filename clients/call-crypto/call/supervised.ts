// SPDX-License-Identifier: AGPL-3.0-or-later
// Reconnect r3, step S6 (openspec/changes/add-call-e2ee/proposal-2026-12-27-reconnect-r3.md §4.3,
// §4.4, §4.9): the supervised core, part 1. It owns the attempts, says when a candidate is the
// connection, runs the loss step, and drives the readers. Nothing imports this module yet; today's
// page runs ./session.ts and is not changed. Importing it has no effect.
//
// Not here, and marked "S7" where they go: the publisher gate and the generations, sources and
// choices, the self reader and the guard, the handoff scheduled before an expiry, what `join()`
// settles with. Until then the core watches and publishes nothing.
//
// What decides what:
//   pacing.ts   when a round may start, and whether an outstanding one still counts;
//   dial.ts     whether a dialed connection can be used (`usable`);
//   feed.ts     which paths count, and the fence between a feed and the readers;
//   here        one attempt at a time, one current connection, one outcome for each.
//
// ONE STEP. Every call into the core, every settled promise and every timer goes through `#enter`:
// a call's end, a connection's, and the cause of a loss are found if they have already come, the
// call is applied, then `#tick` brings the rest up to the present, then the page is told. The
// clocks, `ended()`, the feeds and the admission are read again each time, so it does not matter
// which event came first, came twice, or whether a timer slept. Nothing in a step awaits.
// A call made from inside a step (a reader's report, the page's listener) runs after it, in the
// same turn. There is one timer, set anew after every step for the earliest thing that time alone
// will change.
//
// THE CAUSE OF A LOSS. A relay that closes with a code can be heard of first by its streams failing
// (review of S4): discovery is lost, or the feed ends, and `ended()` says nothing yet. That the
// connection is gone and why it went are therefore two facts. The first is acted on in the step that
// finds it: the readers and the connection are let go of and the pacing is told, so the dead
// connection gathers no stability and an outstanding round is the outage's from then on. The
// transport is held up to CAUSE_WAIT_MS longer, only to hear why, and no round starts meanwhile.
// Otherwise a refusal would be retried as an ordinary loss, on the fast tier.

import type { DialOptions, Dialed, Transport } from "./dial.ts";
import { usable } from "./dial.ts";
import { Feed, Opaques, Readers, collect, type FeedReader } from "./feed.ts";
import type { Timers } from "./media-state.ts";
import { Pacing, type Cause, type PacingView } from "./pacing.ts";
import { admissionUrl } from "./relay-config.ts";

/** D1: the limit of one attempt, from its start until it is installed. */
export const ATTEMPT_MS = 10_000;
/** How long a connection whose streams failed is held to hear why. The pin waits as long in SETUP. */
export const CAUSE_WAIT_MS = 100;
/** The longest delay a browser's timer takes; a later wake is reached in several. */
const TIMER_MAX_MS = 2 ** 31 - 1;

// ---- admission (§4.9) ----

/** Why there is nothing to dial with. */
export type Unusable = "expired" | "ended" | "none";

/** What the core knows of the admission, at one instant. Times are seconds by the page clock. */
export interface AdmissionSnapshot {
  /** The call's end, which ends the session. */
  callEndsAt: number | null;
  /** The grant the relay last admitted (`admitted`); kept across a loss. */
  active: { rev: number; expiresAt: number } | null;
  /** What the next dial presents; provisional until a relay admitted it. */
  candidate: { rev: number; token: string; expiresAt: number } | null;
  /** Why there is no candidate. */
  unusable?: Unusable;
}

export interface AdmissionSource {
  snapshot(nowSec: number): AdmissionSnapshot;
  /** `fn` is called after any change. Returns a disposer. */
  onChange(fn: () => void): () => void;
  /**
   * The connection that presented `rev` was installed: `rev` is the active grant from now on (A3).
   * The core alone calls this, and only then: a revision a relay refused never becomes active.
   * `rev` need not be the candidate any more: a newer one may have been pasted, or this one
   * withdrawn, while it was dialed. So a source keeps the expiry of every revision it offered since
   * the active one, and `active` is that revision with its own expiry.
   */
  admitted(rev: number): void;
}

// ---- ports ----

/** What one attempt reads into and announces from: new and empty for each (D1, D5). */
export interface Ends<I, O> {
  input: I;
  output: O;
  /** Close both. Called once the session on them, if any, was let go of; may find them closed. */
  close(): void;
}

export interface CorePorts<I, O, T extends Transport = Transport> {
  timers: Timers;
  /** Monotonic, in milliseconds. */
  now(): number;
  /** The page clock, in seconds: what expiries are compared with. */
  nowSec(): number;
  /** In [½, 1]. */
  jitter(): number;
  ends(): Ends<I, O>;
  dial(url: string, o: DialOptions<I, O>): Promise<Dialed<T>>;
  /**
   * Build the reader of `label` for the session (feed.ts `BuildReader`). `line()` is the current
   * connection's transport at the instant of the call, undefined when there is none; the reader
   * asks it anew for every broadcast and keeps nothing of a line it was given.
   */
  reader(label: string, line: () => T | undefined, signal: AbortSignal): Promise<FeedReader>;
  /** The opaque path segment of `label`. */
  opaque(label: string): Promise<string>;
}

export interface CoreParams {
  /** This page's own label: collected, and given no reader here (the self reader is S7's). */
  label: string;
  removed(label: string): boolean;
  /** In the order they are tried, 1 to 4 (relay-config.ts). */
  relays: readonly string[];
  admission: AdmissionSource;
}

// ---- what the page is told ----

/**
 * `connecting`     Join's first round is outstanding.
 * `reconnecting`   A later round is outstanding and there is no connection.
 * `waiting`        No connection; the next round starts at `retryAt`.
 * `connected`      A connection is installed. `handoff`: a round is outstanding beside it.
 * `paused`         The 30-minute stop (P5).
 * `no_admission`   No connection and nothing to dial with; `unusable` says why.
 * `ended`, `left`  The call ended, or Leave. Final.
 */
export type CoreState = "new" | "connecting" | "reconnecting" | "waiting" | "connected" | "paused" | "no_admission" | "ended" | "left";

/** Finite codes, times and counts only: no token, address, error or relay text. */
export interface CoreView {
  readonly state: CoreState;
  /** The round that installed the current connection; 0 when there is none. Never reused. */
  readonly connection: number;
  readonly handoff: boolean;
  /** The last handoff failed, and the connection it would have replaced was kept. */
  readonly kept: boolean;
  /**
   * Why the last attempt failed or the last connection ended, whichever came later. Undefined since
   * an install, and from a loss until its cause is known (CAUSE_WAIT_MS) or an attempt fails.
   */
  readonly cause: Cause | undefined;
  /** There is no usable candidate: the Reconnect button does nothing. */
  readonly unusable: Unusable | undefined;
  /** When the next round starts, on the monotonic clock; null when none is to. Sooner if a cause that is awaited comes. */
  readonly retryAt: number | null;
  readonly pacing: PacingView;
}

// ---- the core ----

/** One attempt, and the connection it becomes: the same object, which has one outcome. */
interface Link<I, O, T extends Transport> {
  round: number;
  /** The revision it presented and that revision's expiry. Never the token. */
  rev: number;
  expiresAt: number;
  deadline: number;
  abort: AbortController;
  ends: Ends<I, O>;
  line: { transport: T; feed: Feed; unwatch: () => void } | undefined;
  /** What `closed` settled with, for a transport whose `ended()` does not say. */
  heard: Cause | undefined;
  /** Its streams failed and it has not said why: when to stop waiting for that. */
  giveUpAt: number | undefined;
  over: boolean;
}
interface Round<I, O, T extends Transport> {
  id: number;
  first: boolean;
  next: number;
  attempt: Link<I, O, T> | undefined;
  /** An attempt of this round failed, as opposed to being given up here. */
  failed: boolean;
}

/** Run one step of a release; what it throws must not skip the next. */
const quiet = (step: () => void): void => {
  try {
    step();
  } catch {
    // nobody's to act on
  }
};

export class SupervisedCore<I, O, T extends Transport = Transport> {
  readonly #p: CoreParams;
  readonly #ports: CorePorts<I, O, T>;
  readonly #tell: (view: CoreView) => void;
  readonly #pacing: Pacing;
  readonly #opaques: Opaques;
  readonly #readers: Readers;
  #conn: Link<I, O, T> | undefined;
  /** A connection that is no longer current, held to hear why it ended. */
  #dying: Link<I, O, T> | undefined;
  #round: Round<I, O, T> | undefined;
  /** Revisions a relay, or the page clock, said are expired. Never presented again (P7). */
  #expired = new Set<number>();
  /** The candidate last seen, so that a change of anything else is no hint. */
  #seenRev: number | undefined;
  #joined = false;
  #over: "ended" | "left" | undefined;
  #kept = false;
  #cause: Cause | undefined;
  #timer: unknown;
  #offAdmission: (() => void) | undefined;
  #busy = false;
  #queue: (() => void)[] = [];
  #told: string | undefined;

  constructor(p: CoreParams, ports: CorePorts<I, O, T>, tell: (view: CoreView) => void) {
    this.#p = p;
    this.#ports = ports;
    this.#tell = tell;
    this.#pacing = new Pacing({ now: () => ports.now(), jitter: () => ports.jitter(), addresses: p.relays.length });
    this.#opaques = new Opaques((label) => ports.opaque(label), ports.timers);
    this.#readers = new Readers({
      timers: ports.timers,
      skip: (label) => label === p.label,
      build: (label, signal) => ports.reader(label, () => this.#conn?.line?.transport, signal),
    });
  }

  /** Join: the first round starts in this step. Once. */
  join(): void {
    this.#enter(() => {
      if (this.#joined) return;
      this.#joined = true;
      this.#seenRev = this.#candidate()?.rev;
      this.#offAdmission = this.#p.admission.onChange(() => this.#enter(() => this.#admissionChanged()));
      this.#pacing.join();
    });
  }

  /** The Reconnect button (§4.10). With no usable admission it does nothing (A5). */
  reconnect(): void {
    this.#enter(() => {
      if (this.#candidate() !== undefined) this.#pacing.click();
    });
  }

  /** `online`, or the tab became visible. */
  hint(what: "online" | "visible"): void {
    this.#enter(() => this.#pacing.request(what));
  }

  /** Leave: every attempt, connection, reader, timer and listener is let go of in this step. */
  leave(): void {
    this.#enter(() => this.#finish("left"));
  }

  view(): CoreView {
    const pacing = this.#pacing.view();
    const candidate = this.#over === undefined ? this.#candidate() : undefined;
    let state: CoreState;
    if (this.#over !== undefined) state = this.#over;
    else if (!this.#joined) state = "new";
    else if (this.#conn !== undefined) state = "connected";
    else if (this.#round !== undefined) state = this.#round.first ? "connecting" : "reconnecting";
    else if (candidate === undefined) state = "no_admission";
    else state = pacing.state === "paused" ? "paused" : "waiting";
    return Object.freeze({
      state,
      connection: this.#conn?.round ?? 0,
      handoff: this.#conn !== undefined && this.#round !== undefined,
      kept: this.#kept,
      cause: this.#cause,
      unusable: candidate !== undefined ? undefined : this.#over !== undefined ? "ended" : this.#whyUnusable(),
      retryAt: state === "waiting" && pacing.eligibleAt !== null ? Math.max(pacing.eligibleAt, this.#dying?.giveUpAt ?? 0) : null,
      pacing,
    });
  }

  // ---- the step ----

  #enter(step: () => void): void {
    this.#queue.push(step);
    if (this.#busy) return;
    this.#busy = true;
    try {
      for (let next = this.#queue.shift(); next; next = this.#queue.shift()) {
        // Before anything a caller asks for (A1): a session that is over takes no Join, click, hint
        // or late dial.
        if (!this.#callEnded()) {
          // Nor is a connection that has ended current for the call, whichever was heard of first:
          // an answer to a handoff is then the outage's, and charged (§4.4).
          this.#watchConnection();
          // And why the last one was lost, if that can be read: a failed handoff goes on to the next
          // relay inside the call, and must not present a revision that is known to be expired (P7).
          this.#watchDying();
          next();
        }
        this.#tick();
        if (this.#queue.length === 0) this.#report();
      }
    } finally {
      this.#busy = false;
      this.#arm();
    }
  }

  /** Bring everything up to this instant, in the order of what takes precedence. */
  #tick(): void {
    if (this.#callEnded()) return;
    // The stop comes before any work of the window it ended (P5).
    const r = this.#round;
    if (r !== undefined && !this.#pacing.current(r.id)) this.#dropRound(r);
    // S7: when a pause is owed, release the sources and pending acquisitions (M6) before this.
    this.#pacing.pauseHandled();
    this.#watchAttempt();
    this.#begin();
  }

  /** True when the session is over; ends it if the call's end has come. */
  #callEnded(): boolean {
    if (this.#over !== undefined) return true;
    if (!this.#joined) return false;
    const now = this.#ports.nowSec();
    const end = this.#p.admission.snapshot(now).callEndsAt;
    if (end === null || now < end) return false;
    this.#finish("ended");
    return true;
  }

  #finish(how: "ended" | "left"): void {
    if (this.#over !== undefined) return;
    this.#over = how;
    this.#offAdmission?.();
    this.#pacing.close();
    const links = [this.#round?.attempt, this.#conn, this.#dying];
    this.#round = this.#conn = this.#dying = undefined;
    this.#readers.close();
    for (const l of links) if (l !== undefined) this.#release(l);
    // The timer goes with the end of the step (`#arm`), which nothing can start again.
    this.#report();
  }

  /** One timer, for the earliest instant at which time alone changes something. */
  #arm(): void {
    this.#ports.timers.clear(this.#timer);
    this.#timer = undefined;
    if (this.#over !== undefined || !this.#joined) return;
    const now = this.#ports.now();
    const sec = this.#ports.nowSec();
    const v = this.#pacing.view();
    const candidate = this.#candidate();
    const a = this.#round?.attempt;
    const monotonic: (number | null | undefined)[] = [a?.deadline, a?.giveUpAt, this.#dying?.giveUpAt];
    // With nothing to dial with, and while a loss waits for its cause, a permitted round does not
    // start: only the stop is worth waking for.
    if (this.#round !== undefined || (candidate !== undefined && this.#dying === undefined)) monotonic.push(v.wakeAt);
    else if (v.state === "waiting") monotonic.push(v.windowEndsAt);
    const wall = [this.#p.admission.snapshot(sec).callEndsAt, this.#conn?.expiresAt, this.#dying?.expiresAt, a?.expiresAt, candidate?.expiresAt];
    // Time went on since `#tick` and the stop passed: the pause step is owed, so look again.
    let wait = v.pauseUnhandled ? 0 : Infinity;
    for (const t of monotonic) if (t !== null && t !== undefined) wait = Math.min(wait, t - now);
    for (const t of wall) if (t !== null && t !== undefined) wait = Math.min(wait, (t - sec) * 1000);
    if (wait === Infinity) return;
    this.#timer = this.#ports.timers.set(() => this.#enter(() => {}), Math.min(TIMER_MAX_MS, Math.max(0, Math.ceil(wait))));
  }

  #report(): void {
    const v = this.view();
    const key = JSON.stringify([v.state, v.connection, v.handoff, v.kept, v.cause, v.unusable, v.retryAt, v.pacing.budget.limiting]);
    if (key === this.#told) return;
    this.#told = key;
    quiet(() => this.#tell(v));
  }

  // ---- admission ----

  /** What a dial would present now, or undefined. Read at every use and never kept (A1). */
  #candidate(): { rev: number; token: string; expiresAt: number } | undefined {
    const now = this.#ports.nowSec();
    const c = this.#p.admission.snapshot(now).candidate;
    return c !== null && this.#presentable(c, now) ? c : undefined;
  }

  #presentable(g: { rev: number; expiresAt: number }, now: number): boolean {
    return now < g.expiresAt && !this.#expired.has(g.rev);
  }

  #whyUnusable(): Unusable {
    const s = this.#p.admission.snapshot(this.#ports.nowSec());
    return s.candidate !== null ? "expired" : (s.unusable ?? "none");
  }

  /** A4: a new revision while disconnected is a hint. S7 schedules the handoff to one while healthy. */
  #admissionChanged(): void {
    const rev = this.#candidate()?.rev;
    if (rev === this.#seenRev) return;
    this.#seenRev = rev;
    if (rev !== undefined && this.#conn === undefined) this.#pacing.request("admission");
  }

  // ---- rounds and attempts (§4.2) ----

  #begin(): void {
    if (this.#round !== undefined || this.#dying !== undefined || this.#candidate() === undefined) return;
    const b = this.#pacing.begin();
    if (!b.ok) return;
    this.#kept = false;
    this.#round = { id: b.round.id, first: b.round.trigger === "join", next: 0, attempt: undefined, failed: false };
    this.#dialNext(this.#round);
  }

  /** Try the round's next relay, or end the round. The candidate is read here, for each relay. */
  #dialNext(r: Round<I, O, T>): void {
    const address = r.next++;
    const g = address < this.#p.relays.length ? this.#candidate() : undefined;
    if (g === undefined) {
      this.#round = undefined;
      // Charged only if a relay failed it; giving it up here is not the relay's failure (D4).
      if (r.failed) this.#pacing.fail(r.id);
      else this.#pacing.abandon(r.id);
      this.#kept = this.#conn !== undefined;
      return;
    }
    if (!this.#pacing.dial(r.id, address)) return this.#dropRound(r);
    const ends = this.#ports.ends();
    const a: Link<I, O, T> = {
      round: r.id,
      rev: g.rev,
      expiresAt: g.expiresAt,
      deadline: this.#ports.now() + ATTEMPT_MS,
      abort: new AbortController(),
      ends,
      line: undefined,
      heard: undefined,
      giveUpAt: undefined,
      over: false,
    };
    r.attempt = a;
    const lost: Dialed<T> = { ok: false, cause: "lost" };
    let dialed: Promise<Dialed<T>>;
    try {
      dialed = Promise.resolve(
        this.#ports.dial(admissionUrl(this.#p.relays[address]!, g.token), {
          input: ends.input,
          output: ends.output,
          signal: a.abort.signal,
          timeoutMs: ATTEMPT_MS,
          opened: () => this.#pacing.opened(r.id, address),
        }),
      );
    } catch {
      dialed = Promise.resolve(lost);
    }
    void dialed.then(
      (d) => this.#dialed(a, d),
      () => this.#dialed(a, lost),
    );
  }

  #dialed(a: Link<I, O, T>, d: Dialed<T>): void {
    this.#enter(() => {
      if (a.over) return;
      if (d.ok) this.#open(a, d.transport);
      else this.#attemptOver(a, d.cause);
    });
    // The attempt had its outcome before the dial had one: let go of what arrived, and tell nobody.
    if (d.ok && a.line === undefined) quiet(() => d.transport.close());
  }

  /** A candidate (D3): its end is watched and its feed collected from now on. */
  #open(a: Link<I, O, T>, transport: T): void {
    const look = () => {
      if (!a.over) this.#enter(() => {});
    };
    const feed = new Feed({ opaques: this.#opaques, removed: (label) => this.#p.removed(label), onEnd: look });
    a.line = { transport, feed, unwatch: transport.onChange(look) };
    void transport.closed.then(
      (cause) => {
        a.heard = cause;
        look();
      },
      () => {
        a.heard = "lost";
        look();
      },
    );
    try {
      const stream = transport.announcements();
      collect(stream, feed);
      // After `collect`'s own listener, so the feed is synced when this one looks.
      feed.adopt(stream.onSynced(look));
    } catch {
      this.#attemptOver(a, "lost");
    }
  }

  /** The outstanding attempt: failed, given up, installed, or still a candidate. */
  #watchAttempt(): void {
    const a = this.#round?.attempt;
    if (a === undefined) return;
    // What the relay said comes first: a typed cause is kept whatever else is also true (D4).
    const cause = this.#ended(a);
    if (cause !== undefined) return this.#attemptOver(a, cause);
    // Its own revision, not a newer one that was pasted meanwhile (A2).
    if (!this.#presentable(a, this.#ports.nowSec())) return this.#attemptOver(a);
    if (this.#ports.now() >= a.deadline) return this.#attemptOver(a, "lost");
    if (a.line === undefined) return;
    if (a.line.feed.ended !== undefined) {
      if (this.#gaveUp(a)) this.#attemptOver(a, "lost");
      return;
    }
    if (usable(a.line.transport, a.line.feed)) this.#install(a);
  }

  /** `a` installed nothing. With a cause it failed; without one it was given up here. */
  #attemptOver(a: Link<I, O, T>, cause?: Cause): void {
    const r = this.#round;
    if (a.over || r === undefined || r.attempt !== a) return;
    r.attempt = undefined;
    this.#release(a);
    if (cause !== undefined) {
      r.failed = true;
      this.#cause = cause;
      if (cause === "expired") this.#expired.add(a.rev);
      this.#pacing.answer(r.id, cause);
    }
    this.#dialNext(r);
  }

  /** The stop cancelled the round (P5): its attempt is obsolete and nothing is charged. */
  #dropRound(r: Round<I, O, T>): void {
    this.#round = undefined;
    if (r.attempt !== undefined) this.#release(r.attempt);
  }

  // ---- install (§4.4) ----

  /** `b` passed D3 and D4 in this step. It becomes the connection, and the one before it is closed. */
  #install(b: Link<I, O, T>): void {
    // A loss that still waits for its cause waits no longer.
    if (this.#dying !== undefined) this.#explainLoss(this.#dying, "lost");
    if (!this.#pacing.install(b.round)) return this.#dropRound(this.#round!);
    const a = this.#conn;
    // The old feed is fenced and the readers are offline before anything of the new one reaches them.
    this.#readers.cut();
    // S7: end the generation (M1) and the screen share (M4) here.
    this.#conn = b;
    this.#round = undefined;
    this.#kept = false;
    this.#cause = undefined;
    this.#p.admission.admitted(b.rev);
    this.#readers.install(b.line!.feed);
    // S7: the guard (§4.5), then the gate (§2.3), on this connection.
    if (a !== undefined) this.#release(a);
  }

  // ---- the loss step (§4.3) ----

  #watchConnection(): void {
    const c = this.#conn;
    if (c === undefined) return;
    const cause = this.#endedOrLapsed(c);
    const { transport, feed } = c.line!;
    if (cause === undefined && feed.ended === undefined && transport.discovering()) return;
    // 5, first because it reads the clock: the loss is the pacing's from this instant, whatever its
    //    cause. It opens the outage or is a charge in it (P3), and a round beside it is the outage's.
    this.#pacing.lost(c.round);
    this.#cause = undefined;
    this.#dying = c;
    // 1. Nothing is current. The feed is closed before the transport, so that what the transport
    //    does as it goes reaches no reader. (S7, 3 and 4: the gate is invalidated and the screen
    //    share stopped, in this same step.)
    this.#conn = undefined;
    feed.close();
    // The cause, now or when the transport has said it.
    if (cause !== undefined) this.#explainLoss(c, cause);
    // 2. Every reader goes offline in the step in which the connection went.
    this.#readers.cut();
  }

  #watchDying(): void {
    const c = this.#dying;
    if (c === undefined) return;
    const cause = this.#endedOrLapsed(c);
    if (cause !== undefined) this.#explainLoss(c, cause);
    else if (this.#gaveUp(c)) this.#explainLoss(c, "lost");
  }

  /** Why `c` was lost, once. The pacing has had the loss: a cause can only slow what follows (P2). */
  #explainLoss(c: Link<I, O, T>, cause: Cause): void {
    this.#dying = undefined;
    this.#release(c);
    // An attempt that failed since the loss is the later news.
    this.#cause ??= cause;
    if (cause === "expired") this.#expired.add(c.rev);
    this.#pacing.explain(c.round, cause);
  }

  // ---- links ----

  #ended(l: Link<I, O, T>): Cause | undefined {
    return l.line?.transport.ended() ?? l.heard;
  }

  /**
   * The same for a connection, whose grant can also run out by the page clock (A2). Not when another
   * relay calls its revision expired: that ends the attempt it was said to, and this one is kept.
   */
  #endedOrLapsed(l: Link<I, O, T>): Cause | undefined {
    return this.#ended(l) ?? (this.#ports.nowSec() >= l.expiresAt ? "expired" : undefined);
  }

  /** Its streams failed: true once it has been given CAUSE_WAIT_MS, from the first call, to say why. */
  #gaveUp(l: Link<I, O, T>): boolean {
    const now = this.#ports.now();
    l.giveUpAt ??= now + CAUSE_WAIT_MS;
    return now >= l.giveUpAt;
  }

  /** Let go of everything `l` holds: once, now, awaiting nothing. */
  #release(l: Link<I, O, T>): void {
    if (l.over) return;
    l.over = true;
    const line = l.line;
    if (line !== undefined) {
      line.feed.close();
      quiet(line.unwatch);
      quiet(() => line.transport.close());
    }
    // Ends a dial that is still out; has no effect on one that resolved.
    l.abort.abort();
    // Last: closing the output of a live session would announce its withdrawals.
    quiet(() => l.ends.close());
  }
}
