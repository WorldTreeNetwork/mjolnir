// SPDX-License-Identifier: AGPL-3.0-or-later
// Hang/@moq adapter for the protected call session (design D1/D2/D4, amendment §1, §3).
//
// Ordering, attempt authority, reconnect handoff and teardown live in ../call/session.ts; the
// allocating factories live in ./ports.ts (both node-tested). This file binds them to the pinned Hang
// publish/watch classes, @moq/net transport and browser media APIs. It never logs, stores or reports a secret, token or URL;
// logs are the finite codes the core passes to `log`.
import { Connection, Origin, Path, type Broadcast as NetBroadcast } from "@moq/net";
import { Credential } from "@moq/e2ee";
import * as Publish from "@moq/publish";
import * as Watch from "@moq/watch";
import { DecryptBridge, EncryptBridge, followConnector } from "../bridge.ts";
import { hangFactories, PlatformTrack, type HangTypes, type PeerSample } from "./ports.ts";
import { InstancePolicy } from "../reader-policy.ts";
import { CallPlayer, VideoOnlyPlayer } from "./video-player.ts";
import type { Admission } from "../call/admission.ts";
import { contextFor } from "../call/credential.ts";
import { capabilities } from "../call/codec-policy.ts";
import { installEncoderGate } from "./encoder-gate.ts";
import { note, noteLine, type TrackNote } from "./peer-view.ts";
import type { AudioState, DevicePhase, OutgoingState, VideoState } from "../call/media-state.ts";
import { CallSession as Core, type LogCode, type MediaKind, type ReaderFacts, type SessionPorts, type SessionState } from "../call/session.ts";

const PROFILE = "moq-e2ee-01-wip";
const enc = new TextEncoder();
const LOCAL = Path.from("local");

export interface SessionParams {
  secret: CryptoKey;
  kid: number;
  owner: string;
  room: string;
  label: string;
  admission: Admission;
  removedLabels: string[];
  relays: string[];
}

export interface SessionEvents {
  state(code: SessionState): void;
  /** The person's choice for a camera, microphone or screen share changed (mjolnir-hqdn.1). */
  intent(kind: MediaKind, on: boolean): void;
  /** What may be said about a device changed: off, waiting, starting, live, stopping or failed (mjolnir-hqdn.5). */
  device(kind: MediaKind, phase: DevicePhase): void;
  video(kind: "camera" | "screen", s: VideoState): void;
  audio(s: AudioState): void;
  /**
   * Whether this browser goes on producing encoded audio for its microphone (mjolnir-hqdn.3):
   * evidence that sound is leaving the encoder here, never that anybody hears it.
   */
  outgoingAudio(s: OutgoingState): void;
  receive(code: "audio_receive_ok" | "audio_receive_api_missing"): void;
  peer(label: string, facts: ReaderFacts): void;
  peers(labels: PeerSample[]): void;
  remoteCanvas(label: string, canvas: HTMLCanvasElement | undefined): void;
  /** A remote person's track failed, is being replaced, or came back (mjolnir-rurh.5.3). */
  peerTrack(label: string, n: TrackNote): void;
}

// Feature detection: the DOM lib declares these always present; Partial models a browser without them.
const g: Partial<typeof globalThis> = globalThis;
const caps = () =>
  capabilities({
    isSecureContext: globalThis.isSecureContext,
    VideoEncoder: g.VideoEncoder,
    VideoDecoder: g.VideoDecoder,
    AudioEncoder: g.AudioEncoder,
    AudioDecoder: g.AudioDecoder,
    AudioWorkletNode: g.AudioWorkletNode,
    WebTransport: g.WebTransport,
    getUserMedia: navigator.mediaDevices?.getUserMedia?.bind(navigator.mediaDevices),
    getDisplayMedia: navigator.mediaDevices?.getDisplayMedia?.bind(navigator.mediaDevices),
  });

/** The pinned Hang, e2ee, bridge and DOM types this page binds the factories to (checked by tsc). */
interface Bound extends HangTypes {
  origin: Origin.Producer;
  path: Path.Valid;
  generation: ReturnType<Credential["produce"]>;
  input: Origin.Producer;
  credential: Credential;
  policy: InstancePolicy;
  broadcast: Publish.Broadcast;
  videoCapture: Publish.Video.Capture;
  audioCapture: Publish.Audio.Capture;
  source: MediaStreamTrack;
  videoSource: Publish.Video.StreamTrack;
  audioSource: Publish.Audio.StreamTrack;
  consumer: NetBroadcast.Consumer;
  canvas: HTMLCanvasElement;
}
// Narrowed by the track's own kind (getUserMedia/getDisplayMedia set it); a mismatch is refused.
const isVideo = (t: MediaStreamTrack): t is Publish.Video.StreamTrack => t.kind === "video";
const isAudio = (t: MediaStreamTrack): t is Publish.Audio.StreamTrack => t.kind === "audio";
type Track = PlatformTrack<MediaStreamTrack>;

/** Console lines about remote tracks per session; a subscription that keeps failing must not flood it. */
const NOTE_LINES = 200;

const LOG_TEXT: Record<LogCode, string> = {
  relay_connect_failed: "call: relay connect failed",
  reader_failed: "call: remote reader failed",
  publish_failed: "call: publish setup failed",
  rendition_failed: "call: media encoder setup failed",
};

export class CallSession {
  readonly #core: Core<Origin.Producer, Track>;
  /** A press of Reconnect also builds again every person's video that failed in this browser (mjolnir-hqdn.2). */
  readonly #retryPeerVideo: () => void;

