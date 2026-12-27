// SPDX-License-Identifier: AGPL-3.0-or-later
// The protected call session's lifecycle core (C3 product review R1, R3, R9).
//
// Everything that touches Hang, @moq/net transports or browser media sits behind `SessionPorts`,
// supplied by page/call-session.ts. This module owns only ordering and authority:
//
//   * One root Lifetime per session. Every resource that arrives after an await (transport, reader,
//     publisher, capture track, encoder) is adopted by it, or by a per-slot child; if the session
//     (or that slot attempt) has closed meanwhile, the resource is released at once and nothing is
//     reported. `leave()` is irreversible and idempotent.
//   * `join()` and `reconnect()` coalesce: a second call while one is in flight shares its result.
//     Reconnect is refused before a successful join and after leave.
//   * Reconnect is make-before-break. A fresh input and transport are dialed with the CURRENT
//     admission token; on failure the old connection and input are kept untouched
//     (`reconnect_kept`). On success the new connection is installed atomically, the old one's
//     feed and transport are closed, and the old transport's close callback is fenced by identity.
//     Readers keep their accepted marks and mirrors (the reader policy outlives a connection); once
//     the new announcement stream is synced, every reader is reconciled with the complete active
//     set from that stream. The publisher's generation (its producing claims) is untouched.
//   * Own-label supersession (R2). The publisher's generation, its capture slots and an
//     authenticated SELF reader share one Lifetime. The self reader is fed only own-label
//     announcements whose epoch is GREATER than this device's producing epoch, so this device never
//     downloads its own media and an unauthenticated (forged) greater announcement is never
//     accepted. Only when the reader policy reports an authenticated greater instance
//     (`superseded`) does the generation retire: capture stops, the publisher retires, and the state
//     is `superseded_by_another_instance`. Nothing restarts automatically; `resume()` is explicit
//     and mints a NEW generation (a newer UUIDv7 epoch). Remote readers report their label facts
//     (playback, older_stream_only, unavailable_retryable, metadata_difference) beside playback.
//   * Logs are finite codes only (`LogCode`), never error text (R9).
//   * Factories receive their attempt's authority (review 07711e22). Every port that allocates
//     (`reader`, `publisher`, `video`, `audio`) gets an `Attempt` bound to a child Lifetime and must
//     `own` each allocation the moment it exists and `check()` after each await, BEFORE allocating
//     further. A rejected or thrown factory has its attempt closed by the core, which releases
//     whatever it had already registered (a DecryptBridge before a throwing Player, a Capture before
//     a throwing Encoder). Each release is registered and protected separately, so one throwing
//     release cannot skip the next. Retirement is registered BEFORE `await start`, so Leave (or a
//     rejection) wakes the pending start instead of waiting for it.
//   * What the person switched on or off is kept HERE, in one place (`wants`), and is the only
//     thing that decides whether a device is acquired (mjolnir-hqdn.1). `camera()`, `microphone()`
//     and `screen()` record the choice first, with or without a publisher, connection or join.
//     Every path that starts media for the person — the first join, a join pressed again after a
//     failure, `resume()` — starts exactly what is wanted at that moment and nothing else. A
//     transport reconnect starts nothing. A screen share is never kept for later: it starts only
//     from the person's own press while a publisher exists, and its choice falls back to off when
//     the capture ends, is refused, or its generation is retired.
//   * Join's success boundary is: connection installed AND publisher ready. Media availability is
//     partial and reported separately. A second `join()` shares the pending operation until it
//     settles; `reconnect()` before that boundary shares the pending join (or is refused when none).
//
// Custody limits (stated, not claimed away). Closing an attempt drops the core's and the adapter's
// references and runs every registered release, but an awaited platform promise that is already
// pending (for example `Credential.path`, an HKDF/HMAC `crypto.subtle` call, `getUserMedia`) cannot
// be cancelled: its closure, and any credential it captured, stays reachable until that promise
// settles, after which the continuation's `check()` throws and nothing is allocated. A device
// request (`getUserMedia`, `getDisplayMedia`) that is pending when the session is left stays counted
// for the page (media-state.ts `DeviceCounts`): a session started in the same tab meanwhile shows it
// and waits for its answer before it asks for that device itself (mjolnir-hqdn.9). That pending
// request keeps the session that made it, as any pending platform promise does, and no other: a
// later session is reachable from the page's counts only through its watcher and through the wait
// of a start that is still wanted, and Leave takes both away at once (mjolnir-hqdn.11). Release
// promises started after `leave()` has taken its snapshot (only possible for a late result that
// adopts into an already closed attempt) run, but are not awaited by `leave()`. Nothing here claims
// that JavaScript erases CryptoKey material or that garbage collection is immediate.
import { admissionUrl } from "./relay-config.ts";
import { Lifetime } from "./lifetime.ts";
import { AudioAvailability, PAGE_DEVICES, VideoAvailability, captureFailure, devicePhase, type AudioState, type DeviceCounts, type DeviceKind, type DevicePhase, type Timers, type VideoFailure, type VideoState } from "./media-state.ts";
import type { Capabilities } from "./codec-policy.ts";

