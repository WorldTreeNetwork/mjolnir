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
// Console lines are built from finite values only: Hang's codec strings, hardware preferences,
// sizes and outcome codes. No error text, URL or key reaches them.
import type { HangProbe } from "../call/codec-policy.ts";
import { EncoderGate, type GateDecision, type QualityProbe } from "../call/encode-probe.ts";

/** The picture a probe feeds: mid-gray I420. Its only job is to make the encoder put a chunk out. */
function gray(width: number, height: number, timestamp: number): VideoFrame {
  const chroma = Math.ceil(width / 2) * Math.ceil(height / 2);
  return new VideoFrame(new Uint8Array(width * height + 2 * chroma).fill(0x80), { format: "I420", codedWidth: width, codedHeight: height, timestamp });
}

const describe = (d: GateDecision) =>
  `${d.probe.codec} ${d.probe.hardwareAcceleration} ${d.probe.width}x${d.probe.height}: realtime=${d.realtime ?? "not_tried"} quality=${d.quality ?? "not_tried"}`;

function log(d: GateDecision) {
  if (d.accepted === "realtime") return;
  if (d.accepted === "quality") {
    console.warn(`call: H.264 realtime encoding gave no output here; sending video in quality latency mode (${describe(d)})`);
  } else console.warn(`call: H.264 encoder candidate refused, ${d.refusal} (${describe(d)})`);
}

let installed: EncoderGate<VideoFrame> | undefined;

/**
 * Install the gate over the global `VideoEncoder`, once per page. Returns undefined, and changes
 * nothing, where the browser has no `VideoEncoder` or `VideoFrame` (the capability gate reports that).
 */
export function installEncoderGate(): EncoderGate<VideoFrame> | undefined {
  if (installed) return installed;
  const g: Partial<typeof globalThis> = globalThis;
  const Native = g.VideoEncoder;
  if (typeof Native !== "function" || typeof g.VideoFrame !== "function") return undefined;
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
    timers: { set: (fn, ms) => setTimeout(fn, ms), clear: (h) => clearTimeout(h as number) },
  });
  gate.onDecision(log);
  class GatedVideoEncoder extends Native {
    static override isConfigSupported(config: VideoEncoderConfig): Promise<VideoEncoderSupport> {
      return gate.isConfigSupported(config) as Promise<VideoEncoderSupport>;
    }
    override configure(config: VideoEncoderConfig): void {
      super.configure(gate.effective(config));
    }
  }
  globalThis.VideoEncoder = GatedVideoEncoder;
  installed = gate;
  return gate;
}
