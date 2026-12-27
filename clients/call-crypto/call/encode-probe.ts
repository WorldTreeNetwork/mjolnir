// SPDX-License-Identifier: AGPL-3.0-or-later
// Real-encode H.264 gate (mjolnir-rurh.5.2). Pure: the encoder, the frame, the clock and the timers
// are injected.
//
// Why: Firefox 161 on macOS answers `VideoEncoder.isConfigSupported` with `supported: true` for H.264
// with `latencyMode: "realtime"`, then refuses the configuration with an EncodingError and puts out no
// chunk. The pinned Hang encoder (moq 4a6f522, js/publish/src/video/encoder.ts `#bestCodec`) asks for
// realtime only, and a rejected flush in its own probe ends its whole candidate loop, so the page
// sent no video and showed no reason.
//
// What: the page puts this gate where Hang looks for `VideoEncoder` (page/encoder-gate.ts). For each
// H.264 capability probe Hang sends, the gate answers `supported: true` once a chunk really came out
// of an encoder configured that way, and records the latency mode it came out under for that exact
// shape. Hang's own capability, quantizer and encode probes still run afterwards.
//
// Three kinds of probe outcome are kept apart (review 2026-12-27, finding 2):
//   a chunk             `prompt` (no flush needed) or `delayed` (only after a flush);
//   the encoder failed  `error` (it reported one) or `empty` (a flush completed with no chunk);
//   not judged          `harness` (the test picture or the encoder could not be made), `timeout`,
//                       `cancelled`.
// Only the first two say anything about the configuration. When realtime was not judged and nothing
// else is known, the gate makes NO claim: the browser's own answer is returned as it is, and the
// encoder is configured as Hang asked, exactly as without the gate.
//
// Order, per candidate Hang asks about (Hang's candidate order itself is unchanged):
//   1. realtime, as Hang asks. Any chunk accepts it.
//   2. quality, and the first chunk came out without a flush: accepted.
//   3. quality, but a chunk came out only after a flush: the encoder holds frames back. Measured in
//      Firefox 161: High and Main hold 15 frames (about 465 ms at 30 frames per second), Baseline
//      holds one to four (about 34 ms). So this candidate is refused when the Baseline variant of
//      the same probe does better, which lets Hang reach Baseline; otherwise it is accepted.
//   4. the encoder failed in every mode the browser says it supports: refused.
// The codec family never changes: H.264 only (USER decision 2026-12-06, codec-policy.ts).
//
// What is remembered, and for whom (finding 3):
//   * the latency mode belongs to the measured shape: codec, hardware preference, width and height.
//     A config of another size is never changed by it, except a smaller one that Hang derives from
//     an accepted probe (its `#runResolved` never exceeds the probe), and then only when every
//     measured shape that could be its parent agrees;
//   * a diagnosis belongs to one publishing attempt (`begin`). It is given only when that attempt
//     was the only one alive from its start, from questions asked after it began, all of one size.
//
// Time (finding 6): one absolute budget covers a whole selection, the browser's own support answer
// and the Baseline comparison included. Identical questions inside a selection are measured once.
// When the last publishing attempt ends, the probes still running are stopped.
import { classifyH264, isHangProbe, type HangProbe } from "./codec-policy.ts";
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
 * The longest one probe may take. Long enough for a hardware encoder's first session: Brave 159 on
 * the test Mac took up to about 3 s for its first H.264 chunks in a new process.
 */
export const PROBE_DEADLINE_MS = 5_000;
/**
 * Everything the gate does for one selection ends within this: every candidate, both modes, the
 * browser's support answers and the Baseline comparison. Below the 10 s startup bound of the page,
 * so the gate alone can never use it up. Past it the gate makes no claim.
 */
export const SELECTION_BUDGET_MS = 8_000;
/** A question asked after this long with none running starts a new selection with a new budget. */
export const SELECTION_IDLE_MS = 1_000;
/** How long `verdict` waits for Hang's probes before it answers `inconclusive`. */
export const VERDICT_BOUND_MS = 15_000;
/** The one H.264 candidate whose encoders hold no frames back in quality mode. */
export const BASELINE = "avc1.42E01E";
/** Measured shapes remembered at once; the oldest is dropped first. */
export const MODE_ENTRIES = 64;

