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
  /**
   * A run of `generation_limit` refusals is reported as sustained once it has lasted this long with
   * no room made in between (`probe_refused.sustained`, `DecryptBridge.capacity`). It is C1's
   * longest wait before one candidate is tried again (the bar after a failed authentication and
   * the cap of the timeout backoff), so a refusal that only two events in the wrong order explain
   * is over well before it. Sustained is not permanent: see `capacity`.
   */
  exhaustedAfterMs: LIMITS.barMs,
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
   * The first wait for SUBSCRIBE_START. A subscription that has a group and still no START after
   * its wait is failed and replaced through C1. Each consecutive subscription of a name that
   * timed out waits twice as long as the one before, up to `startWaitMaxMs`, and the first START
   * that is processed puts the wait back to this value (`startWaitFor`).
   *
   * `windowMs / resubscribesPerTrack`: these failures are at least this far apart, so by
   * themselves they leave room in C1's budget for the next replacement. They are charged to the
   * same budget as every other failure of the name: mixed with others they can spend it, and the
   * name is then `unavailable_retryable` until C1's clock admits it again.
   */
  startWaitMs: LIMITS.windowMs / LIMITS.resubscribesPerTrack,
  /**
   * The longest wait for SUBSCRIBE_START. A START that is always later than this is never read;
   * the subscription is then replaced once per this long.
   */
  startWaitMaxMs: LIMITS.windowMs,
  /**
   * Loss rule: a group above the mark whose stream failed has its subscription replaced
   * (uncharged) once this long has passed both since the earliest such group was taken and since
   * the last frame of the name was delivered, unless a frame at or above the highest such group
   * was delivered first. It must stay below 30 s for the reason given at `quietFloorMs`: after
   * that the pinned reader asks a fill for every key between the mark and the lost group, and no
   * read floor can pass that gap, because nothing authenticated says where the feed stands above
   * the mark.
   */
  lossWaitMs: 10_000,
  /**
   * Loss rule, the limit: this long after a lost group above the mark can first have been at the
   * reader, the subscription is replaced whatever was delivered below that group since. Twice
   * `lossWaitMs`, and 10 s short of the 30 s after which the pinned reader asks.
   */
  lossMaxMs: 20_000,
});
/** The wait for SUBSCRIBE_START of a subscription whose name timed out `timeouts` times in a row. */
export function startWaitFor(timeouts: number): number {
  return Math.min(BRIDGE_LIMITS.startWaitMs * 2 ** Math.min(Math.max(timeouts, 0), 30), BRIDGE_LIMITS.startWaitMaxMs);
}

export type BridgeEvent =
  | { kind: "manifest_refused"; epoch: string; group: bigint; reason: string }
  | { kind: "manifest_applied"; epoch: string; group: bigint; names: readonly string[] }
  | MetadataDifference
  | { kind: "track_refused"; track: string; reason: string }
  | { kind: "track_parked" | "track_reopened"; track: string }
  | { kind: "track_refreshed"; track: string; group: bigint }
  | { kind: "frame_refused"; track: string; group: bigint; index: number; result: string }
  | { kind: "track_failed"; track: string; error: string; action: string }
  | { kind: "accepted" | "refreshed" | "probe_failed" | "probe_timeout" | "probe_ended" | "instance_ended"; epoch: string }
  /**
   * A new epoch was not probed: the reader holds `BRIDGE_LIMITS.probeGenerations` reached epochs
   * and none can be let go. One such report is not a permanent state. `since` is the policy clock
   * of the first refusal of the present run, `refusals` how many the run has had with this one,
   * and `sustained` whether the run has lasted `BRIDGE_LIMITS.exhaustedAfterMs`. A run ends with
   * `capacity_restored`.
   */
  | { kind: "probe_refused"; epoch: string; reason: "generation_limit"; since: number; refusals: number; sustained: boolean }
  /** The cache has room again after a run of refusals (a held epoch was accepted): the run, as it ended. */
  | { kind: "capacity_restored"; since: number; refusals: number }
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
/**
 * The name an error is reported under. A thrown value is not the bridge's object: reading it can
 * run other code (a getter, a `toString`, a proxy), which may call back into the bridge or throw.
 * So it is read once, before the bridge commits to anything for it, and whoever asked checks
 * afterwards that the instance is still the live one. A value that cannot be read is "error".
 */
const errName = (e: unknown): string => {
  try {
    return e instanceof Failure ? `Failure:${e.code}` : e instanceof ReadRefused ? `Refused:${e.code}` : String((e as Error)?.message ?? e);
  } catch {
    return "error";
  }
};
/**
 * Close something the bridge was handed and does not read: a remote the connector returned that
 * no reader took over, a mirror track. What its `close()` throws is discarded, as a report's
 * exception is: a release has nobody to tell who could act on it, and the step after it (the
 * abort of the connector's signal, the next release, the report of the outcome, the freeing of
 * the connector slot) must happen all the same. Readers, tracks and groups are closed through
 * owned-reader.ts, whose closes have the same property.
 */
const shut = (x: { close(): void } | undefined): void => {
  try {
    x?.close();
  } catch {
    // discarded: see above
  }
};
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
/**
 * A group the cache let go of before it was read (net StreamCode.TooFarBehind), here or at the
 * sender. Like `old`, that happens only to a group a newer one has superseded for the track's max
 * age, so the newer one is known and the gap below is stale with it: not a loss for the loss rule.
 */
const superseded = (e: unknown) => e instanceof NetErrors.Stream && e.code === StreamCode.TooFarBehind;
/**
 * The instance under a track is over, not the track: a normalized close of the session, or a
 * reset with Unroutable. That code speaks of the broadcast, never of one track ("the instance
 * going away is an end, not a failure", @moq/net consume.ts): a relay sends it for every
 * subscription served from a connection the publisher has replaced (mjolnir-hqdn.10). A
 * replacement opened on that broadcast can only fail again. C1 paces repeated ends.
 */
const instanceOver = (e: unknown) =>
  e instanceof NetErrors.Session || (e instanceof NetErrors.Stream && (e.code === StreamCode.SessionClosed || e.code === StreamCode.Unroutable));
/** Thrown into C1's one pass over a `reconcile` set that a later call overtook. Never leaves the bridge. */
class Overtaken extends Error {}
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
  /** True once a frame of this name was delivered in this session. */
  any: boolean;
  /** Consecutive subscriptions of this name that timed out waiting for SUBSCRIBE_START. */
  startTimeouts: number;
  /** Policy clock at which the current subscription's wait for START ends, while it is timed. */
  startDue: number | undefined;
  /** Policy clock at which the current subscription first knew a group of the track, if it does. */
  knownAt: number | undefined;
  /**
   * Loss rule: the highest group above the mark whose stream failed on the current subscription;
   * `at`, the policy clock when the earliest such group was taken; `since`, the earliest clock at
   * which one of them can have been at the reader (for a group that waited behind START, when
   * the subscription first knew a group). The key is unauthenticated: it is compared with the
   * mark to drop this record, and never bounds what is read.
   */
  lost: { group: bigint; at: number; since: number } | undefined;
  /** The last failure C1 was told of, and what it decided. */
  failure: { error: string; action: string; at: number } | undefined;
  /** Policy clock of the clocked retry C1 set, while one is scheduled. */
  retryAt: number | undefined;
};
/**
 * One protected media or catalog track as the bridge has it now. Read-only diagnostics for a page
 * that shows a track which is waiting, being retried or stopped; nothing here is a policy input.
 * Clock values are the bridge's policy clock (`DecryptOptions.now`, else `performance.now()`).
 *
 * `phase`, the first that applies:
 * - `ended`: the epoch's key for this name is spent; it is not read again in this epoch.
 * - `parked`: the publisher's manifest no longer lists it.
 * - `retrying`: a subscription failed and C1 set `retryAt` for the next.
 * - `opening`: no subscription is open. Between a failure and its replacement, or for good when
 *   C1 refused the replacement (a `track_refused` report says so).
 * - `idle`: subscribed, and the relay has shown no group of the track. Not a fault: a muted
 *   microphone has none.
 * - `starting`: a group is known and its SUBSCRIBE_START is not processed. Nothing is read until
 *   it is; at `startDue` the subscription fails with `Refused:start` and is replaced.
 * - `reading`: START is processed; frames are delivered as they arrive.
 */
