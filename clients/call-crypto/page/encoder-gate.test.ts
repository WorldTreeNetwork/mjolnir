// SPDX-License-Identifier: AGPL-3.0-or-later
// The class the page installs over `VideoEncoder` (encoder-gate.ts), against a stand-in for the
// browser's class. The pure gate is tested in ../call/encode-probe.test.ts; this file tests what
// that one cannot see: what the installed subclass hands to the browser's own `configure` and
// `isConfigSupported` (review 2026-12-27, finding 8).
import assert from "node:assert/strict";
import test from "node:test";
import { HANG_AVC1_CANDIDATES, type HangProbe } from "../call/codec-policy.ts";
import { decisionLine, installEncoderGate, type GateScope } from "./encoder-gate.ts";

type Config = Record<string, unknown> & { codec: string; latencyMode?: string; width: number; height: number };
const [HIGH, , BASELINE] = HANG_AVC1_CANDIDATES;
const probe = (codec: string, width = 640, height = 480): HangProbe => ({
  codec,
  width,
  height,
  framerate: 30,
  bitrate: 1_500_000,
  bitrateMode: "constant",
  latencyMode: "realtime",
  hardwareAcceleration: "prefer-software",
  avc: { format: "annexb" },
});

/** A page with a `VideoEncoder` that encodes in the modes `works` allows, and reports an error in the others. */
function page(works: (c: Config) => boolean) {
  const log = { configured: [] as Config[], asked: [] as Config[], frames: 0, warned: [] as string[], instances: 0 };
  const answers: Promise<unknown>[] = [];
  let now = 0;
  const timers = new Map<number, { at: number; fn: () => void }>();
  let ids = 0;
  class FakeEncoder {
    state = "unconfigured";
    #ok = false;
    readonly #init: { output(chunk: unknown): void; error(e: unknown): void };
    constructor(init: { output(chunk: unknown): void; error(e: unknown): void }) {
      this.#init = init;
      log.instances++;
    }
    static isConfigSupported(config: Config) {
      log.asked.push(config);
      // As a browser does: a copy without members it does not know.
      const { codec, width, height, framerate, bitrate, bitrateMode, latencyMode, hardwareAcceleration } = config;
      const answer = Promise.resolve({ supported: true, config: { codec, width, height, framerate, bitrate, bitrateMode, latencyMode, hardwareAcceleration } });
      answers.push(answer);
      return answer;
    }
    configure(config: Config) {
      log.configured.push(config);
      this.state = "configured";
      this.#ok = works(config);
      if (!this.#ok) queueMicrotask(() => this.state !== "closed" && this.#init.error(new Error("EncodingError")));
    }
    encode() {
      if (this.#ok) queueMicrotask(() => this.state !== "closed" && this.#init.output({}));
    }
    flush() {
      return this.#ok ? Promise.resolve() : Promise.reject(new Error("EncodingError"));
    }
    close() {
      this.state = "closed";
    }
    /** Something the subclass does not override. */
    marker() {
      return "native";
    }
  }
  class FakeFrame {
    constructor() {
      log.frames++;
    }
    close() {}
  }
  const scope = {
    VideoEncoder: FakeEncoder,
    VideoFrame: FakeFrame,
    performance: { now: () => now },
    setTimeout: (fn: () => void, ms: number) => {
      timers.set(++ids, { at: now + ms, fn });
      return ids;
    },
    clearTimeout: (h: number) => void timers.delete(h),
    console: { warn: (line: string) => void log.warned.push(line) },
  };
  /** Run timers until `p` settles. */
  const drive = async <T>(p: Promise<T>): Promise<T> => {
    let done = false;
    void p.then(
      () => (done = true),
      () => (done = true),
    );
    for (;;) {
      await new Promise((r) => setImmediate(r));
      if (done) return p;
      const next = [...timers].sort((a, b) => a[1].at - b[1].at)[0];
      if (!next) return p;
      timers.delete(next[0]);
      now = Math.max(now, next[1].at);
      next[1].fn();
    }
  };
  return { scope, as: scope as unknown as GateScope, FakeEncoder, log, answers, drive };
}
type Installed = { new (init: { output(c: unknown): void; error(e: unknown): void }): { configure(c: unknown): void; marker(): string }; isConfigSupported(c: unknown): Promise<{ supported?: boolean; config?: unknown }> };

test("installed class (finding 8): an encoder is configured under the mode that encoded in the probe, at the browser's own configure", async () => {
  // Firefox 161's shape: realtime reports an error, quality encodes.
  const p = page((c) => c.latencyMode === "quality");
  const gate = installEncoderGate(p.as);
  assert.ok(gate);
  const Gated = p.scope.VideoEncoder as unknown as Installed;
  assert.notEqual(Gated, p.FakeEncoder, "the scope's class was replaced");
  assert.ok(Object.getPrototypeOf(Gated) === p.FakeEncoder, "by a subclass of the browser's own");
  assert.equal((await p.drive(Gated.isConfigSupported(probe(BASELINE)))).supported, true);
  // What Hang does next: a live encoder at the measured shape, with its own bitrate.
  p.log.configured.length = 0;
  const live = { ...probe(BASELINE), bitrate: 400_000 };
  const e = new Gated({ output() {}, error() {} });
  e.configure(live);
  assert.deepEqual(p.log.configured, [{ ...live, latencyMode: "quality" }], "the browser's configure received quality, and everything else as Hang gave it");
  assert.equal(live.latencyMode, "realtime", "Hang's own object is not written to");
  assert.equal(e.marker(), "native", "every other member is the browser's");
  // A shape with no measured mode reaches the browser's configure as the very object that was passed.
  const other = { ...probe(HIGH), width: 1280, height: 720 };
  new Gated({ output() {}, error() {} }).configure(other);
  assert.equal(p.log.configured[1], other);
  assert.ok(p.log.warned.some((l) => l.includes("quality latency mode") && l.includes(BASELINE)));
});

test("installed class: where realtime encodes, configure passes the very object it was given", async () => {
  const p = page(() => true);
  installEncoderGate(p.as);
  const Gated = p.scope.VideoEncoder as unknown as Installed;
  assert.equal((await p.drive(Gated.isConfigSupported(probe(HIGH)))).supported, true);
  p.log.configured.length = 0;
  const live = probe(HIGH);
  new Gated({ output() {}, error() {} }).configure(live);
  assert.equal(p.log.configured[0], live);
  assert.deepEqual(p.log.warned, []);
});

test("installed class (finding 8): the static answer is the browser's: its normalized config for a probe, its own promise for anything else", async () => {
  const p = page(() => true);
  installEncoderGate(p.as);
  const Gated = p.scope.VideoEncoder as unknown as Installed;
  const asked = { ...probe(HIGH), unknownMember: 1 };
  const a = await p.drive(Gated.isConfigSupported(asked));
  assert.equal(a.supported, true);
  assert.ok(a.config !== asked && !("unknownMember" in (a.config as object)), "a copy without the unknown member, as the browser's class returns");
  assert.equal(p.log.asked[0], asked, "asked of the browser with the object Hang passed");
  // Not one of Hang's probes: the promise the browser's class returned, untouched.
  const vp8 = { codec: "vp8", width: 640, height: 480 };
  const before = p.answers.length;
  const mine = Gated.isConfigSupported(vp8);
  assert.equal(mine, p.answers[before]);
  assert.equal(p.log.asked.at(-1), vp8);
});

test("installed class: once per scope; nothing is changed where WebCodecs is missing; probes use the browser's class, not the subclass", async () => {
  const p = page(() => true);
  const first = installEncoderGate(p.as);
  const Gated = p.scope.VideoEncoder;
  assert.equal(installEncoderGate(p.as), first);
  assert.equal(p.scope.VideoEncoder, Gated, "not wrapped a second time");
  const bare = { ...page(() => true).scope, VideoEncoder: undefined };
  assert.equal(installEncoderGate(bare as unknown as GateScope), undefined);
  assert.equal(bare.VideoEncoder, undefined);
  const noFrame = page(() => true);
  const Native = noFrame.scope.VideoEncoder;
  assert.equal(installEncoderGate({ ...noFrame.scope, VideoFrame: undefined } as unknown as GateScope), undefined);
  assert.equal(noFrame.scope.VideoEncoder, Native);
  // A probe encoder is configured with exactly the gate's config: were it the subclass, a second
  // selection would have its realtime probe rewritten to the remembered quality mode.
  const q = page((c) => c.latencyMode === "quality");
  installEncoderGate(q.as);
  const G = q.scope.VideoEncoder as unknown as Installed;
  await q.drive(G.isConfigSupported(probe(BASELINE)));
  q.log.configured.length = 0;
  q.scope.performance.now = () => 1e6;
  await q.drive(G.isConfigSupported(probe(BASELINE)));
  assert.deepEqual(q.log.configured.map((c) => c.latencyMode), ["realtime", "quality"]);
});

test("console lines are made of codec strings, sizes and outcome codes only", () => {
  const base = { seq: 1, probe: probe(HIGH), evidence: "none" as const };
  assert.equal(decisionLine({ ...base, accepted: "realtime", verified: true, realtime: "prompt" }), undefined);
  assert.equal(
    decisionLine({ ...base, accepted: "quality", verified: true, realtime: "error", quality: "prompt" }),
    `call: H.264 realtime encoding gave no output here; sending video in quality latency mode (${HIGH} prefer-software 640x480: realtime=error quality=prompt)`,
  );
  assert.equal(
    decisionLine({ ...base, accepted: undefined, verified: false, refusal: "no_output", realtime: "empty", quality: "empty" }),
    `call: H.264 encoder candidate refused, no_output (${HIGH} prefer-software 640x480: realtime=empty quality=empty)`,
  );
  assert.equal(
    decisionLine({ ...base, accepted: "realtime", verified: false, realtime: "harness", quality: "harness" }),
    `call: H.264 encoder candidate could not be tested; the browser's own answer is used (${HIGH} prefer-software 640x480: realtime=harness quality=harness)`,
  );
});
