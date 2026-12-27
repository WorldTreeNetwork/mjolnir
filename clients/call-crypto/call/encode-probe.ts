// SPDX-License-Identifier: AGPL-3.0-or-later
// Real-encode H.264 gate (mjolnir-rurh.5.2). Pure: the encoder, the frame and the timers are injected.
//
// Why: Firefox 161 on macOS answers `VideoEncoder.isConfigSupported` with `supported: true` for H.264
// with `latencyMode: "realtime"`, then refuses the configuration with an EncodingError and puts out no
// chunk. The pinned Hang encoder (moq 4a6f522, js/publish/src/video/encoder.ts `#bestCodec`) asks for
// realtime only, and a rejected flush in its own probe ends its whole candidate loop, so the page
// sent no video and showed no reason.
//
// What: the page puts this gate where Hang looks for `VideoEncoder` (page/encoder-gate.ts). For each
// H.264 probe Hang sends, the gate answers `supported: true` only after a chunk really came out of
// an encoder configured that way, and records which latency mode it came out under. Hang's own
// capability, quantizer and encode probes still run afterwards, against the mode the gate found.
//
// Order, per candidate Hang asks about (Hang's candidate order itself is unchanged):
//   1. realtime, as Hang asks. Any chunk before the deadline accepts it.
//   2. quality, and the first chunk came out without a flush ("prompt"): accepted.
//   3. quality, but a chunk came out only after a flush ("delayed"): the encoder holds frames back.
//      Measured in Firefox 161: High and Main hold 15 frames (about 465 ms at 30 frames per second),
//      Baseline holds one (about 34 ms). So this candidate is refused when the Baseline variant of
//      the same probe does better, which lets Hang reach Baseline; otherwise it is accepted, because
//      late video is better than none.
//   4. nothing came out: refused, and Hang moves to its next candidate.
// The codec family never changes: H.264 only (USER decision 2026-12-06, codec-policy.ts).
import { classifyH264, type HangProbe } from "./codec-policy.ts";
import type { Timers } from "./media-state.ts";

/**
 * Frames a probe feeds, one per frame interval like a camera, not in a burst. Three, so an encoder
 * that holds one or two frames still puts one out. The pacing matters: Firefox 161's quality-mode
 * Baseline encoder puts a frame out when the next one arrives a frame interval later, but holds
 * five when they are all handed over at once.
 */
export const PROBE_FRAMES = 3;
/** The longest gap between two probe frames, for a slow frame rate. */
export const PROBE_FRAME_GAP_MS = 100;
/** How long a probe waits for a chunk before it flushes. A chunk after this is "delayed". */
export const PROMPT_MS = 500;
/**
 * The whole wait for one probe. Long enough for a hardware encoder's first session: Brave 159 on
 * the test Mac took up to about 3 s for its first H.264 chunks in a new process.
 */
export const PROBE_DEADLINE_MS = 5_000;
/**
 * How long `verdict` waits for Hang's probes before it answers `inconclusive`. An `unsupported`
 * verdict needs only explicit refusals, which arrive in milliseconds each, so this stays short.
 */
export const VERDICT_BOUND_MS = 15_000;
/** The one H.264 candidate whose encoders hold no frames back in quality mode. */
export const BASELINE = "avc1.42E01E";

export type LatencyMode = "realtime" | "quality";
/** `prompt`: a chunk with no flush. `delayed`: only after a flush. `error`: refused, or a flush with no chunk. */
export type ProbeOutcome = "prompt" | "delayed" | "error" | "timeout";

/** The `VideoEncoder` subset a probe drives. */
export interface ProbeEncoder<C, F> {
  readonly state: string;
  configure(config: C): void;
  encode(frame: F, options: { keyFrame: boolean }): void;
  flush(): Promise<void>;
  close(): void;
}

export interface ProbeDeps<C, F extends { close(): void }> {
  encoder(init: { output(): void; error(): void }): ProbeEncoder<C, F>;
  /** A synthetic picture of this size with this timestamp in microseconds. */
  frame(width: number, height: number, timestamp: number): F;
  timers: Timers;
}

/**
 * Configure a throwaway encoder, feed it up to PROBE_FRAMES synthetic frames a frame interval apart
 * and report whether a chunk came out. It stops at the first chunk or error. The encoder is closed
 * before this resolves, whatever happened.
 */
