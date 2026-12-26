/**
 * C2 local-origin bridges for moq-e2ee-01-wip (pinned moq 4a6f522), codec-agnostic.
 *
 * EncryptBridge: follows a plaintext broadcast on a LOCAL origin (never attached to a session) and
 * republishes every listed track of groups, plus the protected D4 `bridge.tracks` manifest, through
 * `@moq/e2ee` on the relay origin at `<label>/<opaque>/<epoch>`.
 *
 * DecryptBridge: drives the accepted C1 `InstancePolicy` for one credential/label: probes candidate
 * epochs through their manifest, reads every track with the owned per-group reader, gates each
 * authenticated frame through its C1 `TrackHandle`, and mirrors delivered plaintext synchronously
 * into a broadcast on a LOCAL origin for the watch component.
 *
 * Nothing plaintext (origin, stats, echo, names) is routed toward the relay by these classes. All
 * policy clocks are `performance.now()` (monotonic); the protected payload's timestamp is
 * unauthenticated and is only copied to the local mirror, never used for ordering.
 *
 * Ownership: every bridge-owned task (probe, read, copy, manifest write) is registered;
 * `retire()` / `close()` cancel synchronously and return a promise that resolves once those tasks
 * have settled. The one exception is a caller connector that ignores its abort signal: its
 * original promise may stay outstanding (`load.connecting`), bounded to one call; a remote it
 * yields late is closed. JavaScript cannot cancel an arbitrary promise. No report, policy call or
 * mirror write happens after `close()`, and no seal starts after `retire()`.
 */
import { Duration } from "@moq/clock";
import {
  type Broadcast as NetBroadcast,
  Error as NetErrors,
  type Group as NetGroup,
  type Origin,
  Path,
  StreamCode,
  Time,
  type Track as NetTrack,
} from "@moq/net";
import { Broadcast, type Credential, Epoch, Failure, type Generation, type Group, type Track } from "@moq/e2ee";
import {
  encodeManifest,
  ManifestGate,
  MANIFEST,
  MANIFEST_LIMITS,
  metadataDifference,
  nameError,
  windowFor,
  type MetadataDifference,
  type Snapshot,
  type TrackMeta,
} from "./manifest.ts";
import { OwnedGroup, OwnedTrack, ProtectedReader, ReadRefused, type OwnedFrame } from "./owned-reader.ts";
import { InstancePolicy, LIMITS, TrackHandle, type Subscription } from "./reader-policy.ts";

export type Timers = Readonly<{
  set: (fn: () => void, ms: number) => unknown;
  clear: (id: unknown) => void;
}>;
const realTimers: Timers = {
  set: (fn, ms) => setTimeout(fn, ms),
  clear: (id) => clearTimeout(id as ReturnType<typeof setTimeout>),
};
const SUB: NetTrack.Subscription = { delay: { max: Duration.millis(60_000) } };

/** Bridge-level bounds. These bound bridge memory and work over an object's whole lifetime. */
export const BRIDGE_LIMITS = Object.freeze({
  /** Distinct semantic names one publisher generation will ever create (its claims are permanent). */
  publisherNames: 128,
  /** Unsettled group copies per published track (all pumps); the oldest active one is aborted to admit a newer one, else refused. */
  publisherGroupsPerTrack: 32,
  /**
   * Probe-only consuming generations per reader (the accepted epoch's is kept apart). Never
   * evicted while reusable: when full, only epochs below the accepted mark (which C1 never selects
   * again) are released; otherwise a probe of a new epoch is refused (fail closed), so no epoch's
   * key accounting is ever rebound within the policy's life.
   */
  probeGenerations: LIMITS.candidates,
  /** Re-opens of a parked (removed, then listed again) track per rolling window, per name, per epoch. */
  reopensPerWindow: LIMITS.resubscribesPerTrack,
  /** Manifest writes in flight per publisher; further refreshes coalesce into one pending write. */
  manifestInFlight: 1,
  /** Rounds of settling owned tasks on retire/close before reporting a leak. */
  settleRounds: 64,
  /**
   * Quiet rule: a media name with no delivered frame for this long reads nothing below its mark
   * (its read floor rises from `mark - window` to the mark). It must stay below 30 s, the least
   * time the pinned reader lets pass before it asks a fill for a gap between two groups it
   * received (its cache's idle window, and the grace a 30 s max age gives the live feed).
   */
  quietFloorMs: 10_000,
  /**
   * A subscription that has a group and still no SUBSCRIBE_START after this long is failed and
   * replaced through C1. `windowMs / resubscribesPerTrack`, so that this failure, repeated, never
   * spends the name's resubscription budget by itself.
   */
  startWaitMs: LIMITS.windowMs / LIMITS.resubscribesPerTrack,
});

export type BridgeEvent =
  | { kind: "manifest_refused"; epoch: string; group: bigint; reason: string }
  | { kind: "manifest_applied"; epoch: string; group: bigint; names: readonly string[] }
  | MetadataDifference
  | { kind: "track_refused"; track: string; reason: string }
  | { kind: "track_parked" | "track_reopened"; track: string }
  | { kind: "frame_refused"; track: string; group: bigint; index: number; result: string }
  | { kind: "track_failed"; track: string; error: string; action: string }
  | { kind: "accepted" | "refreshed" | "probe_failed" | "probe_timeout" | "probe_ended" | "instance_ended"; epoch: string }
  | { kind: "probe_refused"; epoch: string; reason: "generation_limit" }
  | { kind: "listing_refused"; track: string; reason: string }
  | { kind: "listing_duplicate"; track: string }
  | { kind: "group_refused"; track: string; start: bigint; error: string }
  | { kind: "group_ended"; track: string; group: bigint; cause: "old" | "oversize" | "transport"; error: string }
  | { kind: "track_exhausted"; track: string; group: bigint }
  | { kind: "local_track_ended"; track: string; error: string };
export type Report = (e: BridgeEvent) => void;

const init = (m: TrackMeta): NetTrack.InfoInit => ({
  timescale: m.timescale as Time.Timescale | null,
  maxAge: m.maxAgeMs === null ? null : Duration.millis(m.maxAgeMs),
  priority: m.priority,
});
const errName = (e: unknown) =>
  e instanceof Failure ? `Failure:${e.code}` : e instanceof ReadRefused ? `Refused:${e.code}` : String((e as Error)?.message ?? e);
const ownCancel = (e: unknown) => e instanceof ReadRefused && (e.code === "cancelled" || e.code === "closed");
const authFailure = (e: unknown) => e instanceof Failure && (e.code === "authentication" || e.code === "identity");
/**
 * Typed classification of a protected group read error (never by message text):
 * - `auth`: authentication/identity Failure; ends the track at this pin (C1 `trackFailure`).
 * - `exhausted`: the generation's key for this name is spent; permanent for the epoch.
 * - `old`: net StreamCode.Old (0x34), the group exceeded the subscription delay budget.
 * - `oversize` / `transport`: this group only.
 */
