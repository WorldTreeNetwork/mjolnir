// SPDX-License-Identifier: AGPL-3.0-or-later
// H.264 publisher policy (USER, Duke 2026-12-06: "H.264 for now, full compatibility pls") and the
// explicit-evidence classifier for `video_codec_unsupported` (PARENT A1, advise 38840270).
//
// Every browser call video publisher — camera, screen share, any new rendition — passes this exact
// codec prefix to the pinned Hang encoder, which keeps its own isConfigSupported, quantizer and
// encode probes over full RFC 6381 avc1 strings. There is no selector and no fallback to another
// codec. Hang's `required` prefix filter means only its avc1 candidates are ever tried for this prefix.
//
// Latency mode (mjolnir-rurh.5.2, 2026-12-27): Hang asks for `latencyMode: "realtime"` only. Where a
// browser gives no output for H.264 under realtime (Firefox 161 on macOS), encode-probe.ts lets the
// same avc1 candidates run under `latencyMode: "quality"` instead. That changes how the sender's
// encoder is tuned and nothing else: the codec family, the Annex B output, the catalog and the
// encrypted frames a receiver gets are the same, so the reason for H.264 only (the native path
// decodes H.264) is untouched. VP8 would have worked in that Firefox too and is not used.
export const CALL_VIDEO_CODEC = "avc1" as const;

/** The avc1 strings Hang 4a6f522 tries (js/publish/src/video/encoder.ts #bestCodec), all profiles. */
export const HANG_AVC1_CANDIDATES = ["avc1.640028", "avc1.4D401F", "avc1.42E01E"] as const;
export const HARDWARE_PREFERENCES = ["prefer-hardware", "prefer-software"] as const;

/**
 * One probe exactly as Hang 4a6f522 `#bestCodec` sends it for an avc1 candidate: its coded size,
 * target frame rate, `bitrate` = its `ceiling(codec, dimensions, target)`, constant bitrate mode,
 * realtime latency, the pass's hardware preference and Annex B output.
 */
export interface HangProbe {
  codec: string;
  width: number;
  height: number;
  framerate: number;
  bitrate: number;
  bitrateMode: "constant";
  latencyMode: "realtime";
  hardwareAcceleration: "prefer-hardware" | "prefer-software";
  avc: { format: "annexb" };
}

/** Typed by the probe it receives, so the DOM `VideoEncoder.isConfigSupported` fits without a cast. */
type IsConfigSupported = (config: HangProbe) => Promise<{ supported?: boolean }>;

const PROBE_MEMBERS: ReadonlySet<string> = new Set(["codec", "width", "height", "framerate", "bitrate", "bitrateMode", "latencyMode", "hardwareAcceleration", "avc", "hevc"]);

/**
 * Whether `c` is exactly a capability probe Hang 4a6f522 sends for an avc1 candidate: these members
 * and no other. Hang's own object also has `hevc: undefined` for an avc1 candidate, which is
 * allowed; `hevc` with a value, any further member, or anything more inside `avc` is another
 * question, and the page leaves it to the browser.
 */
export const isHangProbe = (c: unknown): c is HangProbe => {
  const p = c as (Partial<HangProbe> & { hevc?: unknown }) | null;
  return (
    typeof p === "object" && p !== null &&
    Object.keys(p).every((k) => PROBE_MEMBERS.has(k)) && p.hevc === undefined &&
    (HANG_AVC1_CANDIDATES as readonly unknown[]).includes(p.codec) &&
    (HARDWARE_PREFERENCES as readonly unknown[]).includes(p.hardwareAcceleration) &&
    Number.isInteger(p.width) && p.width! > 0 && Number.isInteger(p.height) && p.height! > 0 &&
    typeof p.framerate === "number" && p.framerate > 0 &&
    Number.isInteger(p.bitrate) && p.bitrate! > 0 &&
    p.bitrateMode === "constant" && p.latencyMode === "realtime" &&
    typeof p.avc === "object" && p.avc !== null && p.avc.format === "annexb" && Object.keys(p.avc).length === 1
  );
};
const exact = isHangProbe;

/**
 * Classify H.264 availability from explicit answers to the configurations Hang itself would attempt
 * (review R5: no weaker-probe or monotonicity assumption).
 *
 * `unsupported` only when `probes` is a set of exact Hang probes covering at least every avc1
 * candidate of Hang's software pass (which it always runs; the hardware pass is browser-dependent),
 * and every one answered `supported: false`. Anything else — no probes (the page cannot derive
 * Hang's coded size, which depends on its internal capture scale and slot ceilings), a weaker or
 * malformed probe, a missing candidate, a throw or a non-boolean answer — is `inconclusive`: the
 * caller keeps waiting and may report `video_unavailable`, never `video_codec_unsupported`.
 * `supported` means only that a candidate may work; liveness still needs an emitted avc1 catalog.
 */
export async function classifyH264(isConfigSupported: IsConfigSupported | undefined, probes: readonly HangProbe[] | undefined): Promise<"supported" | "unsupported" | "inconclusive"> {
  if (typeof isConfigSupported !== "function" || !probes?.length) return "inconclusive";
  if (!probes.every(exact)) return "inconclusive";
  const software = new Set(probes.filter((p) => p.hardwareAcceleration === "prefer-software").map((p) => p.codec));
  if (!HANG_AVC1_CANDIDATES.every((c) => software.has(c))) return "inconclusive";
  for (const p of probes) {
    let r: { supported?: boolean };
    try {
      r = await isConfigSupported({ ...p, avc: { ...p.avc } });
    } catch {
      return "inconclusive";
    }
    if (r?.supported === true) return "supported";
    if (r?.supported !== false) return "inconclusive";
  }
  return "unsupported";
}

export interface CapabilityGlobals {
  isSecureContext?: boolean;
  VideoEncoder?: unknown;
  VideoDecoder?: unknown;
  AudioEncoder?: unknown;
  AudioDecoder?: unknown;
  AudioWorkletNode?: unknown;
  WebTransport?: unknown;
  getUserMedia?: unknown;
  getDisplayMedia?: unknown;
}

export interface Capabilities {
  secure: boolean;
  transport: boolean;
  videoPublish: boolean;
  videoWatch: boolean;
  audioPublish: boolean;
  audioWatch: boolean;
  screen: boolean;
}

/**
 * Native-only capability gate, evaluated BEFORE any audio/video path is constructed (§4: no polyfill).
 * Audio: AudioEncoder, AudioDecoder and AudioWorkletNode together gate BOTH the publish and the watch
 * path (the agreed §4 gate, R4); publishing also needs getUserMedia. Video is independent.
 */
export function capabilities(g: CapabilityGlobals): Capabilities {
  const secure = g.isSecureContext === true;
  const fn = (v: unknown) => typeof v === "function";
  const audio = secure && fn(g.AudioEncoder) && fn(g.AudioDecoder) && fn(g.AudioWorkletNode);
  return {
    secure,
    transport: secure && fn(g.WebTransport),
    videoPublish: secure && fn(g.VideoEncoder) && fn(g.getUserMedia),
    videoWatch: secure && fn(g.VideoDecoder),
    audioPublish: audio && fn(g.getUserMedia),
    audioWatch: audio,
    screen: secure && fn(g.VideoEncoder) && fn(g.getDisplayMedia),
  };
}