export type TrackState = Readonly<{
  name: string;
  phase: "ended" | "parked" | "retrying" | "opening" | "idle" | "starting" | "reading";
  /** Clock at the newest frame delivered in this session, or undefined before the first. */
  deliveredAt: number | undefined;
  /** Consecutive subscriptions of this name that timed out waiting for START; 0 after a START. */
  startTimeouts: number;
  /** The wait a subscription of this name gets for START now (`startWaitFor(startTimeouts)`). */
  startWaitMs: number;
  /** Clock at which the current wait for START ends; set in `starting` only. */
  startDue: number | undefined;
  /** The last failure reported as `track_failed` for this name in this session, if any. */
  failure: Readonly<{ error: string; action: string; at: number }> | undefined;
  /** Clock of the scheduled retry; set in `retrying` only. */
  retryAt: number | undefined;
}>;
type Session = {
  sub: Subscription;
  es: EpochState;
  reader: ProtectedReader;
  media: Map<string, Media>;
  /**
   * Listed names that an earlier instance of this epoch left waiting for C1's clocked retry, and
   * the clock of that retry. Such a name has no `media` entry until the retry starts: C1 issues
   * no handle for it before then.
   */
  owed: Map<string, number>;
  /** Clock of the manifest's clocked retry in this instance, while C1 holds its subscription back. */
  manifestRetryAt: number | undefined;
  opens: Promise<unknown>;
  /** Every timer of this session, cleared at teardown. */
  retries: Set<unknown>;
  /** The one retry timer of a name, so that a name never has two. */
  retrying: Map<string, unknown>;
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
   *
   * `offline()` is the one exception to that bound. It detaches the outstanding call, so that a
   * call which never settles on a connection that is gone cannot hold back probes on the next
   * one. A detached call is still aborted and a remote it yields is still closed; it is no longer
   * counted (`load.connecting`), and at most one call is detached per `offline()`.
   */
  connect: (epoch: string, signal: AbortSignal) => Promise<NetBroadcast.Consumer | undefined>;
  /** Local-only origin the watch component reads. The caller must never attach it to a session. */
  local: Origin.Producer;
  localPath: Path.Valid;
  now?: () => number;
  timers?: Timers;
  report?: Report;
}>;

/** The one probe a reader has in flight: C1's handle for it and everything it started. */
type Probe = { sub: Subscription; epoch: string; reader: ProtectedReader | undefined; timer: unknown; done: boolean; abort: AbortController };

const owned = new WeakSet<InstancePolicy>();

/**
 * The reader side: C1's policy, driven over one connection at a time.
 *
 * Calling out. This class calls code that is not its own: the `report` callback, the connector and
 * the abort listeners on its signal, the remote objects the connector returns (their `close`,
 * `subscribe` and reads), the local origin, the timers and the clock. Any of it may call back in
 * (`offline()`, `close()`, `reconcile()`, `announce()`) before it returns. So every transition
 * that ends or replaces a probe or an instance is made in one order:
 *
 *   1. commit — the C1 call, then this class's own state: the slot (`#probe`, `#session`,
 *      `#connecting`) is given up or handed over, the session is marked ended, and its timers are
 *      cleared. No foreign code runs in this step.
 *   2. release — the reader is closed and the connector's signal aborted.
 *   3. report — after 1 and 2, so that a callback reads the state the report describes.
 *   4. continue — work that follows a report is done only if the session the report was for is
 *      still the live one (`#say`, `session.ended`); the kick is last.
 *
 * A report about a session that another call ended in the meantime is not made. A probe's outcome
 * and the end of an instance are each reported at most once: once, unless a `close()` came first,
 * after which nothing is reported. What a `report` callback throws is discarded (`#emit`), and so
 * is what a `close()` or `withdraw()` throws that this class calls to let go of something (`shut`,
 * and every close in owned-reader.ts): each step of a release is taken whatever the one before
 * threw. The calls made at an `await` are made with the state at rest. Each continuation checks
 * that its probe, session or subscription is still the current one before it changes anything
 * or reports; a loop may still ask a wrapper that was closed meanwhile for one more read, which
 * the wrapper refuses (`closed`, `cancelled`) without reaching the remote.
 *
 * Three more kinds of foreign code, and what is done about each:
 * - the set given to `reconcile` is read by the caller's iterator: see `reconcile` (`#turn`);
 * - a thrown value is read once, before the guard that follows it (`errName`);
 * - the pinned library calls the remote on its own (it closes a raw subscription with the error
 *   before the read rejects; it calls `track()` and `subscribe()` after a name lookup): a loss
 *   delivered from there wins over what the read would have said, as any cancellation does, and
 *   a closed reader forwards neither call (owned-reader.ts).
 *
 * What the rule does not cover. The local origin and the credential are taken to be the pinned
 * library's own objects on an origin no session is attached to, and the timers and the clock to
 * be plain: none of them calls back into this class from inside a call. `local.route`,
 * `createTrack`, `createGroup`, the mirror writes and `credential.consume` run in the middle of
 * a step and are not guarded (a `consume` that closed the bridge would still have its generation
 * recorded). A caller that passes anything else there is outside what is tested.
 */
