// SPDX-License-Identifier: AGPL-3.0-or-later
// Hang/@moq adapter for the protected call session (design D1/D2/D4, amendment §1, §3).
//
// Ordering, attempt authority, reconnect handoff and teardown live in ../call/session.ts; the
// allocating factories live in ./ports.ts (both node-tested). This file binds them to the pinned Hang
// publish/watch classes, @moq/net transport and browser media APIs. It never logs, stores or reports a secret, token or URL;
// logs are the finite codes the core passes to `log`.
import { Connection, Origin, Path } from "@moq/net";
import { Credential } from "@moq/e2ee";
import * as Publish from "@moq/publish";
import * as Watch from "@moq/watch";
import { DecryptBridge, EncryptBridge, followConnector } from "../bridge.ts";
import { hangFactories } from "./ports.ts";
import { InstancePolicy } from "../reader-policy.ts";
import type { Admission } from "../call/admission.ts";
import { contextFor } from "../call/credential.ts";
import { capabilities, classifyH264 } from "../call/codec-policy.ts";
import type { AudioState, VideoState } from "../call/media-state.ts";
import { CallSession as Core, type CaptureTrack, type LogCode, type ReaderFacts, type SessionPorts, type SessionState } from "../call/session.ts";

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
  video(kind: "camera" | "screen", s: VideoState): void;
  audio(s: AudioState): void;
  receive(code: "audio_receive_ok" | "audio_receive_api_missing"): void;
  peer(label: string, facts: ReaderFacts): void;
  peers(labels: { label: string; codec?: string; frames: number }[]): void;
  remoteCanvas(label: string, canvas: HTMLCanvasElement | undefined): void;
}

const g = globalThis as unknown as Record<string, unknown>;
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

/** A captured MediaStreamTrack as the core sees it. */
class Track implements CaptureTrack {
  readonly media: MediaStreamTrack;
  constructor(media: MediaStreamTrack) {
    this.media = media;
  }
  stop() {
    this.media.stop();
  }
}

const LOG_TEXT: Record<LogCode, string> = {
  relay_connect_failed: "call: relay connect failed",
  reader_failed: "call: remote reader failed",
  publish_failed: "call: publish setup failed",
  rendition_failed: "call: media encoder setup failed",
};

export class CallSession {
  readonly #core: Core<Origin.Producer>;

  constructor(p: SessionParams, ev: SessionEvents) {
    // Hosted, same-origin worklets/workers from the versioned directory this chunk was loaded from.
    const base = new URL("./", import.meta.url);
    Publish.assets(base);
    Watch.assets(base);

    const credential = (label: string) => new Credential({ context: enc.encode(contextFor(p.owner, p.room, label)), kid: p.kid, secret: p.secret });
    const relayOut = new Origin.Producer(); // what we publish (EncryptBridge writes here only)
    const local = new Origin.Producer(); // plaintext, never attached to a session
    const mirror = new Origin.Producer(); // decrypted remote media, never attached to a session
    const selfMirror = new Origin.Producer(); // self reader output, never attached and never read
    // Allocating factories (page/ports.ts): attempt-owned, node-tested against constructor stubs.
    const factories = hangFactories(
      {
        profile: PROFILE,
        kid: p.kid,
        label: p.label,
        credential,
        path: (s: string) => Path.from(s),
        origins: { relayOut, local, mirror, selfMirror },
        localPath: LOCAL,
        Broadcast: Publish.Broadcast as never,
        EncryptBridge: EncryptBridge as never,
        DecryptBridge: DecryptBridge as never,
        InstancePolicy: InstancePolicy as never,
        connector: (input: Origin.Producer, pathFor: (e: string) => Path.Valid) => followConnector(input, pathFor),
        Player: Watch.Player as never,
        VideoCapture: Publish.Video.Capture as never,
        VideoEncoder: Publish.Video.Encoder as never,
        AudioCapture: Publish.Audio.Capture as never,
        AudioEncoder: Publish.Audio.Encoder as never,
        canvas: (label: string) => {
          const c = document.createElement("canvas");
          c.dataset.label = label;
          return c;
        },
        setInterval: (fn: () => void, ms: number) => window.setInterval(fn, ms),
        clearInterval: (h: unknown) => window.clearInterval(h as number),
      },
      { peers: ev.peers, remoteCanvas: (label, canvas) => ev.remoteCanvas(label, canvas as HTMLCanvasElement | undefined) },
    );

    const ports: SessionPorts<Origin.Producer> = {
      caps,
      timers: { set: (fn, ms) => setTimeout(fn, ms), clear: (h) => clearTimeout(h as number) },
      newInput: () => new Origin.Producer(),
      closeInput: (input) => input.close(),
      dial: async (url, input) =>
        (await Connection.connect({
          url: new URL(url),
          websocket: { enabled: false },
          publish: relayOut.consume(),
          consume: input,
        } as never)) as never,
      announcements: (input) => {
        const ann = input.announced();
        return {
          next: () => ann.next(),
          synced: () => ann.synced.peek(),
          onSynced: (fn) => ann.synced.subscribe(() => fn()),
          close: () => (ann as unknown as { close?: () => void }).close?.(),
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
        return new Track(tracks[0]);
      },
      classify: (track) => {
        const s = (track as Track).media.getSettings();
        return classifyH264(g.VideoEncoder ? (cfg) => (g.VideoEncoder as typeof VideoEncoder).isConfigSupported(cfg as never) : undefined, {
          width: 16 * Math.max(1, Math.floor((s.width ?? 640) / 16)),
          height: 16 * Math.max(1, Math.floor((s.height ?? 480) / 16)),
          framerate: s.frameRate ?? 30,
        });
      },
      log: (code) => console.warn(LOG_TEXT[code]),
    };

    this.#core = new Core(
      { label: p.label, removedLabels: p.removedLabels, relays: p.relays, token: () => p.admission.token },
      { state: ev.state, video: ev.video, audio: ev.audio, receive: ev.receive, peer: ev.peer },
      ports,
    );
  }

  get closed() {
    return this.#core.closed;
  }
  join() {
    return this.#core.join();
  }
  reconnect() {
    return this.#core.reconnect();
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
