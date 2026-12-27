// Reconnect r3, step S3 (openspec/changes/add-call-e2ee/proposal-2026-12-27-reconnect-r3.md §4.7,
// F1–F5; gate F4 of §7a). Nothing imports this module yet: the supervised core (S6) will.
//
// Three parts, all driven by calls and by injected timers, with no I/O of their own:
//
//   Opaques   label → opaque path segment, derived once per session, bounded and timed.
//   Feed      the announcement feed of ONE connection, collected independently of the readers:
//             which paths count (F1) and the full active set per label (F2).
//   Readers   the one owner of the reader port: builds a reader per label (F4), reconciles it
//             from the current feed's full set on every change (F2), keeps what the reader
//             answered (F3), and cuts every reader at a loss.
//
// A feed belongs to one connection and a reader to the session. What ties them is `install`: from
// then until `cut` or the next `install`, that feed and no other may cause a reader call. Every
// path from a feed to a reader checks that identity immediately before the call, so a set that
// was queued, a derivation, a timed rebuild, a timed re-offer and a late factory result of a feed
// that is no longer the installed one reach no reader. A reader cannot tell a stale caller by its
// paths (review of S2, 2026-12-27): the fence is here.

import { LABEL_RE } from "./invite.ts";
import type { Timers } from "./media-state.ts";
import type { Announcement, AnnouncementStream } from "./session.ts";

export const FEED_LIMITS = Object.freeze({
  /** Labels one feed collects, and labels one session keeps a reader for. */
  labels: 256,
  /** Active paths kept per label; beyond it the least epochs are let go (C1 offers the greatest 256). */
  pathsPerLabel: 512,
  /** Derivations outstanding at once. */
  derivations: 8,
  /** How long a label waits for its opaque segment, from the request. */
  deriveMs: 10_000,
  /** How long a reader factory may take (F4). */
  factoryMs: 10_000,
  /** The wait before the one timed rebuild, and between offers of a set a reader left incomplete (F4). */
  retryMs: 10_000,
});
export type FeedLimits = { readonly [K in keyof typeof FEED_LIMITS]: number };

