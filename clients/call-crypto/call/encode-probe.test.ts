// SPDX-License-Identifier: AGPL-3.0-or-later
// The real-encode H.264 gate (mjolnir-rurh.5.2) against a model encoder. Transport-free; node --test and bun.
// The model's behaviours are the ones measured in real browsers on 2026-12-26/27:
//   Firefox 161.0.1, macOS: every avc1 realtime config answers supported:true, then EncodingError;
//     quality works, High and Main only put a chunk out after 15 frames or a flush, Baseline at once.
//   Brave 159: realtime puts chunks out with no flush.
import { test } from "node:test";
import assert from "node:assert/strict";
import { HANG_AVC1_CANDIDATES, type HangProbe } from "./codec-policy.ts";
import { BASELINE, EncoderGate, PROBE_DEADLINE_MS, PROBE_FRAME_GAP_MS, PROBE_FRAMES, PROMPT_MS, VERDICT_BOUND_MS, probeEncode, type GateDecision, type ProbeEncoder } from "./encode-probe.ts";

type Config = { codec: string; width: number; height: number; framerate?: number; latencyMode?: string; hardwareAcceleration?: string; bitrateMode?: string };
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
  const encoder = (init: { output(): void; error(): void }): ProbeEncoder<Config, { close(): void }> => {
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
        if (mode === "encode_throws") throw new Error("InvalidStateError");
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
    log.frames++;
    return { close: () => void log.framesClosed++ };
  };
  return { log, encoder, frame };
}

const probe = (codec: string, hardwareAcceleration: "prefer-hardware" | "prefer-software" = "prefer-software"): HangProbe => ({
  codec,
  width: 640,
  height: 480,
  framerate: 30,
  bitrate: 1_500_000,
  bitrateMode: "constant",
  latencyMode: "realtime",
  hardwareAcceleration,
  avc: { format: "annexb" },
});
const [HIGH, MAIN] = HANG_AVC1_CANDIDATES;

function gate(behave: (c: Config) => Behaviour, native: (c: Config) => { supported?: boolean } | Error = () => ({ supported: true })) {
  const c = clock();
  const m = model(behave);
  const decisions: GateDecision[] = [];
  const g = new EncoderGate({
    isConfigSupported: async (config) => {
      m.log.nativeAsked.push(config as Config);
      const r = native(config as Config);
      if (r instanceof Error) throw r;
      return { ...r, config };
    },
    encoder: m.encoder,
    frame: m.frame,
    timers: c.timers,
  });
  g.onDecision((d) => decisions.push(d));
  return { g, c, log: m.log, decisions, ask: (p: unknown) => drive(c, g.isConfigSupported(p)) };
}
const firefox161 = (c: Config): Behaviour => (c.latencyMode === "realtime" ? "error" : c.codec === BASELINE ? "holds_one" : "delayed");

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

test("probe: an encoder error, a throwing configure or encode, and a flush with no chunk are all error", async () => {
  for (const b of ["error", "configure_throws", "encode_throws", "empty_flush", "flush_rejects"] as const) {
    const c = clock();
    const m = model(() => b);
    assert.equal(await drive(c, probeEncode({ ...m, timers: c.timers }, probe(HIGH))), "error", b);
    assert.deepEqual([c.pending, m.log.open, m.log.frames - m.log.framesClosed], [0, 0, 0], `${b}: released`);
  }
});

test("probe: no chunk, no error and a flush that never settles is timeout at the deadline, never sooner", async () => {
  const c = clock();
  const m = model(() => "silent");
  assert.equal(await drive(c, probeEncode({ ...m, timers: c.timers }, probe(HIGH))), "timeout");
  assert.deepEqual([c.now, c.pending, m.log.open], [PROBE_DEADLINE_MS, 0, 0]);
});

