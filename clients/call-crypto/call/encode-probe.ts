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
// What is remembered, and for whom (review of the repair, 2026-12-27, P1):
//   * the latency mode belongs to the probe that was measured and to the configs Hang derives from
//     that probe, and to nothing else. Hang makes one `avc` object per candidate and every config
//     it derives is a shallow copy (pinned publish/src/video/encoder.ts: the quantizer question,
//     both of its own probes, the live config, a new bitrate, a resize), so that object is the
//     key. A config is changed only when it carries the measured probe's own `avc` object, has its
//     codec and hardware preference and is no larger. No other publisher's question, whatever its
//     size, frame rate or outcome, can change or remove it. A config made any other way is
//     configured as it was given;
//   * a diagnosis belongs to one publishing attempt (`begin`). It is given only from questions
//     asked while that attempt was the only one alive, all of one size, and never once a question
//     was asked while another attempt was alive too (it may have been this attempt's).
//
// Time: one budget covers a run of questions with no pause longer than SELECTION_IDLE_MS, the
// Baseline comparison included; a later question starts a new run with a new budget. Identical
// questions inside a run are measured once. The browser's own answer to Hang's question is waited
// for until the budget ends, and for SUPPORT_GRACE_MS when the budget is already spent; with no
// answer by then the candidate is refused as `no_answer`, which is no evidence about the codec.
// When the last publishing attempt ends, every probe still running is stopped, whichever run
// started it.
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
/**
 * How long the browser's own answer to one question is waited for once the budget is spent. Six
 * candidates past the budget add at most 1.5 s, which still ends before the page's 10 s bound.
 */
export const SUPPORT_GRACE_MS = 250;
/** How long `verdict` waits for Hang's probes before it answers `inconclusive`. */
export const VERDICT_BOUND_MS = 15_000;
/** The one H.264 candidate whose encoders hold no frames back in quality mode. */
export const BASELINE = "avc1.42E01E";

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

/**
 * Why a candidate was refused. `native`: the browser said no. `buffers`: step 3 above.
 * `no_answer`: the browser did not answer Hang's question in the time there was.
 */
export type Refusal = "native" | "no_output" | "buffers" | "no_answer";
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
   *                  this attempt's: a question was asked while another attempt was alive too, or
   *                  more than one size was asked.
   */
  verdict(boundMs?: number): Promise<Verdict>;
  /** The publisher is gone. Idempotent. */
  end(): void;
}

interface Measured {
  /** 0 realtime, 1 quality prompt, 2 quality delayed, 3 refused, 4 no claim, 5 the browser did not answer. */
  tier: 0 | 1 | 2 | 3 | 4 | 5;
  /** The browser's own answer to Hang's question. Absent only in tier 5. Never handed out: see `fresh`. */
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
  /** A question was asked while another attempt was alive: it may be this one's, with an answer nobody can assign. */
  unknown: boolean;
  ended: boolean;
  decisions: GateDecision[];
  wait?: Promise<Verdict>;
  settle?: (v: Verdict) => void;
}
/** What was measured for one probe, kept under that probe's own `avc` object. */
interface Mode {
  codec: string;
  hw: string;
  width: number;
  height: number;
  mode: LatencyMode;
}

/** A copy that shares nothing with `v`: plain objects and arrays all the way down. */
const fresh = <T>(v: T): T => {
  if (Array.isArray(v)) return v.map(fresh) as T;
  if (typeof v !== "object" || v === null) return v;
  const proto = Object.getPrototypeOf(v);
  if (proto !== Object.prototype && proto !== null) return v;
  return Object.fromEntries(Object.entries(v).map(([k, x]) => [k, fresh(x)])) as T;
};

const strict = (v: unknown): boolean | undefined => (v === true ? true : v === false ? false : undefined);
/** What one mode of a refused candidate rests on. */
const modeEvidence = (native: boolean | undefined, outcome: ProbeOutcome | undefined): Evidence => (native === false ? "native" : outcome === "error" ? "encoder" : "none");

export class EncoderGate<F extends { close(): void }> {
  readonly #deps: GateDeps<F>;
  readonly #limits: { promptMs: number; deadlineMs: number; budgetMs: number; idleMs: number; graceMs: number };
  /** The latency mode a verified probe encoded under, by the probe's own `avc` object. */
  readonly #modes = new WeakMap<object, Mode>();
  readonly #listeners = new Set<(d: GateDecision) => void>();
  readonly #attempts = new Set<Attempt>();
  #seq = 0;
  #selection: Selection | undefined;
  /** Every selection that may still have a probe or a wait running, the current one included. */
  readonly #open = new Set<Selection>();
  /** An attempt began since the current selection was opened: the next question opens a new one. */
  #fresh = false;

