// SPDX-License-Identifier: AGPL-3.0-or-later
// The real-encode H.264 gate (mjolnir-rurh.5.2) against a model encoder. Transport-free; node --test and bun.
// The model's behaviours are the ones measured in real browsers on 2026-12-26/27:
//   Firefox 161.0.1, macOS: every avc1 realtime config answers supported:true, then EncodingError;
//     quality works, High and Main only put a chunk out after 15 frames or a flush, Baseline at once.
//   Brave 159: realtime puts chunks out with no flush.
import { test } from "node:test";
import assert from "node:assert/strict";
import { HANG_AVC1_CANDIDATES, type HangProbe } from "./codec-policy.ts";
import { BASELINE, Cancel, EncoderGate, PROBE_DEADLINE_MS, PROBE_FRAME_GAP_MS, PROBE_FRAMES, PROMPT_MS, SELECTION_BUDGET_MS, SELECTION_IDLE_MS, SUPPORT_GRACE_MS, VERDICT_BOUND_MS, probeEncode, type GateDecision, type ProbeEncoder } from "./encode-probe.ts";

type Config = { codec: string; width: number; height: number; framerate?: number; latencyMode?: string; hardwareAcceleration?: string; bitrateMode?: string; avc?: { format: string } };
/** What a model encoder does with a config. */
type Behaviour = "prompt" | "holds_one" | "delayed" | "error" | "silent" | "empty_flush" | "flush_rejects" | "configure_throws" | "encode_throws";

function clock() {
  let id = 0;
  let now = 0;
  const pending = new Map<number, { fn: () => void; at: number }>();
  return {
    timers: {
      set(fn: () => void, ms: number) {
        pending.set(++id, { fn, at: now + ms });
        return id;
      },
      clear(h: unknown) {
        pending.delete(h as number);
      },
    },
    get now() {
      return now;
    },
    get pending() {
      return pending.size;
    },
    /** Let time pass with nothing due. */
    advance(ms: number) {
      now += ms;
    },
    /** Fire the earliest timer, moving the clock to it. */
    next() {
      const first = [...pending].sort((a, b) => a[1].at - b[1].at)[0];
      if (!first) return false;
      pending.delete(first[0]);
      now = first[1].at;
      first[1].fn();
      return true;
    },
  };
}
type Clock = ReturnType<typeof clock>;

/** Await `p`, firing model timers whenever nothing else is left to run. */
async function drive<T>(c: Clock, p: Promise<T>): Promise<T> {
  let done = false;
  const settled = p.then(
    () => void (done = true),
    () => void (done = true),
  );
  while (!done) {
    await new Promise((r) => setImmediate(r));
    if (!done && !c.next()) throw new Error("stuck: nothing pending and the promise has not settled");
  }
  await settled;
  return p;
}

function model(behave: (c: Config) => Behaviour) {
  const log = { configured: [] as Config[], frames: 0, framesClosed: 0, keyFrames: [] as boolean[], closed: 0, open: 0, nativeAsked: [] as Config[] };
  const knobs = { frameThrows: false, constructorThrows: false };
  const encoder = (init: { output(): void; error(): void }): ProbeEncoder<Config, { close(): void }> => {
    if (knobs.constructorThrows) throw new TypeError("bad init");
    let state = "unconfigured";
    let mode: Behaviour = "silent";
    let fed = 0;
    log.open++;
    return {
      get state() {
        return state;
      },
      configure(c) {
        mode = behave(c);
        if (mode === "configure_throws") throw new Error("NotSupportedError");
        log.configured.push(c);
        state = "configured";
        if (mode === "error") queueMicrotask(() => state !== "closed" && init.error());
      },
      encode(_f, o) {
        if (mode === "encode_throws") throw new Error("TypeError");
        log.keyFrames.push(o.keyFrame);
        fed++;
        if (mode === "prompt" || (mode === "holds_one" && fed >= 2)) queueMicrotask(() => state !== "closed" && init.output());
      },
      flush() {
        if (mode === "delayed" || mode === "holds_one") return Promise.resolve().then(() => void (fed > 0 && state !== "closed" && init.output()));
        if (mode === "empty_flush") return Promise.resolve();
        if (mode === "flush_rejects" || mode === "error") return Promise.reject(new Error("EncodingError"));
        return new Promise(() => {});
      },
      close() {
        state = "closed";
        log.closed++;
        log.open--;
      },
    };
  };
  const frame = () => {
    if (knobs.frameThrows) throw new RangeError("Array buffer allocation failed");
    log.frames++;
    return { close: () => void log.framesClosed++ };
  };
  return { log, knobs, encoder, frame };
}

const probe = (codec: string, hardwareAcceleration: "prefer-hardware" | "prefer-software" = "prefer-software", width = 640, height = 480): HangProbe => ({
  codec,
  width,
  height,
  framerate: 30,
  bitrate: 1_500_000,
  bitrateMode: "constant",
  latencyMode: "realtime",
  hardwareAcceleration,
  avc: { format: "annexb" },
});
const [HIGH, MAIN] = HANG_AVC1_CANDIDATES;

type Native = { supported?: boolean } | Error | "never";
/** What a browser does to a config it is asked about: a copy with members it does not know left out. */
const normalized = (c: Config) => {
  if (typeof c !== "object" || c === null) return c;
  const { codec, width, height, framerate, latencyMode, hardwareAcceleration, bitrateMode, avc } = c;
  return { codec, width, height, framerate, latencyMode, hardwareAcceleration, bitrateMode, ...(avc ? { avc: { ...avc } } : {}) };
};

/** `p` within a few turns of the event loop and no model time, or a failure: never a wait without end. */
async function soon<T>(p: Promise<T>): Promise<T> {
  let done = false;
  void p.then(
    () => void (done = true),
    () => void (done = true),
  );
  for (let i = 0; i < 5 && !done; i++) await new Promise((r) => setImmediate(r));
  if (!done) throw new Error("not settled without time passing");
  return p;
}