export type LatencyMode = "realtime" | "quality";
export type ProbeOutcome = "prompt" | "delayed" | "error" | "empty" | "harness" | "timeout" | "cancelled";
/** A chunk came out. */
export const gaveChunk = (o: ProbeOutcome | undefined): boolean => o === "prompt" || o === "delayed";
/** The encoder ran and gave nothing. */
const failed = (o: ProbeOutcome | undefined): boolean => o === "error" || o === "empty";

/** Stops work that is no longer wanted. Each listener runs once. */
export class Cancel {
  #fns = new Set<() => void>();
  cancelled = false;
  /** Returns a disposer. Runs `fn` at once when already cancelled. */
  on(fn: () => void): () => void {
    if (this.cancelled) {
      fn();
      return () => {};
    }
    this.#fns.add(fn);
    return () => void this.#fns.delete(fn);
  }
  fire(): void {
    if (this.cancelled) return;
    this.cancelled = true;
    const fns = [...this.#fns];
    this.#fns.clear();
    for (const fn of fns) fn();
  }
}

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
 * and report what happened. It stops at the first chunk, error, the deadline or `cancel`. The
 * encoder is closed before this resolves, whatever happened.
 *
 *   error     the encoder's error callback ran, or `configure` threw, or a call threw on an encoder
 *             that had closed itself;
 *   empty     `flush` completed (resolved or rejected) with no chunk and no error callback;
 *   harness   the encoder could not be constructed, the test picture could not be made, or a call
 *             threw on an encoder that was still configured. This says nothing about the codec.
 */
export function probeEncode<C extends { width: number; height: number; framerate?: number }, F extends { close(): void }>(
  deps: ProbeDeps<C, F>,
  config: C,
  limits: { promptMs: number; deadlineMs: number } = { promptMs: PROMPT_MS, deadlineMs: PROBE_DEADLINE_MS },
  cancel?: Cancel,
): Promise<ProbeOutcome> {
  return new Promise((resolve) => {
    let done = false;
    let flushing = false;
    let step: unknown;
    let encoder: ProbeEncoder<C, F> | undefined;
    let uncancel = () => {};
    const finish = (outcome: ProbeOutcome) => {
      if (done) return;
      done = true;
      if (step !== undefined) deps.timers.clear(step);
      deps.timers.clear(deadline);
      uncancel();
      try {
        if (encoder && encoder.state !== "closed") encoder.close();
      } catch {
        // A throwing close leaves nothing more to release.
      }
      resolve(outcome);
    };
    // One timer for the whole probe, set first: no later step can extend it.
    const deadline = deps.timers.set(() => finish("timeout"), Math.max(0, limits.deadlineMs));
    uncancel = cancel?.on(() => finish("cancelled")) ?? uncancel;
    if (done) return;
    const closed = (live: ProbeEncoder<C, F>) => live.state === "closed";
    const gap = Math.min(PROBE_FRAME_GAP_MS, 1000 / (config.framerate ?? 30));
    const micros = 1_000_000 / (config.framerate ?? 30);
    let fed = 0;
    const flush = (live: ProbeEncoder<C, F>) => {
      step = undefined;
      flushing = true;
      // Chunks are delivered before flush settles, so a flush that settles first means none came.
      let flushed: Promise<void>;
      try {
        flushed = live.flush();
      } catch {
        return finish(closed(live) ? "error" : "harness");
      }
      flushed.then(
        () => finish("empty"),
        () => finish("empty"),
      );
    };
    const feed = (live: ProbeEncoder<C, F>) => {
      step = undefined;
      let frame: F;
      try {
        frame = deps.frame(config.width, config.height, Math.round(fed * micros));
      } catch {
        return finish("harness");
      }
      try {
        live.encode(frame, { keyFrame: fed === 0 });
      } catch {
        return finish(closed(live) ? "error" : "harness");
      } finally {
        try {
          frame.close();
        } catch {
          // Nothing more to release.
        }
      }
      fed += 1;
      if (done) return;
      if (fed < PROBE_FRAMES) step = deps.timers.set(() => feed(live), gap);
      else step = deps.timers.set(() => flush(live), Math.max(0, limits.promptMs - (PROBE_FRAMES - 1) * gap));
    };
    try {
      encoder = deps.encoder({ output: () => finish(flushing ? "delayed" : "prompt"), error: () => finish("error") });
    } catch {
      return finish("harness");
    }
    try {
      encoder.configure(config);
    } catch {
      return finish("error");
    }
    feed(encoder);
  });
}

/** Why a candidate was refused. `native`: the browser said no. `buffers`: step 3 above. */
export type Refusal = "native" | "no_output" | "buffers";
/**
 * What a refusal rests on.
 *   native   the browser's own `isConfigSupported` answered `supported: false` for the candidate in
 *            both latency modes. The only evidence for `video_codec_unsupported`.
 *   encoder  in every mode the browser said it supports, the encoder itself reported an error.
 *   none     anything else: an empty flush, a probe that was not judged, an unclear answer, or a
 *            candidate passed over for Baseline.
 */
export type Evidence = "native" | "encoder" | "none";

/** One answer the gate gave to one of Hang's H.264 capability probes. Finite fields only: safe to log. */
export interface GateDecision {
  /** Order in which the questions were asked, gate-wide. */
  seq: number;
  probe: HangProbe;
  /** The mode an encoder of this shape will be configured with, or undefined when not accepted. */
  accepted: LatencyMode | undefined;
  /** A chunk was seen in that mode. False: no claim was made and the browser's own answer stands. */
  verified: boolean;
  refusal?: Refusal;
  /** The browser's own strict answers; absent when not asked or not a boolean. */
  nativeRealtime?: boolean;
  nativeQuality?: boolean;
  realtime?: ProbeOutcome;
  quality?: ProbeOutcome;
  evidence: Evidence;
}

type Support = { supported?: boolean; config?: unknown };
/** A Hang probe with only its latency mode changed. */
export type QualityProbe = Omit<HangProbe, "latencyMode"> & { latencyMode: "quality" };

export interface GateDeps<F extends { close(): void }> extends ProbeDeps<HangProbe | QualityProbe, F> {
  /** The browser's own `VideoEncoder.isConfigSupported`. */
  isConfigSupported(config: unknown): Promise<Support>;
  /** A clock in milliseconds that never goes back. */
  now(): number;
  /** Told when `effective` left a config alone because measured sizes disagree about its mode. */
  ambiguous?(config: { codec: string; hardwareAcceleration: string; width: number; height: number }): void;
}

/** A diagnosis for one publishing attempt. */
export type Verdict = "supported" | "unsupported" | "encoder_error" | "inconclusive";
/** One publisher's use of the encoder, from before its encoder is constructed until it is released. */
export interface GateAttempt {
  /**
   * `supported`      a candidate was accepted.
   * `unsupported`    Hang's exact probes covered at least every candidate of its software pass, and
   *                  for each the browser itself answered `supported: false` in both latency modes.
   * `encoder_error`  the same coverage, each refused on `native` or `encoder` evidence, at least one
   *                  of them by the encoder.
   * `inconclusive`   anything else by the bound, and always when the answers cannot be shown to be
   *                  this attempt's: another attempt was alive, or more than one size was asked.
   */
  verdict(boundMs?: number): Promise<Verdict>;
  /** The publisher is gone. Idempotent. */
  end(): void;
}

interface Measured {
  /** 0 realtime, 1 quality prompt, 2 quality delayed, 3 refused, 4 no claim. */
  tier: 0 | 1 | 2 | 3 | 4;
  /** The browser's pending answer to Hang's own question, returned when it did not arrive in time. */
  asked: Promise<Support>;
  support?: Support;
  nativeRealtime?: boolean;
  nativeQuality?: boolean;
  realtime?: ProbeOutcome;
  quality?: ProbeOutcome;
}
interface Selection {
  deadline: number;
  cache: Map<string, Promise<Measured>>;
  cancel: Cancel;
  running: number;
  idleSince: number;
}
interface Attempt {
  since: number;
  shared: boolean;
  ended: boolean;
  decisions: GateDecision[];
  wait?: Promise<Verdict>;
  settle?: (v: Verdict) => void;
}
interface Mode {
  codec: string;
  hw: string;
  width: number;
  height: number;
  mode: LatencyMode;
}

const strict = (v: unknown): boolean | undefined => (v === true ? true : v === false ? false : undefined);
const shapeKey = (c: { codec: string; hardwareAcceleration?: string; width: number; height: number }) => `${c.codec}/${c.hardwareAcceleration ?? ""}/${c.width}x${c.height}`;
/** What one mode of a refused candidate rests on. */
const modeEvidence = (native: boolean | undefined, outcome: ProbeOutcome | undefined): Evidence => (native === false ? "native" : outcome === "error" ? "encoder" : "none");

export class EncoderGate<F extends { close(): void }> {
  readonly #deps: GateDeps<F>;
  readonly #limits: { promptMs: number; deadlineMs: number; budgetMs: number; idleMs: number };
  /** The latency mode each measured shape encoded under, oldest first. */
  readonly #modes = new Map<string, Mode>();
  readonly #listeners = new Set<(d: GateDecision) => void>();
  readonly #attempts = new Set<Attempt>();
  #seq = 0;
  #selection: Selection | undefined;
  /** An attempt began since the current selection was opened: the next question opens a new one. */
  #fresh = false;