export type SessionState =
  | "transport_api_missing"
  | "connecting"
  | "connected"
  | "reconnecting"
  | "reconnect_kept"
  | "reconnect_failed"
  | "publish_failed"
  | "superseded_by_another_instance"
  | "resuming";
export type LogCode = "relay_connect_failed" | "reader_failed" | "publish_failed" | "rendition_failed";

export interface Transport {
  close(): void;
  readonly closed: PromiseLike<unknown>;
}

export interface Announcement {
  kind: string;
  prefix: unknown;
}

export interface AnnouncementStream {
  next(): Promise<Announcement | undefined>;
  /** True once every event of the initial set has been read (pinned net `Announced.Consumer.synced`). */
  synced(): boolean;
  /** Called (possibly more than once) whenever `synced()` may have changed; returns a disposer. */
  onSynced(fn: () => void): () => void;
  close(): void;
}

/** A label reader's facts, side by side (spec "Adapter states"): none replaces another. */
export interface ReaderFacts {
  /** An authenticated instance is accepted and may render. */
  playback: boolean;
  /** Self reader only: the accepted instance is greater than this device's producing epoch. */
  superseded: boolean;
  olderStreamOnly: boolean;
  /** Probing budget spent, or nothing accepted yet with candidates outstanding. */
  retryable: boolean;
  /** A later manifest disagreed with fixed track metadata (sticky for the reader's life). */
  metadataDifference: boolean;
}

/** The attempt was closed while a factory was working: it allocated nothing further. */
export class Cancelled extends Error {
  constructor() {
    super("cancelled");
    this.name = "Cancelled";
  }
}

/**
 * A factory's authority, bound to one attempt Lifetime (a reader, a producing generation, a capture
 * slot). Closing it releases everything owned, newest first, each release independently.
 */
export interface Attempt {
  readonly closed: boolean;
  /**
   * Own `release` from now on. If the attempt already closed, `release` runs at once and this
   * returns false. A returned promise is awaited by `leave()` before connections close.
   */
  own(release: () => unknown): boolean;
  /** Throw `Cancelled` if the attempt has closed. Call after every await, before allocating. */
  check(): void;
  /** `fn`, made inert once the attempt has closed (for direct platform callbacks). */
  fence<A extends unknown[]>(fn: (...a: A) => void): (...a: A) => void;
}

/** One label's reader (DecryptBridge [+ player for a remote label] in the page). Released via its Attempt. */
export interface Reader {
  announce(path: string): void;
  withdraw(path: string): void;
  reconcile(active: string[]): void;
  /** Facts after each bridge report; returns a disposer. */
  onFacts(fn: (f: ReaderFacts) => void): () => void;
}

/** A producing generation. Retired via its Attempt (registered before its start was awaited). */
export interface Publisher {
  /** This generation's producing epoch (UUIDv7 text; ordered newest last). */
  readonly epoch: string;
  /** A track of this generation failed (sticky: a late subscriber is told at once). Returns a disposer. */
  onFailed(fn: () => void): () => void;
}

export interface CaptureTrack {
  stop(): void;
  /** The source ended (device unplugged, or the browser's own stop-sharing control). Returns a disposer. */
  onEnded(fn: () => void): () => void;
  /** The source stopped (true) or resumed (false) providing frames. Returns a disposer. */
  onMuted(fn: (muted: boolean) => void): () => void;
}

/** An encoder over a capture. Its Capture and Encoder are released via the slot's Attempt. */
export interface Rendition {
  /** The emitted catalog codec; undefined when withdrawn or reported disabled. Returns a disposer. */
  onCatalog(fn: (codec: string | undefined) => void): () => void;
  onError(fn: () => void): () => void;
  /** Demand: the encoder is actually encoding (Hang `out.active`). Current value first. Returns a disposer. */
  onActive(fn: (active: boolean) => void): () => void;
  /** The resolved encoder config's identity (codec, size, frame rate; never bitrate). Returns a disposer. */
  onConfig(fn: (key: string | undefined) => void): () => void;
}

/** `Tr`: the adapter's capture track type, handed back unchanged to its own video/audio/classify ports. */
export interface SessionPorts<I, Tr extends CaptureTrack = CaptureTrack> {
  caps(): Capabilities;
  timers: Timers;
  newInput(): I;
  closeInput(input: I): void;
  dial(url: string, input: I): Promise<Transport>;
  announcements(input: I): AnnouncementStream;
  /**
   * Build the reader for `label`; `input()` is the CURRENT connection's input, or undefined.
   * `audio: false` (no native audio watch gate) means no audio playback path is constructed.
   * `ownEpoch` set: the SELF reader for this device's own label, with that producing epoch, and no
   * playback at all.
   */
  reader(label: string, input: () => I | undefined, opts: { audio: boolean; ownEpoch?: string }, at: Attempt): Promise<Reader>;
  publisher(at: Attempt): Promise<Publisher>;
  acquire(kind: "camera" | "screen" | "microphone"): Promise<Tr>;
  video(kind: "camera" | "screen", track: Tr, at: Attempt): Rendition;
  audio(track: Tr, at: Attempt): Rendition;
  classify(track: Tr): Promise<"supported" | "unsupported" | "encoder_error" | "inconclusive">;
  log(code: LogCode): void;
  /**
   * Where device requests and held tracks are counted. Left out by the page: every session of the
   * document then counts in `PAGE_DEVICES`, which is the point of it. A test gives its own.
   */
  devices?: DeviceCounts;
}