// ---------- the gate: order of fallback ----------
test("gate: realtime output is accepted as realtime; quality is never tried and the config is unchanged", async () => {
  const t = gate(() => "prompt");
  const p = probe(HIGH, "prefer-hardware");
  assert.equal((await t.ask(p)).supported, true);
  assert.deepEqual(t.log.configured.map((c) => c.latencyMode), ["realtime"]);
  assert.deepEqual(t.decisions.map((d) => [d.accepted, d.realtime, d.quality, d.refusal]), [["realtime", "prompt", undefined, undefined]]);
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
  for (const codec of HANG_AVC1_CANDIDATES) answers.push((await t.ask(probe(codec, "prefer-hardware"))).supported);
  assert.deepEqual(answers, [false, false, true], "Hang's order reaches Baseline");
  assert.deepEqual(
    t.decisions.map((d) => [d.probe.codec, d.accepted, d.refusal, d.realtime, d.quality, d.explicit]),
    [
      [HIGH, undefined, "buffers", "error", "delayed", false],
      [MAIN, undefined, "buffers", "error", "delayed", false],
      [BASELINE, "quality", undefined, "error", "prompt", false],
    ],
  );
  // The encoder Hang then builds is configured under quality; a refused candidate's config is not touched.
  const real = { ...probe(BASELINE, "prefer-hardware"), bitrate: 400_000 };
  assert.deepEqual(t.g.effective(real), { ...real, latencyMode: "quality" });
  assert.equal(t.g.effective(probe(HIGH, "prefer-hardware")).latencyMode, "realtime");
  assert.equal(t.g.effective(probe(BASELINE, "prefer-software")).latencyMode, "realtime", "another hardware preference has its own answer");
  // Hang's quantizer question goes to the browser under the mode that encoded, with no encode of its own.
  const before = t.log.configured.length;
  await t.ask({ ...probe(BASELINE, "prefer-hardware"), bitrateMode: "quantizer" });
  assert.deepEqual([t.log.nativeAsked.at(-1)!.latencyMode, t.log.nativeAsked.at(-1)!.bitrateMode, t.log.configured.length], ["quality", "quantizer", before]);
});

test("gate: a quality encoder that holds frames is still accepted when Baseline is no better", async () => {
  const t = gate((c) => (c.latencyMode === "realtime" ? "error" : c.codec === BASELINE ? "error" : "delayed"));
  assert.equal((await t.ask(probe(HIGH))).supported, true);
  assert.deepEqual([t.decisions[0]!.accepted, t.decisions[0]!.quality, t.decisions[0]!.refusal], ["quality", "delayed", undefined]);
  assert.equal(t.g.effective(probe(HIGH)).latencyMode, "quality");
  // Baseline itself, holding frames, has nothing better to wait for.
  const b = gate((c) => (c.latencyMode === "realtime" ? "error" : "delayed"));
  assert.equal((await b.ask(probe(BASELINE))).supported, true);
});

test("gate: realtime that times out falls to quality when quality puts a chunk out", async () => {
  const t = gate((c) => (c.latencyMode === "realtime" ? "silent" : "prompt"));
  assert.equal((await t.ask(probe(BASELINE))).supported, true);
  assert.deepEqual([t.decisions[0]!.accepted, t.decisions[0]!.realtime, t.c.now], ["quality", "timeout", PROBE_DEADLINE_MS]);
});

test("gate: no output in either mode refuses the candidate; only an explicit refusal counts as explicit", async () => {
  const e = gate(() => "error");
  assert.equal((await e.ask(probe(HIGH))).supported, false);
  assert.deepEqual([e.decisions[0]!.refusal, e.decisions[0]!.explicit, e.log.open], ["no_output", true, 0]);
  const s = gate(() => "silent");
  assert.equal((await s.ask(probe(HIGH))).supported, false);
  assert.deepEqual([s.decisions[0]!.refusal, s.decisions[0]!.explicit, s.decisions[0]!.quality], ["no_output", false, "timeout"]);
  const mixed = gate((c) => (c.latencyMode === "realtime" ? "error" : "silent"));
  await mixed.ask(probe(HIGH));
  assert.equal(mixed.decisions[0]!.explicit, false, "one timeout is enough to make it not explicit");
});