  constructor(deps: GateDeps<F>, limits: Partial<{ promptMs: number; deadlineMs: number; budgetMs: number; idleMs: number }> = {}) {
    this.#deps = deps;
    this.#limits = { promptMs: PROMPT_MS, deadlineMs: PROBE_DEADLINE_MS, budgetMs: SELECTION_BUDGET_MS, idleMs: SELECTION_IDLE_MS, ...limits };
  }

  /** Every answer to an H.264 capability probe, as it is given. Returns a disposer. */
  onDecision(fn: (d: GateDecision) => void): () => void {
    this.#listeners.add(fn);
    return () => void this.#listeners.delete(fn);
  }

  // ---------- time ----------

  /** The selection a question asked now belongs to. */
  #current(): Selection {
    const now = this.#deps.now();
    const s = this.#selection;
    if (s && !this.#fresh && !s.cancel.cancelled && (s.running > 0 || now - s.idleSince <= this.#limits.idleMs)) return s;
    this.#fresh = false;
    return (this.#selection = { deadline: now + this.#limits.budgetMs, cache: new Map(), cancel: new Cancel(), running: 0, idleSince: now });
  }

  /** `p`, or undefined once the selection's budget is spent or it is cancelled. A rejection is passed on. */
  #within<T>(p: Promise<T>, sel: Selection): Promise<T | undefined> {
    const left = sel.deadline - this.#deps.now();
    if (left <= 0 || sel.cancel.cancelled) {
      p.catch(() => {});
      return Promise.resolve(undefined);
    }
    return new Promise((resolve, reject) => {
      const stop = () => {
        this.#deps.timers.clear(timer);
        off();
      };
      const timer = this.#deps.timers.set(() => {
        off();
        resolve(undefined);
      }, left);
      const off = sel.cancel.on(() => {
        this.#deps.timers.clear(timer);
        resolve(undefined);
      });
      p.then(
        (v) => {
          stop();
          resolve(v);
        },
        (e) => {
          stop();
          reject(e);
        },
      );
    });
  }

  #probe(config: HangProbe | QualityProbe, sel: Selection): Promise<ProbeOutcome> {
    if (sel.cancel.cancelled) return Promise.resolve("cancelled");
    const left = sel.deadline - this.#deps.now();
    if (left <= 0) return Promise.resolve("timeout");
    return probeEncode(this.#deps, config, { promptMs: this.#limits.promptMs, deadlineMs: Math.min(this.#limits.deadlineMs, left) }, sel.cancel);
  }

  // ---------- measuring one candidate ----------

  /** Measured once per selection: the Baseline comparison and Hang's own Baseline question share it. */
  #measured(probe: HangProbe, sel: Selection): Promise<Measured> {
    const key = JSON.stringify(probe);
    let m = sel.cache.get(key);
    if (!m) {
      sel.running += 1;
      m = this.#measure(probe, sel).finally(() => {
        sel.running -= 1;
        sel.idleSince = this.#deps.now();
      });
      sel.cache.set(key, m);
    }
    return m;
  }

  async #measure(probe: HangProbe, sel: Selection): Promise<Measured> {
    const asked = this.#deps.isConfigSupported(probe);
    // A rejection here is the browser's own answer to Hang's question and reaches Hang unchanged.
    const support = await this.#within(asked, sel);
    if (support === undefined) return { tier: 4, asked };
    const nativeRealtime = strict(support.supported);
    const base = { asked, support, nativeRealtime };
    if (nativeRealtime === undefined) return { ...base, tier: 4 };
    const quality: QualityProbe = { ...probe, latencyMode: "quality" };
    const askQuality = async () => strict((await this.#within(this.#deps.isConfigSupported(quality).catch((): Support => ({})), sel))?.supported);
    if (!nativeRealtime) {
      // The browser refuses realtime outright. Quality is asked too, so a refusal covers both modes.
      const nativeQuality = await askQuality();
      if (nativeQuality !== true) return { ...base, nativeQuality, tier: 3 };
      const q = await this.#probe(quality, sel);
      return { ...base, nativeQuality, quality: q, tier: q === "prompt" ? 1 : q === "delayed" ? 2 : 3 };
    }
    const r = await this.#probe(probe, sel);
    if (gaveChunk(r)) return { ...base, realtime: r, tier: 0 };
    const nativeQuality = await askQuality();
    const q = nativeQuality === true ? await this.#probe(quality, sel) : undefined;
    if (gaveChunk(q)) {
      // A realtime probe that only ran out of time may have met a cold encoder: ask once more.
      if (r === "timeout") {
        const again = await this.#probe(probe, sel);
        if (gaveChunk(again)) return { ...base, nativeQuality, realtime: again, quality: q, tier: 0 };
      }
      return { ...base, nativeQuality, realtime: r, quality: q, tier: q === "prompt" ? 1 : 2 };
    }
    // Realtime ran and gave nothing: refused. Realtime not judged and quality no help: no claim.
    return { ...base, nativeQuality, realtime: r, quality: q, tier: failed(r) ? 3 : 4 };
  }

  // ---------- the two members the page's VideoEncoder takes from here ----------

  /**
   * What `VideoEncoder.isConfigSupported` resolves to.
   *   * Hang's capability probe for an avc1 candidate: answered as described at the top, with the
   *     browser's own normalized `config` in the answer.
   *   * Hang's quantizer question (the same probe with `bitrateMode: "quantizer"`): the browser's
   *     answer under the mode found for that shape, with the browser's normalized copy of the
   *     config that was asked.
   *   * anything else: the browser's own promise, untouched.
   */
  isConfigSupported<C>(config: C): Promise<Support> {
    const c = config as { bitrateMode?: unknown } | null;
    if (typeof c === "object" && c !== null && c.bitrateMode === "quantizer" && isHangProbe({ ...c, bitrateMode: "constant" })) {
      const effective = this.effective(config);
      if (effective === config) return this.#deps.isConfigSupported(config);
      return Promise.all([this.#deps.isConfigSupported(config), this.#deps.isConfigSupported(effective)]).then(([asked, under]) => ({ ...asked, supported: under?.supported }));
    }
    if (!isHangProbe(config)) return this.#deps.isConfigSupported(config);
    return this.#answer(config);
  }

  async #answer(probe: HangProbe): Promise<Support> {
    const seq = ++this.#seq;
    const sel = this.#current();
    const m = await this.#measured(probe, sel);
    let refusal: Refusal | undefined;
    if (m.tier === 3) refusal = m.nativeRealtime === false && m.nativeQuality !== true ? "native" : "no_output";
    if (m.tier === 2 && probe.codec !== BASELINE) {
      // A rejection here is not this candidate's: it only means Baseline is no better.
      const baseline = await this.#measured({ ...probe, codec: BASELINE }, sel).catch(() => undefined);
      if (baseline && baseline.tier < 2) refusal = "buffers";
    }
    const verified = !refusal && m.tier < 3;
    let accepted: LatencyMode | undefined;
    if (verified) accepted = m.tier === 0 ? "realtime" : "quality";
    else if (m.tier === 4 && m.nativeRealtime === true) accepted = this.#lookup(probe) ?? "realtime";
    if (verified) this.#remember(probe, accepted!);
    else if (refusal) this.#modes.delete(shapeKey(probe));
    const a = modeEvidence(m.nativeRealtime, m.realtime);
    const b = modeEvidence(m.nativeQuality, m.quality);
    const decision: GateDecision = {
      seq,
      probe,
      accepted,
      verified,
      ...(refusal ? { refusal } : {}),
      ...(m.nativeRealtime !== undefined ? { nativeRealtime: m.nativeRealtime } : {}),
      ...(m.nativeQuality !== undefined ? { nativeQuality: m.nativeQuality } : {}),
      ...(m.realtime ? { realtime: m.realtime } : {}),
      ...(m.quality ? { quality: m.quality } : {}),
      evidence: m.tier !== 3 || a === "none" || b === "none" ? "none" : a === "native" && b === "native" ? "native" : "encoder",
    };
    for (const at of this.#attempts) {
      if (seq <= at.since) continue;
      at.decisions.push(decision);
      this.#judge(at);
    }
    for (const l of [...this.#listeners]) l(decision);
    // No claim: what the browser said, or is still to say, as without the gate.
    if (m.tier === 4) return m.support ?? m.asked;
    return { ...m.support, supported: accepted !== undefined };
  }

  /** The config an encoder must really be configured with: Hang's, under the mode that encoded. */
  effective<C>(config: C): C {
    const c = config as Partial<HangProbe> | null;
    if (typeof c !== "object" || c === null || typeof c.codec !== "string" || !c.codec.startsWith("avc1") || c.latencyMode !== "realtime") return config;
    if (!Number.isFinite(c.width) || !Number.isFinite(c.height)) return config;
    return this.#lookup(c as HangProbe) === "quality" ? ({ ...config, latencyMode: "quality" } as C) : config;
  }

  #remember(probe: HangProbe, mode: LatencyMode): void {
    const key = shapeKey(probe);
    this.#modes.delete(key);
    this.#modes.set(key, { codec: probe.codec, hw: probe.hardwareAcceleration, width: probe.width, height: probe.height, mode });
    while (this.#modes.size > MODE_ENTRIES) this.#modes.delete(this.#modes.keys().next().value!);
  }

  /** The mode measured for this shape, or for the shapes a smaller config can have been derived from. */
  #lookup(c: { codec: string; hardwareAcceleration?: string; width: number; height: number }): LatencyMode | undefined {
    const exact = this.#modes.get(shapeKey(c));
    if (exact) return exact.mode;
    const hw = c.hardwareAcceleration ?? "";
    const modes = new Set<LatencyMode>();
    for (const e of this.#modes.values()) if (e.codec === c.codec && e.hw === hw && e.width >= c.width && e.height >= c.height) modes.add(e.mode);
    if (modes.size === 1) return [...modes][0];
    if (modes.size > 1) this.#deps.ambiguous?.({ codec: c.codec, hardwareAcceleration: hw, width: c.width, height: c.height });
    return undefined;
  }

  // ---------- one publishing attempt ----------

  /**
   * Call before the publisher's encoder is constructed, and `end()` when it is released. Questions
   * asked from now on are this attempt's, as long as no other attempt is alive at any time.
   */
  begin(): GateAttempt {
    const at: Attempt = { since: this.#seq, shared: this.#attempts.size > 0, ended: false, decisions: [] };
    for (const other of this.#attempts) other.shared = true;
    this.#attempts.add(at);
    // With no other attempt alive, every probe still running was asked by an encoder that is gone.
    if (this.#attempts.size === 1) this.#selection?.cancel.fire();
    this.#fresh = true;
    return {
      verdict: (boundMs = VERDICT_BOUND_MS) => {
        if (at.ended) return Promise.resolve("inconclusive");
        at.wait ??= new Promise<Verdict>((resolve) => {
          const timer = this.#deps.timers.set(() => at.settle?.("inconclusive"), boundMs);
          at.settle = (v) => {
            at.settle = undefined;
            this.#deps.timers.clear(timer);
            resolve(v);
          };
        });
        this.#judge(at);
        return at.wait;
      },
      end: () => {
        if (at.ended) return;
        at.ended = true;
        this.#attempts.delete(at);
        at.settle?.("inconclusive");
        if (this.#attempts.size === 0) this.#selection?.cancel.fire();
      },
    };
  }

  #judge(at: Attempt): void {
    if (!at.settle) return;
    // Harmless when it is another attempt's: the session acts on a refusal only.
    if (at.decisions.some((d) => d.accepted)) return at.settle("supported");
    if (at.shared) return;
    const sizes = new Set(at.decisions.map((d) => `${d.probe.width}x${d.probe.height}@${d.probe.framerate}`));
    if (sizes.size !== 1) return;
    const n = at.decisions.length;
    // classifyH264 hands back copies of the probes, so answers are found by content. A probe asked
    // twice keeps its latest answer.
    const latest = new Map(at.decisions.map((d) => [JSON.stringify(d.probe), d.evidence] as const));
    const probes = at.decisions.map((d) => d.probe);
    const refusedOn = (ok: (e: Evidence) => boolean) => classifyH264(async (p) => (ok(latest.get(JSON.stringify(p)) ?? "none") ? { supported: false } : {}), probes);
    void Promise.all([refusedOn((e) => e === "native"), refusedOn((e) => e !== "none")]).then(([native, either]) => {
      // Anything that arrived meanwhile is judged by its own call.
      if (!at.settle || at.shared || at.decisions.length !== n) return;
      if (native === "unsupported") at.settle("unsupported");
      else if (either === "unsupported") at.settle("encoder_error");
    });
  }
}