function gate(behave: (c: Config) => Behaviour, native: (c: Config) => Native = () => ({ supported: true })) {
  const c = clock();
  const m = model(behave);
  const decisions: GateDecision[] = [];
  const answers: Promise<unknown>[] = [];
  const g = new EncoderGate({
    isConfigSupported: (config) => {
      m.log.nativeAsked.push(config as Config);
      const r = typeof config === "object" && config !== null ? native(config as Config) : { supported: false };
      const answer: Promise<{ supported?: boolean; config?: unknown }> =
        r === "never" ? new Promise(() => {}) : r instanceof Error ? Promise.reject(r) : Promise.resolve({ ...r, config: normalized(config as Config) });
      answers.push(answer);
      return answer;
    },
    encoder: m.encoder,
    frame: m.frame,
    timers: c.timers,
    now: () => c.now,
  });
  g.onDecision((d) => decisions.push(d));
  return { g, c, log: m.log, knobs: m.knobs, decisions, answers, ask: (p: unknown) => drive(c, g.isConfigSupported(p)) };
}
const firefox161 = (c: Config): Behaviour => (c.latencyMode === "realtime" ? "error" : c.codec === BASELINE ? "holds_one" : "delayed");
const realtimeFails = (c: Config): Behaviour => (c.latencyMode === "realtime" ? "error" : "prompt");

// ---------- one probe ----------
test("probe: a chunk with no flush is prompt, and the probe stops there; the frame and the encoder are closed", async () => {
  const c = clock();
  const m = model(() => "prompt");
  assert.equal(await drive(c, probeEncode({ ...m, timers: c.timers }, probe(HIGH), { promptMs: PROMPT_MS, deadlineMs: PROBE_DEADLINE_MS })), "prompt");
  assert.deepEqual([m.log.frames, m.log.framesClosed, m.log.keyFrames, m.log.closed, m.log.open], [1, 1, [true], 1, 0]);
  assert.deepEqual([c.pending, c.now], [0, 0], "no timer left behind; answered before any wait");
});

test("probe: frames are fed a frame interval apart, so an encoder that holds one frame is still prompt", async () => {
  const c = clock();
  const m = model(() => "holds_one");
  assert.equal(await drive(c, probeEncode({ ...m, timers: c.timers }, probe(HIGH))), "prompt");
  assert.deepEqual([m.log.keyFrames, m.log.framesClosed, c.pending, m.log.open], [[true, false], 2, 0, 0]);
  assert.ok(Math.abs(c.now - 1000 / 30) < 1e-9, "the second frame goes in one frame interval after the first");
  // A slow frame rate does not stretch the probe past the prompt wait.
  const slow = clock();
  const s = model(() => "holds_one");
  assert.equal(await drive(slow, probeEncode({ ...s, timers: slow.timers }, { ...probe(HIGH), framerate: 1 })), "prompt");
  assert.equal(slow.now, PROBE_FRAME_GAP_MS);
});

test("probe: a chunk that comes only with the flush is delayed, after the prompt wait", async () => {
  const c = clock();
  const m = model(() => "delayed");
  assert.equal(await drive(c, probeEncode({ ...m, timers: c.timers }, probe(HIGH))), "delayed");
  assert.deepEqual([c.now, c.pending, m.log.open, m.log.keyFrames], [PROMPT_MS, 0, 0, [true, false, false]]);
  assert.deepEqual([m.log.frames, m.log.framesClosed], [PROBE_FRAMES, PROBE_FRAMES]);
});

test("probe (finding 2): what the encoder said, an empty flush, and a test that could not run are three different outcomes", async () => {
  const run = async (b: Behaviour, knob?: "frameThrows" | "constructorThrows") => {
    const c = clock();
    const m = model(() => b);
    if (knob) m.knobs[knob] = true;
    const outcome = await drive(c, probeEncode({ ...m, timers: c.timers }, probe(HIGH)));
    assert.deepEqual([c.pending, m.log.open, m.log.frames - m.log.framesClosed], [0, 0, 0], `${b} ${knob ?? ""}: released`);
    return outcome;
  };
  // The encoder itself refused.
  assert.equal(await run("error"), "error");
  assert.equal(await run("configure_throws"), "error");
  // The encoder ran and a flush completed with nothing.
  assert.equal(await run("empty_flush"), "empty");
  assert.equal(await run("flush_rejects"), "empty");
  // The test could not be carried out: nothing is learned about the codec.
  assert.equal(await run("prompt", "frameThrows"), "harness", "the synthetic picture could not be allocated");
  assert.equal(await run("prompt", "constructorThrows"), "harness");
  assert.equal(await run("encode_throws"), "harness", "encode threw on an encoder that was still configured");
});

test("probe: no chunk, no error and a flush that never settles is timeout at the deadline, never sooner or later", async () => {
  const c = clock();
  const m = model(() => "silent");
  assert.equal(await drive(c, probeEncode({ ...m, timers: c.timers }, probe(HIGH))), "timeout");
  assert.deepEqual([c.now, c.pending, m.log.open], [PROBE_DEADLINE_MS, 0, 0]);
  // The deadline is one timer for the whole probe: a short one ends it before the flush is reached.
  const short = clock();
  const s = model(() => "silent");
  assert.equal(await drive(short, probeEncode({ ...s, timers: short.timers }, probe(HIGH), { promptMs: PROMPT_MS, deadlineMs: 50 })), "timeout");
  assert.deepEqual([short.now, short.pending, s.log.open], [50, 0, 0]);
});

test("probe (finding 6): cancelling stops it at once and closes the encoder; an already cancelled probe builds none", async () => {
  const c = clock();
  const m = model(() => "silent");
  const cancel = new Cancel();
  const p = probeEncode({ ...m, timers: c.timers }, probe(HIGH), undefined, cancel);
  c.next(); // the second frame
  assert.equal(m.log.open, 1);
  cancel.fire();
  assert.equal(await p, "cancelled");
  assert.deepEqual([c.pending, m.log.open, c.now < PROMPT_MS], [0, 0, true]);
  const again = model(() => "prompt");
  assert.equal(await probeEncode({ ...again, timers: c.timers }, probe(HIGH), undefined, cancel), "cancelled");
  assert.deepEqual([again.log.configured.length, c.pending], [0, 0]);
});

