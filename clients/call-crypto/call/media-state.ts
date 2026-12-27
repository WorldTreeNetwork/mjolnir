// SPDX-License-Identifier: AGPL-3.0-or-later
// Per-kind media availability (amendment §1, PARENT A1). Pure state machine; timers are injected.
//
// Video: `video_codec_unsupported` ONLY from explicit evidence (codec-capability.ts, or a future typed
// exhaustion error) — never from missing output, a timer or console text. "No output" can only ever
// become `video_unavailable` with reason `startup_timeout` after the 10 s UI bound, which:
//   starts only when capture is ready AND video is enabled AND the track has demand;
//   restarts only on a new capture, a new encoder config or an explicit retry (a new attempt);
//   is cancelled and fenced on mute, replacement or leave.
// A late valid success in the SAME attempt recovers; anything from a stale attempt is ignored.
// Audio and data are independent kinds: each reports its own state (partial availability).

export const STARTUP_BOUND_MS = 10_000;

export type VideoCode =
  | "video_idle"
  | "video_starting"
  | "video_live"
  | "video_disabled"
  | "video_api_missing"
  | "video_permission_denied"
  | "video_no_device"
  | "video_codec_unsupported"
  | "video_encoder_error"
  | "video_unavailable";
export type VideoReason = "startup_timeout" | "unknown" | "non_avc1_catalog" | "capture_ended" | "catalog_withdrawn" | "setup_failed" | undefined;
export type AudioCode = "audio_idle" | "audio_live" | "audio_disabled" | "audio_api_missing" | "audio_permission_denied" | "audio_no_device" | "audio_unavailable";
export type DataCode = "data_idle" | "data_live" | "data_unavailable";

/** Explicit, observable video failures. Note: no "timeout" here — that is the bound's job alone. */
/**
 * `encoder_error` is the encoder's own report. `setup_failed` is the page failing to build the
 * capture or the encoder at all, which says nothing about the encoder.
 */
export type VideoFailure = "api_missing" | "permission_denied" | "no_device" | "encoder_error" | "codec_unsupported" | "capture_ended" | "setup_failed" | "unknown";

export interface Timers {
  set(fn: () => void, ms: number): unknown;
  clear(handle: unknown): void;
}

export interface VideoState {
  code: VideoCode;
  reason?: VideoReason;
  codec?: string;
  attempt: number;
}

export class VideoAvailability {
  #timers: Timers;
  #attempt = 0;
  #timer: unknown = undefined;
  #captureReady = false;
  #enabled = false;
  #demand = false;
  #state: VideoState = { code: "video_idle", attempt: 0 };
  #listener: (s: VideoState) => void;

  constructor(timers: Timers, listener: (s: VideoState) => void = () => {}) {
    this.#timers = timers;
    this.#listener = listener;
  }

  get state(): VideoState {
    return { ...this.#state };
  }
  get attempt() {
    return this.#attempt;
  }

  #emit(next: Omit<VideoState, "attempt">) {
    this.#state = { ...next, attempt: this.#attempt };
    this.#listener(this.state);
  }

  #cancelTimer() {
    if (this.#timer !== undefined) this.#timers.clear(this.#timer);
    this.#timer = undefined;
  }