/** The opaque segment as C1 reads it (reader-policy.ts `OPAQUE`). */
const OPAQUE_RE = /^[-_A-Za-z0-9]{22}$/;
/** An epoch as C1 reads it (reader-policy.ts `EPOCH`); a path C1 would refuse is never passed on. */
export const EPOCH_RE = /^[0-9a-f]{8}-[0-9a-f]{4}-7[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/;
const ACTIVE = new Set(["present", "available"]);

/** What a reader's bridge answers (reader-policy.ts `ReconcileResult`). */
export type ReconcileResult = "complete" | "incomplete";

/**
 * One label's reader as this module drives it. `reconcile` returns what the bridge returns (F3);
 * `DecryptBridge` has both methods with these meanings. The set is an ordinary array made for
 * this call and not kept: nothing of this module runs while the reader reads it.
 */
export interface FeedReader {
  reconcile(active: readonly string[]): ReconcileResult;
  offline(): void;
  /** Let go of the reader for good (Leave, or a result that came after its limit). */
  release(): unknown;
}
/** Build the reader of `label`. `signal` aborts at the limit and at Leave. */
export type BuildReader = (label: string, signal: AbortSignal) => Promise<FeedReader>;

// ---- Opaques ----

type Waiter = { fn: (opaque: string | undefined) => void; timer: unknown };

/**
 * The opaque segment of each label, for the session. A derivation is a call into the page's
 * crypto; at most `derivations` are outstanding, and a slot is held until its call settles, so a
 * crypto that never answers cannot be asked without bound. Whoever asks is answered once, in a
 * later step, with the segment or with `undefined` after `deriveMs`.
 */
export class Opaques {
  #derive: (label: string) => Promise<string>;
  #timers: Timers;
  #limits: FeedLimits;
  #known = new Map<string, string>();
  #waiters = new Map<string, Set<Waiter>>();
  /** Labels whose call is outstanding, and labels waiting for a slot, in order. */
  #running = new Set<string>();
  #queued: string[] = [];

  constructor(derive: (label: string) => Promise<string>, timers: Timers, limits: FeedLimits = FEED_LIMITS) {
    this.#derive = derive;
    this.#timers = timers;
    this.#limits = limits;
  }

  /** The segment if it is known already. */
  get(label: string): string | undefined {
    return this.#known.get(label);
  }

  get outstanding(): number {
    return this.#running.size;
  }

  /** Ask for `label`'s segment. `fn` is called once, never in this step. Returns a disposer. */
  want(label: string, fn: (opaque: string | undefined) => void): () => void {
    const w: Waiter = { fn, timer: undefined };
    const set = this.#waiters.get(label) ?? new Set<Waiter>();
    this.#waiters.set(label, set);
    set.add(w);
    w.timer = this.#timers.set(() => this.#answer(label, w, undefined), this.#known.has(label) ? 0 : this.#limits.deriveMs);
    if (!this.#known.has(label) && !this.#running.has(label) && !this.#queued.includes(label)) {
      this.#queued.push(label);
      this.#pump();
    }
    return () => {
      this.#timers.clear(w.timer);
      set.delete(w);
      if (set.size === 0 && this.#waiters.get(label) === set) this.#waiters.delete(label);
    };
  }

  #answer(label: string, w: Waiter, derived: string | undefined): void {
    const set = this.#waiters.get(label);
    if (!set?.delete(w)) return;
    if (set.size === 0) this.#waiters.delete(label);
    this.#timers.clear(w.timer);
    w.fn(derived ?? this.#known.get(label));
  }

  #pump(): void {
    while (this.#running.size < this.#limits.derivations && this.#queued.length > 0) {
      const label = this.#queued.shift()!;
      // Nobody waits any more (every waiter timed out or was disposed): not asked at all.
      if (!this.#waiters.has(label)) continue;
      this.#running.add(label);
      let call: Promise<string>;
      try {
        call = Promise.resolve(this.#derive(label));
      } catch (e) {
        call = Promise.reject(e);
      }
      call.then(
        (v) => this.#settled(label, typeof v === "string" && OPAQUE_RE.test(v) ? v : undefined),
        () => this.#settled(label, undefined),
      );
    }
  }

  #settled(label: string, opaque: string | undefined): void {
    this.#running.delete(label);
    // A segment that comes after its waiters gave up is still the label's segment.
    if (opaque !== undefined) this.#known.set(label, opaque);
    for (const w of [...(this.#waiters.get(label) ?? [])]) this.#answer(label, w, opaque);
    this.#pump();
  }
}

// ---- Feed ----

export type FeedEnd = "ended" | "failed";
type Collected = {
  opaque: string | undefined;
  /** Active epochs under the label's own segment. Empty until the segment is known. */
  epochs: Set<string>;
  /** While the segment is unknown: the latest availability, as `opaque/epoch`. */
  pending: Set<string>;
  asking: (() => void) | undefined;
};

/**
 * The announcement feed of one connection. It keeps, per label, the set of paths that are active
 * now and count (F1): exactly three segments, a label of the canonical form that is not removed,
 * the opaque segment derived for that label, and a valid epoch. There is no roster: any such
 * label is collected. While a label's segment is being derived the latest availability of its
 * paths is kept, withdrawals included, and applied when the derivation answers.
 *
 * The set is authoritative for the connection (F2): `paths(label)` is the whole of it, as a new
 * array, an empty one for a label with nothing active. Nothing here calls a reader.
 */
export class Feed {
  #opaques: Opaques;
  #removed: (label: string) => boolean;
  #limits: FeedLimits;
  #labels = new Map<string, Collected>();
  #listeners = new Set<(label: string) => void>();
  #onEnd: ((why: FeedEnd) => void) | undefined;
  #owned: (() => void)[] = [];
  #synced = false;
  #ended: FeedEnd | undefined;
  #closed = false;
  #dropped = 0;

  constructor(o: { opaques: Opaques; removed: (label: string) => boolean; limits?: FeedLimits; onEnd?: (why: FeedEnd) => void }) {
    this.#opaques = o.opaques;
    this.#removed = o.removed;
    this.#limits = o.limits ?? FEED_LIMITS;
    this.#onEnd = o.onEnd;
  }

  /** The initial set has been drained (D3). */
  get synced(): boolean {
    return this.#synced;
  }
  /** The feed ended or failed: a loss of its connection, or the failure of its candidate (F5). */
  get ended(): FeedEnd | undefined {
    return this.#ended;
  }
  get closed(): boolean {
    return this.#closed;
  }
  /** Announcements that were well formed and not kept, for a bound of `FEED_LIMITS`. */
  get dropped(): number {
    return this.#dropped;
  }

  /** One announcement of the connection's feed. Anything that does not count is ignored. */
  offer(path: unknown, active: boolean): void {
    if (this.#closed || this.#ended) return;
    if (typeof path !== "string") return;
    const seg = path.split("/");
    if (seg.length !== 3) return;
    const [label, opaque, epoch] = seg as [string, string, string];
    if (!LABEL_RE.test(label) || !OPAQUE_RE.test(opaque) || !EPOCH_RE.test(epoch) || this.#removed(label)) return;
    let c = this.#labels.get(label);
    if (!c) {
      if (!active) return; // a withdrawal of nothing this feed holds
      if (this.#labels.size >= this.#limits.labels) return void this.#dropped++;
      c = { opaque: this.#opaques.get(label), epochs: new Set(), pending: new Set(), asking: undefined };
      this.#labels.set(label, c);
    }
    if (c.opaque === undefined) {
      const key = `${opaque}/${epoch}`;
      if (active) this.#keep(c.pending, key, (k) => k.slice(k.indexOf("/") + 1));
      else c.pending.delete(key);
      this.#ask(label, c);
      return;
    }
    if (opaque !== c.opaque) return; // another segment under this label: not this label's path
    const had = c.epochs.has(epoch);
    if (active) this.#keep(c.epochs, epoch, (k) => k);
    else c.epochs.delete(epoch);
    if (c.epochs.has(epoch) !== had) this.#changed(label, c);
  }

  /** Add `key`, letting the least epoch go when the label is at its bound. */
  #keep(set: Set<string>, key: string, epochOf: (key: string) => string): void {
    if (set.has(key)) return;
    set.add(key);
    if (set.size <= this.#limits.pathsPerLabel) return;
    let least = key;
    for (const k of set) if (epochOf(k) < epochOf(least)) least = k;
    set.delete(least);
    this.#dropped++;
  }

  #ask(label: string, c: Collected): void {
    if (c.asking) return;
    c.asking = this.#opaques.want(label, (opaque) => {
      c.asking = undefined;
      // Fenced by feed identity: a feed that is closed or over takes no answer.
      if (this.#closed || this.#ended || this.#labels.get(label) !== c) return;
      // No answer in time: what is known of the label is kept, and its next announcement asks
      // again. A label with nothing left to keep gives its place back.
      if (opaque === undefined) return void (c.pending.size === 0 && this.#labels.delete(label));
      c.opaque = opaque;
      for (const key of c.pending) if (key.startsWith(`${opaque}/`)) c.epochs.add(key.slice(opaque.length + 1));
      c.pending.clear();
      this.#changed(label, c);
    });
  }

  #changed(label: string, c: Collected): void {
    // A label with nothing active holds no place; its segment stays known to the session.
    if (c.epochs.size === 0 && c.opaque !== undefined) this.#labels.delete(label);
    for (const fn of [...this.#listeners]) fn(label);
  }

  /** The label's whole active set on this connection, as a new array of paths, least epoch first. */
  paths(label: string): string[] {
    const c = this.#labels.get(label);
    if (!c || c.opaque === undefined) return [];
    return [...c.epochs].sort().map((epoch) => `${label}/${c.opaque}/${epoch}`);
  }

  /** Labels with at least one active path that counts. */
  labels(): string[] {
    const out: string[] = [];
    for (const [label, c] of this.#labels) if (c.epochs.size > 0) out.push(label);
    return out;
  }

  /** Called with a label whenever its set changed. Returns a disposer. */
  watch(fn: (label: string) => void): () => void {
    this.#listeners.add(fn);
    return () => void this.#listeners.delete(fn);
  }

  markSynced(): void {
    if (this.#closed || this.#ended) return;
    this.#synced = true;
  }

  /** The feed is over. Reported once; a closed feed reports nothing. */
  end(why: FeedEnd): void {
    if (this.#closed || this.#ended) return;
    this.#ended = why;
    this.#forget();
    this.#onEnd?.(why);
  }

  /** Released when the feed is closed (its stream, its sync listener). */
  adopt(release: () => void): void {
    if (this.#closed) return void release();
    this.#owned.push(release);
  }

  /** The fence: from here on the feed answers nothing, tells nobody and takes no announcement. */
  close(): void {
    if (this.#closed) return;
    this.#closed = true;
    this.#forget();
    this.#listeners.clear();
    this.#onEnd = undefined;
    for (const release of this.#owned.splice(0).reverse()) {
      try {
        release();
      } catch {
        // a release is not answered for
      }
    }
  }

  #forget(): void {
    for (const c of this.#labels.values()) c.asking?.();
    if (this.#closed) this.#labels.clear();
  }
}

/**
 * Read the adapter's announcement stream of one connection into `feed`: each event in order, the
 * initial set's end when the stream says so, and the stream's end (F5). Closing the feed closes
 * the stream.
 */
export function collect(stream: AnnouncementStream, feed: Feed): void {
  const sync = () => {
    if (stream.synced()) feed.markSynced();
  };
  feed.adopt(stream.onSynced(sync));
  feed.adopt(() => stream.close());
  sync();
  void (async () => {
    for (;;) {
      let ev: Announcement | undefined;
      try {
        ev = await stream.next();
      } catch {
        return feed.end("failed");
      }
      if (feed.closed) return;
      if (!ev) return feed.end("ended");
      feed.offer(String(ev.prefix), ACTIVE.has(ev.kind));
      sync();
    }
  })();
}

// ---- Readers ----

type Building = { abort: AbortController; timer: unknown; done: boolean };
type Entry = {
  label: string;
  phase: "building" | "ready" | "failed";
  reader: FeedReader | undefined;
  building: Building | undefined;
  /** The reader answered "incomplete" for the set it was last offered (F3). */
  unreconciled: boolean;
  /** The one timed rebuild of this install has been used (F4). */
  retried: boolean;
  /** The pending timed rebuild, or the pending re-offer of an incomplete set. */
  timer: unknown;
};

export interface ReaderView {
  label: string;
  phase: Entry["phase"];
  unreconciled: boolean;
  /** A timed rebuild or re-offer is pending. */
  waiting: boolean;
}

/**
 * The owner of every other person's reader. One reader per label for the session; a reader is
 * never rebuilt while it lives, so its policy keeps its history.
 *
 * - `install(feed)` makes a synced feed the current one (§4.4): the old one is fenced, the readers
 *   that had a current feed are taken offline, every reader is reconciled from the new feed's
 *   full set (an empty one included), a reader that had failed is built again, and a label that
 *   has none gets one.
 * - Every change of the current feed reconciles that label's reader from the label's full set.
 * - `cut()` is step 2 of the loss step (§4.3): the feed is fenced first, then every reader is
 *   taken offline, in one synchronous step.
 *
 * F4. A factory has `factoryMs`. A label that is in the set and whose reader failed or timed out
 * is built once more `retryMs` later, with no further event; a second failure waits for the next
 * install. A reader that answered "incomplete" is not rebuilt: its label's full set is offered
 * again every `retryMs`, and at every change, until it answers "complete" (C1's candidate table
 * frees records as their waits run out, and tells nobody; the offer is how that is noticed).
 *
 * Calls into this object made from inside a reader's `reconcile` or `offline` (a report callback
 * of the page) are not run inside it: they are queued and run, in order, when the step under way
 * is over. So a loss reported from inside an install is applied after that install, to all of
 * its readers.
 */
export class Readers {
  #build: BuildReader;
  #timers: Timers;
  #limits: FeedLimits;
  #skip: (label: string) => boolean;
  #entries = new Map<string, Entry>();
  #feed: Feed | undefined;
  #unwatch: (() => void) | undefined;
  #closed = false;
  #busy = false;
  #queue: (() => void)[] = [];
  #dropped = 0;

  constructor(o: { build: BuildReader; timers: Timers; limits?: FeedLimits; skip?: (label: string) => boolean }) {
    this.#build = o.build;
    this.#timers = o.timers;
    this.#limits = o.limits ?? FEED_LIMITS;
    this.#skip = o.skip ?? (() => false);
  }

  /** The installed feed, if any. */
  get current(): Feed | undefined {
    return this.#feed;
  }
  /** Labels that got no reader because the session holds `FEED_LIMITS.labels` already. */
  get dropped(): number {
    return this.#dropped;
  }
  view(): ReaderView[] {
    return [...this.#entries.values()].map((e) => ({ label: e.label, phase: e.phase, unreconciled: e.unreconciled, waiting: e.timer !== undefined }));
  }

  /** Run `step` now, or after the step under way if this is called from inside one. */
  #enter(step: () => void): void {
    if (this.#busy) return void this.#queue.push(step);
    this.#busy = true;
    try {
      step();
      for (let next = this.#queue.shift(); next; next = this.#queue.shift()) next();
    } finally {
      this.#busy = false;
    }
  }

  /**
   * Make `feed` the current one. False, and nothing changes, unless the feed is synced, open and
   * not over (D3, D4 are the caller's; this is the part of them a feed can answer).
   */
  install(feed: Feed): boolean {
    const usable = () => !this.#closed && feed.synced && !feed.closed && feed.ended === undefined;
    if (!usable()) return false;
    this.#enter(() => {
      if (!usable() || this.#feed === feed) return;
      this.#cutNow();
      this.#feed = feed;
      this.#unwatch = feed.watch((label) => this.#enter(() => this.#changed(feed, label)));
      for (const e of this.#entries.values()) e.retried = false;
      // Every reader there is, then every label of the set that has none.
      for (const e of [...this.#entries.values()]) {
        if (e.phase === "ready") this.#reconcile(feed, e);
        else if (e.phase === "failed" && this.#live(feed) && feed.paths(e.label).length > 0) this.#start(e);
      }
      for (const label of feed.labels()) if (!this.#entries.has(label)) this.#changed(feed, label);
    });
    return true;
  }

  /** The loss step's part for readers: fence the current feed, then take every reader offline. */
  cut(): void {
    this.#enter(() => this.#cutNow());
  }

  /** Leave: every reader is released, every build aborted, every timer cleared. */
  close(): void {
    this.#enter(() => {
      if (this.#closed) return;
      this.#closed = true;
      this.#fence();
      const entries = [...this.#entries.values()];
      this.#entries.clear();
      for (const e of entries) {
        if (e.building) this.#finish(e.building, true);
        if (e.reader) this.#release(e.reader);
      }
    });
  }

  #live(feed: Feed): boolean {
    return !this.#closed && this.#feed === feed && !feed.closed;
  }

  /** No feed is current, and nothing a feed started is pending. Calls no reader. */
  #fence(): void {
    this.#feed = undefined;
    this.#unwatch?.();
    this.#unwatch = undefined;
    for (const e of this.#entries.values()) {
      this.#timers.clear(e.timer);
      e.timer = undefined;
    }
  }

  #cutNow(): void {
    if (!this.#feed) return; // cut already: the readers are offline
    this.#fence();
    // The fence stands before the first reader is called; what a reader's callbacks ask of this
    // object meanwhile waits until every reader has been cut.
    for (const e of [...this.#entries.values()]) {
      if (!e.reader) continue;
      try {
        e.reader.offline();
      } catch {
        // a reader that fails to go offline does not keep the others online
      }
    }
  }

  #changed(feed: Feed, label: string): void {
    if (!this.#live(feed) || this.#skip(label)) return;
    const e = this.#entries.get(label);
    if (e) {
      if (e.phase === "ready") this.#reconcile(feed, e);
      else if (e.phase === "failed") this.#owe(feed, e);
      return; // a build under way reconciles when it is done
    }
    if (feed.paths(label).length === 0) return;
    if (this.#entries.size >= this.#limits.labels) return void this.#dropped++;
    const made: Entry = { label, phase: "building", reader: undefined, building: undefined, unreconciled: false, retried: false, timer: undefined };
    this.#entries.set(label, made);
    this.#start(made);
  }

  #start(e: Entry): void {
    this.#timers.clear(e.timer);
    e.timer = undefined;
    e.phase = "building";
    const b: Building = { abort: new AbortController(), timer: undefined, done: false };
    e.building = b;
    b.timer = this.#timers.set(() => this.#enter(() => this.#built(e, b, undefined, true)), this.#limits.factoryMs);
    let made: Promise<FeedReader>;
    try {
      made = Promise.resolve(this.#build(e.label, b.abort.signal));
    } catch (err) {
      made = Promise.reject(err);
    }
    made.then(
      (reader) => this.#enter(() => this.#built(e, b, reader, false)),
      () => this.#enter(() => this.#built(e, b, undefined, false)),
    );
  }

  /** End a build: its timer is cleared, and its signal aborted if it did not end by itself. */
  #finish(b: Building, abort: boolean): void {
    b.done = true;
    this.#timers.clear(b.timer);
    if (abort) b.abort.abort();
  }

  #release(reader: FeedReader): void {
    try {
      void Promise.resolve(reader.release()).catch(() => {});
    } catch {
      // a release is not answered for
    }
  }

  #built(e: Entry, b: Building, reader: FeedReader | undefined, timedOut: boolean): void {
    // A result after the limit, or after Leave: let go of, never used.
    if (b.done) return void (reader && this.#release(reader));
    this.#finish(b, timedOut);
    e.building = undefined;
    if (!reader) {
      e.phase = "failed";
      if (this.#feed) this.#owe(this.#feed, e);
      return;
    }
    e.phase = "ready";
    e.reader = reader;
    // From the feed that is current now, which need not be the one the build started under.
    if (this.#feed) this.#reconcile(this.#feed, e);
  }

  /** The one timed rebuild of a failed reader whose label is still in the set (F4). */
  #owe(feed: Feed, e: Entry): void {
    if (e.retried || e.timer !== undefined || !this.#live(feed) || feed.paths(e.label).length === 0) return;
    e.timer = this.#timers.set(
      () =>
        this.#enter(() => {
          e.timer = undefined;
          if (!this.#live(feed) || e.phase !== "failed" || feed.paths(e.label).length === 0) return;
          e.retried = true;
          this.#start(e);
        }),
      this.#limits.retryMs,
    );
  }

  #reconcile(feed: Feed, e: Entry): void {
    // The identity of the feed, immediately before the call, and the set as it is at this instant.
    if (!this.#live(feed) || !e.reader) return;
    const set = feed.paths(e.label);
    let answer: ReconcileResult;
    try {
      answer = e.reader.reconcile(set);
    } catch {
      answer = "incomplete";
    }
    e.unreconciled = answer !== "complete";
    this.#timers.clear(e.timer);
    e.timer = undefined;
    if (!e.unreconciled) return;
    e.timer = this.#timers.set(
      () =>
        this.#enter(() => {
          e.timer = undefined;
          this.#reconcile(feed, e);
        }),
      this.#limits.retryMs,
    );
  }
}
