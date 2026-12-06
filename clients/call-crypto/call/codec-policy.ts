// SPDX-License-Identifier: AGPL-3.0-or-later
// H.264 publisher policy (USER, Duke 2026-12-06: "H.264 for now, full compatibility pls") and the
// explicit-evidence classifier for `video_codec_unsupported` (PARENT A1, advise 38840270).
//
// Every browser call video publisher — camera, screen share, any new rendition — passes this exact
// codec prefix to the pinned Hang encoder, which keeps its own isConfigSupported, quantizer and
// realtime probes over full RFC 6381 avc1 strings. There is no selector and no fallback.
export const CALL_VIDEO_CODEC = "avc1" as const;

/** The avc1 strings Hang 4a6f522 tries (js/publish/src/video/encoder.ts #bestCodec), all profiles. */
export const HANG_AVC1_CANDIDATES = ["avc1.640028", "avc1.4D401F", "avc1.42E01E"] as const;
export const HARDWARE_PREFERENCES = ["prefer-hardware", "prefer-software"] as const;

export interface ProbeTarget {
  width: number;
  height: number;
  framerate: number;
}

type IsConfigSupported = (config: Record<string, unknown>) => Promise<{ supported?: boolean }>;

/**
 * Classify H.264 availability with a typed capability result.
 *
 * Each probe is WEAKER than Hang's own (same codec string, size, framerate, realtime mode, Annex B and
 * hardware preference, but no bitrate or bitrate mode). Adding constraints cannot make an unsupported
 * config supported, so "every weaker probe returned supported:false" implies Hang's stricter probes
 * fail too: that, and only that, is `unsupported`. Any throw, cancellation or non-boolean answer is
 * `inconclusive` (the caller keeps waiting / reports `video_unavailable`), never `unsupported`.
 * `supported` means only that a candidate may work; liveness still needs an emitted avc1 catalog.
 */
export async function classifyH264(isConfigSupported: IsConfigSupported | undefined, target: ProbeTarget): Promise<"supported" | "unsupported" | "inconclusive"> {
  if (typeof isConfigSupported !== "function") return "inconclusive"; // api_missing is decided elsewhere
  let falses = 0;
  let total = 0;
  for (const codec of HANG_AVC1_CANDIDATES)
    for (const hardwareAcceleration of HARDWARE_PREFERENCES) {
      total += 1;
      let r: { supported?: boolean };
      try {
        r = await isConfigSupported({ codec, width: target.width, height: target.height, framerate: target.framerate, latencyMode: "realtime", hardwareAcceleration, avc: { format: "annexb" } });
      } catch {
        return "inconclusive";
      }
      if (r?.supported === true) return "supported";
      if (r?.supported === false) falses += 1;
      else return "inconclusive";
    }
  return falses === total ? "unsupported" : "inconclusive";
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