// ---------- the gate: order of fallback ----------
test("gate: realtime output is accepted as realtime; quality is never tried and the config is unchanged", async () => {
  const t = gate(() => "prompt");
  const p = probe(HIGH, "prefer-hardware");
  assert.equal((await t.ask(p)).supported, true);
  assert.deepEqual(t.log.configured.map((c) => c.latencyMode), ["realtime"]);
  assert.deepEqual(t.decisions.map((d) => [d.accepted, d.verified, d.realtime, d.quality, d.refusal]), [["realtime", true, "prompt", undefined, undefined]]);
  assert.equal(t.g.effective(p), p, "the same object: nothing rewritten");
});

test("gate: a slow first realtime chunk (hardware cold start) still accepts realtime", async () => {
  const t = gate((c) => (c.latencyMode === "realtime" ? "delayed" : "prompt"));
  assert.equal((await t.ask(probe(HIGH))).supported, true);
  assert.equal(t.decisions[0]!.accepted, "realtime");
});

test("gate, Firefox 161: isConfigSupported says yes, realtime errors; Baseline in quality mode is chosen over High and Main", async () => {
  const t = gate(firefox161);
  const answers: (boolean | undefined)[] = [];
  const asked = HANG_AVC1_CANDIDATES.map((codec) => probe(codec, "prefer-hardware"));
  for (const p of asked) answers.push((await t.ask(p)).supported);
  assert.deepEqual(answers, [false, false, true], "Hang's order reaches Baseline");
  assert.deepEqual(
    t.decisions.map((d) => [d.probe.codec, d.accepted, d.refusal, d.realtime, d.quality, d.evidence]),
    [
      [HIGH, undefined, "buffers", "error", "delayed", "none"],
      [MAIN, undefined, "buffers", "error", "delayed", "none"],
      [BASELINE, "quality", undefined, "error", "prompt", "none"],
    ],
  );
  // Finding 6: Baseline is measured once, for the comparison, and that answer serves Hang's own
  // Baseline question. Six throwaway encoders, not ten.
  assert.equal(t.log.configured.length, 6);
  // The encoder Hang then builds is configured under quality; a refused candidate's config is not touched.
  const real = { ...asked[2]!, bitrate: 400_000 };
  assert.deepEqual(t.g.effective(real), { ...real, latencyMode: "quality" });
  const refused = { ...asked[0]! };
  assert.equal(t.g.effective(refused), refused);
  // Hang's quantizer question (a shallow copy of its probe): the browser's answer under the mode
  // that encoded, no encode of its own, and the browser's normalized copy of the config that was asked.
  const before = t.log.configured.length;
  const question = { ...asked[2]!, bitrateMode: "quantizer" };
  const q = await t.ask(question);
  assert.deepEqual(t.log.nativeAsked.slice(-2).map((c) => [c.latencyMode, c.bitrateMode]), [["realtime", "quantizer"], ["quality", "quantizer"]]);
  assert.deepEqual([q.supported, t.log.configured.length], [true, before]);
  assert.deepEqual(q.config, normalized(question as unknown as Config));
});

test("gate: a quality encoder that holds frames is still accepted when Baseline is no better", async () => {
  const t = gate((c) => (c.latencyMode === "realtime" ? "error" : c.codec === BASELINE ? "error" : "delayed"));
  const high = probe(HIGH);
  assert.equal((await t.ask(high)).supported, true);
  assert.deepEqual([t.decisions[0]!.accepted, t.decisions[0]!.quality, t.decisions[0]!.refusal], ["quality", "delayed", undefined]);
  assert.equal(t.g.effective({ ...high }).latencyMode, "quality");
  // Baseline itself, holding frames, has nothing better to wait for.
  const b = gate((c) => (c.latencyMode === "realtime" ? "error" : "delayed"));
  assert.equal((await b.ask(probe(BASELINE))).supported, true);
});

test("gate: realtime that only ran out of time is asked once more after quality worked; a cold encoder that then answers stays realtime", async () => {
  const slow = gate((c) => (c.latencyMode === "realtime" ? "silent" : "prompt"));
  assert.equal((await slow.ask(probe(BASELINE))).supported, true);
  assert.deepEqual([slow.decisions[0]!.accepted, slow.decisions[0]!.realtime, slow.c.now], ["quality", "timeout", SELECTION_BUDGET_MS]);
  assert.deepEqual(slow.log.configured.map((c) => c.latencyMode), ["realtime", "quality", "realtime"]);
  let realtimeTries = 0;
  const cold = gate((c) => (c.latencyMode === "quality" ? "prompt" : ++realtimeTries === 1 ? "silent" : "prompt"));
  const warm = probe(HIGH);
  assert.equal((await cold.ask(warm)).supported, true);
  assert.deepEqual([cold.decisions[0]!.accepted, cold.decisions[0]!.verified], ["realtime", true]);
  assert.equal(cold.g.effective(warm), warm);
});

// ---------- finding 2: what a refusal rests on ----------
test("gate (finding 2): an encoder that reports an error in both modes is refused on the encoder's evidence, not the browser's", async () => {
  const t = gate(() => "error");
  assert.equal((await t.ask(probe(HIGH))).supported, false);
  assert.deepEqual([t.decisions[0]!.refusal, t.decisions[0]!.evidence, t.log.open], ["no_output", "encoder", 0]);
});

test("gate (finding 2): a flush that completes empty refuses the candidate and is evidence of nothing", async () => {
  const t = gate(() => "empty_flush");
  assert.equal((await t.ask(probe(HIGH))).supported, false);
  assert.deepEqual([t.decisions[0]!.refusal, t.decisions[0]!.evidence, t.decisions[0]!.realtime, t.decisions[0]!.quality], ["no_output", "none", "empty", "empty"]);
  const mixed = gate((c) => (c.latencyMode === "realtime" ? "error" : "silent"));
  assert.equal((await mixed.ask(probe(HIGH))).supported, false, "realtime is known not to work, so it is not offered");
  assert.equal(mixed.decisions[0]!.evidence, "none", "one mode that was not judged is enough");
});

test("gate (finding 2): a test that could not run makes no claim: the browser's answer stands and the encoder is configured as Hang asked", async () => {
  const silent = gate(() => "silent");
  const p = probe(HIGH);
  const answer = await silent.ask(p);
  assert.deepEqual([answer.supported, silent.decisions[0]!.accepted, silent.decisions[0]!.verified, silent.decisions[0]!.refusal, silent.decisions[0]!.evidence], [true, "realtime", false, undefined, "none"]);
  assert.equal(silent.g.effective(p), p);
  const broken = gate(() => "prompt");
  broken.knobs.frameThrows = true;
  const b = await broken.ask(p);
  assert.deepEqual([b.supported, broken.decisions[0]!.verified, broken.decisions[0]!.realtime, broken.decisions[0]!.quality, broken.decisions[0]!.refusal], [true, false, "harness", "harness", undefined]);
  assert.equal(broken.log.open, 0);
});