export class DecryptBridge {
  #o: DecryptOptions;
  #p: InstancePolicy;
  #now: () => number;
  #timers: Timers;
  #report: Report;
  /** Accepted epoch state. At most the current mark's (lower epochs are released on acceptance). */
  #epochs = new Map<string, EpochState>();
  /**
   * Consuming generations of reached, not (yet) accepted epochs, at most
   * `BRIDGE_LIMITS.probeGenerations`. An epoch is reached when the connector returned a remote for
   * it to a probe that was still wanted; only then is it bound (`#startProbe`). An epoch whose
   * connector returned nothing, failed, was aborted, or answered after its probe was given up
   * holds nothing here. Never evicted while reusable: a reached epoch's generation (and so its
   * pinned key accounting) is kept for the policy's life and released only once the epoch is
   * below the accepted mark; a new epoch is refused (`probe_refused`) when the cache is full.
   */
  #gens = new Map<string, Generation.Consumer>();
  /** The present run of `generation_limit` refusals: the clock of its first, and how many so far. */
  #full: { since: number; refusals: number } | undefined;
  #probe: Probe | undefined;
  /**
   * The single outstanding connector call (settled or not), so pending connections never pile up.
   * A call holds this slot by identity: only the call that is still here frees it and asks for the
   * next probe when it settles (`#connect`). `offline()` empties it without waiting.
   */
  #connecting: Promise<unknown> | undefined;
  #session: Session | undefined;
  #wake: unknown;
  /** Between `offline()` and the next `reconcile`: nothing is probed and no kick is scheduled. */
  #offline = false;
  #closed = false;
  /**
   * Counts what overtakes a `reconcile` whose set is still being read: a loss (`offline()`, also
   * one that finds the reader offline already), `close()`, and every later `reconcile`.
   */
  #turn = 0;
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
  /**
   * The media and catalog tracks of the current session, one `TrackState` each, in manifest order;
   * then, as `retrying`, the listed names that still wait for a retry an earlier instance of this
   * epoch left owed. A fresh frozen copy on every read; empty with no accepted instance, and while
   * the manifest itself waits (`manifestRetryAt`). Every `BridgeEvent`
   * report is a moment at which it may have changed. A wait that ends with nothing to report (a
   * START that arrives) changes it without one, so a page that shows it also reads it on a timer.
   */
  get tracks(): readonly TrackState[] {
    const session = this.#session;
    if (!session || this.#closed) return Object.freeze([]);
    const owed = Array.from(session.owed, ([name, retryAt]) =>
      Object.freeze({
        name,
        phase: "retrying" as const,
        deliveredAt: undefined,
        startTimeouts: 0,
        startWaitMs: startWaitFor(0),
        startDue: undefined,
        failure: undefined,
        retryAt,
      }),
    );
    return Object.freeze([
      ...Array.from(session.media, ([name, m]) => {
        const t = m.track;
        const phase: TrackState["phase"] = session.es.exhausted.has(name)
          ? "ended"
          : m.parked
            ? "parked"
            : m.retryAt !== undefined
              ? "retrying"
              : !t
                ? "opening"
                : t.started
                  ? "reading"
                  : t.known
                    ? "starting"
                    : "idle";
        return Object.freeze({
          name,
          phase,
          deliveredAt: m.any ? m.delivered : undefined,
          startTimeouts: m.startTimeouts,
          startWaitMs: startWaitFor(m.startTimeouts),
          startDue: phase === "starting" ? m.startDue : undefined,
          failure: m.failure && Object.freeze({ ...m.failure }),
          retryAt: phase === "retrying" ? m.retryAt : undefined,
        });
      }),
      ...owed,
    ]);
  }
  /**
   * Clock of the manifest's scheduled retry in the accepted instance, or undefined when it is being
   * read. Read-only diagnostics, like `tracks`. While it is set no snapshot is applied: the tracks
   * already subscribed in this instance go on, and an instance accepted with the retry still owed
   * lists none until then (a `track_refused` report for `bridge.tracks`, reason `retry_wait`,
   * says so).
   */
  get manifestRetryAt(): number | undefined {
    return this.#closed ? undefined : this.#session?.manifestRetryAt;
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

  /**
   * Diagnostics: the cache of reached epochs and the present run of `generation_limit` refusals.
   * `refusedSince` is the policy clock of the run's first refusal, undefined when no new epoch was
   * refused since the cache last had room. `sustained` is true once the run has lasted
   * `BRIDGE_LIMITS.exhaustedAfterMs`; a page that shows it reads this on a timer, since a run grows
   * old without a report.
   *
   * What a run means. While it lasts, an epoch this reader has not reached is not probed, however
   * long it is offered and whether or not the connection is replaced. Epochs it holds are probed
   * as before, under the generation each has. The run ends when one of them is accepted: that one
   * leaves the cache, with every held epoch below it. So a run is over when its cause is, and it
   * is never over by the passing of time alone.
   */
  get capacity(): Readonly<{ limit: number; held: number; refusedSince: number | undefined; refusals: number; sustained: boolean }> {
    const run = this.#closed ? undefined : this.#full;
    return Object.freeze({
      limit: BRIDGE_LIMITS.probeGenerations,
      held: this.#gens.size,
      refusedSince: run?.since,
      refusals: run?.refusals ?? 0,
      sustained: run !== undefined && this.#now() - run.since >= BRIDGE_LIMITS.exhaustedAfterMs,
    });
  }

  /**
   * Make one report. The callback is the caller's code: it may call back into this bridge, and an
   * exception it throws is caught and discarded here, so an observer cannot leave a transition of
   * the reader half done.
   */
  #emit(e: BridgeEvent): void {
    if (this.#closed) return;
    try {
      this.#report(e);
    } catch {
      // A report is an observation. What its callback throws changes nothing here.
    }
  }

  /**
   * A report made for `session`, and whether the session is still the live one when the callback
   * has returned. Work that follows a report is done only then: the callback may have taken the
   * reader offline or closed it.
   */
  #say(session: Session, e: BridgeEvent): boolean {
    this.#emit(e);
    return !session.ended;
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
  /**
   * The complete set of this label's active paths on the current connection (C1 `reconcile`). After
   * `offline()` this is the call that brings the reader back: probing starts again from this set.
   * A call C1 refuses (it throws on a malformed set, before any change) leaves the reader offline.
   *
   * The set is the caller's and reading it runs the caller's code (the getter of its iterator, each
   * `next()`, a `return()`). C1 reads it in one bounded pass and changes nothing until the pass is
   * over. If that code takes the reader offline, closes it or reconciles it while the set is read,
   * this call is overtaken: the pass is stopped at the next element, C1 changes nothing for it,
   * the reader is neither brought online nor asked to probe, and the answer is "incomplete" (this
   * set was not taken). What the call from inside did stands, whole.
   */
  reconcile(active: Iterable<string>): ReturnType<InstancePolicy["reconcile"]> {
    if (this.#closed) return "incomplete";
    const turn = ++this.#turn;
    const overtaken = () => turn !== this.#turn;
    // Only a set C1 would read is wrapped; anything else is C1's to refuse, in its own words.
    const iterable = active !== null && typeof active === "object" && typeof (active as Iterable<string>)[Symbol.iterator] === "function";
    const fenced: Iterable<string> = !iterable
      ? active
      : {
          *[Symbol.iterator]() {
            // Checked after every step of the caller's iterator and before C1 sees its result, the
            // last step (the one that says the set is over) included.
            for (const path of active) {
              if (overtaken()) throw new Overtaken();
              yield path;
            }
            if (overtaken()) throw new Overtaken();
          },
        };
    let r: ReturnType<InstancePolicy["reconcile"]>;
    try {
      r = this.#p.reconcile(fenced);
    } catch (e) {
      if (e instanceof Overtaken) return "incomplete";
      throw e;
    }
    this.#offline = false;
    this.#kick();
    return r;
  }

  /**
   * Try the next eligible candidate now; schedules itself while candidates wait on backoff. Does
   * nothing while offline, whoever asks: a path announced or withdrawn then is recorded in C1 and
   * not probed, and no timer is set, until `reconcile`.
   */
  #kick(): void {
    if (this.#closed || this.#offline) return;
    // The one wake is armed before a probe is started, never after. A probe can end in the step
    // that starts it (a refusal with no room) and ask for the next one from there, and its report
    // can take the reader offline: either way the wake that stands when this returns is the last
    // one armed, or none.
    this.#timers.clear(this.#wake);
    this.#wake = this.#timers.set(() => this.#kick(), 250);
    if (this.#probe || this.#connecting) return;
    const now = this.#now();
    const epoch = this.#p.nextCandidate(now);
    if (epoch && epoch !== this.#session?.es.epoch) this.#tasks.spawn(this.#startProbe(epoch, now));
  }

  /** The accepted epoch (C1's mark as this bridge knows it), if any. */
  #mark(): string | undefined {
    let m: string | undefined;
    for (const e of this.#epochs.keys()) if (m === undefined || e > m) m = e;
    return m;
  }

  /**
   * Whether `epoch` has, or could be given, a consuming generation: it is accepted, already bound,
   * or the cache has room once everything below the accepted mark is released. Binds nothing.
   */
  #room(epoch: string): boolean {
    if (this.#epochs.has(epoch) || this.#gens.has(epoch)) return true;
    if (this.#gens.size >= BRIDGE_LIMITS.probeGenerations) this.#releaseBelowMark();
    return this.#gens.size < BRIDGE_LIMITS.probeGenerations;
  }

  /**
   * The one consuming generation for a reached `epoch` for the policy's life, or undefined when
   * the cache is full of reusable epochs (fail closed). Call it only with a remote for the epoch
   * in hand: a binding is what the cache counts, and it is kept until the epoch falls below the
   * accepted mark, after which C1 never selects it again; so no reusable epoch is ever rebound to
   * fresh key accounting.
   */
  #generation(epoch: string): Generation.Consumer | undefined {
    const accepted = this.#epochs.get(epoch);
    if (accepted) return accepted.generation;
    const known = this.#gens.get(epoch);
    if (known) return known;
    if (!this.#room(epoch)) return undefined;
    const g = this.#o.credential.consume(epoch as Epoch.Valid);
    this.#gens.set(epoch, g);
    return g;
  }

  #releaseBelowMark(): void {
    const mark = this.#mark();
    if (mark === undefined) return;
    for (const e of [...this.#gens.keys()]) if (e < mark) this.#gens.delete(e);
  }

  /**
   * Take a probe out of the bridge: it is done, its timer is cleared and the probe slot is free.
   * Runs nobody else's code. False when it was done already. Giving a probe up is always this,
   * then `#release`, in that order (a deadline, an end, a failure, a refusal, `offline()`,
   * `close()`); what C1 is told about the probe comes before both.
   */
  #detach(probe: Probe): boolean {
    if (probe.done) return false;
    probe.done = true;
    this.#timers.clear(probe.timer);
    if (this.#probe === probe) this.#probe = undefined;
    return true;
  }

  /**
   * Let go of what a detached probe started: close its reader with every subscription it made and
   * abort its connector call. The reader's remote and the listeners of the signal are the
   * connector's code and may call back into this bridge.
   */
  #release(probe: Probe): void {
    // The reader's close takes every step and never throws (owned-reader.ts), so the abort below
    // always follows it.
    probe.reader?.close();
    probe.abort.abort();
  }

  async #startProbe(epoch: string, now: number): Promise<void> {
    const sub = this.#p.subscribe(epoch, now);
    if (!sub) return;
    const probe: Probe = { sub, epoch, reader: undefined, timer: undefined, done: false, abort: new AbortController() };
    this.#probe = probe;
    const gone = () => probe.done || this.#closed;
    // Every exit below has the same order. C1 is told the outcome by the caller; then `finish`
    // detaches the probe; only then is anything closed or aborted (a remote the probe was handed
    // and did not open, the probe's reader, the connector's signal), the outcome reported and the
    // next probe asked for. The remote, the signal's listeners and the report are other code and
    // may call back: they find the outcome recorded and no probe.
    const finish = (e: BridgeEvent, unopened?: NetBroadcast.Consumer) => {
      const mine = this.#detach(probe);
      shut(unopened);
      if (!mine) return;
      this.#release(probe);
      this.#emit(e);
      this.#kick();
    };
    // The policy owns the 1500 ms deadline from subscription; this timer releases all probe work:
    // it aborts the connector call and closes the probe's reader and subscriptions.
    probe.timer = this.#timers.set(() => {
      if (gone()) return;
      this.#p.tick(this.#now());
      finish({ kind: "probe_timeout", epoch });
    }, LIMITS.probeDeadlineMs + 1);
    let reader: ProtectedReader | undefined;
    // Fail closed: C1 treats it like a manifest subscription ended early.
    const refuse = (unopened?: NetBroadcast.Consumer) => {
      const at = this.#now();
      this.#p.probeEnded(sub, at);
      const run = (this.#full ??= { since: at, refusals: 0 });
      run.refusals++;
      finish(
        {
          kind: "probe_refused", epoch, reason: "generation_limit",
          since: run.since, refusals: run.refusals, sustained: at - run.since >= BRIDGE_LIMITS.exhaustedAfterMs,
        },
        unopened,
      );
    };
    // No room for an epoch that has no generation yet: refused before any transport. Nothing is
    // bound here. Only this probe can bind until it is done, so room found now is still there
    // when the connector answers.
    if (!this.#room(epoch)) return refuse();
    try {
      const remote = await this.#connect(epoch, probe.abort.signal);
      // Given up while the connector worked (deadline, close): nothing was bound for the epoch, and
      // whatever the call still yields is closed in `#connect` and never reaches this point.
      if (gone()) return shut(remote);
      if (!remote) {
        this.#p.probeEnded(sub, this.#now());
        return finish({ kind: "probe_ended", epoch });
      }
      // C1 ends a probe by its clock, `LIMITS.probeDeadlineMs` after the subscription. The timer
      // above is asked for a millisecond after that and runs whenever the page gets to it. A remote
      // that comes in between can no longer be accepted, so it is not opened and nothing is bound
      // for it: the same rule as C1's, applied here before the first use of the epoch's keys.
      if (this.#now() - now >= LIMITS.probeDeadlineMs) {
        this.#p.tick(this.#now());
        return finish({ kind: "probe_timeout", epoch }, remote);
      }
      // The epoch is reached. From here its generation may be used, so from here it is counted.
      // (Room was found before the connector was called and only this probe could bind since, so
      // the refusal here is a second line and nothing reaches it.)
      const generation = this.#generation(epoch);
      if (!generation) return refuse(remote);
      const opened = new ProtectedReader(remote, generation);
      reader = opened;
      probe.reader = opened;
      const manifest = await opened.open(MANIFEST, SUB);
      for (;;) {
        if (gone()) return opened.close();
        const g = await manifest.recvGroup();
        if (gone()) return opened.close();
        if (!g) {
          this.#p.probeEnded(sub, this.#now());
          return finish({ kind: "probe_ended", epoch });
        }
        const f = await g.read();
        if (gone()) return opened.close();
        if (!f) {
          g.close();
          continue;
        }
        // A frame the pinned library opened: authenticated. Only now may the policy hear success.
        const acc = this.#p.authenticated(sub, MANIFEST, this.#now());
        if (acc !== "accepted") return finish({ kind: "probe_ended", epoch });
        // The handoff. C1 has accepted, and the session takes the reader and C1's handle before
        // anyone else's code runs: `#accept` installs it ahead of everything it closes or reports,
        // and the connector's signal is aborted only after that, whatever `#accept` does. A
        // `close()` or `offline()` called from any of them therefore finds a session to end and
        // leaves nothing behind. The reader is the session's from here, not this probe's.
        this.#detach(probe);
        reader = undefined;
        try {
          this.#accept(sub, epoch, opened, manifest, g, f);
        } finally {
          probe.abort.abort();
        }
        // The next probe, after the transfer: the accepted epoch has left the cache and everything
        // below it is released, so the room this acceptance made is there for it.
        this.#kick();
        return;
      }
    } catch (e) {
      // Read from the error before asking whether the probe is still there.
      const failed = authFailure(e);
      // Given up while the read was pending: the outcome was recorded by whoever gave it up, and
      // an error that arrives now, an authentication failure included, changes nothing in C1.
      if (gone()) return void reader?.close();
      // The outcome first, in C1; `finish` then closes the reader.
      if (failed) this.#p.rejectCandidate(sub, this.#now());
      else this.#p.probeEnded(sub, this.#now());
      return finish({ kind: failed ? "probe_failed" : "probe_ended", epoch });
    }
  }

  /**
   * Call the connector once, owning the call: the returned promise settles at the latest when
   * `signal` aborts. The underlying call stays registered as the single outstanding connection
   * until it settles or `offline()` detaches it; a remote it yields after the abort is closed and
   * never used.
   *
   * A call holds the slot by identity, and a call that `offline()` detached is fenced twice by
   * that one fact. Its invocation is queued, not made here: detached before it runs (`offline()`
   * in the step that started the probe), it never reaches the connector. And when it settles it
   * neither frees the slot nor asks for the next probe: it settles into nothing, whether the
   * reader is offline then or already probing on a new connection, where the slot is another
   * call's. A call that was not detached behaves as it always did, also when its probe was given
   * up before the invocation ran: the connector is called with a signal that is already aborted.
   */
  #connect(epoch: string, signal: AbortSignal): Promise<NetBroadcast.Consumer | undefined> {
    const holds = () => this.#connecting === tracked;
    const call = Promise.resolve().then(() => (holds() ? this.#o.connect(epoch, signal) : undefined));
    const tracked: Promise<void> = call.then(
      (remote) => {
        // A remote that throws from its close must not keep the slot: `tracked` always fulfils.
        if (signal.aborted) shut(remote);
      },
      () => {},
    );
    this.#connecting = tracked;
    void tracked.then(() => {
      if (!holds()) return;
      this.#connecting = undefined;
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
    // 1. The bridge's own state, whole, before any code that is not the bridge's: the previous
    // instance is ended here and the new one installed, with its epoch and generation. C1 made
    // the same switch when it accepted.
    const prior = this.#session;
    if (prior) this.#detachSession(prior);
    // A greater accepted epoch releases every lower epoch's state (C1 released its marks too).
    const lower: EpochState[] = [];
    for (const [e, s] of this.#epochs)
      if (e < epoch) {
        lower.push(s);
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
    const session: Session = {
      sub, es, reader, media: new Map(), owed: new Map(), manifestRetryAt: undefined,
      opens: Promise.resolve(), retries: new Set(), retrying: new Map(), ended: false,
    };
    this.#session = session;
    // The accepted epoch left the cache, with all below it. If that made room, a run of refusals
    // ends here, before anyone is told of the acceptance: `capacity` never shows a run that is
    // over. An acceptance that frees no room (the same mark again, a full cache above it) keeps it.
    const run = this.#full;
    const restored = run && this.#gens.size < BRIDGE_LIMITS.probeGenerations ? run : undefined;
    if (restored) this.#full = undefined;
    // 2. Let go of what the previous instance and the lower epochs held: its reader with every
    // subscription, their mirrors and their route. The previous remote is the connector's code.
    // If it took the reader offline or closed it, that ended the instance installed above, with
    // its reader, and there is nothing more to do here or to report.
    prior?.reader.close();
    for (const s of lower) this.#releaseEpoch(s);
    if (session.ended) return;
    // 3. The reports, each followed by the same question.
    if (!this.#say(session, { kind: "accepted", epoch })) return;
    if (restored && !this.#say(session, { kind: "capacity_restored", since: restored.since, refusals: restored.refusals })) return;
    // 4. The manifest of the instance.
    let h = this.#p.track(sub, MANIFEST, 0n, es.gate, this.#now());
    if (!(h instanceof TrackHandle) && h.kind === "unavailable_retryable" && h.reason === "retry_wait") {
      // An earlier instance of this epoch ended while the manifest waited for its clocked retry.
      // C1 keeps that retry across instances and only `retryTrack` takes it up. Ending this
      // instance for it would end every later one too, and the reader would stay silent for good.
      // Past its time, it is taken now, charged, and the probe's subscription is read on. Before
      // it, the instance is kept and reads no manifest until then: C1 issued no handle to judge
      // a frame with, so the probe's subscription and its frame are let go, and the retry opens
      // the manifest again.
      h = this.#p.retryTrack(sub, MANIFEST, this.#now());
      if (!(h instanceof TrackHandle) && h.kind === "unavailable_retryable" && h.reason === "retry_wait") {
        // The wait and its timer first, then the probe's subscription is let go, then the report.
        this.#scheduleRetry(session, MANIFEST, h.retryAt);
        first.close();
        manifest.close();
        if (!session.ended) this.#emit({ kind: "track_refused", track: MANIFEST, reason: h.reason });
        return;
      }
    }
    if (!(h instanceof TrackHandle)) return this.#endSession(session, { kind: "track_refused", track: MANIFEST, reason: h.kind });
    this.#manifestFrame(session, h, f);
    if (session.ended) return;
    this.#tasks.spawn(this.#readManifest(session, h, manifest, first));
  }

  /** Let go of one epoch's mirrors and route. Every step is taken whatever another threw. */
  #releaseEpoch(s: EpochState): void {
    for (const m of s.mirrors.values()) shut(m.out);
    s.mirrors.clear();
    s.meta.clear();
    try {
      s.route?.withdraw();
    } catch {
      // as `shut`
    }
  }

  #manifestFrame(session: Session, h: TrackHandle, f: OwnedFrame): void {
    if (session.ended) return;
    const r = h.frame({ group: f.group, index: f.index, authenticated: true });
    if (r !== "deliver") return this.#emit({ kind: "frame_refused", track: MANIFEST, group: f.group, index: f.index, result: r });
    const es = session.es;
    const res = es.gate.offer(f.group, f.index, f.plaintext);
    if (res.kind === "refused") return this.#emit({ kind: "manifest_refused", epoch: es.epoch, group: f.group, reason: res.reason });
    // The gate holds the snapshot from here. Its names are admitted after the report, one by one,
    // and only if the report left the instance live.
    if (!this.#say(session, { kind: "manifest_applied", epoch: es.epoch, group: res.group, names: [...res.snapshot.keys()] })) return;
    this.#applySnapshot(session, res.snapshot);
  }

  async #drainManifestGroup(session: Session, h: TrackHandle, g: OwnedGroup): Promise<void> {
    try {
      for (let f = await g.read(); f && !session.ended; f = await g.read()) this.#manifestFrame(session, h, f);
    } finally {
      g.close();
    }
  }

  /**
   * Read the manifest subscription of `session`. `first` is the group the probe took and read one
   * frame of: the rest of it is read here, inside the same handler as every later group, so an
   * error on it ends the instance (or fails the track) instead of leaving an accepted instance
   * with nothing reading its manifest.
   */
  async #readManifest(session: Session, h: TrackHandle, track: OwnedTrack, first?: OwnedGroup): Promise<void> {
    try {
      if (first) await this.#drainManifestGroup(session, h, first);
      for (;;) {
        const g = await track.recvGroup();
        if (session.ended || !h.current) return g?.close();
        // Transport ended the accepted instance's manifest: end the session, keep its epoch state.
        if (!g) return this.#endSession(session);
        // The publisher writes a manifest group every refresh (1 s unless it was configured
        // otherwise). Each one is a moment that needs no timer of this page to check the quiet
        // and loss rules of every track, so a page whose timers are throttled applies them too.
        for (const [name, m] of session.media) {
          if (m.track) this.#rules(session, name, m, m.track);
          // A rule may close a subscription or report: the instance may be over when it returns.
          if (session.ended) return g.close();
        }
        await this.#drainManifestGroup(session, h, g);
      }
    } catch (e) {
      const error = errName(e);
      const failed = authFailure(e);
      if (session.ended || ownCancel(e) || !h.current) return;
      // Only an authentication/identity failure is a track failure; a transport error on the
      // manifest (publisher retired, relay dropped the broadcast) ends the session.
      if (failed) return this.#trackFailed(session, h, MANIFEST, e, error, track);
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
    if (session.ended) return;
    const es = session.es;
    if (!es.route) es.route = this.#o.local.route(this.#o.localPath, { hidden: true });
    // Parking closes a subscription and reports; so do the steps below. After each of them the
    // instance may be over (the report's callback, or the remote, took the reader offline or
    // closed it), and then nothing more of this snapshot is applied: no name admitted, no mirror
    // made, nothing announced.
    for (const [name, m] of session.media)
      if (!snap.has(name) && !m.parked) {
        this.#park(session, name, m);
        if (session.ended) return;
      }
    // A name that waits for an owed retry and is no longer listed stops waiting: its timer is
    // cancelled and nothing is charged. C1 keeps the retry; a later listing meets it again below.
    for (const name of [...session.owed.keys()])
      if (!snap.has(name)) {
        session.owed.delete(name);
        this.#unschedule(session, name);
      }
    for (const [name, meta] of snap) {
      if (session.ended) return;
      const known = session.media.get(name);
      if (known) {
        this.#updateMeta(es, name, meta);
        if (known.parked) this.#reopen(session, name, known);
        continue;
      }
      if (session.owed.has(name)) {
        this.#updateMeta(es, name, meta);
        continue;
      }
      const r = this.#p.track(session.sub, name, windowFor(name, es.meta.get(name) ?? meta), es.mirrors, this.#now());
      if (!(r instanceof TrackHandle)) {
        if (r.kind === "unavailable_retryable" && r.reason === "retry_wait") {
          // The name spent its budget in an earlier instance of this epoch, which ended with the
          // clocked retry owed. C1 keeps that retry across instances and only `retryTrack` takes
          // it up; C1 admitted the name then, so its metadata and mirror are this epoch's
          // already. It is recorded as waiting and the retry is taken up: now if its time has
          // passed, else at its time (`#retry`). `#restart` then gives it its session state.
          this.#updateMeta(es, name, meta);
          if (session.ended) return;
          session.owed.set(name, r.retryAt);
          this.#retry(session, name);
          if (!session.owed.has(name)) continue; // taken up at once: nothing was refused
        }
        this.#emit({ kind: "track_refused", track: name, reason: "reason" in r ? r.reason : r.kind });
        continue;
      }
      // Admitted: only now allocate metadata and the mirror track.
      this.#updateMeta(es, name, meta);
      if (session.ended) return;
      this.#mirror(es, name);
      const media = this.#media(r);
      session.media.set(name, media);
      this.#tasks.spawn(this.#runTrack(session, name, media));
    }
    if (session.ended) return;
    if (!es.announced) {
      es.announced = true;
      es.route.announce();
    }
  }

  #media(handle: TrackHandle): Media {
    return {
      handle, track: undefined, parked: false, delivered: this.#now(), any: false,
      startTimeouts: 0, startDue: undefined, knownAt: undefined, lost: undefined, failure: undefined, retryAt: undefined,
    };
  }

  #updateMeta(es: EpochState, name: string, meta: TrackMeta): void {
    const prior = es.meta.get(name);
    es.meta.set(name, meta);
    // A later snapshot cannot change a tracker's window (fixed for the mark's life): report it.
    if (prior && windowFor(name, prior) !== windowFor(name, meta)) {
      const d = metadataDifference(name, meta, undefined, windowFor(name, prior));
      if (d) this.#emit(d);
    }
  }

  /**
   * Park a name dropped from the snapshot: close its transport subscription only. Its local
   * mirror track and open mirror groups, its C1 handle, mark and resubscription budget all stay,
   * so a re-listing continues the same mirror groups strictly above the mark. A frame is marked
   * only in the same synchronous step that writes it to the mirror, so cancelling an in-flight
   * read cannot mark a frame the mirror lacks.
   *
   * A clocked retry the name waits for is not taken while it is parked: its timer is cancelled
   * here, so C1 is not charged for a name that is not subscribed. C1 keeps the retry, and
   * `#reopen` meets it when the name is listed again.
   */
  #park(session: Session, name: string, m: Media): void {
    m.parked = true;
    this.#unschedule(session, name);
    const track = m.track;
    m.track = undefined;
    track?.close();
    if (!session.ended) this.#emit({ kind: "track_parked", track: name });
  }

  /**
   * Re-open a parked name. A live (never failed) handle re-opens uncharged to C1's failure
   * budget, rate-bounded per name per epoch; a handle a failure retired goes through C1's charged
   * `track()` / `retry_wait`, exactly as a failure resubscription would. Either way the name is
   * listed again from here on, and counts as one re-open.
   */
  #reopen(session: Session, name: string, m: Media): void {
    if (session.ended) return;
    const es = session.es;
    if (es.exhausted.has(name)) return this.#emit({ kind: "track_refused", track: name, reason: "exhausted" });
    const now = this.#now();
    const times = (es.reopens.get(name) ?? []).filter((t) => t > now - LIMITS.windowMs);
    es.reopens.set(name, times);
    if (times.length >= BRIDGE_LIMITS.reopensPerWindow) return this.#emit({ kind: "track_refused", track: name, reason: "reopen_rate" });
    let owed: number | undefined;
    if (!m.handle.current) {
      const r = this.#restartHandle(session, name);
      if (r instanceof TrackHandle) m.handle = r;
      else if (r.kind === "unavailable_retryable" && r.reason === "retry_wait") owed = r.retryAt;
      else return this.#emit({ kind: "track_refused", track: name, reason: "reason" in r ? r.reason : r.kind });
    }
    times.push(now);
    m.parked = false;
    // C1 owes the name its clocked retry. Listed again, it is no longer parked and takes the
    // retry up: now if its time has passed, else at its time, when `#restart` subscribes it.
    if (owed !== undefined) m.retryAt = owed;
    if (!this.#say(session, { kind: "track_reopened", track: name })) return;
    if (owed === undefined) return void this.#tasks.spawn(this.#runTrack(session, name, m));
    this.#retry(session, name);
    if (!session.ended && m.retryAt !== undefined) this.#emit({ kind: "track_refused", track: name, reason: "retry_wait" });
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
    if (session.ended) return;
    const h = m.handle;
    const es = session.es;
    if (es.exhausted.has(name)) return this.#emit({ kind: "track_refused", track: name, reason: "exhausted" });
    const meta = es.meta.get(name)!;
    const diff = metadataDifference(name, meta, undefined, h.window);
    if (diff && !this.#say(session, diff)) return;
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
    m.retryAt = undefined;
    m.startDue = undefined;
    // A lost group is a fact about the subscription that saw it, and so is what it knows.
    m.lost = undefined;
    m.knownAt = undefined;
    const current = () => !session.ended && h.current && m.track === track && !track.closed;
    // A resubscription keeps the mark: C1 refuses every group below its window, so none is read.
    const mark = h.mark;
    if (mark) track.floor(mark.group - h.window);
    // The quiet and loss rules, checked when one falls due for as long as this subscription is
    // current. A timer is one of three moments they are checked at; see `#rules`.
    const check = () => {
      if (!current()) return;
      const left = this.#rules(session, name, m, track);
      if (current()) this.#later(session, check, left);
    };
    check();
    // Nothing is read before SUBSCRIBE_START (OwnedTrack.recvGroup). A relay that sends a group
    // and no START would hold this name silent for good: once a group is known, START gets a
    // wait, then the subscription fails like any other and C1 decides its replacement. The wait
    // doubles with each subscription of the name that timed out in a row (`startWaitFor`): a
    // START that takes a steady 10.1 s is then met by the second subscription, where a fixed
    // wait would fail every one. A track with no group yet is not timed: its START may rightly
    // wait for a first group.
    this.#tasks.spawn(
      track.arrived().then(() => {
        if (current() && track.known) m.knownAt = this.#now();
        if (!current() || track.started) return;
        const wait = startWaitFor(m.startTimeouts);
        m.startDue = this.#now() + wait;
        this.#later(
          session,
          () => {
            if (!current() || track.started) return;
            m.startTimeouts++;
            this.#trackFailed(session, h, name, new ReadRefused("start"));
          },
          wait,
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
        // Only for the subscription that is still the name's: one that was replaced while its
        // info was on the way says nothing about the live one.
        if (d && current()) this.#emit(d);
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
        // A group was handed over, so START was processed: the wait for it starts over.
        m.startTimeouts = 0;
        m.startDue = undefined;
        // The pinned reader asks its fills on the next receive: apply the rules first, in case
        // the timer that would have applied them is late (a throttled page). The loss rule may
        // replace this subscription; the group then went with it, and its successor reads it.
        this.#rules(session, name, m, track);
        if (m.track !== track) return;
        this.#tasks.spawn(this.#readGroup(session, h, name, track, g, this.#now()));
      }
    } catch (e) {
      if (!session.ended && !ownCancel(e) && h.current && m.track === track) this.#trackFailed(session, h, name, e);
    }
  }

  /**
   * The two rules that keep the pinned reader from asking fills for a track that stopped
   * delivering, applied to the name's current subscription. Returns the time until one of them
   * next falls due, in ms.
   *
   * Checked at three moments: by this subscription's timer; when a group of the track is taken,
   * before the next receive; and when a manifest group is taken (`#readManifest`). The last two
   * need no timer of this page. The pinned reader asks a fill on a receive, or when its own timer
   * fires 30 s after a gap opened, so a check of the quiet rule, or of the loss rule with nothing
   * delivered since the loss, that runs within 20 s of falling due is in time; a loss rule that
   * waited on a delivery, or fell due at `lossMaxMs`, has 10 s. A page on which no timer fires and
   * no group of the track or of the manifest arrives for that long applies neither rule, and the
   * pinned reader then walks what the rule would have closed. A group lost behind a
   * SUBSCRIBE_START that took 30 s or more is the case no check here is in time for: the pinned
   * reader asks on the receive that hands that group over, before its failure is known, and the
   * replacement withdraws what was asked (one or two requests in the pinned tests).
   *
   * Quiet rule (`BRIDGE_LIMITS.quietFloorMs`): once no frame of the name was delivered for that
   * long, raise the read floor to the mark's group. Only authenticated state and the policy
   * clock decide it; no received key does. What it gives up: a group below the mark that reaches
   * the reader after the rule was applied. A group that arrives after the 10 s and before the
   * next check is still handed over, so this is not a deadline on arrival.
   *
   * Loss rule (`BRIDGE_LIMITS.lossWaitMs`, `lossMaxMs`): `m.lost` records the groups above the
   * mark whose stream failed (`#lostGroup`). A frame delivered at or above the highest of them
   * drops the record. Otherwise the subscription is replaced at the earlier of two times:
   * `lossWaitMs` after the earliest of them was taken or after the last frame of the name was
   * delivered, whichever is later; and `lossMaxMs` after the earliest of them can first have been
   * at the reader. The first is put off by a delivery below the loss, so a track that still plays
   * is not interrupted within `lossWaitMs` of a frame; the second is not, because the pinned
   * reader dates the gap below a lost group from that group's arrival and asks it 30 s later
   * whatever was delivered below it. A second loss does not restart either wait. For a group that
   * waited behind SUBSCRIBE_START the second time may already be past when its failure is
   * reported, and the replacement is then immediate.
   *
   * To replace is to close the subscription and open the name again on the same C1 handle, as a
   * re-listing does, with no failure charged. A read floor cannot close the gap between the mark
   * and a lost group without trusting that group's unauthenticated key; closing the subscription
   * withdraws every fill it asked. It also cancels every group of the name still being read, a
   * whole one above the loss included. The replacement is offered the publisher's cached groups
   * again: a cancelled group plays if the publisher still has it, and the lost one is refused,
   * since its mirror group was ended when it failed. At most one replacement per `lossWaitMs` per
   * name while groups are taken after START, since the replacement must take a group and wait
   * again.
   */
  #rules(session: Session, name: string, m: Media, track: OwnedTrack): number {
    if (session.ended || m.track !== track || track.closed) return BRIDGE_LIMITS.quietFloorMs;
    const now = this.#now();
    const mark = m.handle.mark;
    const quiet = m.delivered + BRIDGE_LIMITS.quietFloorMs - now;
    if (quiet <= 0 && mark) {
      track.floor(mark.group);
      // The floor is set on the remote's subscription, which is the connector's code.
      if (session.ended || m.track !== track) return BRIDGE_LIMITS.quietFloorMs;
    }
    let left = quiet > 0 ? quiet : BRIDGE_LIMITS.quietFloorMs;
    const lost = m.lost;
    if (lost && mark && mark.group >= lost.group) m.lost = undefined;
    else if (lost) {
      const due = Math.min(Math.max(lost.at, m.delivered) + BRIDGE_LIMITS.lossWaitMs, lost.since + BRIDGE_LIMITS.lossMaxMs) - now;
      if (due > 0) left = Math.min(left, due);
      else if (m.handle.current && !m.parked) {
        m.lost = undefined;
        m.track = undefined;
        track.close();
        if (session.ended || !this.#say(session, { kind: "track_refreshed", track: name, group: lost.group })) return left + 1;
        this.#tasks.spawn(this.#runTrack(session, name, m));
      }
    }
    return left + 1;
  }

  /**
   * Loss rule, the record: group `key`, taken at `taken`, ended with a stream error and delivered
   * nothing. Kept only while it is above the mark. The group is still a group the pinned reader
   * received, so the gap below it never goes stale by itself. A group given up under the budget
   * (`old`) or let go by the cache (`superseded`) is not recorded: either needs a newer group to
   * have arrived 30 s before, and the gap below is stale with it.
   */
  #lostGroup(session: Session, name: string, track: OwnedTrack, key: bigint, taken: number): void {
    const m = session.media.get(name);
    if (!m || m.track !== track) return;
    const mark = m.handle.mark;
    if (mark && mark.group >= key) return;
    // A group that was known before START was processed may have been at the reader since the
    // subscription first knew a group. The pinned reader dates the gap below it from then.
    const backlog = track.backlog;
    const since = backlog !== undefined && key <= backlog && m.knownAt !== undefined ? Math.min(m.knownAt, taken) : taken;
    const lost = m.lost;
    m.lost = {
      group: lost && lost.group > key ? lost.group : key,
      at: lost ? Math.min(lost.at, taken) : taken,
      since: lost ? Math.min(lost.since, since) : since,
    };
    // Already due when a group stalled for longer than the wait before it failed.
    this.#rules(session, name, m, track);
  }

  /** A session-owned timer: cleared when the session's transport work is torn down. */
  #later(session: Session, fn: () => void, ms: number): void {
    if (session.ended || this.#closed) return;
    const id = this.#timers.set(() => {
      session.retries.delete(id);
      if (!session.ended && !this.#closed) fn();
    }, ms);
    session.retries.add(id);
  }

  async #readGroup(session: Session, h: TrackHandle, name: string, track: OwnedTrack, g: OwnedGroup, taken: number): Promise<void> {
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
          if (m) {
            m.delivered = this.#now();
            m.any = true;
          }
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
      // Read from the error first, all of it, and then ask whether this is still the live read.
      const error = errName(e);
      const cls = classifyGroupError(e);
      const transient = superseded(e);
      if (session.ended || ownCancel(e) || !h.current || track.closed) return;
      // Authentication/identity ends the track at this pin: C1 decides, and a resubscription may
      // continue this same group above the mark, so the mirror group stays open for it.
      if (cls === "auth") return this.#trackFailed(session, h, name, e, error);
      // Every other error ends this mirror group terminally (held readers wake with the error);
      // nothing is marked for it and no C1 budget is charged.
      const mirror = es.mirrors.get(name);
      this.#endMirrorGroup(mirror, g.start, e instanceof Error ? e : new Error(error));
      if (cls === "exhausted") {
        // Permanent for this epoch's generation: stop the subscription, never re-open it.
        es.exhausted.add(name);
        const m = session.media.get(name);
        const stopped = m?.track;
        if (m) m.track = undefined;
        stopped?.close();
        if (!session.ended) this.#emit({ kind: "track_exhausted", track: name, group: g.start });
        return;
      }
      if (!this.#say(session, { kind: "group_ended", track: name, group: g.start, cause: cls, error })) return;
      if (cls === "transport" && !transient) this.#lostGroup(session, name, track, g.start, taken);
    } finally {
      g.close();
    }
  }

  /**
   * The subscription of `name` under `h` failed with `e`. `error` is `e`'s name if the caller has
   * read it already; `subscription` is the failed one where the name's media entry does not hold
   * it (the manifest has no entry).
   */
  #trackFailed(session: Session, h: TrackHandle, name: string, e: unknown, error = errName(e), subscription?: OwnedTrack): void {
    // Everything that is read from the error is read before this line (`errName`).
    const over = instanceOver(e);
    if (session.ended || this.#closed || !h.current) return;
    // A normalized session close, or a broadcast that is gone, is instance recovery, not
    // content-authentication failure. Stream.Internal also has code zero: never classify by
    // number or message alone.
    if (over) return this.#endSession(session);
    const action = this.#p.trackFailure(h, this.#now());
    if (action.kind === "ignored") return;
    const m = session.media.get(name);
    // The whole outcome is recorded before anything is closed or anyone is told: the failure, the
    // subscription gone from the name, and for a clocked retry its time and its timer. A listener
    // that reads `tracks` in its callback sees it, and one that takes the reader offline there
    // finds that timer among the session's and cancels it.
    const failed = m?.track ?? subscription;
    if (m) {
      m.failure = { error, action: action.kind, at: this.#now() };
      m.track = undefined;
    }
    if (action.kind !== "resubscribe") this.#scheduleRetry(session, name, action.retryAt);
    // The failed subscription is let go of here, the manifest's too: the pin closed its raw
    // subscription when the frame failed, and this releases the wrapper the reader still counts.
    failed?.close();
    if (session.ended || !this.#say(session, { kind: "track_failed", track: name, error, action: action.kind })) return;
    if (action.kind !== "resubscribe") return;
    // The replacement C1 allowed is asked for after the report, and only on a live instance: C1
    // charges it when it issues the handle, and an instance that ended in between leaves the
    // permission with C1 for the next.
    const r = this.#restartHandle(session, name);
    if (!(r instanceof TrackHandle)) return this.#emit({ kind: "track_refused", track: name, reason: r.kind });
    this.#restart(session, name, r);
  }

  #restartHandle(session: Session, name: string): ReturnType<InstancePolicy["track"]> {
    const es = session.es;
    return name === MANIFEST
      ? this.#p.track(session.sub, MANIFEST, 0n, es.gate, this.#now())
      : this.#p.track(session.sub, name, windowFor(name, es.meta.get(name)), es.mirrors, this.#now());
  }

  #restart(session: Session, name: string, h: TrackHandle): void {
    if (session.ended) return;
    if (name !== MANIFEST) {
      let m = session.media.get(name);
      if (!m) {
        // The retry an earlier instance left owed has started: the name gets its session state
        // now, on the handle C1 just issued. Its mirror and mark are the epoch's and were kept.
        if (!session.owed.delete(name)) return;
        this.#mirror(session.es, name);
        m = this.#media(h);
        session.media.set(name, m);
      }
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

  /** Take up the clocked retry of `name` if C1 admits it now; if not yet, wait for its time. */
  #retry(session: Session, name: string): void {
    if (session.ended || this.#closed) return;
    const r = this.#p.retryTrack(session.sub, name, this.#now());
    if (r instanceof TrackHandle) {
      this.#unschedule(session, name);
      if (name === MANIFEST) session.manifestRetryAt = undefined;
      else {
        const media = session.media.get(name);
        if (media) media.retryAt = undefined;
      }
      this.#restart(session, name, r);
    } else if (r.kind === "unavailable_retryable" && r.reason === "retry_wait") this.#scheduleRetry(session, name, r.retryAt);
  }

  /** Record the time of the clocked retry of `name` and set its timer, one per name. */
  #scheduleRetry(session: Session, name: string, at: number): void {
    // Never for an instance that is over: its timers were cleared once, and C1 keeps the retry.
    if (session.ended || this.#closed) return;
    const media = session.media.get(name);
    if (name === MANIFEST) session.manifestRetryAt = at;
    else if (media) media.retryAt = at;
    else if (session.owed.has(name)) session.owed.set(name, at);
    if (session.retrying.has(name)) return;
    const id = this.#timers.set(() => {
      session.retries.delete(id);
      session.retrying.delete(name);
      this.#retry(session, name);
    }, Math.max(0, at - this.#now()) + 1);
    session.retries.add(id);
    session.retrying.set(name, id);
  }

  #unschedule(session: Session, name: string): void {
    if (!session.retrying.has(name)) return;
    const id = session.retrying.get(name);
    this.#timers.clear(id);
    session.retries.delete(id);
    session.retrying.delete(name);
  }

  /**
   * The accepted instance is over, by the bridge's own finding (its manifest ended, C1 refused it
   * a handle, the session closed under a track). C1 hears it and the bridge holds no session and
   * none of its timers before the reader is closed; `first`, if given, is reported ahead of
   * `instance_ended`. Both reports are made whatever the closing reader's remote did meanwhile:
   * the instance ended here, once, and nothing else reports it.
   */
  #endSession(session: Session, first?: BridgeEvent): void {
    if (session.ended) return;
    this.#p.endInstance(session.sub, this.#now());
    this.#detachSession(session);
    if (this.#session === session) this.#session = undefined;
    session.reader.close();
    if (first) this.#emit(first);
    this.#emit({ kind: "instance_ended", epoch: session.es.epoch });
    this.#kick();
  }

  /**
   * End a session inside the bridge: it is ended, every timer it set is cleared and no name holds
   * a subscription. Runs nobody else's code. Its reader, with every subscription, is closed by the
   * caller after this. Epoch state (gate, marks via C1, mirrors) is kept.
   */
  #detachSession(session: Session): void {
    session.ended = true;
    for (const id of session.retries) this.#timers.clear(id);
    session.retries.clear();
    session.retrying.clear();
    for (const m of session.media.values()) m.track = undefined;
  }

  /**
   * The connection this reader was reading from is gone; the reader itself is kept for the next.
   * Synchronous: when it returns, all of the following has happened. Idempotent: a second call
   * before the next `reconcile` has returned ends nothing more (it overtakes a `reconcile` whose
   * set is being read, which then changes nothing), and a call on a closed bridge does nothing.
   *
   * What ends, each once:
   * - every candidate becomes unavailable, in one policy call (`reconcile([])`);
   * - the live probe, if any: C1 hears `probeEnded` (the timeout rule: the epoch backs off 3 s,
   *   doubling to 60 s; never a bar), its timer is cleared, its reader closed, its connector
   *   call aborted; reported as `probe_ended`, and no `probe_timeout` follows;
   * - the accepted instance, if any: C1 hears `endInstance`, every retry timer and subscription of
   *   the session is cancelled; reported as `instance_ended`;
   * - the outstanding connector call no longer holds the slot, also one left over from an earlier
   *   probe that would not settle. What it does afterwards is fenced (`#connect`);
   * - the 250 ms kick. Nothing is probed, and no timer of this bridge is pending, until the next
   *   `reconcile`. A path announced or withdrawn in between is recorded and not probed.
   *
   * What stays: accepted epoch state with its mirrors and manifest gate, C1's marks, bars,
   * backoffs, probe window and track budgets with any retry still owed, the generations of reached
   * epochs and the run of capacity refusals. Nothing is reset: the epoch accepted before is
   * accepted again under the same generation, into the same mirror, above the same marks.
   *
   * The bridge's own state and C1's are changed first; closing readers, the connector's abort
   * listeners and the two reports run last, so code called from them finds the reader offline.
   * This reader cannot tell one caller's `reconcile` from another's: a set from the connection
   * that was lost, delivered after this, would bring it back online. Fencing that is the caller's.
   */
  offline(): void {
    if (this.#closed) return;
    // A loss overtakes a `reconcile` whose set is being read, also when the reader is offline
    // already (the usual case: that `reconcile` is the one that would bring it back).
    this.#turn++;
    if (this.#offline) return;
    this.#offline = true;
    const now = this.#now();
    this.#timers.clear(this.#wake);
    this.#wake = undefined;
    this.#connecting = undefined;
    const probe = this.#probe;
    const session = this.#session;
    // C1. A deadline that had already passed is the policy's to apply; either way the handle ends.
    if (probe) this.#p.probeEnded(probe.sub, now);
    if (session) this.#p.endInstance(session.sub, now);
    this.#p.reconcile([]);
    if (probe) this.#detach(probe);
    if (session) {
      this.#detachSession(session);
      this.#session = undefined;
    }
    // From here on, other code may run.
    if (probe) this.#release(probe);
    if (session) session.reader.close();
    if (probe) this.#emit({ kind: "probe_ended", epoch: probe.epoch });
    if (session) this.#emit({ kind: "instance_ended", epoch: session.es.epoch });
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
      const probe = this.#probe;
      const session = this.#session;
      // C1 holds neither a probe nor an instance of a closed reader: both handles end here, as in
      // `offline()`, before anything is closed.
      if (probe) this.#p.probeEnded(probe.sub, this.#now());
      if (session) this.#p.endInstance(session.sub, this.#now());
      // Everything the bridge holds is let go of here, in the bridge, before anything is closed:
      // the readers, the connector's abort listeners and the mirrors' consumers then find a
      // closed bridge that retains nothing.
      this.#closed = true;
      this.#turn++;
      this.#timers.clear(this.#wake);
      this.#wake = undefined;
      if (probe) this.#detach(probe);
      if (session) {
        this.#detachSession(session);
        this.#session = undefined;
      }
      const epochs = [...this.#epochs.values()];
      this.#epochs.clear();
      this.#gens.clear();
      this.#full = undefined;
      if (probe) this.#release(probe);
      if (session) session.reader.close();
      for (const es of epochs) this.#releaseEpoch(es);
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