export interface SessionParams {
  label: string;
  removedLabels: readonly string[];
  relays: readonly string[];
  /** Read at every dial, so a refreshed admission is what the next connection presents. */
  token(): string;
}

/** The three things a person switches on and off. */
export type MediaKind = DeviceKind;

export interface SessionEvents {
  state(code: SessionState): void;
  /**
   * The person's choice for `kind` changed, by their press or because a screen share ended. The
   * page shows its buttons from this and from `wants`, never from a copy of its own.
   */
  intent(kind: MediaKind, on: boolean): void;
  /**
   * What the page may say about `kind` changed (media-state.ts `DevicePhase`, with the invariant).
   * Derived here from the choice, the outstanding requests, the tracks held and the availability
   * code. The page shows each line and button from this; it never decides "off" for itself.
   */
  device(kind: MediaKind, phase: DevicePhase): void;
  video(kind: "camera" | "screen", s: VideoState): void;
  audio(s: AudioState): void;
  /** Remote audio playback availability for this browser (R4), reported once per join. */
  receive(code: "audio_receive_ok" | "audio_receive_api_missing"): void;
  /** A remote label's reader facts (R2). */
  peer(label: string, facts: ReaderFacts): void;
}

interface Conn<I> {
  id: number;
  input: I;
  life: Lifetime;
  /** label -> active announcement paths seen on THIS connection's stream. */
  active: Map<string, Set<string>>;
  reconciled: boolean;
}

interface VideoSlot {
  avail: VideoAvailability;
  life?: Lifetime;
}

const ACTIVE = new Set(["present", "available"]);
const epochOf = (path: string) => path.split("/")[2] ?? "";

interface Own {
  epoch: string;
  reader: Promise<Reader | undefined> | undefined;
}

export class CallSession<I, Tr extends CaptureTrack = CaptureTrack> {
  readonly #p: SessionParams;
  readonly #ev: SessionEvents;
  readonly #ports: SessionPorts<I, Tr>;
  /** Media, readers and the publisher. Closed first on leave. */
  readonly #root = new Lifetime();
  /** Connections. Closed after the root's retirements settle, so retirement can still be written. */
  readonly #net = new Lifetime();
  #settling: Promise<unknown>[] = [];
  #conn: Conn<I> | undefined;
  #connSeq = 0;
  #joining: Promise<boolean> | undefined;
  #joined = false;
  #reconnecting: Promise<boolean> | undefined;
  #publisher: Publisher | undefined;
  /** The current producing generation: publisher, self reader and capture slots. */
  #pubLife: Lifetime | undefined;
  #own: Own | undefined;
  #superseded = false;
  #resuming: Promise<boolean> | undefined;
  #readers = new Map<string, Promise<Reader | undefined>>();
  #camera: VideoSlot;
  #screen: VideoSlot;
  #audio: AudioAvailability;
  #audioLife: Lifetime | undefined;
  #left: Promise<void> | undefined;
  /**
   * What the person has switched on. Camera and microphone start on, as the buttons do; a screen
   * share starts off. Nothing else in this class decides whether a device is acquired.
   */
  #want: Record<MediaKind, boolean> = { camera: true, microphone: true, screen: false };
  /**
   * Per device: requests to the browser not yet answered, and tracks held and not yet stopped.
   * Counted for the page, not for this session: an earlier session's are in it (mjolnir-hqdn.9).
   */
  readonly #dev: DeviceCounts;
  /**
   * Per device: the page's `cleared` number as this session began, when requests of earlier
   * sessions were outstanding then; undefined when none were. A number and no callback: a session
   * that never asks for the device has nothing registered with the page on its account.
   */
  readonly #behind: Record<MediaKind, number | undefined>;
  /** Per device: requests of this session that are waiting for those before the browser is asked. */
  #queued: Record<MediaKind, number> = { camera: 0, microphone: 0, screen: 0 };
  /** What was last reported for each device: `devicePhase` of the facts above, the choice and the code. */
  #phase: Record<MediaKind, DevicePhase>;
  /** Set as Leave begins, before its fences and before the root closes: see `#sync`. */
  #leaving = false;
  /** Steps in progress: see `#step`. */
  #steps = 0;

