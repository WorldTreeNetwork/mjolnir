// SPDX-License-Identifier: AGPL-3.0-or-later
// C3 client review R4 (mjolnir-rurh.9.12) on the ACTUAL pinned @moq/watch (moq 4a6f5224), run by
// scripts/test-watch-pinned.sh inside the frozen workspace. A real Hang catalog track carrying a
// supported Opus audio rendition AND an H.264 video rendition is published over an in-process
// origin. Every audio API the page could touch is a counting spy (or absent):
//   * VideoOnlyPlayer, with each of AudioEncoder / AudioDecoder / AudioWorkletNode missing:
//     zero AudioContext, AudioWorkletNode, AudioDecoder, AudioEncoder constructions and zero
//     worklet loads, while the video rendition is selected and the decoder enabled;
//   * control: the real Watch.Player with audio muted, same catalog, DOES construct an
//     AudioContext / schedule the worklet — so the detector is live, not vacuous.
import { afterEach, beforeEach, expect, mock, test } from "bun:test";
import path from "node:path";
import * as Catalog from "@moq/hang/catalog";
import * as Json from "@moq/json";
import { Origin, Path, Time } from "@moq/net";

// Bun cannot load Vite's `?worklet` imports; the graph imports this module even when nothing runs.
const WATCH_SRC = path.join(process.env.MOQ_ROOT ?? "", "js", "watch", "src");
mock.module(path.join(WATCH_SRC, "audio", "render-worklet.ts") + "?worklet", () => ({ default: async () => "blob:fake-render" }));

const { VideoOnlyPlayer } = await import("./video-player.ts");
const { Player } = await import("@moq/watch");

type Counts = Record<"AudioContext" | "AudioWorkletNode" | "AudioDecoder" | "AudioEncoder" | "addModule", number>;
let counts: Counts;
const NAMES = ["AudioContext", "AudioWorkletNode", "AudioDecoder", "AudioEncoder", "VideoDecoder"] as const;
const saved = new Map<string, PropertyDescriptor | undefined>();

function install(name: string, value: unknown) {
  if (!saved.has(name)) saved.set(name, Object.getOwnPropertyDescriptor(globalThis, name));
  Object.defineProperty(globalThis, name, { value, configurable: true, writable: true });
}
function remove(name: string) {
  if (!saved.has(name)) saved.set(name, Object.getOwnPropertyDescriptor(globalThis, name));
  Reflect.deleteProperty(globalThis, name);
}

// Every audio API present and SUPPORTED unless a case removes one: the dangerous configuration.
function spies(missing: (typeof NAMES)[number] | undefined) {
  counts = { AudioContext: 0, AudioWorkletNode: 0, AudioDecoder: 0, AudioEncoder: 0, addModule: 0 };
  const c = counts;
  install("AudioContext", class {
    state = "running";
    sampleRate = 48000;
    destination = {};
    currentTime = 0;
    baseLatency = 0;
    outputLatency = 0;
    audioWorklet = { addModule: async () => void c.addModule++ };
    constructor() {
      c.AudioContext++;
    }
    addEventListener() {}
    removeEventListener() {}
    resume() {
      return Promise.resolve();
    }
    suspend() {
      return Promise.resolve();
    }
    getOutputTimestamp() {
      return { contextTime: 0, performanceTime: 0 };
    }
    close() {
      return Promise.resolve();
    }
  });
  install("AudioWorkletNode", class {
    port = { postMessage() {}, onmessage: null, addEventListener() {}, removeEventListener() {}, start() {}, close() {} };
    context: unknown;
    constructor(context: unknown) {
      c.AudioWorkletNode++;
      this.context = context; // the decoder's ring reads worklet.context.outputLatency
    }
    connect() {}
    disconnect() {}
  });
  install("AudioDecoder", Object.assign(class {
    constructor() {
      c.AudioDecoder++;
    }
  }, { isConfigSupported: async (config: unknown) => ({ supported: true, config }) }));
  install("AudioEncoder", Object.assign(class {
    constructor() {
      c.AudioEncoder++;
    }
  }, { isConfigSupported: async (config: unknown) => ({ supported: true, config }) }));
  // Inert: frames never decode here; the cases assert selection and enablement, not pixels.
  install("VideoDecoder", Object.assign(class {
    state = "unconfigured";
    decodeQueueSize = 0;
    configure() {
      this.state = "configured";
    }
    decode() {}
    flush() {
      return Promise.resolve();
    }
    reset() {}
    close() {
      this.state = "closed";
    }
  }, { isConfigSupported: async (config: unknown) => ({ supported: true, config }) }));
  if (missing) remove(missing);
}

