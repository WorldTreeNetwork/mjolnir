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
import { admissionUrl } from "./relay-config.ts";
import { Lifetime } from "./lifetime.ts";
import { AudioAvailability, VideoAvailability, captureFailure, type AudioState, type Timers, type VideoState } from "./media-state.ts";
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

/** One label's reader (DecryptBridge [+ player for a remote label] in the page). */
export interface Reader {
  announce(path: string): void;
  withdraw(path: string): void;
  reconcile(active: string[]): void;
  /** Facts after each bridge report; returns a disposer. */
  onFacts(fn: (f: ReaderFacts) => void): () => void;
  close(): Promise<unknown>;
}

export interface Publisher {
  /** This generation's producing epoch (UUIDv7 text; ordered newest last). */
  readonly epoch: string;
  /** Retire the producing generation; resolves once retirement is written or abandoned. */
  retire(): Promise<unknown>;
}

export interface CaptureTrack {
  stop(): void;
}

export interface Rendition {
  /** The emitted catalog codec (undefined when withdrawn). Returns a disposer. */
  onCatalog(fn: (codec: string | undefined) => void): () => void;
  onError(fn: () => void): () => void;
  close(): void;
}

export interface SessionPorts<I> {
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
  reader(label: string, input: () => I | undefined, opts: { audio: boolean; ownEpoch?: string }): Promise<Reader>;
  publisher(): Promise<Publisher>;
  acquire(kind: "camera" | "screen" | "microphone"): Promise<CaptureTrack>;
  video(kind: "camera" | "screen", track: CaptureTrack): Rendition;
  audio(track: CaptureTrack): Rendition;
  classify(track: CaptureTrack): Promise<"supported" | "unsupported" | "inconclusive">;
  log(code: LogCode): void;
}

export interface SessionParams {
  label: string;
  removedLabels: readonly string[];
  relays: readonly string[];
  /** Read at every dial, so a refreshed admission is what the next connection presents. */
  token(): string;
}

export interface SessionEvents {
  state(code: SessionState): void;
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

export class CallSession<I> {
  readonly #p: SessionParams;
  readonly #ev: SessionEvents;
  readonly #ports: SessionPorts<I>;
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