test("gate: the browser's own supported:false refuses without building an encoder; its rejection is passed on", async () => {
  const no = gate(() => "prompt", () => ({ supported: false }));
  assert.equal((await no.ask(probe(HIGH))).supported, false);
  assert.deepEqual([no.decisions[0]!.refusal, no.decisions[0]!.explicit, no.log.configured.length], ["native", true, 0]);
  const thrown = gate(() => "prompt", () => new Error("boom"));
  await assert.rejects(thrown.ask(probe(HIGH)), /boom/);
  assert.equal(thrown.decisions.length, 0);
});

test("gate: only H.264 realtime probes are gated; anything else goes to the browser untouched", async () => {
  const t = gate(() => "error", (c) => ({ supported: c.codec === "vp8" }));
  const vp8 = { ...probe("vp8"), avc: undefined };
  const quality = { ...probe(HIGH), latencyMode: "quality" };
  assert.equal((await t.ask(vp8)).supported, true);
  assert.equal((await t.ask(quality)).supported, false);
  assert.equal((await t.ask({ codec: HIGH, width: 1280, height: 720 })).supported, false);
  assert.deepEqual([t.log.configured.length, t.decisions.length], [0, 0]);
  assert.equal(t.g.effective(vp8), vp8);
});

// ---------- the verdict the page shows ----------
const passes = () => [...HANG_AVC1_CANDIDATES.map((c) => probe(c, "prefer-hardware")), ...HANG_AVC1_CANDIDATES.map((c) => probe(c, "prefer-software"))];

test("verdict: every probe of both passes refused on explicit evidence is unsupported", async () => {
  const t = gate(() => "error");
  const v = t.g.verdict();
  for (const p of passes()) await t.ask(p);
  assert.equal(await drive(t.c, v), "unsupported");
  assert.equal(t.c.pending, 0);
  // Safari and old Firefox run the software pass only.
  const s = gate(() => "prompt", () => ({ supported: false }));
  const sv = s.g.verdict();
  for (const p of passes().slice(3)) await s.ask(p);
  assert.equal(await drive(s.c, sv), "unsupported");
});

test("verdict: an incomplete software pass, or a timeout among the refusals, is inconclusive at the bound", async () => {
  const part = gate(() => "error");
  const pv = part.g.verdict();
  for (const p of passes().slice(0, 5)) await part.ask(p);
  assert.equal(await drive(part.c, pv), "inconclusive");
  assert.equal(part.c.now, VERDICT_BOUND_MS);
  const slow = gate((c) => (c.codec === MAIN && c.hardwareAcceleration === "prefer-software" ? "silent" : "error"));
  const sv = slow.g.verdict();
  for (const p of passes()) await slow.ask(p);
  assert.equal(await drive(slow.c, sv), "inconclusive", "missing output and a timer never mean unsupported");
});

test("verdict: an accepted candidate is supported, and refusals before the verdict was asked do not count", async () => {
  const t = gate(firefox161);
  const v = t.g.verdict();
  for (const codec of HANG_AVC1_CANDIDATES) await t.ask(probe(codec, "prefer-hardware"));
  assert.equal(await drive(t.c, v), "supported");
  const late = gate(() => "error");
  for (const p of passes()) await late.ask(p);
  assert.equal(await drive(late.c, late.g.verdict()), "inconclusive");
});

test("verdict: two videos starting together cannot tell their refusals apart, so neither is unsupported", async () => {
  const t = gate(() => "error");
  const [a, b] = [t.g.verdict(), t.g.verdict()];
  for (const p of passes()) await t.ask(p);
  assert.deepEqual(await drive(t.c, Promise.all([a, b])), ["inconclusive", "inconclusive"]);
  // Once they have ended, a new attempt is judged on its own.
  const again = t.g.verdict();
  for (const p of passes()) await t.ask(p);
  assert.equal(await drive(t.c, again), "unsupported");
});