test("gate (finding 2): only a strict false from the browser is its refusal; a missing answer is passed on as it is", async () => {
  const unclear = gate(() => "prompt", () => ({}));
  const u = await unclear.ask(probe(HIGH));
  assert.deepEqual([u.supported, unclear.log.configured.length], [undefined, 0]);
  assert.deepEqual([unclear.decisions[0]!.accepted, unclear.decisions[0]!.refusal, unclear.decisions[0]!.evidence], [undefined, undefined, "none"]);
  // Refused in both modes by the browser itself: the one case that is explicit.
  const no = gate(() => "prompt", () => ({ supported: false }));
  assert.equal((await no.ask(probe(HIGH))).supported, false);
  assert.deepEqual([no.decisions[0]!.refusal, no.decisions[0]!.evidence, no.log.configured.length], ["native", "native", 0]);
  assert.deepEqual(no.log.nativeAsked.map((c) => c.latencyMode), ["realtime", "quality"], "quality is asked too before the refusal is called complete");
  // Realtime refused by the browser, quality not: quality is tried, and used when it encodes.
  const half = gate(() => "prompt", (c) => ({ supported: c.latencyMode === "quality" }));
  const halfAsked = probe(HIGH);
  assert.equal((await half.ask(halfAsked)).supported, true);
  assert.deepEqual([half.decisions[0]!.accepted, half.decisions[0]!.quality, half.g.effective({ ...halfAsked }).latencyMode], ["quality", "prompt", "quality"]);
  const halfBad = gate(() => "error", (c) => ({ supported: c.latencyMode === "quality" }));
  assert.equal((await halfBad.ask(probe(HIGH))).supported, false);
  assert.equal(halfBad.decisions[0]!.evidence, "encoder", "one mode by the browser, the other by the encoder: not the browser's refusal alone");
  // The browser's quality answer missing: the realtime refusal stands, but it is not explicit.
  const halfUnclear = gate(() => "prompt", (c) => (c.latencyMode === "quality" ? {} : { supported: false }));
  assert.equal((await halfUnclear.ask(probe(HIGH))).supported, false);
  assert.deepEqual([halfUnclear.decisions[0]!.refusal, halfUnclear.decisions[0]!.evidence], ["native", "none"]);
});

test("gate: a rejection of the browser's own answer to Hang's question is passed on", async () => {
  const thrown = gate(() => "prompt", () => new Error("boom"));
  await assert.rejects(thrown.ask(probe(HIGH)), /boom/);
  assert.equal(thrown.decisions.length, 0);
  // A rejection of the gate's own quality question is not Hang's: it counts as no answer.
  const q = gate(() => "error", (c) => (c.latencyMode === "quality" ? new Error("boom") : { supported: true }));
  assert.equal((await q.ask(probe(HIGH))).supported, false);
  assert.equal(q.decisions[0]!.evidence, "none");
});

// ---------- finding 8: the static API ----------
test("gate (finding 8): only Hang's exact probes are answered here; every other question is the browser's own promise", async () => {
  const t = gate(() => "error", (c) => ({ supported: c.codec === "vp8" }));
  const others = [
    { ...probe("vp8"), avc: undefined },
    { ...probe(HIGH), latencyMode: "quality" },
    { codec: HIGH, width: 1280, height: 720 },
    { ...probe(HIGH), avc: { format: "avc" } },
    { ...probe(HIGH), bitrateMode: "variable" },
    { ...probe("avc1.64001F") },
    { ...probe(HIGH), bitrateMode: "quantizer" }, // no mode measured for it: unchanged
    // Review of the repair, P2: a member Hang does not send makes it another question.
    { ...probe(HIGH), unknownMember: 1 },
    { ...probe(HIGH), bitrateMode: "quantizer", unknownMember: 1 },
    { ...probe(HIGH), hevc: { format: "annexb" } },
    { ...probe(HIGH), avc: { format: "annexb", extra: 1 } },
    { ...probe(HIGH), avc: null },
    null,
    "avc1",
  ];
  for (const o of others) {
    const before = t.answers.length;
    const mine = t.g.isConfigSupported(o);
    assert.equal(mine, t.answers[before], `the same promise for ${JSON.stringify(o)}`);
    assert.equal(t.answers.length, before + 1);
    assert.equal(t.g.effective(o), o);
  }
  assert.deepEqual([t.log.configured.length, t.decisions.length], [0, 0]);
});

test("gate (finding 8): the answer to a Hang probe carries the browser's normalized config, accepted or refused", async () => {
  const yes = gate(() => "prompt");
  // Hang's own object has `hevc: undefined` for an avc1 candidate (pinned encoder.ts #bestCodec).
  const asked = { ...probe(HIGH), hevc: undefined };
  const a = await yes.ask(asked);
  assert.deepEqual(a, { supported: true, config: normalized(asked) });
  assert.ok(!("hevc" in (a.config as object)) && a.config !== asked);
  assert.equal(yes.decisions.length, 1, "answered by the gate");
  const quality = gate(realtimeFails);
  assert.deepEqual(await quality.ask(asked), { supported: true, config: normalized(asked) }, "the config that was asked, not the quality variant");
  const no = gate(() => "error");
  assert.deepEqual(await no.ask(asked), { supported: false, config: normalized(asked) });
});

