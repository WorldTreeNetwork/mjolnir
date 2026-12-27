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