  #maybeStart() {
    if (this.#timer !== undefined || this.#state.code === "video_live") return;
    if (!(this.#captureReady && this.#enabled && this.#demand)) return;
    // Do not overwrite an explicit failure of this attempt with "starting".
    if (this.#state.code !== "video_idle" && this.#state.code !== "video_starting" && this.#state.code !== "video_disabled") return;
    const mine = this.#attempt;
    this.#emit({ code: "video_starting" });
    this.#timer = this.#timers.set(() => {
      this.#timer = undefined;
      if (mine !== this.#attempt || this.#state.code !== "video_starting") return;
      this.#emit({ code: "video_unavailable", reason: "startup_timeout" });
    }, STARTUP_BOUND_MS);
  }

  /** New capture source, new encoder config, or explicit user retry: a new attempt. Returns its id. */
  newAttempt(): number {
    this.#cancelTimer();
    this.#attempt += 1;
    this.#captureReady = false;
    this.#emit({ code: this.#enabled ? "video_idle" : "video_disabled" });
    return this.#attempt;
  }

  /** Inputs to the start condition. A manifest refresh is NOT an input and never restarts the bound. */
  conditions(attempt: number, c: { captureReady?: boolean; enabled?: boolean; demand?: boolean }) {
    if (attempt !== this.#attempt) return;
    if (c.enabled !== undefined) this.#enabled = c.enabled;
    if (c.demand !== undefined) this.#demand = c.demand;
    if (c.captureReady !== undefined) this.#captureReady = c.captureReady;
    if (!this.#enabled) {
      this.#cancelTimer();
      if (this.#state.code !== "video_disabled") this.#emit({ code: "video_disabled" });
      return;
    }
    if (this.#state.code === "video_disabled") this.#emit({ code: "video_idle" });
    // The bound runs only while capture is ready AND there is demand: losing either cancels it.
    if ((!this.#demand || !this.#captureReady) && this.#state.code === "video_starting") {
      this.#cancelTimer();
      this.#emit({ code: "video_idle" });
      return;
    }
    this.#maybeStart();
  }

  /** The encoder's emitted catalog rendition for this attempt. Only `avc1.` counts as live. */
  emitted(attempt: number, catalogCodec: string) {
    if (attempt !== this.#attempt || !this.#enabled) return;
    this.#cancelTimer();
    if (typeof catalogCodec !== "string" || !catalogCodec.startsWith("avc1.")) {
      this.#emit({ code: "video_encoder_error", reason: "non_avc1_catalog" });
      return;
    }
    this.#emit({ code: "video_live", codec: catalogCodec });
  }

  /**
   * The emitted catalog disappeared (or reports the rendition disabled). After success that is no
   * longer live; it does not restart the bound. A later `emitted` in the same attempt recovers.
   */
  withdrawn(attempt: number) {
    if (attempt !== this.#attempt || this.#state.code !== "video_live") return;
    this.#emit({ code: "video_unavailable", reason: "catalog_withdrawn" });
  }

  failed(attempt: number, failure: VideoFailure) {
    if (attempt !== this.#attempt) return;
    this.#cancelTimer();
    const code: Record<VideoFailure, Omit<VideoState, "attempt">> = {
      api_missing: { code: "video_api_missing" },
      permission_denied: { code: "video_permission_denied" },
      no_device: { code: "video_no_device" },
      encoder_error: { code: "video_encoder_error" },
      codec_unsupported: { code: "video_codec_unsupported" },
      capture_ended: { code: "video_unavailable", reason: "capture_ended" },
      setup_failed: { code: "video_unavailable", reason: "setup_failed" },
      unknown: { code: "video_unavailable", reason: "unknown" },
    };
    this.#emit(code[failure]);
  }

  /** Mute, replacement or leave: cancel the bound and fence every callback of the current attempt. */
  fence(why: "mute" | "replace" | "leave") {
    this.#cancelTimer();
    this.#attempt += 1;
    this.#captureReady = false;
    if (why === "mute") this.#enabled = false;
    this.#emit({ code: why === "mute" ? "video_disabled" : "video_idle" });
  }
}

export interface AudioState {
  code: AudioCode;
}

export class AudioAvailability {
  #attempt = 0;
  #state: AudioState = { code: "audio_idle" };
  #listener: (s: AudioState) => void;
  constructor(listener: (s: AudioState) => void = () => {}) {
    this.#listener = listener;
  }
  get state() {
    return { ...this.#state };
  }
  #emit(code: AudioCode) {
    this.#state = { code };
    this.#listener(this.state);
  }
  newAttempt() {
    this.#attempt += 1;
    this.#emit("audio_idle");
    return this.#attempt;
  }
  live(attempt: number) {
    if (attempt === this.#attempt) this.#emit("audio_live");
  }
  failed(attempt: number, f: "api_missing" | "permission_denied" | "no_device" | "unknown") {
    if (attempt !== this.#attempt) return;
    this.#emit(({ api_missing: "audio_api_missing", permission_denied: "audio_permission_denied", no_device: "audio_no_device", unknown: "audio_unavailable" } as const)[f]);
  }
  fence(why: "mute" | "leave") {
    this.#attempt += 1;
    this.#emit(why === "mute" ? "audio_disabled" : "audio_idle");
  }
}

/** A microphone that is announced and has produced no encoded audio for this long is said not to be sending. */
export const OUTGOING_STALLED_MS = 5_000;
/** The most one gap between two looks counts for: a machine that slept has not shown five seconds of nothing. */
export const OUTGOING_GAP_MS = 2_000;
export type OutgoingState = "unknown" | "flowing" | "stalled";

/**
 * Whether this browser is producing encoded audio for a microphone it has switched on
 * (mjolnir-hqdn.3).
 *
 * WHAT THIS IS EVIDENCE OF. A sender has no evidence that anybody hears it: the relay acknowledges
 * nothing the page can read, and no person in the call reports what they hear. What the sender can
 * know is one stage earlier: that its own encoder goes on producing frames. The page's microphone
 * is published as a plain track, which the pinned encoder does not gate for silence, so frames
 * come fifty times a second for as long as the capture runs, whatever is said or not said. A count
 * that does not move is therefore a fault in this browser (a capture that delivers nothing, an
 * audio context that is not running, an encoder that stopped), and nothing downstream can be
 * heard while it lasts. A count that moves proves only that: produced here.
 *
 * `sample` is given the encoder's running count of frames (undefined when it has none to give).
 * Time without a new frame adds up over looks that are at most OUTGOING_GAP_MS apart, so a tab
 * whose timers were held back, or a machine that slept, has to be seen quiet again after it wakes.
 */
export class Outgoing {
  #frames: number | undefined;
  #last: number | undefined;
  #quiet = 0;
  #state: OutgoingState = "unknown";
  get state(): OutgoingState {
    return this.#state;
  }
  sample(now: number, frames: number | undefined): OutgoingState {
    if (frames === undefined) {
      this.#frames = this.#last = undefined;
      this.#quiet = 0;
      return (this.#state = "unknown");
    }
    const before = this.#frames;
    const gap = this.#last === undefined ? 0 : Math.max(0, now - this.#last);
    this.#frames = frames;
    this.#last = now;
    if (frames > (before ?? 0)) {
      this.#quiet = 0;
      return (this.#state = "flowing");
    }
    // A count that went down is another encoder's: nothing is known of it yet.
    if (before !== undefined && frames < before) {
      this.#quiet = 0;
      return (this.#state = "unknown");
    }
    this.#quiet += Math.min(gap, OUTGOING_GAP_MS);
    if (this.#quiet >= OUTGOING_STALLED_MS) this.#state = "stalled";
    return this.#state;
  }
}

/**
 * What the page says about one device (camera, microphone or screen share): the words of its line
 * and of its button both come from this, and from nothing else.
 *
 * THE INVARIANT (review of repair 2, P0, mjolnir-hqdn.5): the page says a device is "off" only
 * while the person's choice is off, no request for it is outstanding and no track of it is held,
 * and says "live" only while this device is announcing it to the call; at every other moment it
 * says what is happening instead: on and waiting to be able to send, starting, switching off, or
 * the failure.
 *
 *   off       the choice is off; nothing is asked of the browser and nothing is held
 *   waiting   the choice is on; nothing has been asked for yet (no publisher to carry it)
 *   starting  the choice is on; the device is being asked for, or is held and not yet announced
 *   live      the choice is on and the device is announced in this device's catalog
 *   stopping  the choice is off, and a request is still outstanding or a track is still held:
 *             the track is stopped the moment it arrives, and nothing of it is sent
 *   failed    the choice is on and the attempt failed; the code says how
 */
export type DevicePhase = "off" | "waiting" | "starting" | "live" | "stopping" | "failed";
/** The three things a person switches on and off. */
export type DeviceKind = "camera" | "microphone" | "screen";

export interface DeviceFacts {
  /** The person's choice (CallSession `wants`): the one source of what should be on. */
  want: boolean;
  /** Requests for this device, by any session of this page, that have not been answered. */
  requests: number;
  /** Tracks of this device that any session of this page holds and has not stopped. */
  held: number;
  code: VideoCode | AudioCode;
}

const LIVE = new Set<string>(["video_live", "audio_live"]);
/** Codes that are no failure: nothing went wrong, or nothing was tried. */
const NEUTRAL = new Set<string>(["video_idle", "video_starting", "video_disabled", "audio_idle", "audio_disabled", ...LIVE]);

/** Pure. See the invariant above; `page/copy.ts` turns the result into words. */
export function devicePhase(f: DeviceFacts): DevicePhase {
  const busy = f.requests > 0 || f.held > 0;
  if (!f.want) return busy || LIVE.has(f.code) ? "stopping" : "off";
  if (LIVE.has(f.code)) return "live";
  if (!NEUTRAL.has(f.code)) return "failed";
  return busy ? "starting" : "waiting";
}

/**
 * Two of the four facts of `devicePhase`, per device: the requests the browser has not answered,
 * and the tracks that are held and not stopped. They are facts about the page (one document), not
 * about one call session: a request a session made is still outstanding after that session was
 * left, and a session started in the same tab meanwhile must not say "off" (review of repair 3, P0,
 * mjolnir-hqdn.9). So every session of a page counts in the same object, reads the same object, and
 * is told of every change by whichever session made it.
 *
 * It holds these counts and nothing else: no choice, no label, no invite, no key and no track. A
 * track stays with the session that asked for it, which stops it.
 *
 * What it holds of a session, and for how long (review of repair 4, P1, mjolnir-hqdn.11). A session
 * is reachable from here through two things only, and takes both away itself: its watcher, for as
 * long as it has not been left, and the wait of one start that is queued behind an earlier
 * session's request (`whenAnswered`), for as long as that start is still wanted. Leave, switching
 * the device off and a newer start each withdraw the wait at that moment, not when the browser
 * answers. So an unanswered request keeps nothing of a call that has been left: not the session,
 * not its callbacks, not its credential. Whether earlier requests have been answered since some
 * moment is read as a number (`cleared`), which needs no callback at all.
 */
export class DeviceCounts {
  readonly #n: Record<DeviceKind, { requests: number; held: number }> = { camera: { requests: 0, held: 0 }, microphone: { requests: 0, held: 0 }, screen: { requests: 0, held: 0 } };
  readonly #cleared: Record<DeviceKind, number> = { camera: 0, microphone: 0, screen: 0 };
  readonly #waits: Record<DeviceKind, Set<() => void>> = { camera: new Set(), microphone: new Set(), screen: new Set() };
  readonly #watchers = new Set<(kind: DeviceKind) => void>();

  /** The counts for `kind` now. A copy. */
  of(kind: DeviceKind): { requests: number; held: number } {
    return { ...this.#n[kind] };
  }

  /** The browser is being asked for `kind`. */
  asked(kind: DeviceKind) {
    this.#n[kind].requests += 1;
    this.#tell(kind);
  }

  /** The browser answered one request. `held`: with a track, held from this same moment. */
  answered(kind: DeviceKind, held: boolean) {
    const n = this.#n[kind];
    n.requests -= 1;
    if (held) n.held += 1;
    if (n.requests === 0) {
      this.#cleared[kind] += 1;
      // Taken out before any is called: a wait is called once, and holds nothing here afterwards.
      const waits = [...this.#waits[kind]];
      this.#waits[kind].clear();
      for (const go of waits) go();
    }
    this.#tell(kind);
  }

  /** One held track of `kind` has been stopped. Called after the stop, never before it. */
  released(kind: DeviceKind) {
    this.#n[kind].held -= 1;
    this.#tell(kind);
  }

  /**
   * How many times the requests for `kind` have all been answered: it grows by one each time the
   * last outstanding one is. A session that began while some were outstanding keeps the number of
   * that moment; they have all been answered once the number is greater.
   */
  cleared(kind: DeviceKind): number {
    return this.#cleared[kind];
  }

  /**
   * Call `go` once, when no request for `kind` is outstanding any more. Returns the way to withdraw
   * the wait: after it `go` is not called and nothing of the caller is kept here. Undefined, and
   * `go` is never called, when no request is outstanding now. A request the browser never answers
   * never calls it; the caller withdraws when it stops waiting.
   */
  whenAnswered(kind: DeviceKind, go: () => void): (() => void) | undefined {
    if (this.#n[kind].requests === 0) return undefined;
    // A fresh function per wait, so the same `go` given twice is two waits, withdrawn one by one.
    const wait = () => go();
    this.#waits[kind].add(wait);
    return () => void this.#waits[kind].delete(wait);
  }

  /** How many waits are held: none of a session that has been left, none of a start that was given up. */
  get waiting(): number {
    return this.#waits.camera.size + this.#waits.microphone.size + this.#waits.screen.size;
  }

  /** `fn(kind)` after every change of a count of `kind`. Returns a disposer. */
  watch(fn: (kind: DeviceKind) => void): () => void {
    this.#watchers.add(fn);
    return () => void this.#watchers.delete(fn);
  }

  /** How many are watching: a session that has been left is not one of them. */
  get watchers(): number {
    return this.#watchers.size;
  }

  #tell(kind: DeviceKind) {
    for (const fn of this.#watchers) fn(kind);
  }
}

/** The page's counts: every session that is given no other uses these (tests give their own). */
export const PAGE_DEVICES = new DeviceCounts();

/** Map a getUserMedia rejection to a kind-scoped failure. */
export function captureFailure(err: unknown): "permission_denied" | "no_device" | "api_missing" | "unknown" {
  const name = (err as { name?: unknown } | null)?.name;
  if (name === "NotAllowedError" || name === "SecurityError") return "permission_denied";
  if (name === "NotFoundError" || name === "OverconstrainedError") return "no_device";
  if (name === "TypeError" || name === "NotSupportedError") return "api_missing";
  return "unknown";
}

export interface Availability {
  video: VideoCode;
  audio: AudioCode;
  data: DataCode;
  partial: boolean;
}

export function summarize(video: VideoCode, audio: AudioCode, data: DataCode): Availability {
  const live = [video === "video_live", audio === "audio_live", data === "data_live"];
  const any = live.some(Boolean);
  return { video, audio, data, partial: any && !live.every(Boolean) };
}