test("gate (repair review, P2): identical questions share the measurement, and each answer is a copy of its own", async () => {
  const t = gate(realtimeFails);
  const [a, b] = await drive(t.c, Promise.all([t.g.isConfigSupported(probe(HIGH)), t.g.isConfigSupported(probe(HIGH))]));
  assert.equal(t.log.configured.length, 2, "measured once");
  const [x, y] = [a.config as Config, b.config as Config];
  assert.ok(x !== y && x.avc !== y.avc, "no object in one answer is in the other");
  // What a caller does to its answer is not in the next one.
  x.codec = "changed";
  x.avc!.format = "changed";
  (a as { supported?: boolean }).supported = false;
  const c = await t.ask(probe(HIGH));
  assert.deepEqual([t.log.configured.length, c], [2, { supported: true, config: normalized(probe(HIGH)) }]);
  // The same for an answer the gate only passes on (no claim) and for a refusal.
  const silent = gate(() => "silent");
  const [m, n] = await drive(silent.c, Promise.all([silent.g.isConfigSupported(probe(HIGH)), silent.g.isConfigSupported(probe(HIGH))]));
  assert.ok(m !== n && m.config !== n.config && (m.config as Config).avc !== (n.config as Config).avc);
  assert.deepEqual(m, n);
  const refused = gate(() => "error");
  const [r, q] = await drive(refused.c, Promise.all([refused.g.isConfigSupported(probe(HIGH)), refused.g.isConfigSupported(probe(HIGH))]));
  assert.ok(r.config !== q.config && r.supported === false && q.supported === false);
});

// ---------- whose mode: a probe and the configs Hang copies from it ----------
/** The configs Hang 4a6f522 derives from an accepted probe, each a shallow copy as in its source. */
const hangCopies = (p: HangProbe) => {
  const live = { ...p, width: 320, height: 240, bitrate: 200_000 }; // encoder.ts:822 `{ ...detected.config, width, height, bitrate }`
  return {
    "the quantizer question (encoder.ts:1173)": { ...p, bitrateMode: "quantizer" },
    "the quantizer scale probe (quantizer.ts:203)": { ...p, width: 320, height: 240, bitrateMode: "quantizer" },
    "the live config (encoder.ts:822)": live,
    "the live config in quantizer mode (encoder.ts:460)": { ...live, bitrate: undefined },
    "a new bitrate": { ...live, bitrate: 100_000 },
    "resized back to the probe's size": { ...live, width: p.width, height: p.height },
  };
};
const modesOf = (t: ReturnType<typeof gate>, p: HangProbe) => Object.values(hangCopies(p)).map((c) => (t.g.effective(c) as { latencyMode: string }).latencyMode);
const SIX = (mode: string) => [mode, mode, mode, mode, mode, mode];

test("gate (repair review, P1): a mode belongs to the probe it was measured for and to every copy Hang makes of it", async () => {
  // The review's model: 640 wide encodes in quality only, 1280 wide in realtime, same profile and preference.
  const t = gate((c) => (c.width <= 640 && c.latencyMode === "realtime" ? "error" : "prompt"));
  const small = probe(HIGH, "prefer-hardware", 640, 480);
  const large = probe(HIGH, "prefer-hardware", 1280, 720);
  await t.ask(small);
  assert.deepEqual(modesOf(t, small), SIX("quality"));
  for (const [name, c] of Object.entries(hangCopies(small))) assert.deepEqual(t.g.effective(c), { ...c, latencyMode: "quality" }, name);
  // Serially: the larger probe is measured after the smaller one.
  await t.ask(large);
  assert.deepEqual(modesOf(t, small), SIX("quality"), "the 320x240 live copy of the 640 probe is still quality");
  for (const [name, c] of Object.entries(hangCopies(large))) assert.equal(t.g.effective(c), c, `${name}: the larger probe's own copies are untouched`);
  // With two publishing records open, and after both have ended.
  const o = gate((c) => (c.width <= 640 && c.latencyMode === "realtime" ? "error" : "prompt"));
  const camera = o.g.begin();
  const [s2, l2] = [probe(HIGH, "prefer-hardware", 640, 480), probe(HIGH, "prefer-hardware", 1280, 720)];
  await o.ask(s2);
  const screen = o.g.begin();
  await o.ask(l2);
  assert.deepEqual([modesOf(o, s2), modesOf(o, l2)], [SIX("quality"), SIX("realtime")]);
  camera.end();
  screen.end();
  assert.deepEqual([modesOf(o, s2), modesOf(o, l2)], [SIX("quality"), SIX("realtime")], "and after both have ended");
});

test("gate (repair review, P1): two probes of one size keep their own modes; a refusal of one, at any frame rate, removes nothing", async () => {
  // The review's Firefox case: the camera at 30 frames per second, a second publisher at the same size at 15.
  const t = gate(realtimeFails, (c) => ({ supported: c.framerate !== 15 }));
  const camera = probe(BASELINE);
  const a = t.g.begin();
  assert.equal((await t.ask(camera)).supported, true);
  const b = t.g.begin();
  const other = { ...probe(BASELINE), framerate: 15 };
  assert.equal((await t.ask(other)).supported, false);
  assert.equal(t.decisions[1]!.refusal, "native");
  assert.deepEqual(modesOf(t, camera), SIX("quality"), "the camera's bitrate change and resize are still configured the way it encoded");
  assert.equal(t.g.effective(other), other);
  // Two separate probes, equal in every member, measured with different results.
  let realtimeWorks = false;
  const two = gate((c) => (c.latencyMode === "realtime" && !realtimeWorks ? "error" : "prompt"));
  const [first, second, never] = [probe(HIGH), probe(HIGH), probe(HIGH)];
  await two.ask(first);
  realtimeWorks = true;
  two.c.advance(SELECTION_IDLE_MS + 1);
  await two.ask(second);
  assert.deepEqual([two.decisions[0]!.accepted, two.decisions[1]!.accepted], ["quality", "realtime"]);
  assert.deepEqual([modesOf(two, first), modesOf(two, second)], [SIX("quality"), SIX("realtime")]);
  // A later probe that is refused outright leaves the first one's copies alone too.
  const gone = gate((c) => (c.latencyMode === "realtime" || c.framerate === 1 ? "error" : "prompt"));
  const kept = probe(HIGH);
  await gone.ask(kept);
  gone.c.advance(SELECTION_IDLE_MS + 1);
  assert.equal((await gone.ask({ ...probe(HIGH), framerate: 1 })).supported, false);
  assert.deepEqual(modesOf(gone, kept), SIX("quality"));
  // No answer is kept for a shape: an equal object nobody asked about is configured as it was given.
  assert.equal(two.g.effective(never), never);
  for (const c of Object.values(hangCopies(never))) assert.equal(two.g.effective(c), c);
  for (const x of [a, b]) x.end();
});

