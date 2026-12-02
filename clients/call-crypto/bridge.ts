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
 * Nothing plaintext (origin, stats, echo, names) is routed toward the relay. All policy clocks are
 * `performance.now()` (monotonic); the protected payload's timestamp is unauthenticated and is only
 * copied to the local mirror, never used for ordering.
 */
import { Duration } from "@moq/clock";
import {
  type Broadcast as NetBroadcast,
  type Group as NetGroup,
  type Origin,
  Path,
  Time,
  type Track as NetTrack,
} from "@moq/net";
import { Broadcast, type Credential, Epoch, Failure, type Generation, type Track } from "@moq/e2ee";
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
import { OwnedTrack, ProtectedReader, ReadRefused, type OwnedFrame } from "./owned-reader.ts";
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

export type BridgeEvent =
  | { kind: "manifest_refused"; epoch: string; group: bigint; reason: string }
  | { kind: "manifest_applied"; epoch: string; group: bigint; names: readonly string[] }
  | MetadataDifference
  | { kind: "track_refused"; track: string; reason: string }
  | { kind: "frame_refused"; track: string; group: bigint; index: number; result: string }
  | { kind: "track_failed"; track: string; error: string; action: string }
  | { kind: "accepted" | "refreshed" | "probe_failed" | "probe_timeout" | "probe_ended" | "instance_ended"; epoch: string }
  | { kind: "listing_refused"; track: string; reason: string }
  | { kind: "listing_duplicate"; track: string }
  | { kind: "group_refused"; track: string; start: bigint; error: string }
  | { kind: "local_track_ended"; track: string; error: string };
export type Report = (e: BridgeEvent) => void;

const init = (m: TrackMeta): NetTrack.InfoInit => ({
  timescale: m.timescale as Time.Timescale | null,
  maxAge: m.maxAgeMs === null ? null : Duration.millis(m.maxAgeMs),
  priority: m.priority,
});
const errName = (e: unknown) =>
  e instanceof Failure ? `Failure:${e.code}` : e instanceof ReadRefused ? `Refused:${e.code}` : String((e as Error)?.message ?? e);
const terminalTrackError = (e: unknown) => !(e instanceof ReadRefused && (e.code === "cancelled" || e.code === "closed"));