afterEach(() => {
  for (const [name, d] of saved) {
    if (d) Object.defineProperty(globalThis, name, d);
    else Reflect.deleteProperty(globalThis, name);
  }
  saved.clear();
});

let k = 0n;
beforeEach(() => {
  k = 0n;
});
const key = () => Time.Timestamp.unscaled(k++);

const catalog: Catalog.Root = {
  video: {
    renditions: {
      camera: Catalog.VideoConfigSchema.parse({ codec: "avc1.42E01E", container: { kind: "legacy" }, codedWidth: 640, codedHeight: 360, bitrate: 800_000 }),
    },
  },
  audio: {
    renditions: {
      audio: Catalog.AudioConfigSchema.parse({ codec: "opus", sampleRate: 48000, numberOfChannels: 1, container: { kind: "legacy" }, bitrate: 32_000 }),
    },
  },
};

/** A remote broadcast whose catalog track carries the audio + video catalog. */
function remote() {
  const owner = new Origin.Producer();
  const name = Path.from("t/owner/room/alice");
  const published = owner.route(name).broadcast;
  const track = published.createTrack(Catalog.TRACK, { compression: "none" });
  const producer = new Json.Snapshot.Producer<Catalog.Root>({ track, deltas: false });
  producer.update(catalog, key());
  return { owner, name, close: () => (producer.finish(), owner.close()) };
}

async function settle(cond: () => boolean, what: string) {
  for (let i = 0; i < 400; i++) {
    if (cond()) return;
    await new Promise((r) => setTimeout(r, 5));
  }
  throw new Error(`timeout: ${what}`);
}

// Runs first so no failure in a later case can mask that the spies are live.
test("control: the real Watch.Player, muted, with the same catalog constructs audio (detector is live)", async () => {
  spies(undefined);
  const r = remote();
  const player = new Player({ origin: r.owner, name: r.name, video: { visible: "always" }, audio: { muted: true, volume: 1 } });
  try {
    await settle(() => counts.AudioContext > 0 || counts.addModule > 0, "Player audio warm-up");
    expect(counts.AudioContext + counts.addModule).toBeGreaterThan(0);
  } finally {
    player.close();
    r.close();
  }
});

for (const missing of [undefined, "AudioEncoder", "AudioDecoder", "AudioWorkletNode"] as const) {
  test(`video-only player: remote audio catalog, ${missing ?? "all audio APIs present"} missing → no audio object, video selected`, async () => {
    spies(missing);
    const r = remote();
    const player = new VideoOnlyPlayer({ origin: r.owner, name: r.name, video: { canvas: undefined, backend: "2d", visible: "always" } });
    try {
      await settle(() => player.video.source.out.track.peek() !== undefined, "video rendition selected");
      expect(player.video.source.out.track.peek()).toBe("camera");
      expect(player.broadcast.out.catalog.peek()?.audio?.renditions?.audio?.codec).toBe("opus"); // the audio catalog DID arrive
      expect(player.video.in.enabled.peek()).toBe(true);
      // Give any audio effect every chance to run.
      for (let i = 0; i < 20; i++) await new Promise((res) => setTimeout(res, 2));
      expect(counts).toEqual({ AudioContext: 0, AudioWorkletNode: 0, AudioDecoder: 0, AudioEncoder: 0, addModule: 0 });
      expect("audio" in player).toBe(false);
    } finally {
      player.close();
      r.close();
    }
  });
}