test("gate (repair review, P1): a copy is changed only with the probe's codec and preference and no larger than it", async () => {
  const t = gate(realtimeFails);
  const p = probe(HIGH, "prefer-hardware", 640, 480);
  await t.ask(p);
  assert.equal(t.g.effective({ ...p, width: 640, height: 480 }).latencyMode, "quality", "the probe's own size");
  assert.equal(t.g.effective({ ...p, width: 1, height: 1 }).latencyMode, "quality");
  for (const [name, c] of Object.entries({
    "wider than the probe": { ...p, width: 641 },
    "taller than the probe": { ...p, height: 481 },
    "another profile": { ...p, codec: MAIN },
    "another hardware preference": { ...p, hardwareAcceleration: "prefer-software" },
    "no hardware preference": { ...p, hardwareAcceleration: undefined },
    "already another latency mode": { ...p, latencyMode: "quality" },
    "an equal `avc` object that is not the probe's": { ...p, avc: { format: "annexb" } },
    "no `avc`": { ...p, avc: undefined },
    "a size that is not a number": { ...p, width: undefined },
  })) assert.equal(t.g.effective(c), c, name);
  for (const o of [null, undefined, "avc1", 7]) assert.equal(t.g.effective(o), o);
});

// ---------- finding 6: time ----------
test("gate (finding 6): six silent candidates cost one budget in all, not a deadline each; past it the gate makes no claim", async () => {
  const t = gate(() => "silent");
  const answers: (boolean | undefined)[] = [];
  for (const p of passes()) answers.push((await t.ask(p)).supported);
  assert.equal(t.c.now, SELECTION_BUDGET_MS, "8 s, where a deadline per mode and candidate would be 60 s");
  assert.deepEqual(answers, [true, true, true, true, true, true], "as the browser answered");
  assert.ok(t.decisions.every((d) => !d.verified && d.evidence === "none"));
  assert.deepEqual([t.log.configured.length, t.log.open, t.c.pending], [2, 0, 0], "no encoder is built once the budget is spent");
  // A question after a pause is a new selection with a budget of its own.
  t.c.advance(SELECTION_IDLE_MS + 1);
  await t.ask(probe(HIGH));
  assert.equal(t.log.configured.length, 4);
  // A selection with nothing running is not kept once another replaces it, however many follow.
  for (let i = 0; i < 5; i++) {
    t.c.advance(SELECTION_IDLE_MS + 1);
    await t.ask(probe(HIGH));
  }
  assert.equal(t.g.selections, 1);
});

test("gate (repair review, P2): the browser's own answer is waited for until the budget ends, then the candidate is refused as unanswered", async () => {
  const t = gate(() => "prompt", () => "never");
  const at = t.g.begin();
  const v = at.verdict();
  const first = passes()[0]!;
  const answer = await drive(t.c, t.g.isConfigSupported(first));
  assert.deepEqual([t.c.now, t.log.configured.length, t.log.open], [SELECTION_BUDGET_MS, 0, 0], "at the end of the budget, with no encoder built");
  assert.deepEqual(answer, { supported: false, config: first }, "Hang goes on to its next candidate instead of waiting without end");
  assert.ok(answer.config !== first && (answer.config as Config).avc !== first.avc, "a copy of the question, not the object Hang holds");
  assert.deepEqual([t.decisions[0]!.accepted, t.decisions[0]!.verified, t.decisions[0]!.refusal, t.decisions[0]!.evidence], [undefined, false, "no_answer", "none"]);
  // The budget is spent: each further question waits for the browser a short time only.
  for (const p of passes().slice(1)) assert.equal((await t.ask(p)).supported, false);
  assert.equal(t.c.now, SELECTION_BUDGET_MS + 5 * SUPPORT_GRACE_MS);
  // Silence is not a refusal by the browser: never `unsupported`, never an encoder error.
  assert.equal(await drive(t.c, v), "inconclusive");
  assert.equal(t.c.pending, 0);
  at.end();
  // A browser that answers at once is heard after the budget is spent, and its answer stands.
  let quiet = true;
  const late = gate(() => "silent", () => (quiet ? "never" : { supported: true }));
  await late.ask(probe(HIGH));
  quiet = false;
  const next = await late.ask(probe(MAIN));
  assert.deepEqual([next.supported, late.decisions[1]!.verified, late.decisions[1]!.refusal, late.c.now], [true, false, undefined, SELECTION_BUDGET_MS]);
});

test("gate (repair review, P2): a quantizer question under quality mode is bounded too, and unanswered means no quantizer mode", async () => {
  let quiet = false;
  const t = gate(realtimeFails, (c) => (quiet && c.bitrateMode === "quantizer" ? "never" : { supported: true }));
  const p = probe(BASELINE);
  await t.ask(p);
  quiet = true;
  const question = { ...p, bitrateMode: "quantizer" };
  const q = await t.ask(question);
  assert.deepEqual([q.supported, q.config], [false, question]);
  assert.ok(q.config !== question && (q.config as Config).avc !== question.avc);
  assert.deepEqual([t.c.now, t.c.pending], [SELECTION_BUDGET_MS, 0], "until the budget that began with the first question ends");
  // The budget is spent: the short wait applies.
  assert.equal((await t.ask({ ...p, bitrateMode: "quantizer" })).supported, false);
  assert.equal(t.c.now, SELECTION_BUDGET_MS + SUPPORT_GRACE_MS);
});

test("gate (finding 6): the same question asked twice in one selection is measured once", async () => {
  const t = gate(realtimeFails);
  const [a, b] = await drive(t.c, Promise.all([t.g.isConfigSupported(probe(HIGH)), t.g.isConfigSupported(probe(HIGH))]));
  assert.deepEqual([a.supported, b.supported, t.log.configured.length, t.decisions.length], [true, true, 2, 2]);
  await t.ask(probe(HIGH));
  assert.equal(t.log.configured.length, 2, "and again at once: still the same answer");
});

// ---------- the diagnosis, per publishing attempt ----------
const passes = () => [...HANG_AVC1_CANDIDATES.map((c) => probe(c, "prefer-hardware")), ...HANG_AVC1_CANDIDATES.map((c) => probe(c, "prefer-software"))];

