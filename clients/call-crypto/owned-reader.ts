/**
 * Owned per-group protected reader (C2 boundary accepted at 24ba20ef, review d5f2abad).
 *
 * Exposes the authenticated transport frame index the pinned `@moq/e2ee` (moq 4a6f522) consumer
 * uses for its AEAD nonce but drops from its public `Frame`. Public API only: the adapter wraps
 * the `@moq/net` broadcast it hands to the public `Broadcast.Consumer`, so every raw group the
 * pinned `Group.Consumer` reads passes through an observation slot owned by exactly one
 * `OwnedGroup`. Relied-on pinned behaviour (guarded by tests, re-checked at every pin change):
 * one `readFrameIndex()` per `readFrame()`, and `Broadcast.Consumer.subscribe` calling
 * `track(name).subscribe()` synchronously after resolving the physical name.
 *
 * Order the pin fixes and this adapter does not change: on a frame that fails to open, the pinned
 * group closes the raw subscription with the error (`@moq/e2ee` group.ts, terminal.ts) before the
 * read rejects. The raw subscription is the remote's, so the remote's code can run there, ahead of
 * anything the owner of this reader has seen of the failure. If it ends the reader then (a loss),
 * the loss wins: the read rejects `cancelled`, and the failure is not reported to the owner. The
 * adapter does not hold the pin's call back to reverse that order.
 *
 * Never infers an index from timestamps and never renumbers a resumed group.
 */
import type { Broadcast as NetBroadcast, Track as NetTrack } from "@moq/net";
import { Broadcast, type Generation } from "@moq/e2ee";

export type RefusalCode = "busy" | "closed" | "cancelled" | "association" | "cap" | "fail_closed" | "start";
export class ReadRefused extends Error {
  readonly code: RefusalCode;
  constructor(code: RefusalCode) {
    super(`owned reader: ${code}`);
    this.code = code;
  }
}
/** Live protected group readers per track. Not the C1 128-starts policy cap; see brief R1. */
export const GROUP_READERS_PER_TRACK = 128;
const MAX_INDEX = 0xffffffff;

export type OwnedFrame = Readonly<{ group: bigint; index: number; timestamp: unknown; plaintext: Uint8Array }>;
type Slot = { reads: number; index: number | undefined };
type Opening = { physical: string; raw: NetTrack.Subscriber | undefined; fifo: Slot[] };

/**
 * Run one step of a release and discard what it throws. Everything a `close()` in this module
 * lets go of ends in code that is not this module's (the pinned subscriptions, and through them
 * the remote the connector returned). A release has nobody to report a failure to who could act
 * on it, and the steps are independent: a step that throws must not leave the ones after it
 * undone, nor replace the refusal its caller was about to throw.
 */
const quiet = (step: () => void): void => {
  try {
    step();
  } catch {
    // discarded: see above
  }
};

const bound = (t: object, k: PropertyKey) => {
  const v = Reflect.get(t, k, t);
  return typeof v === "function" ? v.bind(t) : v;
};

/** One remote protected broadcast read under one consuming generation. Owns `remote`. */
export class ProtectedReader {
  readonly generation: Generation.Consumer;
  #bc: Broadcast.Consumer;
  #opening: Opening | undefined;
  #closed = false;
  #tracks = new Set<OwnedTrack>();
  readonly groupCap: number;