  constructor(p: SessionParams, ev: SessionEvents, ports: SessionPorts<I, Tr>) {
    this.#p = p;
    this.#ev = ev;
    this.#ports = ports;
    const fenced =
      <A extends unknown[]>(fn: (...a: A) => void) =>
      (...a: A) => {
        if (!this.#root.closed) fn(...a);
      };
    // The code first, then what it makes of the device: the page never has a phase without its code.
    this.#camera = { avail: new VideoAvailability(ports.timers, fenced((s) => (ev.video("camera", s), this.#sync("camera")))) };
    this.#screen = { avail: new VideoAvailability(ports.timers, fenced((s) => (ev.video("screen", s), this.#sync("screen")))) };
    this.#audio = new AudioAvailability(fenced((s) => (ev.audio(s), this.#sync("microphone"))));
    const dev = (this.#dev = ports.devices ?? PAGE_DEVICES);
    const behind = (kind: MediaKind) => (dev.of(kind).requests > 0 ? dev.cleared(kind) : undefined);
    this.#behind = { camera: behind("camera"), microphone: behind("microphone"), screen: behind("screen") };
    // With nothing outstanding in the page: on and waiting, and no screen share. With a request of
    // an earlier session outstanding: whatever that makes it, from the first moment.
    this.#phase = { camera: this.#now("camera"), microphone: this.#now("microphone"), screen: this.#now("screen") };
    // Told of every change in the page's counts, an earlier session's too, until Leave.
    this.#root.adopt(dev.watch((kind) => this.#sync(kind)));
  }

  /** What may be said about `kind` at this moment, from its four facts. */
  #now(kind: MediaKind): DevicePhase {
    const code = kind === "microphone" ? this.#audio.state.code : (kind === "camera" ? this.#camera : this.#screen).avail.state.code;
    const n = this.#dev.of(kind);
    return devicePhase({ want: this.#want[kind], requests: n.requests + this.#queued[kind], held: n.held, code });
  }

  get closed(): boolean {
    return this.#root.closed;
  }

  /** Diagnostics for tests: the current connection id (0 when none). */
  get connectionId(): number {
    return this.#conn?.id ?? 0;
  }

  #emit(code: SessionState) {
    if (!this.#root.closed) this.#ev.state(code);
  }

  /** The person's current choices. */
  get wants(): Readonly<Record<MediaKind, boolean>> {
    return { ...this.#want };
  }

  #setWant(kind: MediaKind, on: boolean) {
    if (this.#want[kind] === on) return;
    this.#want[kind] = on;
    this.#ev.intent(kind, on);
    // Always inside a step (a press, a takeover, the end of a share), which reports the phase.
  }

  /** What the page may say about each device now (see `DevicePhase`). */
  get devices(): Readonly<Record<MediaKind, DevicePhase>> {
    return { ...this.#phase };
  }

  /**
   * Work out what may be said about `kind` and report it when it changed. Called after every change
   * of one of its four inputs outside a step (a count of the page changed: an answer from the
   * browser or a track stopped, in this session or an earlier one; a new availability code), and
   * for every device when a step ends. Nothing else sets a phase.
   */
  #sync(kind: MediaKind) {
    // Leave reports nothing about a device: the page takes its device lines away as Leave starts.
    // Inside a step nothing is reported either: the step reports once, at its end.
    if (this.#leaving || this.#steps > 0) return;
    const next = this.#now(kind);
    if (next === this.#phase[kind]) return;
    this.#phase[kind] = next;
    this.#ev.device(kind, next);
  }

  /**
   * One press, one answer from the browser or one event changes several of a device's facts one
   * after the other (the choice, then the code, then what is held). `op` is such a change: the
   * phase is worked out once, from the facts as they stand when `op` returns or first waits, and
   * never from a pair of facts that belong to two different moments. An async `op` is covered up
   * to its first wait, which for a start is the request to the browser.
   */
  #step<T>(op: () => T): T {
    this.#steps += 1;
    try {
      return op();
    } finally {
      this.#steps -= 1;
      for (const kind of ["camera", "microphone", "screen"] as const) this.#sync(kind);
    }
  }

  /**
   * Ask the browser for a device and give its track to `life`. From the call until the track is
   * stopped the device counts as requested or held, for every session of this page, so it is never
   * shown as off (`DevicePhase`). The track belongs to `life` alone: no other session is given it.
   * Undefined when the browser refused (`refused` has then run, unless `life` ended meanwhile) and
   * when `life` ended while the browser was answering: that late track is stopped here, at once.
   */
  async #hold(kind: MediaKind, life: Lifetime, refused: (e: unknown) => void): Promise<Tr | undefined> {
    const d = this.#dev;
    // A request an earlier session of this page made has not been answered. The browser is not
    // asked for the same device a second time meanwhile: this request waits for that answer, and
    // counts as a request from now, so the device reads starting and never off. If `life` ends
    // while it waits (switched off, a newer start, or Leave), the wait ends then and there and
    // the browser is not asked at all.
    if (this.#behind[kind] !== undefined && d.cleared(kind) === this.#behind[kind]) {
      this.#queued[kind] += 1;
      await this.#turn(kind, life);
      // Counted as queued up to the very moment it is counted as asked: nothing in between.
      this.#queued[kind] -= 1;
      // Given up while it waited, or in the very turn of the answer: nothing is asked for.
      if (life.closed) {
        this.#sync(kind);
        return undefined;
      }
    }
    // Counted before the step of the press that asks has reported: that report says "starting".
    d.asked(kind);
    let track: Tr;
    try {
      track = await this.#ports.acquire(kind);
    } catch (e) {
      // Answered and, for a device that is still wanted, failed: one step, one report.
      this.#step(() => {
        d.answered(kind, false);
        if (!life.closed) refused(e);
      });
      return undefined;
    }
    // Answered and held in one step: there is no moment between the two in which it is neither.
    d.answered(kind, true);
    // A track that arrives for a lifetime that has ended is released, and reported, right here.
    // Stopped first, counted as released after: "off" is never said of a track that is still live.
    const kept = life.adopt(() => {
      track.stop();
      d.released(kind);
    });
    return kept ? track : undefined;
  }

  /**
   * Wait, as part of `life`, for this start's turn: settles when the requests that earlier sessions
   * of this page left outstanding for `kind` have been answered, or as soon as `life` ends,
   * whichever comes first. In the second case the wait is withdrawn from the page's counts in that
   * same moment, so a start that was given up, and a session that was left, are held by nothing
   * there while the browser has still not answered (mjolnir-hqdn.11). The caller reads `life` to
   * know which it was.
   */
  #turn(kind: MediaKind, life: Lifetime): Promise<void> {
    return new Promise((done) => {
      const withdraw = this.#dev.whenAnswered(kind, done);
      if (!withdraw) return done();
      life.adopt(() => {
        withdraw();
        done();
      });
    });
  }

  /**
   * Start what the person has switched on, and only that. The one place a join or a resume starts
   * media: a camera or microphone that is off is not acquired, whatever led here.
   */
  async #startWanted() {
    await Promise.all([this.#want.camera ? this.camera(true) : undefined, this.#want.microphone ? this.microphone(true) : undefined]);
  }

  #settle(p: Promise<unknown>) {
    this.#settling.push(p.catch(() => undefined));
  }

  /** A factory's authority over `life` (see `Attempt`). */
  #attempt(life: Lifetime): Attempt {
    const settle = (r: unknown) => {
      if (r && typeof (r as PromiseLike<unknown>).then === "function") this.#settle(Promise.resolve(r));
    };
    return {
      get closed() {
        return life.closed;
      },
      own: (release) => life.adopt(() => settle(release())) !== undefined,
      check: () => {
        if (life.closed) throw new Cancelled();
      },
      fence:
        <A extends unknown[]>(fn: (...a: A) => void) =>
        (...a: A) => {
          if (!life.closed) fn(...a);
        },
    };
  }