test("verdict: the browser's own refusal of every candidate in both modes is unsupported", async () => {
  const t = gate(() => "prompt", () => ({ supported: false }));
  const at = t.g.begin();
  const v = at.verdict();
  for (const p of passes()) await t.ask(p);
  assert.equal(await drive(t.c, v), "unsupported");
  assert.equal(t.c.pending, 0);
  // Safari and old Firefox run the software pass only.
  at.end();
  const s = t.g.begin();
  t.c.advance(SELECTION_IDLE_MS + 1);
  for (const p of passes().slice(3)) await t.ask(p);
  assert.equal(await drive(t.c, s.verdict()), "unsupported", "answers that arrived before the verdict was asked for count: they are this attempt's");
});

test("verdict (finding 2): encoder errors in every mode are an encoder error, never unsupported", async () => {
  const t = gate(() => "error");
  const v = t.g.begin().verdict();
  for (const p of passes()) await t.ask(p);
  assert.equal(await drive(t.c, v), "encoder_error");
  // One candidate refused by the browser, the rest by the encoder: still the encoder's.
  const mixed = gate(() => "error", (c) => ({ supported: c.codec !== HIGH }));
  const mv = mixed.g.begin().verdict();
  for (const p of passes()) await mixed.ask(p);
  assert.equal(await drive(mixed.c, mv), "encoder_error");
});

test("verdict (finding 2): empty flushes, a probe that timed out, and a test that could not run are never a diagnosis", async () => {
  // The review's two reproductions.
  const empty = gate(() => "empty_flush");
  const ev = empty.g.begin().verdict();
  for (const p of passes()) await empty.ask(p);
  assert.equal(await drive(empty.c, ev), "inconclusive");
  assert.equal(empty.c.now, VERDICT_BOUND_MS);
  const broken = gate(() => "prompt");
  broken.knobs.frameThrows = true;
  const bv = broken.g.begin().verdict();
  for (const p of passes().slice(3)) await broken.ask(p);
  assert.equal(await drive(broken.c, bv), "supported", "no claim was made: the browser's yes stands, and nothing is diagnosed");
  const slow = gate((c) => (c.codec === MAIN && c.hardwareAcceleration === "prefer-software" && c.latencyMode === "quality" ? "silent" : "error"));
  const sv = slow.g.begin().verdict();
  for (const p of passes()) await slow.ask(p);
  assert.equal(await drive(slow.c, sv), "inconclusive", "missing output and a timer never mean unsupported");
  // A missing `supported` is not a false.
  const unclear = gate(() => "prompt", () => ({}));
  const uv = unclear.g.begin().verdict();
  for (const p of passes()) await unclear.ask(p);
  assert.equal(await drive(unclear.c, uv), "inconclusive");
});

test("verdict: an incomplete software pass is inconclusive at the bound; an accepted candidate is supported", async () => {
  const part = gate(() => "prompt", () => ({ supported: false }));
  const pv = part.g.begin().verdict();
  for (const p of passes().slice(0, 5)) await part.ask(p);
  assert.equal(await drive(part.c, pv), "inconclusive");
  assert.equal(part.c.now, VERDICT_BOUND_MS);
  const t = gate(firefox161);
  const v = t.g.begin().verdict();
  for (const codec of HANG_AVC1_CANDIDATES) await t.ask(probe(codec, "prefer-hardware"));
  assert.equal(await drive(t.c, v), "supported");
});

test("verdict (finding 3): refusals at more than one size are no diagnosis for any one configuration", async () => {
  // The review's reproduction: software High, Main and Baseline at 640, 672 and 704.
  const t = gate(() => "prompt", () => ({ supported: false }));
  const v = t.g.begin().verdict();
  for (const [i, codec] of HANG_AVC1_CANDIDATES.entries()) await t.ask(probe(codec, "prefer-software", 640 + 32 * i, 480));
  assert.equal(await drive(t.c, v), "inconclusive");
});

test("verdict (repair review, P1): a diagnosis rests on questions asked while the attempt was alone; one asked during an overlap is nobody's", async () => {
  const t = gate(() => "prompt", () => ({ supported: false }));
  const camera = t.g.begin();
  for (const p of passes()) await t.ask(p);
  // A screen share begins while the camera's record is open, and asks nothing yet: the camera's
  // questions were all asked alone, so its diagnosis is still its own.
  const screen = t.g.begin();
  assert.equal(await drive(t.c, camera.verdict()), "unsupported");
  // Questions asked with both alive can be either one's: neither is diagnosed from them.
  const again = t.g.begin();
  for (const p of passes()) await t.ask(p);
  assert.deepEqual(await drive(t.c, Promise.all([again.verdict(), screen.verdict()])), ["inconclusive", "inconclusive"]);
  for (const a of [camera, again, screen]) a.end();
  // An attempt that asked alone and then lived through someone's question is not diagnosed either:
  // that question may have been its own, with an answer nobody can assign.
  const first = t.g.begin();
  t.c.advance(SELECTION_IDLE_MS + 1);
  for (const p of passes()) await t.ask(p);
  const second = t.g.begin();
  t.c.advance(SELECTION_IDLE_MS + 1);
  await t.ask(probe(HIGH));
  second.end();
  assert.equal(await drive(t.c, first.verdict()), "inconclusive");
  first.end();
  // Another attempt that came and went without any question being asked changes nothing.
  const cam2 = t.g.begin();
  t.g.begin().end();
  t.c.advance(SELECTION_IDLE_MS + 1);
  for (const p of passes()) await t.ask(p);
  assert.equal(await drive(t.c, cam2.verdict()), "unsupported");
  cam2.end();
  // An accepted answer during an overlap settles neither attempt as supported.
  const yes = gate(() => "prompt");
  const [x, y] = [yes.g.begin(), yes.g.begin()];
  assert.equal((await yes.ask(probe(HIGH))).supported, true);
  assert.deepEqual(await drive(yes.c, Promise.all([x.verdict(), y.verdict()])), ["inconclusive", "inconclusive"]);
  assert.equal(yes.c.now, VERDICT_BOUND_MS);
});