async function activeBroadcast(origin: Origin.Producer, path: Path.Valid): Promise<NetBroadcast.Consumer> {
  const req = origin.follow(path);
  for (;;) {
    const front = req.active.peek();
    if (front) return front;
    await req.active.changed();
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

/** One publisher generation. Keep it across camera toggles; mint a new one for a fresh producer. */
export class EncryptBridge {
  #o: EncryptOptions;
  #timers: Timers;
  #report: Report;
  #route: ReturnType<Origin.Producer["route"]> | undefined;
  #bc: Broadcast.Producer | undefined;
  #manifest: Track.Producer | undefined;
  #lastManifest = -1n;
  #tracks = new Map<string, { out: Track.Producer; newest: bigint }>();
  #listed = new Map<string, TrackMeta>();
  #refresh: unknown;
  #retired = false;
  #listing: { close(): void } | undefined;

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

  async start(): Promise<void> {
    const plain = await activeBroadcast(this.#o.local, this.#o.localPath);
    if (this.#retired) return;
    this.#route = this.#o.relay.route(this.#o.path, {
      hidden: true,
      instance: { id: Epoch.instance(this.#o.generation.epoch), epoch: 0n },
    });
    this.#bc = new Broadcast.Producer(this.#route.broadcast, this.#o.generation);
    this.#manifest = await this.#bc.createTrack(MANIFEST, { timescale: Time.Timescale.MILLI });
    this.#publish();
    this.#route.announce();
    this.#refresh = this.#tick();
    const tracks = plain.tracks();
    this.#listing = tracks as unknown as { close(): void };
    void this.#listen(plain, tracks).catch((e) => this.#report({ kind: "listing_refused", track: "*", reason: errName(e) }));
  }

  #tick(): unknown {
    return this.#timers.set(() => {
      if (this.#retired) return;
      this.#publish();
      this.#refresh = this.#tick();
    }, this.#o.refreshMs ?? 1000);
  }

  async #listen(plain: NetBroadcast.Consumer, tracks: ReturnType<NetBroadcast.Consumer["tracks"]>): Promise<void> {
    for (let ev = await tracks.next(); ev && !this.#retired; ev = await tracks.next()) {
      if (ev.kind === "added") {
        if (ev.datagrams) {
          this.#report({ kind: "listing_refused", track: ev.name, reason: "datagrams_unsupported" });
          continue;
        }
        const bad = nameError(ev.name);
        if (bad) {
          this.#report({ kind: "listing_refused", track: ev.name, reason: bad });
          continue;
        }
        const meta: TrackMeta = {
          timescale: ev.info.timescale ?? null,
          maxAgeMs: ev.info.maxAge ? Number(ev.info.maxAge.asMillis()) : null,
          priority: ev.info.priority ?? 0,
        };
        if (!this.#listed.has(ev.name) && this.#listed.size >= MANIFEST_LIMITS.entries) {
          this.#report({ kind: "listing_refused", track: ev.name, reason: "too_many_entries" });
          continue;
        }
        let t = this.#tracks.get(ev.name);
        if (t) this.#report({ kind: "listing_duplicate", track: ev.name });
        else {
          // A generation claims each physical name for good: never recreate, reuse instead.
          t = { out: await this.#bc!.createTrack(ev.name, init(meta)), newest: -1n };
          this.#tracks.set(ev.name, t);
        }
        this.#listed.set(ev.name, meta);
        this.#publish();
        void this.#pump(ev.name, plain.track(ev.name).subscribe(SUB), t);
      } else if (ev.kind === "removed" || ev.kind === "finished") {
        if (this.#listed.delete(ev.name)) this.#publish();
      }
    }
  }

  async #pump(name: string, sub: NetTrack.Subscriber, t: { out: Track.Producer; newest: bigint }): Promise<void> {
    try {
      for (let g = await sub.recvGroup(); g && !this.#retired; g = await sub.recvGroup()) {
        // Shared across re-listings: an equal or older start would reuse nonces and is refused upstream.
        if (g.start <= t.newest) {
          g.close();
          continue;
        }
        t.newest = g.start;
        let eg: ReturnType<Track.Producer["createGroup"]>;
        try {
          eg = t.out.createGroup(g.start);
        } catch (e) {
          this.#report({ kind: "group_refused", track: name, start: g.start, error: errName(e) });
          g.close();
          continue;
        }
        void (async () => {
          for (let f = await g.readFrame(); f; f = await g.readFrame()) await eg.writeFrame(f.timestamp, f.payload);
          eg.finish();
        })().catch((e) => {
          eg.abort(e instanceof Error ? e : new Error(String(e)));
          this.#report({ kind: "group_refused", track: name, start: g.start, error: errName(e) });
        });
      }
    } catch (e) {
      if (!this.#retired) this.#report({ kind: "local_track_ended", track: name, error: errName(e) });
    } finally {
      sub.close();
    }
  }

  /** Write one complete current snapshot in a new, strictly greater manifest group. */
  #publish(): void {
    if (!this.#manifest || this.#retired) return;
    const nowMs = BigInt(Math.floor(Date.now()));
    const start = nowMs > this.#lastManifest ? nowMs : this.#lastManifest + 1n;
    this.#lastManifest = start;
    const bytes = encodeManifest(this.#listed);
    const g = this.#manifest.createGroup(start);
    void g
      .writeFrame(Time.Timestamp.fromMillis(Number(start)), bytes)
      .then(() => g.finish())
      .catch(() => {});
  }

  /** Stop publication: finish every track, close the broadcast and withdraw. Idempotent. */
  retire(): void {
    if (this.#retired) return;
    this.#retired = true;
    this.#timers.clear(this.#refresh);
    this.#listing?.close();
    for (const t of this.#tracks.values()) t.out.finish();
    this.#manifest?.finish();
    this.#bc?.close();
    this.#route?.withdraw();
  }
}

// ---------------------------------------------------------------- reader

type MirrorTrack = {
  out: NetTrack.Producer;
  groups: Map<bigint, NetGroup.Producer>;
};
/** Per-epoch state that survives the session ending and the same epoch being accepted again. */
type EpochState = {
  epoch: string;
  generation: Generation.Consumer;
  gate: ManifestGate;
  meta: Map<string, TrackMeta>;
  route: ReturnType<Origin.Producer["route"]> | undefined;
  announced: boolean;
  mirrors: Map<string, MirrorTrack>;
};
type Session = {
  sub: Subscription;
  es: EpochState;
  reader: ProtectedReader;
  tracks: Map<string, OwnedTrack>;
  opens: Promise<unknown>;
  retries: Set<unknown>;
  ended: boolean;
};

export type DecryptOptions = Readonly<{
  policy: InstancePolicy;
  credential: Credential;
  /** Resolve the relay broadcast for `<label>/<opaque>/<epoch>`, or undefined if gone. */
  connect: (epoch: string) => Promise<NetBroadcast.Consumer | undefined>;
  /** Local-only origin the watch component reads. */
  local: Origin.Producer;
  localPath: Path.Valid;
  now?: () => number;
  timers?: Timers;
  report?: Report;
}>;

export class DecryptBridge {
  #o: DecryptOptions;
  #p: InstancePolicy;
  #now: () => number;
  #timers: Timers;
  #report: Report;
  #epochs = new Map<string, EpochState>();
  #probe: { sub: Subscription; epoch: string; reader?: ProtectedReader; timer: unknown; done: boolean } | undefined;
  #session: Session | undefined;
  #wake: unknown;
  #closed = false;

  constructor(o: DecryptOptions) {
    if ((o.local as unknown) === undefined) throw new TypeError("local origin required");
    this.#o = o;
    this.#p = o.policy;
    this.#now = o.now ?? (() => performance.now());
    this.#timers = o.timers ?? realTimers;
    this.#report = o.report ?? (() => {});
  }

  get policy(): InstancePolicy {
    return this.#p;
  }
  /** Diagnostics: the accepted epoch's applied snapshot group, if any. */
  applied(epoch: string): bigint | undefined {
    return this.#epochs.get(epoch)?.gate.applied?.group;
  }

  // Announcement feed (relative `<label>/<opaque>/<epoch>` paths), forwarded to C1.
  announce(path: string): ReturnType<InstancePolicy["announce"]> {
    const r = this.#p.announce(path);
    this.#kick();
    return r;
  }
  withdraw(path: string): void {
    this.#p.withdraw(path);
    this.#kick();
  }
  reconcile(active: Iterable<string>): ReturnType<InstancePolicy["reconcile"]> {
    const r = this.#p.reconcile(active);
    this.#kick();
    return r;
  }

  /** Try the next eligible candidate now; schedules itself while candidates wait on backoff. */
  #kick(): void {
    if (this.#closed) return;
    this.#timers.clear(this.#wake);
    this.#wake = undefined;
    if (!this.#probe) {
      const now = this.#now();
      const epoch = this.#p.nextCandidate(now);
      if (epoch && epoch !== this.#session?.es.epoch) void this.#startProbe(epoch, now);
    }
    this.#wake = this.#timers.set(() => this.#kick(), 250);
  }

  #epochState(epoch: string): EpochState {
    let es = this.#epochs.get(epoch);
    if (!es) {
      es = {
        epoch,
        // The same consuming generation for every subscription of this epoch, for the mark's life.
        generation: this.#o.credential.consume(epoch as Epoch.Valid),
        gate: new ManifestGate(),
        meta: new Map(),
        route: undefined,
        announced: false,
        mirrors: new Map(),
      };
      this.#epochs.set(epoch, es);
    }
    return es;
  }

  async #startProbe(epoch: string, now: number): Promise<void> {
    const sub = this.#p.subscribe(epoch, now);
    if (!sub) return;
    const probe = { sub, epoch, reader: undefined as ProtectedReader | undefined, timer: undefined as unknown, done: false };
    this.#probe = probe;
    const finish = (kind: "probe_timeout" | "probe_failed" | "probe_ended" | undefined) => {
      if (probe.done) return;
      probe.done = true;
      this.#timers.clear(probe.timer);
      if (this.#probe === probe) this.#probe = undefined;
      if (kind) this.#report({ kind, epoch });
      this.#kick();
    };
    // The policy owns the 1500 ms deadline from subscription; this timer only releases transport.
    probe.timer = this.#timers.set(() => {
      if (probe.done) return;
      this.#p.tick(this.#now());
      probe.reader?.close();
      finish("probe_timeout");
    }, LIMITS.probeDeadlineMs + 1);
    try {
      const remote = await this.#o.connect(epoch);
      if (probe.done) return remote?.close();
      if (!remote) {
        this.#p.probeEnded(sub, this.#now());
        return finish("probe_ended");
      }
      const es = this.#epochState(epoch);
      const reader = new ProtectedReader(remote, es.generation);
      probe.reader = reader;
      const manifest = await reader.open(MANIFEST, SUB);
      for (;;) {
        const g = await manifest.recvGroup();
        if (probe.done) return;
        if (!g) {
          this.#p.probeEnded(sub, this.#now());
          reader.close();
          return finish("probe_ended");
        }
        const f = await g.read();
        if (probe.done) return;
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
        this.#accept(sub, es, reader, manifest, g, f);
        return;
      }
    } catch (e) {
      if (probe.done) return;
      probe.reader?.close();
      if (e instanceof Failure && (e.code === "authentication" || e.code === "identity")) {
        this.#p.rejectCandidate(sub, this.#now());
        return finish("probe_failed");
      }
      this.#p.probeEnded(sub, this.#now());
      return finish("probe_ended");
    }
  }

  #accept(sub: Subscription, es: EpochState, reader: ProtectedReader, manifest: OwnedTrack, first: any, f: OwnedFrame): void {
    const prior = this.#session;
    if (prior) this.#teardown(prior, false);
    // A greater accepted epoch releases every lower epoch's state (C1 released its marks too).
    for (const [e, s] of this.#epochs)
      if (e < es.epoch) {
        for (const m of s.mirrors.values()) m.out.close();
        s.route?.withdraw();
        this.#epochs.delete(e);
      }
    const session: Session = { sub, es, reader, tracks: new Map(), opens: Promise.resolve(), retries: new Set(), ended: false };
    this.#session = session;
    this.#report({ kind: "accepted", epoch: es.epoch });
    const h = this.#p.track(sub, MANIFEST, 0n, es.gate, this.#now());
    if (!(h instanceof TrackHandle)) {
      this.#report({ kind: "track_refused", track: MANIFEST, reason: h.kind });
      return;
    }
    session.tracks.set(MANIFEST, manifest);
    this.#manifestFrame(session, h, f);
    void this.#drainManifestGroup(session, h, first).then(() => this.#readManifest(session, h, manifest));
  }

  #manifestFrame(session: Session, h: TrackHandle, f: OwnedFrame): void {
    const r = h.frame({ group: f.group, index: f.index, authenticated: true });
    if (r !== "deliver") {
      this.#report({ kind: "frame_refused", track: MANIFEST, group: f.group, index: f.index, result: r });
      return;
    }
    const es = session.es;
    const res = es.gate.offer(f.group, f.index, f.plaintext);
    if (res.kind === "refused") {
      this.#report({ kind: "manifest_refused", epoch: es.epoch, group: f.group, reason: res.reason });
      return;
    }
    this.#report({ kind: "manifest_applied", epoch: es.epoch, group: res.group, names: [...res.snapshot.keys()] });
    this.#applySnapshot(session, res.snapshot);
  }

  async #drainManifestGroup(session: Session, h: TrackHandle, g: any): Promise<void> {
    try {
      for (let f = await g.read(); f && !session.ended; f = await g.read()) this.#manifestFrame(session, h, f);
    } catch (e) {
      if (terminalTrackError(e)) await this.#trackFailed(session, h, MANIFEST, e);
    } finally {
      g.close();
    }
  }

  async #readManifest(session: Session, h: TrackHandle, track: OwnedTrack): Promise<void> {
    try {
      for (;;) {
        const g = await track.recvGroup();
        if (session.ended || !h.current) return;
        if (!g) {
          // Transport ended the accepted instance's manifest: end the session, keep its epoch state.
          return this.#endSession(session);
        }
        await this.#drainManifestGroup(session, h, g);
      }
    } catch (e) {
      if (terminalTrackError(e) && h.current) await this.#trackFailed(session, h, MANIFEST, e);
    }
  }

  #applySnapshot(session: Session, snap: Snapshot): void {
    const es = session.es;
    if (!es.route) es.route = this.#o.local.route(this.#o.localPath, { hidden: true });
    for (const [name, meta] of snap) {
      const prior = es.meta.get(name);
      es.meta.set(name, meta);
      // A later snapshot cannot change a tracker's window (fixed for the mark's life): report it.
      if (prior && windowFor(name, prior) !== windowFor(name, meta)) {
        const d = metadataDifference(name, meta, undefined, windowFor(name, prior));
        if (d) this.#report(d);
      }
      // Mirror tracks exist before the mirror is announced, so a watcher never races a missing name.
      this.#mirror(es, name);
      if (session.tracks.has(name)) continue; // kept across camera toggles; no second start
      session.tracks.set(name, undefined as unknown as OwnedTrack);
      void this.#startTrack(session, name, undefined);
    }
    if (!es.announced) {
      es.announced = true;
      es.route.announce();
    }
  }

  #mirror(es: EpochState, name: string): MirrorTrack {
    let m = es.mirrors.get(name);
    if (!m) {
      const meta = es.meta.get(name)!;
      m = { out: es.route!.broadcast.createTrack(name, init(meta)), groups: new Map() };
      es.mirrors.set(name, m);
    }
    return m;
  }

  /** Synchronously mirror one delivered frame (same step as the `deliver` result). */
  #write(es: EpochState, name: string, f: OwnedFrame): void {
    const m = this.#mirror(es, name);
    let g = m.groups.get(f.group);
    if (!g) {
      g = m.out.createGroup(f.group);
      m.groups.set(f.group, g);
      while (m.groups.size > LIMITS.startsPerTrack) {
        const oldest = [...m.groups.keys()].reduce((a, b) => (a < b ? a : b));
        m.groups.get(oldest)!.finish();
        m.groups.delete(oldest);
      }
    }
    g.writeFrame({ payload: f.plaintext, timestamp: f.timestamp as Time.Timestamp });
  }

  async #startTrack(session: Session, name: string, handle: TrackHandle | undefined): Promise<void> {
    const es = session.es;
    const meta = es.meta.get(name)!;
    let h = handle;
    if (!h) {
      const r = this.#p.track(session.sub, name, windowFor(name, meta), es.mirrors, this.#now());
      if (!(r instanceof TrackHandle)) {
        this.#report({ kind: "track_refused", track: name, reason: "reason" in r ? r.reason : r.kind });
        if (r.kind === "unavailable_retryable" && r.reason === "retry_wait") this.#scheduleRetry(session, name, r.retryAt);
        if (r.kind !== "live") session.tracks.delete(name);
        return;
      }
      h = r;
    }
    const diff = metadataDifference(name, meta, undefined, h.window);
    if (diff) this.#report(diff);
    let track: OwnedTrack;
    try {
      const opened = session.opens.then(() => session.reader.open(name, SUB));
      session.opens = opened.catch(() => {});
      track = await opened;
    } catch (e) {
      if (h.current && terminalTrackError(e)) await this.#trackFailed(session, h, name, e);
      return;
    }
    if (session.ended || !h.current) return track.close();
    session.tracks.set(name, track);
    void track
      .info()
      .then((i) => {
        const d = metadataDifference(name, meta, {
          timescale: i.timescale ?? null,
          maxAgeMs: i.maxAge ? Number(i.maxAge.asMillis()) : null,
          priority: i.priority,
        });
        if (d) this.#report(d);
      })
      .catch(() => {});
    try {
      for (let g = await track.recvGroup(); g; g = await track.recvGroup()) {
        if (session.ended || !h.current) return g.close();
        void this.#readGroup(session, h, name, g);
      }
    } catch (e) {
      if (terminalTrackError(e) && h.current) await this.#trackFailed(session, h, name, e);
    }
  }

  async #readGroup(session: Session, h: TrackHandle, name: string, g: any): Promise<void> {
    const es = session.es;
    try {
      for (let f: OwnedFrame | undefined = await g.read(); f; f = await g.read()) {
        if (session.ended) return;
        const r = h.frame({ group: f.group, index: f.index, authenticated: true });
        if (r === "deliver") this.#write(es, name, f);
        else this.#report({ kind: "frame_refused", track: name, group: f.group, index: f.index, result: r });
      }
      // Clean group end: finish the mirrored group only while this handle is current.
      if (h.current) {
        const m = es.mirrors.get(name);
        m?.groups.get(g.start)?.finish();
        m?.groups.delete(g.start);
      }
    } catch (e) {
      if (terminalTrackError(e) && h.current) await this.#trackFailed(session, h, name, e);
    } finally {
      g.close();
    }
  }

  async #trackFailed(session: Session, h: TrackHandle, name: string, e: unknown): Promise<void> {
    const action = this.#p.trackFailure(h, this.#now());
    this.#report({ kind: "track_failed", track: name, error: errName(e), action: action.kind });
    session.tracks.get(name)?.close();
    if (action.kind === "resubscribe" && !session.ended) {
      const r = name === MANIFEST
        ? this.#p.track(session.sub, MANIFEST, 0n, session.es.gate, this.#now())
        : this.#p.track(session.sub, name, windowFor(name, session.es.meta.get(name)), session.es.mirrors, this.#now());
      if (!(r instanceof TrackHandle)) return this.#report({ kind: "track_refused", track: name, reason: r.kind });
      return this.#restart(session, name, r);
    }
    if (action.kind === "unavailable_retryable") this.#scheduleRetry(session, name, action.retryAt);
  }

  async #restart(session: Session, name: string, h: TrackHandle): Promise<void> {
    if (name !== MANIFEST) return this.#startTrack(session, name, h);
    try {
      const opened = session.opens.then(() => session.reader.open(MANIFEST, SUB));
      session.opens = opened.catch(() => {});
      const t = await opened;
      session.tracks.set(MANIFEST, t);
      return this.#readManifest(session, h, t);
    } catch (e) {
      if (terminalTrackError(e) && h.current) return this.#trackFailed(session, h, MANIFEST, e);
    }
  }

  #scheduleRetry(session: Session, name: string, at: number): void {
    const id = this.#timers.set(() => {
      session.retries.delete(id);
      if (session.ended) return;
      const r = this.#p.retryTrack(session.sub, name, this.#now());
      if (r instanceof TrackHandle) void this.#restart(session, name, r);
      else if (r.kind === "unavailable_retryable" && r.reason === "retry_wait") this.#scheduleRetry(session, name, r.retryAt);
    }, Math.max(0, at - this.#now()) + 1);
    session.retries.add(id);
  }

  #endSession(session: Session): void {
    if (session.ended) return;
    this.#p.endInstance(session.sub, this.#now());
    this.#report({ kind: "instance_ended", epoch: session.es.epoch });
    this.#teardown(session, false);
    if (this.#session === session) this.#session = undefined;
    this.#kick();
  }

  #teardown(session: Session, all: boolean): void {
    session.ended = true;
    for (const id of session.retries) this.#timers.clear(id);
    session.retries.clear();
    for (const t of session.tracks.values()) t?.close();
    session.reader.close();
    if (all) {
      for (const m of session.es.mirrors.values()) m.out.close();
      session.es.route?.withdraw();
    }
  }

  /** Stop reading: close the probe and session, withdraw the local mirror. Idempotent. */
  close(): void {
    if (this.#closed) return;
    this.#closed = true;
    this.#timers.clear(this.#wake);
    if (this.#probe) {
      this.#probe.done = true;
      this.#timers.clear(this.#probe.timer);
      this.#probe.reader?.close();
      this.#probe = undefined;
    }
    if (this.#session) {
      this.#p.endInstance(this.#session.sub, this.#now());
      this.#teardown(this.#session, true);
      this.#session = undefined;
    }
    for (const es of this.#epochs.values()) {
      for (const m of es.mirrors.values()) m.out.close();
      es.route?.withdraw();
    }
  }
}

/** Relative `<label>/<opaque>/<epoch>` for a credential's label (C1 announcement format). */
export async function labelPath(label: string, credential: Credential, epoch: string): Promise<string> {
  const opaque = await credential.path("call");
  return `${label}/${opaque}/${epoch}`;
}