  // ---- connections ----

  /** Dial each configured relay in order with a fresh input. Undefined if none answered or the session closed. */
  async #dial(): Promise<Conn<I> | undefined> {
    const input = this.#ports.newInput();
    for (const relay of this.#p.relays) {
      if (this.#root.closed) break;
      let t: Transport;
      try {
        t = await this.#ports.dial(admissionUrl(relay, this.#p.token()), input);
      } catch {
        this.#ports.log("relay_connect_failed");
        continue;
      }
      if (this.#root.closed) {
        t.close();
        break;
      }
      const life = new Lifetime(this.#net);
      life.adopt(() => this.#ports.closeInput(input));
      life.adopt(() => t.close());
      const conn: Conn<I> = { id: ++this.#connSeq, input, life, active: new Map(), reconciled: false };
      void Promise.resolve(t.closed).then(() => {
        // Fenced by identity: only the CURRENT connection's loss is reported.
        if (this.#conn === conn && !this.#root.closed) {
          this.#conn = undefined;
          conn.life.close();
          this.#emit("reconnect_failed");
        }
      });
      return conn;
    }
    this.#ports.closeInput(input);
    return undefined;
  }

  /** Atomic handoff: the new connection becomes current, then the old one is closed. */
  #install(next: Conn<I>) {
    const old = this.#conn;
    this.#conn = next;
    void this.#feed(next);
    old?.life.close();
  }

  // ---- join / reconnect ----

  join(): Promise<boolean> {
    if (this.#root.closed) return Promise.resolve(false);
    // The pending (or settled successful) operation first: callers share it through its boundary.
    if (this.#joining) return this.#joining;
    this.#joining = this.#join().then((ok) => {
      if (!ok) this.#joining = undefined;
      return ok;
    });
    return this.#joining;
  }

  async #join(): Promise<boolean> {
    if (!this.#ports.caps().transport) {
      this.#emit("transport_api_missing");
      return false;
    }
    // A join that connected and could not publish left its connection in place (below): a retry
    // dials again while that one goes on carrying what is watched.
    const had = this.#conn;
    this.#emit("connecting");
    const conn = await this.#dial();
    if (!conn) {
      // "No connection" only when there is none. With the earlier connection still current, what
      // is true is what was true before the retry: this device is not publishing.
      this.#emit(had !== undefined && this.#conn === had ? "publish_failed" : "reconnect_failed");
      return false;
    }
    // Outer fence: #dial's own check ran before its return; Leave may have run since (07711e22).
    if (this.#root.closed || conn.life.closed) {
      conn.life.close();
      return false;
    }
    this.#install(conn);
    this.#emit("connected");
    if (!this.#root.closed) this.#ev.receive(this.#ports.caps().audioWatch ? "audio_receive_ok" : "audio_receive_api_missing");
    // Success boundary: connection AND publisher. A publisher failure is a failed join (the
    // connection stays, so watching continues and a later join() retries publishing).
    if (!(await this.#startPublishing())) return false;
    this.#joined = true;
    // Partial media availability is allowed and reported per slot; it does not change the result.
    await this.#startWanted();
    return !this.#root.closed;
  }

  reconnect(): Promise<boolean> {
    if (this.#root.closed) return Promise.resolve(false);
    // Before the join boundary: share the pending join, or refuse when there is none.
    if (!this.#joined) return this.#joining ?? Promise.resolve(false);
    this.#reconnecting ??= this.#reconnect().finally(() => {
      this.#reconnecting = undefined;
    });
    return this.#reconnecting;
  }

  /**
   * What the page's Reconnect button does (mjolnir-hqdn). After a successful join it reconnects.
   * Before one — the first dial failed, or publishing could not start — there is nothing to
   * reconnect, so it joins again; a join that is still pending is shared, never doubled. This is
   * the whole of it: no timer and no retry of its own.
   */
  retry(): Promise<boolean> {
    return this.#joined ? this.reconnect() : this.join();
  }

  async #reconnect(): Promise<boolean> {
    const old = this.#conn;
    this.#emit("reconnecting");
    const next = await this.#dial();
    if (!next) {
      // The old connection (if it is still current) and its input are untouched.
      this.#emit(old !== undefined && this.#conn === old ? "reconnect_kept" : "reconnect_failed");
      return false;
    }
    if (this.#root.closed || next.life.closed) {
      next.life.close();
      return false;
    }
    this.#install(next);
    this.#emit("connected");
    return true;
  }

  // ---- announcements -> readers ----

  async #feed(conn: Conn<I>) {
    const stream = this.#ports.announcements(conn.input);
    conn.life.adopt(() => stream.close());
    const reconcileWhenSynced = () => void this.#reconcile(conn, stream);
    const off = stream.onSynced(reconcileWhenSynced);
    conn.life.adopt(off);
    reconcileWhenSynced();
    for (;;) {
      let ev: Announcement | undefined;
      try {
        ev = await stream.next();
      } catch {
        return;
      }
      if (!ev || conn.life.closed || this.#root.closed) return;
      const path = String(ev.prefix);
      const parts = path.split("/");
      if (parts.length !== 3) continue;
      const [label] = parts;
      if (this.#p.removedLabels.includes(label)) continue;
      const set = conn.active.get(label) ?? new Set<string>();
      conn.active.set(label, set);
      const on = ACTIVE.has(ev.kind);
      if (on) set.add(path);
      else set.delete(path);
      if (label === this.#p.label) {
        // Own label: never a remote; only the self reader sees it, and only greater epochs (R2).
        if (this.#conn === conn) this.#routeOwn(path, on);
        reconcileWhenSynced();
        continue;
      }
      const r = await this.#reader(label);
      if (!r || conn.life.closed || this.#conn !== conn) return;
      if (on) r.announce(path);
      else r.withdraw(path);
      reconcileWhenSynced();
    }
  }

  /** Once this connection's stream is synced: reconcile every reader with this stream's complete set. */
  async #reconcile(conn: Conn<I>, stream: AnnouncementStream) {
    if (conn.reconciled || conn.life.closed || !stream.synced()) return;
    conn.reconciled = true;
    const own = this.#own;
    void own?.reader?.then((r) => {
      if (r && this.#own === own && this.#conn === conn && own) r.reconcile(this.#ownGreater(conn, own.epoch));
    });
    for (const [label, pending] of [...this.#readers]) {
      const r = await pending;
      if (conn.life.closed || this.#conn !== conn) return;
      r?.reconcile([...(conn.active.get(label) ?? [])]);
    }
  }

  /** Own-label paths on `conn` above this device's producing epoch. */
  #ownGreater(conn: Conn<I>, epoch: string): string[] {
    return [...(conn.active.get(this.#p.label) ?? [])].filter((p) => epochOf(p) > epoch);
  }

  #routeOwn(path: string, on: boolean) {
    const own = this.#own;
    if (!own?.reader || !(epochOf(path) > own.epoch)) return;
    void own.reader.then((r) => {
      if (!r || this.#own !== own) return;
      if (on) r.announce(path);
      else r.withdraw(path);
    });
  }

  /** One reader per label for the session, created once even under concurrent announcements. */
  #reader(label: string): Promise<Reader | undefined> {
    if (this.#root.closed) return Promise.resolve(undefined);
    let p = this.#readers.get(label);
    if (!p) {
      const life = new Lifetime(this.#root);
      p = this.#built(life, this.#ports.reader(label, () => this.#conn?.input, { audio: this.#ports.caps().audioWatch }, this.#attempt(life)), (r) => {
        life.adopt(r.onFacts((f) => !life.closed && this.#ev.peer(label, f)));
      });
      this.#readers.set(label, p);
    }
    return p;
  }

  /**
   * Settle a reader factory: on success (attempt still open) wire it; on rejection close the
   * attempt, which releases whatever the factory had already registered. `Cancelled` is not a fault.
   */
  #built(life: Lifetime, made: Promise<Reader>, wire: (r: Reader) => void): Promise<Reader | undefined> {
    return made.then(
      (r) => {
        if (life.closed) return undefined;
        wire(r);
        return r;
      },
      (e: unknown) => {
        const ended = life.closed;
        life.close();
        if (!ended && !(e instanceof Cancelled)) this.#ports.log("reader_failed");
        return undefined;
      },
    );
  }

  // ---- publishing ----

  /** Start a producing generation; true once the publisher is ready. Never on a closed root. */
  async #startPublishing(): Promise<boolean> {
    if (this.#root.closed) return false;
    const life = (this.#pubLife = new Lifetime(this.#root));
    let pub: Publisher;
    try {
      pub = await this.#ports.publisher(this.#attempt(life));
    } catch (e) {
      const ended = life.closed;
      life.close(); // releases (retires) whatever the factory registered before failing
      if (!ended && !(e instanceof Cancelled)) {
        this.#ports.log("publish_failed");
        this.#emit("publish_failed");
      }
      return false;
    }
    // No field is written for a publisher whose attempt already ended.
    if (life.closed) return false;
    this.#publisher = pub;
    life.adopt(() => {
      if (this.#publisher === pub) this.#publisher = undefined;
    });
    life.adopt(pub.onFailed(() => !life.closed && this.#emit("publish_failed")));
    this.#startSelf(life, pub.epoch);
    return true;
  }

  /** The authenticated self reader for this generation (R2). */
  #startSelf(life: Lifetime, epoch: string) {
    const own: Own = { epoch, reader: undefined };
    this.#own = own;
    life.adopt(() => {
      if (this.#own === own) this.#own = undefined;
    });
    const rlife = new Lifetime(life);
    own.reader = this.#built(rlife, this.#ports.reader(this.#p.label, () => this.#conn?.input, { audio: false, ownEpoch: epoch }, this.#attempt(rlife)), (r) => {
      rlife.adopt(
        r.onFacts((f) => {
          if (f.superseded && this.#own === own) this.#supersede(life);
        }),
      );
      const conn = this.#conn;
      if (conn) r.reconcile(this.#ownGreater(conn, epoch));
    });
  }

  /** An authenticated greater instance of this label exists: retire this generation; never fight. */
  #supersede(life: Lifetime) {
    if (life.closed || this.#root.closed) return;
    this.#superseded = true;
    // A camera or microphone that is switched off stays shown as muted; the others stop with the
    // generation. The screen share is over, and is not started again by a resume.
    this.#step(() => {
      this.#camera.avail.fence(this.#want.camera ? "replace" : "mute");
      this.#screen.avail.fence("replace");
      this.#audio.fence(this.#want.microphone ? "leave" : "mute");
      this.#setWant("screen", false);
      life.close();
    });
    this.#emit("superseded_by_another_instance");
  }

  /** Explicitly publish again from this device, with a NEW generation (refused unless superseded). */
  resume(): Promise<boolean> {
    if (this.#resuming) return this.#resuming;
    if (this.#root.closed || !this.#superseded || !this.#conn) return Promise.resolve(false);
    this.#resuming = (async () => {
      this.#emit("resuming");
      if (!(await this.#startPublishing()) || this.#root.closed || !this.#publisher) return false;
      // Keep explicit retry eligibility until a new publisher actually exists.
      // Its own authenticated observer may already have retired it during startup.
      this.#superseded = false;
      await this.#startWanted();
      const ok = !this.#root.closed && this.#publisher !== undefined;
      if (ok) this.#emit("connected");
      return ok;
    })().finally(() => {
      this.#resuming = undefined;
    });
    return this.#resuming;
  }

  /** Publication fact independent of transport status and reconnect progress. */
  get superseded(): boolean {
    return this.#superseded;
  }

  /** Diagnostics for tests: whether a producing generation's publisher is currently held. */
  get publishing(): boolean {
    return this.#publisher !== undefined;
  }

  // ---- video: one child Lifetime per attempt ----

  async #startVideo(slot: VideoSlot, kind: "camera" | "screen") {
    if (!this.#publisher || this.#root.closed) return;
    const life = (slot.life = new Lifetime(this.#pubLife ?? this.#root));
    const avail = slot.avail;
    // Mutable: a new encoder config starts a new attempt (R5); every input reads the current one.
    let attempt = avail.newAttempt();
    avail.conditions(attempt, { enabled: true });
    // This attempt is over and holds nothing. For a screen share that also ends the choice: a
    // share is on only while it is being asked for or held, so the next press asks again, whatever
    // ended this one (a missing API, a refusal, a setup that failed, the capture ending). Each of
    // those four calls it inside a step (the press; `#hold`, for the browser's answer; the two
    // below), so the code and the choice are reported together.
    const over = (failure: VideoFailure) => {
      avail.failed(attempt, failure);
      if (kind === "screen") this.#setWant("screen", false);
    };
    const c = this.#ports.caps();
    if (!(kind === "screen" ? c.screen : c.videoPublish)) return over("api_missing");
    const track = await this.#hold(kind, life, (e) => over(captureFailure(e)));
    if (!track) return;
    let muted = false;
    let demand = false;
    life.adopt(
      track.onEnded(() => {
        if (life.closed) return;
        this.#step(() => {
          // Releases the track and the encoder: an ended capture holds nothing.
          life.close();
          over("capture_ended");
        });
      }),
    );
    life.adopt(
      track.onMuted((m) => {
        if (life.closed) return;
        muted = m;
        avail.conditions(attempt, { captureReady: !m });
      }),
    );
    let r: Rendition;
    try {
      r = this.#ports.video(kind, track, this.#attempt(life));
    } catch {
      this.#ports.log("rendition_failed");
      this.#step(() => {
        // Releases the track and any Capture the factory registered before its Encoder threw.
        life.close();
        // The capture or the encoder could not be built: no encoder has reported anything.
        over("setup_failed");
      });
      return;
    }
    avail.conditions(attempt, { captureReady: !muted });
    life.adopt(
      r.onCatalog((codec) => {
        if (life.closed) return;
        if (codec) avail.emitted(attempt, codec);
        else avail.withdrawn(attempt);
      }),
    );
    life.adopt(r.onError(() => !life.closed && avail.failed(attempt, "encoder_error")));
    life.adopt(
      r.onActive((a) => {
        if (life.closed) return;
        demand = a;
        avail.conditions(attempt, { demand: a });
      }),
    );
    let config: string | undefined;
    life.adopt(
      r.onConfig((key) => {
        if (life.closed || key === undefined) return;
        const changed = config !== undefined && key !== config;
        config = key;
        if (!changed) return;
        attempt = avail.newAttempt(); // restarts the bound for the new config
        avail.conditions(attempt, { enabled: true, captureReady: !muted, demand });
      }),
    );
    // Not awaited: the diagnosis may take as long as the encoder selection does, and a join or a
    // camera switch must not wait for it (review 2026-12-27, finding 6). It is a diagnosis of the
    // attempt it was asked in, and of no later one: a new encoder config, a mute, a replacement
    // and Leave each start another attempt, and `failed` drops what is not the current one's. It
    // is also never set over video that is being sent (review of the repair, P2).
    const asked = attempt;
    let classified: ReturnType<SessionPorts<I, Tr>["classify"]>;
    try {
      classified = this.#ports.classify(track);
    } catch {
      return;
    }
    void classified.then(
      (verdict) => {
        if (avail.state.code === "video_live") return;
        if (verdict === "unsupported") avail.failed(asked, "codec_unsupported");
        else if (verdict === "encoder_error") avail.failed(asked, "encoder_error");
      },
      () => {},
    );
  }

  #stopVideo(slot: VideoSlot, why: "mute" | "replace" | "leave") {
    slot.avail.fence(why);
    slot.life?.close();
    slot.life = undefined;
  }

  /** The person switches the camera on or off. Recorded first; capture starts only with a publisher. */
  async camera(on: boolean) {
    if (this.#root.closed) return;
    await this.#step(async () => {
      this.#setWant("camera", on);
      this.#stopVideo(this.#camera, on ? "replace" : "mute");
      if (on) await this.#startVideo(this.#camera, "camera");
    });
  }

  /** Start the camera again after a failure. Does nothing for a camera that is switched off. */
  async retryVideo() {
    if (this.#want.camera) await this.camera(true);
  }

  /**
   * The person starts or stops a screen share. It starts only now, from this press, and only while
   * a publisher exists to carry it: with none, nothing is recorded and nothing starts later.
   */
  async screen(on: boolean) {
    if (this.#root.closed) return;
    const start = on && this.#publisher !== undefined;
    await this.#step(async () => {
      this.#setWant("screen", start);
      this.#stopVideo(this.#screen, start ? "replace" : "mute");
      if (start) await this.#startVideo(this.#screen, "screen");
    });
  }

  // ---- audio ----

  /** The person switches the microphone on or off. Recorded first; capture starts only with a publisher. */
  async microphone(on: boolean) {
    if (this.#root.closed) return;
    await this.#step(() => this.#microphone(on));
  }

  async #microphone(on: boolean) {
    this.#setWant("microphone", on);
    this.#audioLife?.close();
    this.#audioLife = undefined;
    if (!on) return this.#audio.fence("mute");
    // Switched on: no longer "muted", whether or not there is a publisher to send it yet.
    const attempt = this.#audio.newAttempt();
    if (!this.#publisher) return;
    const life = (this.#audioLife = new Lifetime(this.#pubLife ?? this.#root));
    if (!this.#ports.caps().audioPublish) return this.#audio.failed(attempt, "api_missing");
    const track = await this.#hold("microphone", life, (e) => this.#audio.failed(attempt, captureFailure(e)));
    if (!track) return;
    life.adopt(track.onEnded(() => !life.closed && this.#audio.failed(attempt, "unknown")));
    let r: Rendition;
    try {
      r = this.#ports.audio(track, this.#attempt(life));
    } catch {
      this.#ports.log("rendition_failed");
      this.#audio.failed(attempt, "unknown");
      life.close();
      return;
    }
    let live = false;
    life.adopt(
      r.onCatalog((codec) => {
        if (codec) {
          live = true;
          this.#audio.live(attempt);
        } else if (live) {
          // Catalog withdrawn after success: no longer live (R4).
          live = false;
          this.#audio.failed(attempt, "unknown");
        }
      }),
    );
    life.adopt(
      r.onError(() => {
        live = false;
        this.#audio.failed(attempt, "unknown");
      }),
    );
  }

  // ---- leave ----

  /** Irreversible: fence every state, release media/readers/publisher, then close connections. */
  leave(): Promise<void> {
    if (this.#left) return this.#left;
    this.#leaving = true;
    this.#camera.avail.fence("leave");
    this.#screen.avail.fence("leave");
    this.#audio.fence("leave");
    this.#root.close();
    this.#publisher = undefined;
    const settling = this.#settling.splice(0);
    this.#left = Promise.all(settling).then(() => {
      this.#conn = undefined;
      this.#net.close();
    });
    return this.#left;
  }
}