export function probeEncode<C extends { width: number; height: number; framerate?: number }, F extends { close(): void }>(
  deps: ProbeDeps<C, F>,
  config: C,
  limits: { promptMs: number; deadlineMs: number } = { promptMs: PROMPT_MS, deadlineMs: PROBE_DEADLINE_MS },
): Promise<ProbeOutcome> {
  return new Promise((resolve) => {
    let done = false;
    let flushing = false;
    let timer: unknown;
    let encoder: ProbeEncoder<C, F> | undefined;
    const finish = (outcome: ProbeOutcome) => {
      if (done) return;
      done = true;
      if (timer !== undefined) deps.timers.clear(timer);
      try {
        if (encoder && encoder.state !== "closed") encoder.close();
      } catch {
        // A throwing close leaves nothing more to release.
      }
      resolve(outcome);
    };
    const gap = Math.min(PROBE_FRAME_GAP_MS, 1000 / (config.framerate ?? 30));
    const micros = 1_000_000 / (config.framerate ?? 30);
    let fed = 0;
    const flush = (live: ProbeEncoder<C, F>) => {
      flushing = true;
      timer = deps.timers.set(() => {
        timer = undefined;
        finish("timeout");
      }, Math.max(0, limits.deadlineMs - limits.promptMs));
      // Chunks are delivered before flush settles, so a flush that settles first means none came.
      let flushed: Promise<void>;
      try {
        flushed = live.flush();
      } catch {
        return finish("error");
      }
      flushed.then(
        () => finish("error"),
        () => finish("error"),
      );
    };
    const feed = (live: ProbeEncoder<C, F>) => {
      timer = undefined;
      try {
        const frame = deps.frame(config.width, config.height, Math.round(fed * micros));
        try {
          live.encode(frame, { keyFrame: fed === 0 });
        } finally {
          frame.close();
        }
      } catch {
        return finish("error");
      }
      fed += 1;
      if (done) return;
      if (fed < PROBE_FRAMES) timer = deps.timers.set(() => feed(live), gap);
      else timer = deps.timers.set(() => flush(live), Math.max(0, limits.promptMs - (PROBE_FRAMES - 1) * gap));
    };
    try {
      encoder = deps.encoder({ output: () => finish(flushing ? "delayed" : "prompt"), error: () => finish("error") });
      encoder.configure(config);
    } catch {
      return finish("error");
    }
    feed(encoder);
  });
}

/** Why a candidate was refused. `native`: isConfigSupported said no. `buffers`: see step 3 above. */
export type Refusal = "native" | "no_output" | "buffers";

/** One answer the gate gave to one of Hang's H.264 probes. Finite fields only: safe to log. */
export interface GateDecision {
  probe: HangProbe;
  accepted: LatencyMode | undefined;
  refusal?: Refusal;
  realtime?: ProbeOutcome;
  quality?: ProbeOutcome;
  /**
   * Refused on explicit evidence: the browser's own `supported: false`, or an encoder that refused
   * or flushed with no chunk in both modes. A timeout or a `buffers` refusal is not explicit.
   */
  explicit: boolean;
}

export interface GateDeps<F extends { close(): void }> extends ProbeDeps<HangProbe | QualityProbe, F> {
  /** The browser's own `VideoEncoder.isConfigSupported`. */
  isConfigSupported(config: unknown): Promise<{ supported?: boolean }>;
}
/** A Hang probe with only its latency mode changed. */
export type QualityProbe = Omit<HangProbe, "latencyMode"> & { latencyMode: "quality" };

interface Measured {
  /** 0 realtime, 1 quality prompt, 2 quality delayed, 3 nothing. Lower is better. */
  tier: 0 | 1 | 2 | 3;
  native: boolean;
  realtime?: ProbeOutcome;
  quality?: ProbeOutcome;
}

const isAvc1Realtime = (c: unknown): c is HangProbe => {
  const p = c as Partial<HangProbe> | null;
  return typeof p?.codec === "string" && p.codec.startsWith("avc1") && p.latencyMode === "realtime";
};
const key = (c: { codec: string; hardwareAcceleration?: string }) => `${c.codec}/${c.hardwareAcceleration ?? ""}`;
const explicitNo = (o: ProbeOutcome | undefined) => o === "error";

export class EncoderGate<F extends { close(): void }> {
  readonly #deps: GateDeps<F>;
  readonly #limits: { promptMs: number; deadlineMs: number };
  /** The latency mode the last accepted probe of each codec and hardware preference encoded under. */
  readonly #modes = new Map<string, LatencyMode>();
  readonly #listeners = new Set<(d: GateDecision) => void>();
  #watchers = 0;

  constructor(deps: GateDeps<F>, limits: { promptMs: number; deadlineMs: number } = { promptMs: PROMPT_MS, deadlineMs: PROBE_DEADLINE_MS }) {
    this.#deps = deps;
    this.#limits = limits;
  }