test("gate (repair review, P2): every probe still running is stopped when the last publisher ends, whichever selection started it", async () => {
  // The review's model: two silent overlapping selections, then both publishers end.
  const t = gate(() => "silent");
  const a = t.g.begin();
  const one = t.g.isConfigSupported(probe(HIGH));
  await new Promise((r) => setImmediate(r));
  const b = t.g.begin(); // a new attempt: its first question opens a new selection
  const two = t.g.isConfigSupported(probe(MAIN));
  await new Promise((r) => setImmediate(r));
  assert.deepEqual([t.log.open, t.c.pending > 0, t.g.selections], [2, true, 2], "two throwaway encoders, one per selection, both still known");
  a.end();
  assert.equal(t.log.open, 2, "one publisher is still there: whose probe is whose cannot be told");
  // (A replaced selection whose work ends by itself is dropped then: see the test below.)
  b.end();
  const answers = await soon(Promise.all([one, two]));
  assert.deepEqual([t.log.open, t.c.pending, t.c.now], [0, 0, 0], "both stopped at once: no encoder, no timer, no time spent");
  assert.equal(t.g.selections, 0);
  assert.deepEqual(t.decisions.map((d) => [d.realtime, d.verified]), [["cancelled", false], ["cancelled", false]]);
  assert.deepEqual(answers.map((x) => x.supported), [true, true], "the browser's own answers, passed on");
  // The same when a publisher begins with none alive: strays from two selections are both stopped.
  const s = gate(() => "silent");
  const stray1 = s.g.isConfigSupported(probe(HIGH));
  await new Promise((r) => setImmediate(r));
  s.c.advance(SELECTION_IDLE_MS + 1); // not idle (a probe is running), so the same selection
  const x = s.g.begin();
  await soon(stray1);
  const mine = s.g.isConfigSupported(probe(HIGH));
  await new Promise((r) => setImmediate(r));
  assert.equal(s.log.open, 1);
  x.end();
  await soon(mine);
  assert.deepEqual([s.log.open, s.c.pending], [0, 0]);
});

test("gate (repair review, P2): a replaced selection is known for as long as it has work running, and no longer", async () => {
  const t = gate((c) => (c.codec === HIGH ? "silent" : "prompt"));
  const a = t.g.begin();
  const slow = t.g.isConfigSupported(probe(HIGH));
  await new Promise((r) => setImmediate(r));
  const b = t.g.begin();
  await t.ask(probe(MAIN));
  assert.equal(t.g.selections, 2, "the first selection's probe is still running");
  await drive(t.c, slow);
  assert.deepEqual([t.g.selections, t.log.open], [1, 0], "its work ended by itself at its own budget");
  a.end();
  b.end();
});

test("gate (repair review, P2): a selection stopped during the Baseline comparison keeps nothing it found", async () => {
  // High puts a chunk out only after a flush; the comparison with Baseline is still running when
  // the publisher ends. Without the comparison, High in quality mode was never verified.
  const t = gate((c) => (c.latencyMode === "realtime" ? "error" : c.codec === BASELINE ? "silent" : "delayed"));
  const at = t.g.begin();
  const high = probe(HIGH);
  const pending = t.g.isConfigSupported(high);
  while (t.log.configured.filter((c) => c.codec === BASELINE && c.latencyMode === "quality").length === 0) {
    await new Promise((r) => setImmediate(r));
    if (t.log.configured.filter((c) => c.codec === BASELINE && c.latencyMode === "quality").length === 0) assert.ok(t.c.next(), "the comparison is reached");
  }
  at.end();
  const answer = await soon(pending);
  assert.deepEqual([t.decisions[0]!.verified, t.decisions[0]!.accepted, t.decisions[0]!.quality, answer.supported], [false, "realtime", "delayed", true]);
  assert.equal(t.g.effective(high), high, "no mode is kept for it");
  assert.deepEqual([t.log.open, t.c.pending], [0, 0]);
});

test("verdict (findings 3 and 6): a probe still running when its publisher ends is stopped, and its answer is not the next attempt's", async () => {
  let refuse = false;
  const t = gate(() => "silent", () => ({ supported: !refuse }));
  const old = t.g.begin();
  const pending = t.g.isConfigSupported(probe(HIGH, "prefer-software"));
  await new Promise((r) => setImmediate(r));
  assert.deepEqual([t.log.open, t.c.pending > 0], [1, true], "a throwaway encoder is waiting for a chunk");
  // Camera off and on again in one turn: the publisher is released and a new one begins before
  // the old question has been answered.
  old.end();
  refuse = true;
  const next = t.g.begin();
  assert.equal(t.decisions.length, 0, "the old question is still unanswered");
  const answer = await soon(pending);
  assert.deepEqual([t.log.open, t.c.pending, t.c.now], [0, 0, 0], "stopped at once: encoder closed, no timer left, no time spent");
  assert.deepEqual([answer.supported, t.decisions[0]!.realtime, t.decisions[0]!.verified, t.decisions[0]!.accepted], [true, "cancelled", false, "realtime"]);
  // The old answer (High, software, passed on as the browser gave it) is not the new attempt's:
  // counted, it would read as an accepted candidate, and the verdict below would be `supported`.
  await t.ask(probe(MAIN, "prefer-software"));
  await t.ask(probe(BASELINE, "prefer-software"));
  assert.equal(await drive(t.c, next.verdict()), "inconclusive");
  // The end of the last publisher stops a running probe by itself, with no new attempt.
  const solo = gate(() => "silent");
  const only = solo.g.begin();
  const running = solo.g.isConfigSupported(probe(HIGH));
  await new Promise((r) => setImmediate(r));
  assert.equal(solo.log.open, 1);
  only.end();
  await soon(running);
  assert.deepEqual([solo.log.open, solo.c.pending, solo.c.now, solo.decisions[0]!.realtime], [0, 0, 0, "cancelled"]);
  // A probe asked by an encoder nobody announced is stopped when a publisher begins.
  const stray = gate(() => "silent");
  const asked = stray.g.isConfigSupported(probe(HIGH));
  await new Promise((r) => setImmediate(r));
  stray.g.begin();
  await soon(asked);
  assert.deepEqual([stray.log.open, stray.c.pending, stray.c.now], [0, 0, 0]);
  // Ending an attempt answers its verdict at once.
  const ended = t.g.begin();
  const ev = ended.verdict();
  ended.end();
  assert.equal(await ev, "inconclusive");
  assert.equal(await ended.verdict(), "inconclusive");
});