  constructor(p: SessionParams, ev: SessionEvents, ports: SessionPorts<I>) {
    this.#p = p;
    this.#ev = ev;
    this.#ports = ports;
    const fenced =
      <A extends unknown[]>(fn: (...a: A) => void) =>
      (...a: A) => {
        if (!this.#root.closed) fn(...a);
      };
    this.#camera = { avail: new VideoAvailability(ports.timers, fenced((s) => ev.video("camera", s))) };
    this.#screen = { avail: new VideoAvailability(ports.timers, fenced((s) => ev.video("screen", s))) };
    this.#audio = new AudioAvailability(fenced((s) => ev.audio(s)));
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

  #settle(p: Promise<unknown>) {
    this.#settling.push(p.catch(() => undefined));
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
    if (this.#joined) return Promise.resolve(true);
    this.#joining ??= this.#join().then((ok) => {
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
    this.#emit("connecting");
    const conn = await this.#dial();
    if (!conn) {
      this.#emit("reconnect_failed");
      return false;
    }
    this.#install(conn);
    this.#joined = true;
    this.#emit("connected");
    if (!this.#root.closed) this.#ev.receive(this.#ports.caps().audioWatch ? "audio_receive_ok" : "audio_receive_api_missing");
    await this.#startPublishing();
    return !this.#root.closed;
  }

  reconnect(): Promise<boolean> {
    if (this.#root.closed || !this.#joined) return Promise.resolve(false);
    this.#reconnecting ??= this.#reconnect().finally(() => {
      this.#reconnecting = undefined;
    });
    return this.#reconnecting;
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
      p = this.#ports
        .reader(label, () => this.#conn?.input, { audio: this.#ports.caps().audioWatch })
        .then(
          (r) => {
            if (!this.#root.adopt(() => this.#settle(r.close()))) return undefined;
            this.#root.adopt(r.onFacts((f) => !this.#root.closed && this.#ev.peer(label, f)));
            return r;
          },
          () => {
            this.#ports.log("reader_failed");
            return undefined;
          },
        );
      this.#readers.set(label, p);
    }
    return p;
  }

  // ---- publishing ----

  async #startPublishing() {
    const life = (this.#pubLife = new Lifetime(this.#root));
    let pub: Publisher;
    try {
      pub = await this.#ports.publisher();
    } catch {
      this.#ports.log("publish_failed");
      if (!life.closed) this.#emit("publish_failed");
      return;
    }
    if (!life.adopt(() => this.#settle(pub.retire()))) return;
    this.#publisher = pub;
    life.adopt(() => {
      if (this.#publisher === pub) this.#publisher = undefined;
    });
    this.#startSelf(life, pub.epoch);
    await Promise.all([this.camera(true), this.microphone(true)]);
  }

  /** The authenticated self reader for this generation (R2). */
  #startSelf(life: Lifetime, epoch: string) {
    const own: Own = { epoch, reader: undefined };
    this.#own = own;
    life.adopt(() => {
      if (this.#own === own) this.#own = undefined;
    });
    own.reader = this.#ports.reader(this.#p.label, () => this.#conn?.input, { audio: false, ownEpoch: epoch }).then(
      (r) => {
        if (!life.adopt(() => this.#settle(r.close()))) return undefined;
        life.adopt(
          r.onFacts((f) => {
            if (f.superseded && this.#own === own) this.#supersede(life);
          }),
        );
        const conn = this.#conn;
        if (conn) r.reconcile(this.#ownGreater(conn, epoch));
        return r;
      },
      () => {
        this.#ports.log("reader_failed");
        return undefined;
      },
    );
  }

  /** An authenticated greater instance of this label exists: retire this generation; never fight. */
  #supersede(life: Lifetime) {
    if (life.closed || this.#root.closed || this.#superseded) return;
    this.#superseded = true;
    this.#camera.avail.fence("replace");
    this.#screen.avail.fence("replace");
    this.#audio.fence("leave");
    life.close();
    this.#emit("superseded_by_another_instance");
  }

  /** Explicitly publish again from this device, with a NEW generation (refused unless superseded). */
  resume(): Promise<boolean> {
    if (this.#resuming) return this.#resuming;
    if (this.#root.closed || !this.#superseded || !this.#conn) return Promise.resolve(false);
    this.#resuming = (async () => {
      this.#superseded = false;
      this.#emit("resuming");
      await this.#startPublishing();
      const ok = !this.#root.closed && this.#publisher !== undefined;
      if (ok) this.#emit("connected");
      return ok;
    })().finally(() => {
      this.#resuming = undefined;
    });
    return this.#resuming;
  }

  /** Diagnostics for tests. */
  get superseded(): boolean {
    return this.#superseded;
  }

  // ---- video: one child Lifetime per attempt ----

  async #startVideo(slot: VideoSlot, kind: "camera" | "screen") {
    if (!this.#publisher || this.#root.closed) return;
    const life = (slot.life = new Lifetime(this.#pubLife ?? this.#root));
    const attempt = slot.avail.newAttempt();
    slot.avail.conditions(attempt, { enabled: true });
    const c = this.#ports.caps();
    if (!(kind === "screen" ? c.screen : c.videoPublish)) return slot.avail.failed(attempt, "api_missing");
    let track: CaptureTrack;
    try {
      track = await this.#ports.acquire(kind);
    } catch (e) {
      if (!life.closed) slot.avail.failed(attempt, captureFailure(e));
      return;
    }
    if (!life.adopt(() => track.stop())) return;
    let r: Rendition;
    try {
      r = this.#ports.video(kind, track);
    } catch {
      this.#ports.log("rendition_failed");
      return slot.avail.failed(attempt, "encoder_error");
    }
    life.adopt(() => r.close());
    life.adopt(
      r.onCatalog((codec) => {
        if (codec) slot.avail.emitted(attempt, codec);
      }),
    );
    life.adopt(r.onError(() => slot.avail.failed(attempt, "encoder_error")));
    slot.avail.conditions(attempt, { captureReady: true, demand: true });
    let verdict: Awaited<ReturnType<SessionPorts<I>["classify"]>>;
    try {
      verdict = await this.#ports.classify(track);
    } catch {
      verdict = "inconclusive";
    }
    if (!life.closed && verdict === "unsupported") slot.avail.failed(attempt, "codec_unsupported");
  }

  #stopVideo(slot: VideoSlot, why: "mute" | "replace" | "leave") {
    slot.avail.fence(why);
    slot.life?.close();
    slot.life = undefined;
  }

  async camera(on: boolean) {
    if (this.#root.closed) return;
    this.#stopVideo(this.#camera, on ? "replace" : "mute");
    if (on) await this.#startVideo(this.#camera, "camera");
  }

  async screen(on: boolean) {
    if (this.#root.closed) return;
    this.#stopVideo(this.#screen, on ? "replace" : "mute");
    if (on) await this.#startVideo(this.#screen, "screen");
  }

  // ---- audio ----

  async microphone(on: boolean) {
    if (this.#root.closed) return;
    this.#audioLife?.close();
    this.#audioLife = undefined;
    if (!on) return this.#audio.fence("mute");
    if (!this.#publisher) return;
    const life = (this.#audioLife = new Lifetime(this.#pubLife ?? this.#root));
    const attempt = this.#audio.newAttempt();
    if (!this.#ports.caps().audioPublish) return this.#audio.failed(attempt, "api_missing");
    let track: CaptureTrack;
    try {
      track = await this.#ports.acquire("microphone");
    } catch (e) {
      if (!life.closed) this.#audio.failed(attempt, captureFailure(e));
      return;
    }
    if (!life.adopt(() => track.stop())) return;
    let r: Rendition;
    try {
      r = this.#ports.audio(track);
    } catch {
      this.#ports.log("rendition_failed");
      return this.#audio.failed(attempt, "unknown");
    }
    life.adopt(() => r.close());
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