  constructor(p: SessionParams, ev: SessionEvents) {
    // Hosted, same-origin worklets/workers from the versioned directory this chunk was loaded from.
    const base = new URL("./", import.meta.url);
    Publish.assets(base);
    Watch.assets(base);

    // Before any encoder exists: Hang's H.264 probes are answered by a real encode (mjolnir-rurh.5.2).
    const gate = installEncoderGate();

    const credential = (label: string) => new Credential({ context: enc.encode(contextFor(p.owner, p.room, label)), kid: p.kid, secret: p.secret });
    const relayOut = new Origin.Producer(); // what we publish (EncryptBridge writes here only)
    const local = new Origin.Producer(); // plaintext, never attached to a session
    const mirror = new Origin.Producer(); // decrypted remote media, never attached to a session
    const selfMirror = new Origin.Producer(); // self reader output, never attached and never read
    let lines = 0;
    // Allocating factories (page/ports.ts): attempt-owned, node-tested against constructor stubs.
    const factories = hangFactories<Bound>(
      {
        profile: PROFILE,
        kid: p.kid,
        label: p.label,
        credential,
        path: (s: string) => Path.from(s),
        origins: { relayOut, local, mirror, selfMirror },
        localPath: LOCAL,
        Broadcast: Publish.Broadcast,
        EncryptBridge: EncryptBridge,
        DecryptBridge: DecryptBridge,
        InstancePolicy: InstancePolicy,
        connector: (input: Origin.Producer, pathFor: (e: string) => Path.Valid) => followConnector(input, pathFor),
        Player: CallPlayer,
        VideoPlayer: VideoOnlyPlayer,
        videoSource: (t) => (isVideo(t) ? t : undefined),
        audioSource: (t) => (isAudio(t) ? t : undefined),
        VideoCapture: Publish.Video.Capture,
        VideoEncoder: Publish.Video.Encoder,
        AudioCapture: Publish.Audio.Capture,
        AudioEncoder: Publish.Audio.Encoder,
        canvas: (label: string) => {
          const c = document.createElement("canvas");
          c.dataset.label = label;
          return c;
        },
        gate,
        setInterval: (fn: () => void, ms: number) => window.setInterval(fn, ms),
        clearInterval: (h: unknown) => window.clearInterval(h as number),
      },
      {
        peers: ev.peers,
        remoteCanvas: ev.remoteCanvas,
        outgoingAudio: ev.outgoingAudio,
        // The reader's own reports, checked (peer-view.ts `note`): one console line with the reason,
        // and the page's per-person indication. Nothing here feeds back into the reader.
        readerReport: (label, e) => {
          const n = note(e);
          if (!n) return;
          const line = noteLine(label, n);
          if (line && lines < NOTE_LINES) console.warn(++lines === NOTE_LINES ? `${line} (no further lines about remote tracks in this call)` : line);
          ev.peerTrack(label, n);
        },
      },
    );

    this.#retryPeerVideo = factories.retryPeerVideo;

    const ports: SessionPorts<Origin.Producer, Track> = {
      caps,
      timers: { set: (fn, ms) => setTimeout(fn, ms), clear: (h) => clearTimeout(h as number) },
      newInput: () => new Origin.Producer(),
      closeInput: (input) => input.close(),
      dial: (url, input) =>
        Connection.connect({
          url: new URL(url),
          websocket: { enabled: false },
          publish: relayOut.consume(),
          consume: input,
        }),
      announcements: (input) => {
        const ann = input.announced();
        return {
          next: () => ann.next(),
          synced: () => ann.synced.peek(),
          onSynced: (fn) => ann.synced.subscribe(() => fn()),
          close: () => ann.close(),
        };
      },
      ...factories,
      acquire: async (kind) => {
        const md = navigator.mediaDevices;
        const stream =
          kind === "camera"
            ? await md.getUserMedia({ video: true, audio: false })
            : kind === "screen"
              ? await md.getDisplayMedia({ video: true, audio: false })
              : await md.getUserMedia({ audio: true, video: false });
        const tracks = kind === "microphone" ? stream.getAudioTracks() : stream.getVideoTracks();
        for (const extra of tracks.slice(1)) extra.stop();
        if (!tracks[0]) throw Object.assign(new Error("no track"), { name: "NotFoundError" });
        return new PlatformTrack(tracks[0]);
      },
      log: (code) => console.warn(LOG_TEXT[code]),
    };

    this.#core = new Core(
      { label: p.label, removedLabels: p.removedLabels, relays: p.relays, token: () => p.admission.token },
      { state: ev.state, intent: ev.intent, device: ev.device, video: ev.video, audio: ev.audio, receive: ev.receive, peer: ev.peer },
      ports,
    );
  }

  get superseded() {
    return this.#core.superseded;
  }
  get closed() {
    return this.#core.closed;
  }
  /** What the person has switched on: the buttons are drawn from this, never from a copy. */
  get wants() {
    return this.#core.wants;
  }
  /** What may be said about each device now. */
  get devices() {
    return this.#core.devices;
  }
  /** Start the camera again after a failure; nothing for a camera that is switched off. */
  retryVideo() {
    return this.#core.retryVideo();
  }
  join() {
    return this.#core.join();
  }
  reconnect() {
    return this.#core.reconnect();
  }
  /** The Reconnect button: reconnect once joined, join again before that (mjolnir-hqdn). */
  retry() {
    this.#retryPeerVideo();
    return this.#core.retry();
  }
  resume() {
    return this.#core.resume();
  }
  camera(on: boolean) {
    return this.#core.camera(on);
  }
  screen(on: boolean) {
    return this.#core.screen(on);
  }
  microphone(on: boolean) {
    return this.#core.microphone(on);
  }
  leave() {
    return this.#core.leave();
  }
}