  constructor(deps: GateDeps<F>, limits: Partial<{ promptMs: number; deadlineMs: number; budgetMs: number; idleMs: number; graceMs: number }> = {}) {
    this.#deps = deps;
    this.#limits = { promptMs: PROMPT_MS, deadlineMs: PROBE_DEADLINE_MS, budgetMs: SELECTION_BUDGET_MS, idleMs: SELECTION_IDLE_MS, graceMs: SUPPORT_GRACE_MS, ...limits };
  }

  /** Every answer to an H.264 capability probe, as it is given. Returns a disposer. */
  onDecision(fn: (d: GateDecision) => void): () => void {
    this.#listeners.add(fn);
    return () => void this.#listeners.delete(fn);
  }

  /** Diagnostics for tests: selections that may still have work running, the current one included. */
  get selections(): number {
    return this.#open.size;
  }

  // ---------- time ----------

  /** The selection a question asked now belongs to. */
  #current(): Selection {
    const now = this.#deps.now();
    const s = this.#selection;
    if (s && !this.#fresh && !s.cancel.cancelled && (s.running > 0 || now - s.idleSince <= this.#limits.idleMs)) return s;
    this.#fresh = false;
    // The one it replaces stays in `#open` while it has work running, so it can still be stopped.
    if (s && s.running === 0) this.#open.delete(s);
    const next: Selection = { deadline: now + this.#limits.budgetMs, cache: new Map(), cancel: new Cancel(), running: 0, idleSince: now };
    this.#open.add(next);
    return (this.#selection = next);
  }

  /** Stop every probe and wait still running, whichever selection started it. */
  #stopAll(): void {
    for (const s of [...this.#open]) s.cancel.fire();
    this.#open.clear();
  }

  /**
   * `p`, or undefined once the selection's budget is spent or it is cancelled. `graceMs` is waited
   * even when the budget is spent. A rejection is passed on.
   */
  #within<T>(p: Promise<T>, sel: Selection, graceMs = 0): Promise<T | undefined> {
    const left = Math.max(sel.deadline - this.#deps.now(), graceMs);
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
        if (sel.running === 0 && sel !== this.#selection) this.#open.delete(sel);
      });
      sel.cache.set(key, m);
    }
    return m;
  }

  async #measure(probe: HangProbe, sel: Selection): Promise<Measured> {
    // A rejection here is the browser's own answer to Hang's question and reaches Hang unchanged.
    const support = await this.#within(this.#deps.isConfigSupported(probe), sel, this.#limits.graceMs);
    if (support === undefined) return { tier: 5 };
    const nativeRealtime = strict(support.supported);
    const base = { support, nativeRealtime };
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
   *   * Hang's capability probe for an avc1 candidate (exactly its members, nothing more): answered
   *     as described at the top, with a copy of the browser's own normalized `config`.
   *   * Hang's quantizer question (the same probe with `bitrateMode: "quantizer"`), when the probe it
   *     comes from encoded under quality mode: the browser's answer for quality mode, with the
   *     browser's normalized copy of the config that was asked. Both are waited for as long as the
   *     support answer above; with no answer by then it is `supported: false`, which Hang reads as
   *     "no quantizer mode" and goes on in constant bitrate.
   *   * anything else: the browser's own promise, untouched.
   */
  isConfigSupported<C>(config: C): Promise<Support> {
    const c = config as { bitrateMode?: unknown } | null;
    if (typeof c === "object" && c !== null && c.bitrateMode === "quantizer" && isHangProbe({ ...c, bitrateMode: "constant" })) {
      const effective = this.effective(config);
      if (effective === config) return this.#deps.isConfigSupported(config);
      const sel = this.#selection;
      const both = Promise.all([this.#deps.isConfigSupported(config), this.#deps.isConfigSupported(effective)]);
      const wait = Math.max(sel ? sel.deadline - this.#deps.now() : 0, this.#limits.graceMs);
      return this.#timed(both, wait).then((r) => (r ? { ...r[0], supported: r[1]?.supported } : { supported: false, config: fresh(config) }));
    }
    if (!isHangProbe(config)) return this.#deps.isConfigSupported(config);
    return this.#answer(config);
  }

  /** `p`, or undefined after `ms`. A rejection is passed on. */
  #timed<T>(p: Promise<T>, ms: number): Promise<T | undefined> {
    return new Promise((resolve, reject) => {
      const timer = this.#deps.timers.set(() => resolve(undefined), ms);
      p.then(
        (v) => {
          this.#deps.timers.clear(timer);
          resolve(v);
        },
        (e) => {
          this.#deps.timers.clear(timer);
          reject(e);
        },
      );
    });
  }

  async #answer(probe: HangProbe): Promise<Support> {
    const seq = ++this.#seq;
    // Whose question this is can be told only while one attempt is alive. With more, it may be any
    // of theirs: none of them can be given a diagnosis from here on.
    const asker = this.#attempts.size === 1 ? [...this.#attempts][0] : undefined;
    if (this.#attempts.size > 1) for (const at of this.#attempts) at.unknown = true;
    const sel = this.#current();
    const m = await this.#measured(probe, sel);
    let refusal: Refusal | undefined;
    if (m.tier === 5) refusal = "no_answer";
    if (m.tier === 3) refusal = m.nativeRealtime === false && m.nativeQuality !== true ? "native" : "no_output";
    if (m.tier === 2 && probe.codec !== BASELINE) {
      // A rejection here is not this candidate's: it only means Baseline is no better.
      const baseline = await this.#measured({ ...probe, codec: BASELINE }, sel).catch(() => undefined);
      if (baseline && baseline.tier < 2) refusal = "buffers";
    }
    // A selection stopped meanwhile was asked by an encoder that is gone, and its comparison did
    // not run: nothing it found is kept.
    const verified = !refusal && m.tier < 3 && !sel.cancel.cancelled;
    let accepted: LatencyMode | undefined;
    if (verified) accepted = m.tier === 0 ? "realtime" : "quality";
    // No claim: the browser's own yes stands, and the encoder is configured as Hang asks.
    else if (!refusal && m.nativeRealtime === true) accepted = "realtime";
    if (verified) this.#modes.set(probe.avc, { codec: probe.codec, hw: probe.hardwareAcceleration, width: probe.width, height: probe.height, mode: accepted! });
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
    // An asker that has ended meanwhile has no verdict left to settle.
    if (asker) {
      asker.decisions.push(decision);
      this.#judge(asker);
    }
    for (const l of [...this.#listeners]) l(decision);
    if (m.support === undefined) return { supported: false, config: fresh(probe) };
    // Each caller gets its own copy: two identical questions share the measurement, not the object.
    const support = fresh(m.support);
    // No claim: what the browser said, as without the gate.
    if (!verified && !refusal) return support;
    return { ...support, supported: accepted !== undefined };
  }

  /**
   * The config an encoder must really be configured with: Hang's, under the mode its probe encoded
   * under. Only a config that carries a verified probe's own `avc` object, with that probe's codec
   * and hardware preference and no larger than it, is changed; any other is returned as it is.
   */
  effective<C>(config: C): C {
    const c = config as Partial<HangProbe> | null;
    if (typeof c !== "object" || c === null || c.latencyMode !== "realtime" || typeof c.avc !== "object" || c.avc === null) return config;
    const m = this.#modes.get(c.avc);
    if (m?.mode !== "quality" || c.codec !== m.codec || c.hardwareAcceleration !== m.hw) return config;
    if (!(Number(c.width) <= m.width && Number(c.height) <= m.height)) return config;
    return { ...config, latencyMode: "quality" } as C;
  }

  // ---------- one publishing attempt ----------

  /**
   * Call before the publisher's encoder is constructed, and `end()` when it is released. A question
   * asked while this is the only attempt alive is this attempt's.
   */
  begin(): GateAttempt {
    const at: Attempt = { unknown: false, ended: false, decisions: [] };
    this.#attempts.add(at);
    // With no other attempt alive, every probe still running was asked by an encoder that is gone.
    if (this.#attempts.size === 1) this.#stopAll();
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
        if (this.#attempts.size === 0) this.#stopAll();
      },
    };
  }

  #judge(at: Attempt): void {
    if (!at.settle) return;
    if (at.decisions.some((d) => d.accepted)) return at.settle("supported");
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
      if (!at.settle || at.unknown || at.decisions.length !== n) return;
      if (native === "unsupported") at.settle("unsupported");
      else if (either === "unsupported") at.settle("encoder_error");
    });
  }
}