  constructor(remote: NetBroadcast.Consumer, generation: Generation.Consumer, groupCap = GROUP_READERS_PER_TRACK) {
    this.generation = generation;
    this.groupCap = groupCap;
    const self = this;
    const tapped = new Proxy(remote, {
      get(t, k) {
        if (k !== "track") return bound(t, k);
        return (name: string) => {
          // The pin comes here after its name lookup, and to `subscribe` below in the same step.
          // Both are forwarded to the remote, which is the connector's code, only by a reader
          // that is still open: one closed during the lookup, or by the remote's own `track()`,
          // forwards nothing more, and the open under way rejects `closed`.
          if (self.#closed) throw new ReadRefused("closed");
          const track = t.track(name);
          return new Proxy(track, {
            get(tt, kk) {
              if (kk !== "subscribe") return bound(tt, kk);
              return (s?: NetTrack.Subscription) => {
                if (self.#closed) throw new ReadRefused("closed");
                const op = self.#opening;
                // Only the open in flight may subscribe, once, to exactly its own physical name.
                if (!op || op.raw || op.physical !== name) throw new ReadRefused("association");
                const raw = tt.subscribe(s);
                op.raw = raw;
                return self.#tapSubscriber(raw, op.fifo);
              };
            },
          });
        };
      },
    });
    this.#bc = new Broadcast.Consumer(tapped, generation);
  }

  #tapSubscriber(raw: NetTrack.Subscriber, fifo: Slot[]): NetTrack.Subscriber {
    return new Proxy(raw, {
      get(t, k) {
        if (k !== "recvGroup") return bound(t, k);
        return async (...a: unknown[]) => {
          const g = await (t.recvGroup as (...x: unknown[]) => Promise<any>)(...a);
          if (!g) return g;
          const slot: Slot = { reads: 0, index: undefined };
          fifo.push(slot);
          return new Proxy(g, {
            get(gt, gk) {
              if (gk !== "readFrameIndex") return bound(gt, gk);
              return async (...ra: unknown[]) => {
                const f = await gt.readFrameIndex(...ra);
                slot.reads++;
                if (f) slot.index = f.index;
                return f;
              };
            },
          });
        };
      },
    }) as NetTrack.Subscriber;
  }

  /**
   * Open one protected track. One open at a time per reader; an overlapping open is `busy`.
   * The reader owns the result: `close()` cancels it, including an open still in flight, whose
   * raw subscription is released even when the open then rejects.
   */
  async open(semantic: string, subscription?: NetTrack.Subscription): Promise<OwnedTrack> {
    if (this.#closed) throw new ReadRefused("closed");
    if (this.#opening) throw new ReadRefused("busy");
    const op: Opening = { physical: "", raw: undefined, fifo: [] };
    this.#opening = op;
    let track: ProtectedTrack | undefined;
    try {
      op.physical = await this.generation.name(semantic);
      if (this.#closed) throw new ReadRefused("closed");
      track = await this.#bc.subscribe(semantic, subscription);
      if (this.#closed) throw new ReadRefused("closed");
      if (!op.raw || track.name !== op.physical) throw new ReadRefused("association");
      const owned = new OwnedTrack(semantic, track, op.raw, op.fifo, this.groupCap, this);
      this.#tracks.add(owned);
      return owned;
    } catch (e) {
      quiet(() => track?.close());
      quiet(() => op.raw?.close());
      throw e;
    } finally {
      this.#opening = undefined;
    }
  }

  /** Live tracks this reader opened and has not released. */
  get tracks(): number {
    return this.#tracks.size;
  }

  /** @internal to this module */
  release(t: OwnedTrack): void {
    this.#tracks.delete(t);
  }

  /**
   * Cancel every owned track and group (pending reads reject `cancelled`), release raw
   * subscriptions, then the broadcast. An open in flight rejects `closed`. Idempotent. Never
   * throws: every step is taken whatever an earlier one threw (`quiet`), the remote's own
   * `close()` included, so the reader holds nothing when this returns.
   */
  close(): void {
    if (this.#closed) return;
    this.#closed = true;
    for (const t of [...this.#tracks]) t.close();
    quiet(() => this.#opening?.raw?.close());
    quiet(() => this.#bc.close());
  }
}

type ProtectedTrack = Awaited<ReturnType<Broadcast.Consumer["subscribe"]>>;
type ProtectedGroup = NonNullable<Awaited<ReturnType<ProtectedTrack["recvGroup"]>>>;

/** One protected track subscription. Exclusively owns its raw subscriber and groups. */
export class OwnedTrack {
  readonly semantic: string;
  #t: ProtectedTrack;
  #raw: NetTrack.Subscriber;
  #fifo: Slot[];
  #receiving = false;
  #closed = false;
  #started = false;
  #known = false;
  #newest: bigint | undefined;
  #backlog: bigint | undefined;
  #floor = 0n;
  #cap: number;
  #room: Promise<void> | undefined;
  #freed: (() => void) | undefined;
  #parent: ProtectedReader;
  readonly live = new Set<OwnedGroup>();

  constructor(semantic: string, t: ProtectedTrack, raw: NetTrack.Subscriber, fifo: Slot[], cap: number, parent: ProtectedReader) {
    this.semantic = semantic;
    this.#parent = parent;
    this.#t = t;
    this.#raw = raw;
    this.#fifo = fifo;
    this.#cap = cap;
  }

  get closed(): boolean {
    return this.#closed;
  }

  /** Relay-supplied TRACK_INFO, compared only, never substituted. */
  info(): Promise<NetTrack.Info> {
    return this.#raw.info();
  }

  /** True once the first receive has passed the wait for SUBSCRIBE_START. */
  get started(): boolean {
    return this.#started;
  }

  /**
   * Resolves once the pinned subscriber knows a group of this track: SUBSCRIBE_START named one or
   * the feed delivered one. Nothing is read. A track with no group yet stays pending; a track that
   * ends first resolves too, so check `closed` and `started` afterwards.
   */
  async arrived(): Promise<void> {
    const first = await this.#raw.largest();
    if (first === undefined) return;
    this.#known = true;
    this.#newest = first.group;
    // Until START is processed, keep the newest key the pinned subscriber knows (see `backlog`).
    // One call stays pending after that; it ends with the next newer group or with the track.
    void (async () => {
      while (!this.#started && !this.#closed) {
        const next = await this.#raw.largest();
        if (next === undefined || this.#started) return;
        this.#newest = next.group;
      }
    })().catch(() => {});
  }

  /** True once `arrived()` has seen a group of this track. Read-only; nothing is read for it. */
  get known(): boolean {
    return this.#known;
  }

  /**
   * The newest group key the pinned subscriber knew when SUBSCRIBE_START was processed, if
   * `arrived()` was called and had seen one by then; undefined otherwise, and before START. A
   * group at or below it may have been at the reader for as long as the subscription waited for
   * START. The key is unauthenticated: use it to date an event, never to decide what is read.
   */
  get backlog(): bigint | undefined {
    return this.#backlog;
  }

  /**
   * Resolves once another group may be received: at once while fewer than the cap are live, else
   * when a live group is released or the track closes. Groups not yet received stay buffered in
   * the pinned subscriber, in key order.
   */
  room(): Promise<void> {
    if (this.#closed || this.live.size < this.#cap) return Promise.resolve();
    return (this.#room ??= new Promise((r) => (this.#freed = r)));
  }

  /**
   * Raise the lowest group this subscription reads to `group`; it is never lowered. A local read
   * filter of the pinned subscriber (`withRange`): nothing is sent to the publisher, and the
   * pinned reader stops asking fills (one FETCH per key) for anything below it.
   */
  floor(group: bigint): void {
    if (this.#closed || group <= this.#floor) return;
    this.#floor = group;
    this.#raw.withRange({ start: { included: group } });
  }

  /**
   * Next group. One receive at a time; overlapping is `busy`. Excess live groups: `cap`.
   *
   * The first receive waits until the publisher's SUBSCRIBE_START has been processed. On
   * moq-lite-06 the pinned reader asks no fill below the start that message names, and until it
   * is processed a read asks one FETCH for every key below the groups received. START and the
   * first group travel on separate streams, so their order is not fixed. `info()` resolves in the
   * step that registers the subscription, after which `start()` stays pending until START is
   * processed or the track closes. A track with no wire subscription resolves both at once.
   */
  async recvGroup(): Promise<OwnedGroup | undefined> {
    if (this.#closed) throw new ReadRefused("closed");
    if (this.#receiving) throw new ReadRefused("busy");
    this.#receiving = true;
    try {
      if (!this.#started) {
        try {
          await this.#raw.info();
          await this.#raw.start();
        } catch {
          // A track that closed before its info: the read below reports how it ended.
        }
        if (this.#closed) throw new ReadRefused("cancelled");
        this.#started = true;
        this.#backlog = this.#newest;
      }
      let p: ProtectedGroup | undefined;
      try {
        p = await this.#t.recvGroup();
      } catch (e) {
        if (this.#closed) throw new ReadRefused("cancelled");
        throw e;
      }
      if (this.#closed) {
        quiet(() => p?.close());
        throw new ReadRefused("cancelled");
      }
      if (!p) {
        if (this.#fifo.length !== 0) throw new ReadRefused("association");
        return undefined;
      }
      if (this.#fifo.length !== 1) {
        quiet(() => p!.close());
        this.#fifo.length = 0;
        throw new ReadRefused("association");
      }
      const slot = this.#fifo.shift()!;
      if (this.live.size >= this.#cap) {
        quiet(() => p!.close());
        throw new ReadRefused("cap");
      }
      const g = new OwnedGroup(p, slot, this);
      this.live.add(g);
      return g;
    } finally {
      this.#receiving = false;
    }
  }

  /**
   * Cancel every group read, then release the protected and raw subscriptions. Idempotent, and
   * never throws: each release is attempted whatever another threw.
   */
  close(): void {
    if (this.#closed) return;
    this.#closed = true;
    for (const g of [...this.live]) g.close();
    this.#fifo.length = 0;
    quiet(() => this.#t.close());
    quiet(() => this.#raw.close());
    this.#parent.release(this);
    this.#open();
  }

  /** @internal to this module */
  release(g: OwnedGroup): void {
    this.live.delete(g);
    this.#open();
  }

  #open(): void {
    this.#freed?.();
    this.#room = this.#freed = undefined;
  }
}

/** One protected group. At most one read in flight; results carry the authenticated index. */
export class OwnedGroup {
  readonly start: bigint;
  #p: ProtectedGroup;
  #slot: Slot;
  #owner: OwnedTrack;
  #busy = false;
  #gen = 0;
  #closed = false;

  constructor(p: ProtectedGroup, slot: Slot, owner: OwnedTrack) {
    this.#p = p;
    this.#slot = slot;
    this.#owner = owner;
    this.start = p.start;
  }

  get closed(): boolean {
    return this.#closed;
  }

  /**
   * Read one authenticated frame with its original transport index, or `undefined` at group end.
   * Errors from the pinned library (authentication, identity, oversize, exhausted, net) propagate;
   * none of them exposes an index. A read cancelled by `close()` rejects `cancelled`.
   */
  async read(): Promise<OwnedFrame | undefined> {
    if (this.#closed) throw new ReadRefused("closed");
    if (this.#busy) throw new ReadRefused("busy");
    this.#busy = true;
    const gen = this.#gen;
    this.#slot.reads = 0;
    this.#slot.index = undefined;
    try {
      let f: Awaited<ReturnType<ProtectedGroup["readFrame"]>>;
      try {
        f = await this.#p.readFrame();
      } catch (e) {
        if (gen !== this.#gen || this.#closed) throw new ReadRefused("cancelled");
        throw e;
      }
      if (gen !== this.#gen || this.#closed) throw new ReadRefused("cancelled");
      if (!f) {
        if (this.#slot.reads !== 1 || this.#slot.index !== undefined) throw new ReadRefused("fail_closed");
        return undefined;
      }
      const i = this.#slot.index;
      if (this.#slot.reads !== 1 || i === undefined || !Number.isInteger(i) || i < 0 || i > MAX_INDEX)
        throw new ReadRefused("fail_closed");
      return Object.freeze({ group: this.start, index: i, timestamp: f.timestamp, plaintext: f.plaintext.slice() });
    } finally {
      this.#slot.reads = 0;
      this.#slot.index = undefined;
      this.#busy = false;
    }
  }

  /** Cancel the read in flight and release the group. Idempotent; never throws. */
  close(): void {
    if (this.#closed) return;
    this.#gen++;
    this.#closed = true;
    quiet(() => this.#p.close());
    this.#owner.release(this);
  }
}
