// SPDX-License-Identifier: AGPL-3.0-or-later
// Browser binding of the real-encode H.264 gate (../call/encode-probe.ts, mjolnir-rurh.5.2).
//
// The pinned Hang encoder reaches WebCodecs through the global name `VideoEncoder`, and the build
// takes its sources byte for byte from the pin, so the page cannot hand it another class. Instead
// the global is replaced, once, by a subclass of the browser's own class that differs in two
// methods only:
//   * `isConfigSupported` asks the gate, which encodes for real before it says yes;
//   * `configure` passes the gate's `effective` config, so an encoder is configured under the
//     latency mode that produced output in the probe.
// Everything else — construction, encode, flush, state, events — is the browser's class untouched.
// The gate's own probes use the browser's class directly, never the subclass.
//
// The scope whose `VideoEncoder` is replaced is a parameter, so the installed class itself is
// tested (encoder-gate.test.ts) against a stand-in for the browser's class.
//
// Console lines are built from finite values only: Hang's codec strings, hardware preferences,
// sizes and outcome codes. No error text, URL or key reaches them.
import type { HangProbe } from "../call/codec-policy.ts";
import { EncoderGate, type GateDecision, type QualityProbe } from "../call/encode-probe.ts";


/** What the installer needs of a page: the two WebCodecs classes, a clock, timers and a console. */
export interface GateScope {
  VideoEncoder?: typeof VideoEncoder;
  VideoFrame?: typeof VideoFrame;
  performance: { now(): number };
  setTimeout(fn: () => void, ms: number): unknown;
  clearTimeout(handle: never): void;
  console: { warn(line: string): void };
}

const describe = (d: GateDecision) =>
  `${d.probe.codec} ${d.probe.hardwareAcceleration} ${d.probe.width}x${d.probe.height}: realtime=${d.realtime ?? "not_tried"} quality=${d.quality ?? "not_tried"}`;

/** The console line for one answer, or undefined when there is nothing to say. Finite values only. */
export function decisionLine(d: GateDecision): string | undefined {
  if (d.accepted === "realtime" && d.verified) return undefined;
  if (d.accepted === "quality") return `call: H.264 realtime encoding gave no output here; sending video in quality latency mode (${describe(d)})`;
  if (d.refusal) return `call: H.264 encoder candidate refused, ${d.refusal} (${describe(d)})`;
  return `call: H.264 encoder candidate could not be tested; the browser's own answer is used (${describe(d)})`;
}

const installed = new WeakMap<object, EncoderGate<VideoFrame>>();

/**
 * Install the gate over `scope.VideoEncoder`, once per scope. Returns undefined, and changes
 * nothing, where the scope has no `VideoEncoder` or `VideoFrame` (the capability gate reports that).
 */
export function installEncoderGate(scope: GateScope = globalThis as unknown as GateScope): EncoderGate<VideoFrame> | undefined {
  const had = installed.get(scope);
  if (had) return had;
  const Native = scope.VideoEncoder;
  const Frame = scope.VideoFrame;
  if (typeof Native !== "function" || typeof Frame !== "function") return undefined;
  /** The picture a probe feeds: mid-gray I420. Its only job is to make the encoder put a chunk out. */
  const gray = (width: number, height: number, timestamp: number): VideoFrame => {
    const chroma = Math.ceil(width / 2) * Math.ceil(height / 2);
    return new Frame(new Uint8Array(width * height + 2 * chroma).fill(0x80), { format: "I420", codedWidth: width, codedHeight: height, timestamp });
  };
  const gate = new EncoderGate<VideoFrame>({
    // Read at call time, so the page's capability stubs in acceptance tests still apply.
    isConfigSupported: (config) => Native.isConfigSupported(config as VideoEncoderConfig),
    encoder: (init) => {
      const e = new Native({ output: () => init.output(), error: () => init.error() });
      return {
        get state() {
          return e.state;
        },
        configure: (c: HangProbe | QualityProbe) => e.configure(c),
        encode: (f, o) => e.encode(f, o),
        flush: () => e.flush(),
        close: () => e.close(),
      };
    },
    frame: gray,
    timers: { set: (fn, ms) => scope.setTimeout(fn, ms), clear: (h) => scope.clearTimeout(h as never) },
    now: () => scope.performance.now(),
    ambiguous: (c) =>
      scope.console.warn(`call: H.264 latency mode not applied, measured sizes disagree (${c.codec} ${c.hardwareAcceleration} ${c.width}x${c.height})`),
  });
  gate.onDecision((d) => {
    const line = decisionLine(d);
    if (line) scope.console.warn(line);
  });
  class GatedVideoEncoder extends Native {
    static override isConfigSupported(config: VideoEncoderConfig): Promise<VideoEncoderSupport> {
      return gate.isConfigSupported(config) as Promise<VideoEncoderSupport>;
    }
    override configure(config: VideoEncoderConfig): void {
      super.configure(gate.effective(config));
    }
  }
  scope.VideoEncoder = GatedVideoEncoder;
  installed.set(scope, gate);
  return gate;
}