  /** Every answer to an H.264 probe, as it is given. Returns a disposer. */
  onDecision(fn: (d: GateDecision) => void): () => void {
    this.#listeners.add(fn);
    return () => void this.#listeners.delete(fn);
  }

  async #measure(probe: HangProbe): Promise<Measured> {
    const native = (await this.#deps.isConfigSupported(probe))?.supported === true;
    if (!native) return { tier: 3, native };
    const realtime = await probeEncode(this.#deps, probe, this.#limits);
    if (realtime === "prompt" || realtime === "delayed") return { tier: 0, native, realtime };
    const quality = await probeEncode(this.#deps, { ...probe, latencyMode: "quality" }, this.#limits);
    return { tier: quality === "prompt" ? 1 : quality === "delayed" ? 2 : 3, native, realtime, quality };
  }

  /**
   * What Hang's `VideoEncoder.isConfigSupported` resolves to. Anything but an H.264 realtime probe
   * goes to the browser unchanged. Hang's quantizer question (`bitrateMode: "quantizer"`) goes to the
   * browser under the mode already found for that candidate; Hang's own quantizer probe encodes.
   * A rejection from the browser's isConfigSupported is passed on, as Hang would have seen it.
   */
  async isConfigSupported<C>(config: C): Promise<{ supported?: boolean; config?: unknown }> {
    if (!isAvc1Realtime(config)) return this.#deps.isConfigSupported(config);
    if ((config as { bitrateMode?: string }).bitrateMode === "quantizer") return this.#deps.isConfigSupported(this.effective(config));
    const probe = config;
    const m = await this.#measure(probe);
    let refusal: Refusal | undefined = m.tier === 3 ? (m.native ? "no_output" : "native") : undefined;
    if (m.tier === 2 && probe.codec !== BASELINE) {
      // A rejection here is not this candidate's: it only means Baseline is no better.
      const baseline = await this.#measure({ ...probe, codec: BASELINE }).catch((): Measured => ({ tier: 3, native: false }));
      if (baseline.tier < 2) refusal = "buffers";
    }
    const accepted: LatencyMode | undefined = refusal ? undefined : m.tier === 0 ? "realtime" : "quality";
    if (accepted) this.#modes.set(key(probe), accepted);
    const decision: GateDecision = {
      probe,
      accepted,
      ...(refusal ? { refusal } : {}),
      ...(m.realtime ? { realtime: m.realtime } : {}),
      ...(m.quality ? { quality: m.quality } : {}),
      explicit: refusal === "native" || (refusal === "no_output" && explicitNo(m.realtime) && explicitNo(m.quality)),
    };
    for (const l of [...this.#listeners]) l(decision);
    return { supported: accepted !== undefined, config };
  }

  /** The config an encoder must really be configured with: Hang's, under the mode that encoded. */
  effective<C>(config: C): C {
    if (!isAvc1Realtime(config) || this.#modes.get(key(config)) !== "quality") return config;
    return { ...config, latencyMode: "quality" } as C;
  }

  /**
   * H.264 availability for the video that is starting now, from the gate's answers to Hang's probes
   * from this call on.
   *   `supported`     a candidate was accepted.
   *   `unsupported`   codec-policy's rule: Hang's exact probes cover at least every candidate of
   *                   its software pass and every one was refused on explicit evidence.
   *   `inconclusive`  anything else by the bound: a timeout among the refusals, no probes, or
   *                   another video starting at the same time (its answers cannot be told apart).
   */
  verdict(boundMs = VERDICT_BOUND_MS): Promise<"supported" | "unsupported" | "inconclusive"> {
    return new Promise((resolve) => {
      const seen: GateDecision[] = [];
      let shared = this.#watchers > 0;
      this.#watchers += 1;
      let done = false;
      const finish = (v: "supported" | "unsupported" | "inconclusive") => {
        if (done) return;
        done = true;
        this.#watchers -= 1;
        off();
        this.#deps.timers.clear(timer);
        resolve(v);
      };
      const off = this.onDecision((d) => {
        if (this.#watchers > 1) shared = true;
        if (d.accepted) return finish("supported");
        seen.push(d);
        // classifyH264 hands back copies of the probes, so answers are found by content. A probe
        // asked twice keeps its latest answer.
        const refused = new Map(seen.map((s) => [JSON.stringify(s.probe), s.explicit] as const));
        void classifyH264(
          async (p) => (refused.get(JSON.stringify(p)) === true ? { supported: false } : {}),
          seen.map((s) => s.probe),
        ).then((v) => (v === "unsupported" && !shared ? finish("unsupported") : undefined));
      });
      const timer = this.#deps.timers.set(() => finish("inconclusive"), boundMs);
    });
  }
}