type GroupErrorClass = "auth" | "exhausted" | "old" | "oversize" | "transport";
function classifyGroupError(e: unknown): GroupErrorClass {
  if (authFailure(e)) return "auth";
  if (e instanceof Failure && e.code === "exhausted") return "exhausted";
  if (e instanceof Failure && e.code === "oversize") return "oversize";
  if (e instanceof NetErrors.Stream && e.code === StreamCode.Old) return "old";
  return "transport";
}
/** The error every protected track and group of a retired generation is aborted with. */
export class Retired extends Error {
  constructor() {
    super("publisher generation retired");
  }
}

/** Registry of owned asynchronous tasks, so teardown can wait for every one to settle. */
class Tasks {
  #set = new Set<Promise<unknown>>();
  spawn(p: Promise<unknown>): void {
    const q: Promise<unknown> = p.then(
      () => {},
      () => {},
    );
    this.#set.add(q);
    void q.then(() => this.#set.delete(q));
  }
  get size(): number {
    return this.#set.size;
  }
  /** Resolve true once no task is pending (tasks may spawn tasks: bounded rounds). */
  async settle(rounds: number): Promise<boolean> {
    for (let i = 0; i < rounds && this.#set.size; i++) await Promise.allSettled([...this.#set]);
    return this.#set.size === 0;
  }
}

// ---------------------------------------------------------------- publisher

export type EncryptOptions = Readonly<{
  /** Local-only origin holding the plaintext broadcast (publish component). */
  local: Origin.Producer;
  localPath: Path.Valid;
  /** The origin a relay session serves. Must not be `local`. */
  relay: Origin.Producer;
  /** Absolute `<room-root>/<label>/<opaque>/<epoch>` for this generation. */
  path: Path.Valid;
  generation: Generation.Producer;
  refreshMs?: number;
  timers?: Timers;
  report?: Report;
}>;

type Copy = { local: NetGroup.Consumer; out: Group.Producer };
/** One local subscription of a published name. `copies`: its ACTIVE copies, by group start. */
type Pump = { sub: NetTrack.Subscriber; copies: Map<bigint, Copy> };
/**
 * A published semantic track, for the generation's life. `permits` holds every copy task of this
 * track that has not yet SETTLED, from any pump, current or replaced: active copies, rotated-out
 * copies and copies of a removed/replaced local track. A permit is taken before the group is
 * allocated and released only in the copy task's `finally`, i.e. after its awaited pinned write
 * settled (an aborted group's queued write settles only when the per-track serial pump reaches
 * it). Admission counts `permits`, so neither rotation nor pump replacement can reset the bound.
 */
type Published = { out: Track.Producer; newest: bigint; pump: Pump | undefined; permits: Set<Copy> };

/**
 * One publisher generation. Keep it across camera toggles; mint a new one for a fresh producer.
 *
 * Retirement contract (spec "Removal retires old publication immediately"): `retire()` sets a
 * synchronous fence and aborts every protected track and group of this generation before it
 * returns. After it returns: (1) this bridge starts no new AES-GCM seal: every write the pinned
 * serial pump had queued is rejected by the abort before its nonce is admitted, and every bridge
 * path checks the fence immediately before calling `writeFrame`; (2) at most one seal per
 * protected track that the pinned pump had already started before `retire()` may complete, and
 * its ciphertext is discarded by the pinned post-encrypt check, never written to the network;
 * (3) no protected track or group is allocated; local plaintext readers are closed.
 */
export class EncryptBridge {
  #o: EncryptOptions;
  #timers: Timers;
  #report: Report;
  #route: ReturnType<Origin.Producer["route"]> | undefined;
  #bc: Broadcast.Producer | undefined;
  #manifest: Track.Producer | undefined;
  #manifestGroups = new Set<Group.Producer>();
  #manifestPending = false;
  #lastManifest = -1n;
  #tracks = new Map<string, Published>();
  #listed = new Map<string, TrackMeta>();
  #following: { close(): void } | undefined;
  #listing: { close(): void } | undefined;
  #refresh: unknown;
  #retired = false;
  #tasks = new Tasks();

  constructor(o: EncryptOptions) {
    if ((o.local as unknown) === (o.relay as unknown)) throw new TypeError("plaintext origin must not be the relay origin");
    if (Path.parts(o.path).at(-1) !== o.generation.epoch) throw new TypeError("path must end with this generation's epoch");
    this.#o = o;
    this.#timers = o.timers ?? realTimers;
    this.#report = o.report ?? (() => {});
  }

  /** Current snapshot as published (diagnostics). */
  get snapshot(): Snapshot {
    return new Map(this.#listed);
  }
  get retired(): boolean {
    return this.#retired;
  }
  /**
   * Diagnostics: distinct names created; `copies` = unsettled copy tasks of every track (active +
   * draining, across current and replaced pumps); `active` = copies of current pumps; `tasks` =
   * every pending owned task.
   */
  get load(): Readonly<{ names: number; copies: number; active: number; tasks: number }> {
    let copies = 0;
    let active = 0;
    for (const t of this.#tracks.values()) {
      copies += t.permits.size;
      active += t.pump?.copies.size ?? 0;
    }
    return { names: this.#tracks.size, copies, active, tasks: this.#tasks.size };
  }

  /** Follow the local broadcast and start publishing. Resolves early (doing nothing) if retired. */
  async start(): Promise<void> {
    const following = this.#o.local.follow(this.#o.localPath);
    this.#following = following;
    let plain: NetBroadcast.Consumer | undefined;
    while (!this.#retired && !(plain = following.active.peek()))
      await Promise.race([following.active.changed(), following.closed]);
    if (this.#retired || !plain) return;
    const route = this.#o.relay.route(this.#o.path, {
      hidden: true,
      instance: { id: Epoch.instance(this.#o.generation.epoch), epoch: 0n },
    });
    this.#route = route;
    this.#bc = new Broadcast.Producer(route.broadcast, this.#o.generation);
    const manifest = await this.#bc.createTrack(MANIFEST, { timescale: Time.Timescale.MILLI });
    if (this.#retired) return manifest.abort(new Retired());
    this.#manifest = manifest;
    this.#publish();
    route.announce();
    this.#refresh = this.#tick();
    const tracks = plain.tracks();
    this.#listing = tracks as unknown as { close(): void };
    this.#tasks.spawn(this.#listen(plain, tracks));
  }

  #tick(): unknown {
    return this.#timers.set(() => {
      if (this.#retired) return;
      this.#publish();
      this.#refresh = this.#tick();
    }, this.#o.refreshMs ?? 1000);
  }

  async #listen(plain: NetBroadcast.Consumer, tracks: ReturnType<NetBroadcast.Consumer["tracks"]>): Promise<void> {
    try {
      for (let ev = await tracks.next(); ev && !this.#retired; ev = await tracks.next()) {
        if (ev.kind === "added") await this.#added(plain, ev);
        else if (ev.kind === "removed" || ev.kind === "finished") {
          this.#stopPump(this.#tracks.get(ev.name));
          if (this.#listed.delete(ev.name)) this.#publish();
        }
      }
    } catch (e) {
      if (!this.#retired) this.#report({ kind: "listing_refused", track: "*", reason: errName(e) });
    }
  }

  async #added(plain: NetBroadcast.Consumer, ev: { name: string; datagrams?: boolean; info: any }): Promise<void> {
    if (ev.datagrams) return this.#report({ kind: "listing_refused", track: ev.name, reason: "datagrams_unsupported" });
    const bad = nameError(ev.name);
    if (bad) return this.#report({ kind: "listing_refused", track: ev.name, reason: bad });
    const meta: TrackMeta = {
      timescale: ev.info.timescale ?? null,
      maxAgeMs: ev.info.maxAge ? Number(ev.info.maxAge.asMillis()) : null,
      priority: ev.info.priority ?? 0,
    };
    if (!this.#listed.has(ev.name) && this.#listed.size >= MANIFEST_LIMITS.entries)
      return this.#report({ kind: "listing_refused", track: ev.name, reason: "too_many_entries" });
    let t = this.#tracks.get(ev.name);
    if (t) this.#report({ kind: "listing_duplicate", track: ev.name });
    else {
      // Lifetime bound, checked before allocation: a generation's name claims are permanent.
      if (this.#tracks.size >= BRIDGE_LIMITS.publisherNames)
        return this.#report({ kind: "listing_refused", track: ev.name, reason: "name_limit" });
      const out = await this.#bc!.createTrack(ev.name, init(meta));
      if (this.#retired) return out.abort(new Retired());
      // Re-check: another listing of the same name may have raced this await.
      t = this.#tracks.get(ev.name);
      if (t) out.abort(new Error("duplicate"));
      else {
        t = { out, newest: -1n, pump: undefined, permits: new Set() };
        this.#tracks.set(ev.name, t);
      }
    }
    this.#listed.set(ev.name, meta);
    this.#publish();
    // One pump per name: a re-listing replaces the previous local subscription.
    this.#stopPump(t);
    const pump: Pump = { sub: plain.track(ev.name).subscribe(SUB), copies: new Map() };
    t.pump = pump;
    this.#tasks.spawn(this.#pump(ev.name, t, pump));
  }

  #stopPump(t: Published | undefined): void {
    const p = t?.pump;
    if (!p) return;
    t!.pump = undefined;
    p.sub.close();
    // Removed/replaced: abort (a queued write is rejected before nonce admission). Each copy keeps
    // its permit on the published track until its task settles.
    for (const c of p.copies.values()) {
      c.local.close();
      c.out.abort(new Error("replaced"));
    }
    p.copies.clear();
  }

  async #pump(name: string, t: Published, pump: Pump): Promise<void> {
    try {
      for (let g = await pump.sub.recvGroup(); g; g = await pump.sub.recvGroup()) {
        if (this.#retired || t.pump !== pump) return g.close();
        // Shared across re-listings: an equal or older start would reuse nonces and is refused upstream.
        if (g.start <= t.newest) {
          g.close();
          continue;
        }
        // Bound: rotate the oldest active copy out (abort: its queued write is rejected before
        // nonce admission); if every slot is still draining, refuse this group before allocating.
        if (t.permits.size >= BRIDGE_LIMITS.publisherGroupsPerTrack && pump.copies.size > 0) {
          const [start, oldest] = pump.copies.entries().next().value!;
          pump.copies.delete(start);
          oldest.local.close();
          oldest.out.abort(new Error("rotated"));
        }
        if (t.permits.size >= BRIDGE_LIMITS.publisherGroupsPerTrack) {
          this.#report({ kind: "group_refused", track: name, start: g.start, error: "pending_limit" });
          g.close();
          continue;
        }
        t.newest = g.start;
        let out: Group.Producer;
        try {
          out = t.out.createGroup(g.start);
        } catch (e) {
          this.#report({ kind: "group_refused", track: name, start: g.start, error: errName(e) });
          g.close();
          continue;
        }
        const copy: Copy = { local: g, out };
        t.permits.add(copy);
        pump.copies.set(g.start, copy);
        this.#tasks.spawn(this.#copy(name, t, pump, copy));
      }
    } catch (e) {
      if (!this.#retired && t.pump === pump) this.#report({ kind: "local_track_ended", track: name, error: errName(e) });
    } finally {
      pump.sub.close();
    }
  }

  async #copy(name: string, t: Published, pump: Pump, c: Copy): Promise<void> {
    try {
      for (let f = await c.local.readFrame(); f; f = await c.local.readFrame()) {
        // Fence immediately before the seal is enqueued.
        if (this.#retired || pump.copies.get(c.local.start) !== c) return;
        await c.out.writeFrame(f.timestamp, f.payload);
      }
      if (!this.#retired) c.out.finish();
    } catch (e) {
      if (this.#retired) return;
      c.out.abort(e instanceof Error ? e : new Error(String(e)));
      this.#report({ kind: "group_refused", track: name, start: c.local.start, error: errName(e) });
    } finally {
      if (pump.copies.get(c.local.start) === c) pump.copies.delete(c.local.start);
      c.local.close();
      t.permits.delete(c); // released only now: the awaited pinned write has settled
    }
  }

  /**
   * Write one complete current snapshot in a new, strictly greater manifest group. At most
   * `manifestInFlight` writes are outstanding; calls meanwhile coalesce into ONE pending write of
   * the then-current snapshot, issued when the in-flight write settles. Bounded regardless of how
   * many refresh ticks or track changes arrive while a seal is held.
   */
  #publish(): void {
    if (!this.#manifest || this.#retired) return;
    if (this.#manifestGroups.size >= BRIDGE_LIMITS.manifestInFlight) {
      this.#manifestPending = true;
      return;
    }
    this.#manifestPending = false;
    const nowMs = BigInt(Math.floor(Date.now()));
    const start = nowMs > this.#lastManifest ? nowMs : this.#lastManifest + 1n;
    this.#lastManifest = start;
    const bytes = encodeManifest(this.#listed);
    const g = this.#manifest.createGroup(start);
    this.#manifestGroups.add(g);
    this.#tasks.spawn(
      g
        .writeFrame(Time.Timestamp.fromMillis(Number(start)), bytes)
        .then(() => g.finish())
        .finally(() => {
          this.#manifestGroups.delete(g);
          if (this.#manifestPending && !this.#retired) this.#publish();
        }),
    );
  }

  /**
   * Retire this generation (see the class contract). Synchronous fence and abort; the returned
   * promise resolves true once every owned task has settled. Idempotent.
   */
  retire(): Promise<boolean> {
    if (!this.#retired) {
      this.#retired = true;
      this.#timers.clear(this.#refresh);
      const err = new Retired();
      this.#manifestPending = false;
      for (const g of this.#manifestGroups) g.abort(err);
      this.#manifest?.abort(err);
      for (const t of this.#tracks.values()) {
        const p = t.pump;
        t.pump = undefined;
        if (p) {
          p.sub.close();
          for (const c of p.copies.values()) {
            c.local.close();
            c.out.abort(err);
          }
          p.copies.clear();
        }
        t.out.abort(err);
      }
      this.#listing?.close();
      this.#following?.close();
      this.#bc?.close();
      this.#route?.withdraw();
    }
    return this.#tasks.settle(BRIDGE_LIMITS.settleRounds);
  }
}

// ---------------------------------------------------------------- reader

/** `timescale`: the authenticated manifest timescale the mirror track was built with (authoritative). */
/** `ended`: mirror groups aborted after an input group error; never re-opened (bounded). */
type MirrorTrack = { out: NetTrack.Producer; groups: Map<bigint, NetGroup.Producer>; timescale: number | null; ended: Set<bigint> };

/**
 * The frame's timestamp expressed in the mirror track's authoritative timescale. The decrypted
 * frame's timestamp is the transport's (e.g. moq-lite-05/06 carry a scale-less track at 1000), so
 * writing it unchanged into a null-scale mirror throws TimestampMismatch. Null: the pinned
 * scale-less convention, unscaled at the group key. Timed: converted. Undefined when an unscaled
 * transport timestamp cannot be placed on a timed mirror.
 */
function mirrorTimestamp(m: MirrorTrack, f: OwnedFrame): Time.Timestamp | undefined {
  const t = f.timestamp as Time.Timestamp;
  if (m.timescale === null) return Time.Timestamp.unscaled(f.group);
  if (t.scale === undefined) return undefined;
  if (t.scale === m.timescale) return t;
  try {
    // The pinned checked conversion throws RangeError when the value cannot be represented.
    return new Time.Timestamp(t.as(m.timescale as Time.Timescale), m.timescale as Time.Timescale);
  } catch {
    return undefined;
  }
}
/** State of the ACCEPTED epoch; survives the session ending and the same epoch being re-accepted. */
type EpochState = {
  epoch: string;
  generation: Generation.Consumer;
  gate: ManifestGate;
  /** Authenticated metadata of names C1 admitted (never of refused names). */
  meta: Map<string, TrackMeta>;
  route: ReturnType<Origin.Producer["route"]> | undefined;
  announced: boolean;
  /** Mirrors live as long as the epoch's marks: parking never closes or resets them. */
  mirrors: Map<string, MirrorTrack>;
  /** Re-open times per name, epoch-scoped so session replacement cannot refill it. */
  reopens: Map<string, number[]>;
  /** Names whose key this epoch's generation has spent: never subscribed again in this epoch. */
  exhausted: Set<string>;
};
type Media = {
  handle: TrackHandle;
  track: OwnedTrack | undefined;
  parked: boolean;
  /** Policy clock at the newest delivered frame of this name (at admission before any). */
  delivered: number;
};
type Session = {
  sub: Subscription;
  es: EpochState;
  reader: ProtectedReader;
  media: Map<string, Media>;
  opens: Promise<unknown>;
  retries: Set<unknown>;
  ended: boolean;
};

export type DecryptOptions = Readonly<{
  policy: InstancePolicy;
  credential: Credential;
  /**
   * Resolve the relay broadcast for `<label>/<opaque>/<epoch>`, or undefined if gone. Owned and
   * cancellable: when `signal` aborts (probe deadline, bridge close) the connector must release
   * whatever it holds (e.g. close its Following) and settle promptly. A connector that ignores the
   * signal is tolerated but bounded: the bridge starts no further probe while one connector call
   * is outstanding, and closes a remote that resolves late. See `followConnector`.
   */
  connect: (epoch: string, signal: AbortSignal) => Promise<NetBroadcast.Consumer | undefined>;
  /** Local-only origin the watch component reads. The caller must never attach it to a session. */
  local: Origin.Producer;
  localPath: Path.Valid;
  now?: () => number;
  timers?: Timers;
  report?: Report;
}>;

const owned = new WeakSet<InstancePolicy>();

export class DecryptBridge {
  #o: DecryptOptions;
  #p: InstancePolicy;
  #now: () => number;
  #timers: Timers;
  #report: Report;
  /** Accepted epoch state. At most the current mark's (lower epochs are released on acceptance). */
  #epochs = new Map<string, EpochState>();
  /**
   * Consuming generations of probed, not (yet) accepted epochs, at most
   * `BRIDGE_LIMITS.probeGenerations`. Never evicted while reusable: an epoch's generation (and so
   * its pinned key accounting) is kept for the policy's life and released only once the epoch is
   * below the accepted mark; a new epoch is refused (`probe_refused`) when the cache is full.
   */
  #gens = new Map<string, Generation.Consumer>();
  #probe: { sub: Subscription; epoch: string; reader?: ProtectedReader; timer: unknown; done: boolean; abort: AbortController } | undefined;
  /** The single outstanding connector call (settled or not), so pending connections never pile up. */
  #connecting: Promise<unknown> | undefined;
  #session: Session | undefined;
  #wake: unknown;
  #closed = false;
  #tasks = new Tasks();

  constructor(o: DecryptOptions) {
    // One bridge owns a policy for its life: generation accounting below is per policy life, so a
    // second bridge on the same policy could rebind keys this one has spent.
    if (owned.has(o.policy)) throw new TypeError("policy already owned by a DecryptBridge");
    owned.add(o.policy);
    this.#o = o;
    this.#p = o.policy;
    this.#now = o.now ?? (() => performance.now());
    this.#timers = o.timers ?? realTimers;
    this.#report = o.report ?? (() => {});
  }

  get policy(): InstancePolicy {
    return this.#p;
  }
  /** Diagnostics: the C1 tracker window (group-start units) of a name in the current session. */
  trackWindow(name: string): bigint | undefined {
    return this.#session?.media.get(name)?.handle.window;
  }
  /** Diagnostics: the accepted epoch's applied snapshot group, if any. */
  applied(epoch: string): bigint | undefined {
    return this.#epochs.get(epoch)?.gate.applied?.group;
  }
  /** Diagnostics: retained state sizes, for bound tests. */
  get load(): Readonly<{ epochs: number; generations: number; media: number; meta: number; mirrors: number; tasks: number; connecting: number }> {
    let meta = 0;
    let mirrors = 0;
    for (const es of this.#epochs.values()) {
      meta += es.meta.size;
      mirrors += es.mirrors.size;
    }
    return {
      epochs: this.#epochs.size,
      generations: this.#gens.size,
      media: this.#session?.media.size ?? 0,
      meta,
      mirrors,
      tasks: this.#tasks.size,
      connecting: this.#connecting ? 1 : 0,
    };
  }

  #emit(e: BridgeEvent): void {
    if (!this.#closed) this.#report(e);
  }

  // Announcement feed (relative `<label>/<opaque>/<epoch>` paths), forwarded to C1.
  announce(path: string): ReturnType<InstancePolicy["announce"]> {
    if (this.#closed) return "invalid";
    const r = this.#p.announce(path);
    this.#kick();
    return r;
  }
  withdraw(path: string): void {
    if (this.#closed) return;
    this.#p.withdraw(path);
    this.#kick();
  }
  reconcile(active: Iterable<string>): ReturnType<InstancePolicy["reconcile"]> {
    if (this.#closed) return "incomplete";
    const r = this.#p.reconcile(active);
    this.#kick();
    return r;
  }

  /** Try the next eligible candidate now; schedules itself while candidates wait on backoff. */
  #kick(): void {
    if (this.#closed) return;
    this.#timers.clear(this.#wake);
    this.#wake = undefined;
    if (!this.#probe && !this.#connecting) {
      const now = this.#now();
      const epoch = this.#p.nextCandidate(now);
      if (epoch && epoch !== this.#session?.es.epoch) this.#tasks.spawn(this.#startProbe(epoch, now));
    }
    this.#wake = this.#timers.set(() => this.#kick(), 250);
  }

  /** The accepted epoch (C1's mark as this bridge knows it), if any. */
  #mark(): string | undefined {
    let m: string | undefined;
    for (const e of this.#epochs.keys()) if (m === undefined || e > m) m = e;
    return m;
  }

  /**
   * The one consuming generation for `epoch` for the policy's life, or undefined when the probe
   * cache is full of reusable epochs (fail closed). An epoch's generation is released only when
   * the epoch falls below the accepted mark, after which C1 never selects it again; so no
   * reusable epoch is ever rebound to fresh key accounting.
   */
  #generation(epoch: string): Generation.Consumer | undefined {
    const accepted = this.#epochs.get(epoch);
    if (accepted) return accepted.generation;
    const known = this.#gens.get(epoch);
    if (known) return known;
    if (this.#gens.size >= BRIDGE_LIMITS.probeGenerations) {
      this.#releaseBelowMark();
      if (this.#gens.size >= BRIDGE_LIMITS.probeGenerations) return undefined;
    }
    const g = this.#o.credential.consume(epoch as Epoch.Valid);
    this.#gens.set(epoch, g);
    return g;
  }

  #releaseBelowMark(): void {
    const mark = this.#mark();
    if (mark === undefined) return;
    for (const e of [...this.#gens.keys()]) if (e < mark) this.#gens.delete(e);
  }

  async #startProbe(epoch: string, now: number): Promise<void> {
    const sub = this.#p.subscribe(epoch, now);
    if (!sub) return;
    const probe = {
      sub,
      epoch,
      reader: undefined as ProtectedReader | undefined,
      timer: undefined as unknown,
      done: false,
      abort: new AbortController(),
    };
    this.#probe = probe;
    const gone = () => probe.done || this.#closed;
    const finish = (kind: "probe_timeout" | "probe_failed" | "probe_ended" | undefined) => {
      if (probe.done) return;
      probe.done = true;
      probe.abort.abort();
      this.#timers.clear(probe.timer);
      if (this.#probe === probe) this.#probe = undefined;
      if (kind) this.#emit({ kind, epoch });
      this.#kick();
    };
    // The policy owns the 1500 ms deadline from subscription; this timer releases all probe work:
    // it aborts the connector call and closes the probe's reader and subscriptions.
    probe.timer = this.#timers.set(() => {
      if (gone()) return;
      this.#p.tick(this.#now());
      probe.reader?.close();
      finish("probe_timeout");
    }, LIMITS.probeDeadlineMs + 1);
    let reader: ProtectedReader | undefined;
    const generation = this.#generation(epoch);
    if (!generation) {
      // Fail closed without transport: C1 treats it like a manifest subscription ended early.
      this.#p.probeEnded(sub, this.#now());
      this.#emit({ kind: "probe_refused", epoch, reason: "generation_limit" });
      return finish(undefined);
    }
    try {
      const remote = await this.#connect(epoch, probe.abort.signal);
      if (gone()) return remote?.close();
      if (!remote) {
        this.#p.probeEnded(sub, this.#now());
        return finish("probe_ended");
      }
      reader = new ProtectedReader(remote, generation);
      probe.reader = reader;
      const manifest = await reader.open(MANIFEST, SUB);
      for (;;) {
        if (gone()) return reader.close();
        const g = await manifest.recvGroup();
        if (gone()) return reader.close();
        if (!g) {
          this.#p.probeEnded(sub, this.#now());
          reader.close();
          return finish("probe_ended");
        }
        const f = await g.read();
        if (gone()) return reader.close();
        if (!f) {
          g.close();
          continue;
        }
        // A frame the pinned library opened: authenticated. Only now may the policy hear success.
        const acc = this.#p.authenticated(sub, MANIFEST, this.#now());
        if (acc !== "accepted") {
          reader.close();
          return finish("probe_ended");
        }
        finish(undefined);
        this.#accept(sub, epoch, reader, manifest, g, f);
        return;
      }
    } catch (e) {
      reader?.close();
      if (gone()) return;
      if (authFailure(e)) {
        this.#p.rejectCandidate(sub, this.#now());
        return finish("probe_failed");
      }
      this.#p.probeEnded(sub, this.#now());
      return finish("probe_ended");
    }
  }

  /**
   * Call the connector once, owning the call: the returned promise settles at the latest when
   * `signal` aborts. The underlying call stays registered as the single outstanding connection
   * until it settles; a remote it yields after the abort is closed and never used.
   */
  #connect(epoch: string, signal: AbortSignal): Promise<NetBroadcast.Consumer | undefined> {
    const call = Promise.resolve().then(() => this.#o.connect(epoch, signal));
    const tracked = call.then(
      (remote) => {
        if (signal.aborted) remote?.close();
      },
      () => {},
    );
    this.#connecting = tracked;
    void tracked.then(() => {
      if (this.#connecting === tracked) this.#connecting = undefined;
      this.#kick();
    });
    return new Promise((resolve, reject) => {
      const onAbort = () => resolve(undefined);
      if (signal.aborted) return onAbort();
      signal.addEventListener("abort", onAbort, { once: true });
      call.then(
        (r) => {
          signal.removeEventListener("abort", onAbort);
          resolve(r);
        },
        (e) => {
          signal.removeEventListener("abort", onAbort);
          reject(e);
        },
      );
    });
  }

  #accept(sub: Subscription, epoch: string, reader: ProtectedReader, manifest: OwnedTrack, first: OwnedGroup, f: OwnedFrame): void {
    const prior = this.#session;
    if (prior) this.#teardown(prior);
    // A greater accepted epoch releases every lower epoch's state (C1 released its marks too).
    for (const [e, s] of this.#epochs)
      if (e < epoch) {
        this.#releaseEpoch(s);
        this.#epochs.delete(e);
      }
    let es = this.#epochs.get(epoch);
    if (!es) {
      es = {
        epoch,
        generation: reader.generation,
        gate: new ManifestGate(),
        meta: new Map(),
        route: undefined,
        announced: false,
        mirrors: new Map(),
        reopens: new Map(),
        exhausted: new Set(),
      };
      this.#epochs.set(epoch, es);
      this.#gens.delete(epoch);
    }
    this.#releaseBelowMark();
    const session: Session = { sub, es, reader, media: new Map(), opens: Promise.resolve(), retries: new Set(), ended: false };
    this.#session = session;
    this.#emit({ kind: "accepted", epoch });
    const h = this.#p.track(sub, MANIFEST, 0n, es.gate, this.#now());
    if (!(h instanceof TrackHandle)) {
      this.#emit({ kind: "track_refused", track: MANIFEST, reason: h.kind });
      return this.#endSession(session);
    }
    this.#manifestFrame(session, h, f);
    this.#tasks.spawn(this.#drainManifestGroup(session, h, first).then(() => this.#readManifest(session, h, manifest)));
  }

  #releaseEpoch(s: EpochState): void {
    for (const m of s.mirrors.values()) m.out.close();
    s.mirrors.clear();
    s.meta.clear();
    s.route?.withdraw();
  }

  #manifestFrame(session: Session, h: TrackHandle, f: OwnedFrame): void {
    if (session.ended) return;
    const r = h.frame({ group: f.group, index: f.index, authenticated: true });
    if (r !== "deliver") return this.#emit({ kind: "frame_refused", track: MANIFEST, group: f.group, index: f.index, result: r });
    const es = session.es;
    const res = es.gate.offer(f.group, f.index, f.plaintext);
    if (res.kind === "refused") return this.#emit({ kind: "manifest_refused", epoch: es.epoch, group: f.group, reason: res.reason });
    this.#emit({ kind: "manifest_applied", epoch: es.epoch, group: res.group, names: [...res.snapshot.keys()] });
    this.#applySnapshot(session, res.snapshot);
  }

  async #drainManifestGroup(session: Session, h: TrackHandle, g: OwnedGroup): Promise<void> {
    try {
      for (let f = await g.read(); f && !session.ended; f = await g.read()) this.#manifestFrame(session, h, f);
    } finally {
      g.close();
    }
  }

  async #readManifest(session: Session, h: TrackHandle, track: OwnedTrack): Promise<void> {
    try {
      for (;;) {
        const g = await track.recvGroup();
        if (session.ended || !h.current) return g?.close();
        // Transport ended the accepted instance's manifest: end the session, keep its epoch state.
        if (!g) return this.#endSession(session);
        await this.#drainManifestGroup(session, h, g);
      }
    } catch (e) {
      if (session.ended || ownCancel(e) || !h.current) return;
      // Only an authentication/identity failure is a track failure; a transport error on the
      // manifest (publisher retired, relay dropped the broadcast) ends the session.
      if (authFailure(e)) return this.#trackFailed(session, h, MANIFEST, e);
      this.#endSession(session);
    }
  }

  /**
   * Apply one authenticated, validated snapshot. Every new name is admitted by C1 BEFORE any
   * metadata or mirror is allocated, so C1's 128 names per accepted instance bound this epoch's
   * metadata, mirrors and subscriptions for its whole lifetime, across any number of snapshots.
   * A name dropped from the snapshot is parked: only its transport subscription closes; its mirror
   * track, open mirror groups, C1 handle and mark remain; listing it again re-opens it
   * (rate-bounded per epoch).
   */
  #applySnapshot(session: Session, snap: Snapshot): void {
    const es = session.es;
    if (!es.route) es.route = this.#o.local.route(this.#o.localPath, { hidden: true });
    for (const [name, m] of session.media) if (!snap.has(name) && !m.parked) this.#park(session, name, m);
    for (const [name, meta] of snap) {
      const known = session.media.get(name);
      if (known) {
        this.#updateMeta(es, name, meta);
        if (known.parked) this.#reopen(session, name, known);
        continue;
      }
      const r = this.#p.track(session.sub, name, windowFor(name, es.meta.get(name) ?? meta), es.mirrors, this.#now());
      if (!(r instanceof TrackHandle)) {
        this.#emit({ kind: "track_refused", track: name, reason: "reason" in r ? r.reason : r.kind });
        if (r.kind === "unavailable_retryable" && r.reason === "retry_wait") this.#scheduleRetry(session, name, r.retryAt);
        continue;
      }
      // Admitted: only now allocate metadata and the mirror track.
      this.#updateMeta(es, name, meta);
      this.#mirror(es, name);
      const media: Media = { handle: r, track: undefined, parked: false, delivered: this.#now() };
      session.media.set(name, media);
      this.#tasks.spawn(this.#runTrack(session, name, media));
    }
    if (!es.announced) {
      es.announced = true;
      es.route.announce();
    }
  }

  #updateMeta(es: EpochState, name: string, meta: TrackMeta): void {
    const prior = es.meta.get(name);
    // A later snapshot cannot change a tracker's window (fixed for the mark's life): report it.
    if (prior && windowFor(name, prior) !== windowFor(name, meta)) {
      const d = metadataDifference(name, meta, undefined, windowFor(name, prior));
      if (d) this.#emit(d);
    }
    es.meta.set(name, meta);
  }

  /**
   * Park a name dropped from the snapshot: close its transport subscription only. Its local
   * mirror track and open mirror groups, its C1 handle, mark and resubscription budget all stay,
   * so a re-listing continues the same mirror groups strictly above the mark. A frame is marked
   * only in the same synchronous step that writes it to the mirror, so cancelling an in-flight
   * read cannot mark a frame the mirror lacks.
   */
  #park(session: Session, name: string, m: Media): void {
    m.parked = true;
    m.track?.close();
    m.track = undefined;
    this.#emit({ kind: "track_parked", track: name });
  }

  /**
   * Re-open a parked name. A live (never failed) handle re-opens uncharged to C1's failure
   * budget, rate-bounded per name per epoch; a handle a failure retired goes through C1's charged
   * `track()` / `retry_wait`, exactly as a failure resubscription would.
   */
  #reopen(session: Session, name: string, m: Media): void {
    const es = session.es;
    if (es.exhausted.has(name)) return this.#emit({ kind: "track_refused", track: name, reason: "exhausted" });
    const now = this.#now();
    const times = (es.reopens.get(name) ?? []).filter((t) => t > now - LIMITS.windowMs);
    es.reopens.set(name, times);
    if (times.length >= BRIDGE_LIMITS.reopensPerWindow) return this.#emit({ kind: "track_refused", track: name, reason: "reopen_rate" });
    if (!m.handle.current) {
      const r = this.#restartHandle(session, name);
      if (!(r instanceof TrackHandle)) {
        this.#emit({ kind: "track_refused", track: name, reason: "reason" in r ? r.reason : r.kind });
        if (r.kind === "unavailable_retryable" && r.reason === "retry_wait") this.#scheduleRetry(session, name, r.retryAt);
        return;
      }
      m.handle = r;
    }
    times.push(now);
    m.parked = false;
    this.#emit({ kind: "track_reopened", track: name });
    this.#tasks.spawn(this.#runTrack(session, name, m));
  }

  #mirror(es: EpochState, name: string): MirrorTrack {
    let m = es.mirrors.get(name);
    if (!m) {
      const meta = es.meta.get(name)!;
      m = { out: es.route!.broadcast.createTrack(name, init(meta)), groups: new Map(), timescale: meta.timescale, ended: new Set() };
      es.mirrors.set(name, m);
    }
    return m;
  }

  /** Synchronously mirror one delivered frame (same step as the `deliver` result). */
  /**
   * The local mirror group for `key`, allocated BEFORE the C1 gate so a frame is marked only when
   * it has somewhere to go. Undefined if that mirror group was ended by an input error, or the
   * local producer refuses the key.
   */
  #mirrorGroup(m: MirrorTrack, key: bigint): NetGroup.Producer | undefined {
    if (m.ended.has(key)) return undefined;
    let g = m.groups.get(key);
    if (g) return g;
    try {
      g = m.out.createGroup(key);
    } catch {
      return undefined;
    }
    m.groups.set(key, g);
    while (m.groups.size > LIMITS.startsPerTrack) {
      const oldest = [...m.groups.keys()].reduce((a, b) => (a < b ? a : b));
      m.groups.get(oldest)!.finish();
      m.groups.delete(oldest);
    }
    return g;
  }

  /** Terminally end one mirror group with `error`, waking its held readers. Bounded memory. */
  #endMirrorGroup(m: MirrorTrack | undefined, key: bigint, error: Error): void {
    if (!m) return;
    m.groups.get(key)?.abort(error);
    m.groups.delete(key);
    m.ended.add(key);
    while (m.ended.size > LIMITS.startsPerTrack) {
      const oldest = [...m.ended].reduce((a, b) => (a < b ? a : b));
      m.ended.delete(oldest);
    }
  }

  #write(g: NetGroup.Producer, f: OwnedFrame, timestamp: Time.Timestamp): void {
    g.writeFrame({ payload: f.plaintext, timestamp });
  }

  async #runTrack(session: Session, name: string, m: Media): Promise<void> {
    const h = m.handle;
    const es = session.es;
    if (es.exhausted.has(name)) return this.#emit({ kind: "track_refused", track: name, reason: "exhausted" });
    const meta = es.meta.get(name)!;
    const diff = metadataDifference(name, meta, undefined, h.window);
    if (diff) this.#emit(diff);
    let track: OwnedTrack;
    try {
      const opened = session.opens.then(() => session.reader.open(name, SUB));
      session.opens = opened.catch(() => {});
      track = await opened;
    } catch (e) {
      if (!session.ended && !ownCancel(e) && h.current) this.#trackFailed(session, h, name, e);
      return;
    }
    if (session.ended || !h.current || m.parked || m.handle !== h) return track.close();
    m.track = track;
    const current = () => !session.ended && h.current && m.track === track && !track.closed;
    // A resubscription keeps the mark: C1 refuses every group below its window, so none is read.
    const mark = h.mark;
    if (mark) track.floor(mark.group - h.window);
    // The quiet rule, checked when it falls due for as long as this subscription is current.
    const quiet = () => {
      if (!current()) return;
      const left = this.#quietFloor(m, track);
      this.#later(session, quiet, left > 0 ? left + 1 : BRIDGE_LIMITS.quietFloorMs);
    };
    quiet();
    // Nothing is read before SUBSCRIBE_START (OwnedTrack.recvGroup). A relay that sends a group
    // and no START would hold this name silent for good: once a group is known, START gets
    // `startWaitMs`, then the subscription fails like any other and C1 decides its replacement.
    // A track with no group yet is not timed: its START may rightly wait for a first group.
    this.#tasks.spawn(
      track.arrived().then(() => {
        if (!current() || track.started) return;
        this.#later(
          session,
          () => {
            if (current() && !track.started) this.#trackFailed(session, h, name, new ReadRefused("start"));
          },
          BRIDGE_LIMITS.startWaitMs,
        );
      }),
    );
    this.#tasks.spawn(
      track.info().then((i) => {
        const d = metadataDifference(name, meta, {
          timescale: i.timescale ?? null,
          maxAgeMs: i.maxAge ? Number(i.maxAge.asMillis()) : null,
          priority: i.priority,
        });
        if (d && !session.ended) this.#emit(d);
      }),
    );
    try {
      for (;;) {
        // No more groups are taken than the reader cap admits. A backlog (a late START can
        // leave hundreds of complete groups) stays buffered in the pinned subscriber, in key
        // order, and drains as reads finish, instead of failing the track at the cap.
        await track.room();
        const g = await track.recvGroup();
        if (!g) break;
        if (session.ended || !h.current || m.track !== track) return g.close();
        // The pinned reader asks its fills on the next receive: apply the quiet rule first, in
        // case the timer that would have applied it is late (a throttled page).
        this.#quietFloor(m, track);
        this.#tasks.spawn(this.#readGroup(session, h, name, track, g));
      }
    } catch (e) {
      if (!session.ended && !ownCancel(e) && h.current && m.track === track) this.#trackFailed(session, h, name, e);
    }
  }

  /**
   * Quiet rule (`BRIDGE_LIMITS.quietFloorMs`): once no frame of the name was delivered for that
   * long, raise the read floor to the mark's group. Only authenticated state and the policy
   * clock decide it; no received key does. What it gives up: a group below the mark that arrives
   * more than `quietFloorMs` after the newest delivered frame. Returns the time left, in ms.
   */
  #quietFloor(m: Media, track: OwnedTrack): number {
    const left = m.delivered + BRIDGE_LIMITS.quietFloorMs - this.#now();
    const mark = m.handle.mark;
    if (left <= 0 && mark) track.floor(mark.group);
    return left;
  }

  /** A session-owned timer: cleared when the session's transport work is torn down. */
  #later(session: Session, fn: () => void, ms: number): void {
    const id = this.#timers.set(() => {
      session.retries.delete(id);
      if (!session.ended && !this.#closed) fn();
    }, ms);
    session.retries.add(id);
  }

  async #readGroup(session: Session, h: TrackHandle, name: string, track: OwnedTrack, g: OwnedGroup): Promise<void> {
    const es = session.es;
    try {
      for (let f = await g.read(); f; f = await g.read()) {
        if (session.ended || track.closed) return;
        // Place the frame on the mirror's timeline BEFORE the gate, so a frame is marked only if
        // it can be mirrored in the same synchronous step (no marked-but-unmirrored frame).
        // An unrepresentable frame is refused alone; later frames of the group continue.
        const mirror = es.mirrors.get(name);
        const timestamp = mirror && mirrorTimestamp(mirror, f);
        if (!timestamp) {
          this.#emit({ kind: "frame_refused", track: name, group: f.group, index: f.index, result: mirror ? "timestamp" : "no_mirror" });
          continue;
        }
        const lg = this.#mirrorGroup(mirror!, f.group);
        if (!lg) {
          this.#emit({ kind: "frame_refused", track: name, group: f.group, index: f.index, result: "mirror_group" });
          continue;
        }
        const r = h.frame({ group: f.group, index: f.index, authenticated: true });
        if (r === "deliver") {
          this.#write(lg, f, timestamp);
          const m = session.media.get(name);
          if (m) m.delivered = this.#now();
          // The mark is at or above this group, and C1 now refuses every group below the mark's
          // window as `too_old`. The transport stops reading there, so the pinned reader asks no
          // fill for the keys of an old gap when a later group makes that gap look fresh again.
          track.floor(f.group - h.window);
        } else this.#emit({ kind: "frame_refused", track: name, group: f.group, index: f.index, result: r });
      }
      // Clean group end: finish the mirrored group only while this subscription is current.
      if (h.current && !track.closed) {
        const m = es.mirrors.get(name);
        m?.groups.get(g.start)?.finish();
        m?.groups.delete(g.start);
      }
    } catch (e) {
      if (session.ended || ownCancel(e) || !h.current || track.closed) return;
      const cls = classifyGroupError(e);
      // Authentication/identity ends the track at this pin: C1 decides, and a resubscription may
      // continue this same group above the mark, so the mirror group stays open for it.
      if (cls === "auth") return this.#trackFailed(session, h, name, e);
      // Every other error ends this mirror group terminally (held readers wake with the error);
      // nothing is marked for it and no C1 budget is charged.
      const mirror = es.mirrors.get(name);
      this.#endMirrorGroup(mirror, g.start, e instanceof Error ? e : new Error(String(e)));
      if (cls === "exhausted") {
        // Permanent for this epoch's generation: stop the subscription, never re-open it.
        es.exhausted.add(name);
        const m = session.media.get(name);
        if (m?.track) {
          m.track.close();
          m.track = undefined;
        }
        this.#emit({ kind: "track_exhausted", track: name, group: g.start });
        return;
      }
      this.#emit({ kind: "group_ended", track: name, group: g.start, cause: cls, error: errName(e) });
    } finally {
      g.close();
    }
  }

  #trackFailed(session: Session, h: TrackHandle, name: string, e: unknown): void {
    if (session.ended || this.#closed || !h.current) return;
    // A normalized session close is instance recovery, not content-authentication failure.
    // Stream.Internal also has code zero: never classify by number or message alone.
    if (e instanceof NetErrors.Session || (e instanceof NetErrors.Stream && e.code === StreamCode.SessionClosed)) {
      return this.#endSession(session);
    }
    const action = this.#p.trackFailure(h, this.#now());
    if (action.kind === "ignored") return;
    this.#emit({ kind: "track_failed", track: name, error: errName(e), action: action.kind });
    const m = session.media.get(name);
    if (m) {
      m.track?.close();
      m.track = undefined;
    }
    if (action.kind === "resubscribe") {
      const r = this.#restartHandle(session, name);
      if (!(r instanceof TrackHandle)) return this.#emit({ kind: "track_refused", track: name, reason: r.kind });
      return this.#restart(session, name, r);
    }
    this.#scheduleRetry(session, name, action.retryAt);
  }

  #restartHandle(session: Session, name: string): ReturnType<InstancePolicy["track"]> {
    const es = session.es;
    return name === MANIFEST
      ? this.#p.track(session.sub, MANIFEST, 0n, es.gate, this.#now())
      : this.#p.track(session.sub, name, windowFor(name, es.meta.get(name)), es.mirrors, this.#now());
  }

  #restart(session: Session, name: string, h: TrackHandle): void {
    if (name !== MANIFEST) {
      const m = session.media.get(name);
      if (!m) return;
      m.handle = h;
      if (m.parked) return; // reopened on the next listing
      this.#tasks.spawn(this.#runTrack(session, name, m));
      return;
    }
    const opened = session.opens.then(() => session.reader.open(MANIFEST, SUB));
    session.opens = opened.catch(() => {});
    this.#tasks.spawn(
      opened.then(
        (t) => (session.ended ? t.close() : this.#readManifest(session, h, t)),
        (e) => {
          if (!session.ended && !ownCancel(e) && h.current) this.#trackFailed(session, h, MANIFEST, e);
        },
      ),
    );
  }

  #scheduleRetry(session: Session, name: string, at: number): void {
    const id = this.#timers.set(() => {
      session.retries.delete(id);
      if (session.ended || this.#closed) return;
      const r = this.#p.retryTrack(session.sub, name, this.#now());
      if (r instanceof TrackHandle) this.#restart(session, name, r);
      else if (r.kind === "unavailable_retryable" && r.reason === "retry_wait") this.#scheduleRetry(session, name, r.retryAt);
    }, Math.max(0, at - this.#now()) + 1);
    session.retries.add(id);
  }

  #endSession(session: Session): void {
    if (session.ended) return;
    this.#p.endInstance(session.sub, this.#now());
    this.#emit({ kind: "instance_ended", epoch: session.es.epoch });
    this.#teardown(session);
    if (this.#session === session) this.#session = undefined;
    this.#kick();
  }

  /** Cancel a session's transport work. Epoch state (gate, marks via C1, mirrors) is kept. */
  #teardown(session: Session): void {
    session.ended = true;
    for (const id of session.retries) this.#timers.clear(id);
    session.retries.clear();
    for (const m of session.media.values()) m.track = undefined;
    session.reader.close();
  }

  /**
   * Stop reading: cancel the probe and session (every owned read rejects `cancelled`, raw
   * subscriptions close, the connector signal aborts), withdraw the local mirror and drop all
   * retained state. No report, policy call or mirror write happens after this returns. The
   * promise resolves true once every bridge-owned task settled; an uncooperative connector's
   * original promise may remain outstanding (`load.connecting`, at most one). Idempotent.
   */
  close(): Promise<boolean> {
    if (!this.#closed) {
      if (this.#session) this.#p.endInstance(this.#session.sub, this.#now());
      this.#closed = true;
      this.#timers.clear(this.#wake);
      const probe = this.#probe;
      if (probe) {
        probe.done = true;
        probe.abort.abort();
        this.#timers.clear(probe.timer);
        probe.reader?.close();
        this.#probe = undefined;
      }
      if (this.#session) {
        this.#teardown(this.#session);
        this.#session = undefined;
      }
      for (const es of this.#epochs.values()) this.#releaseEpoch(es);
      this.#epochs.clear();
      this.#gens.clear();
    }
    return this.#tasks.settle(BRIDGE_LIMITS.settleRounds);
  }
}

/** Relative `<label>/<opaque>/<epoch>` for a credential's label (C1 announcement format). */
export async function labelPath(label: string, credential: Credential, epoch: string): Promise<string> {
  const opaque = await credential.path("call");
  return `${label}/${opaque}/${epoch}`;
}

/**
 * A cancellable connector over an origin's `follow`: resolves the active broadcast at `pathFor`,
 * or undefined if the follow closes. On abort it closes the Following and resolves undefined.
 * The returned consumer's `close()` also closes the Following that keeps it alive.
 */
export function followConnector(origin: Origin.Producer, pathFor: (epoch: string) => Path.Valid): DecryptOptions["connect"] {
  return (epoch, signal) =>
    new Promise((resolve) => {
      const following = origin.follow(pathFor(epoch));
      let settled = false;
      const done = (v: NetBroadcast.Consumer | undefined) => {
        if (settled) return v?.close();
        settled = true;
        signal.removeEventListener("abort", onAbort);
        if (!v) following.close();
        resolve(v);
      };
      const onAbort = () => done(undefined);
      if (signal.aborted) return onAbort();
      signal.addEventListener("abort", onAbort, { once: true });
      void (async () => {
        for (;;) {
          if (settled) return;
          const front = following.active.peek();
          if (front) {
            const closeBoth = () => {
              front.close();
              following.close();
            };
            return done(new Proxy(front, { get: (t, k) => (k === "close" ? closeBoth : ((v) => (typeof v === "function" ? v.bind(t) : v))(Reflect.get(t, k, t))) }));
          }
          const closed = await Promise.race([following.active.changed().then(() => false), following.closed.then(() => true)]);
          if (closed) return done(undefined);
        }
      })().catch(() => done(undefined));
    });
}
