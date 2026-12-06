// SPDX-License-Identifier: AGPL-3.0-or-later
// Hang/@moq adapter for the protected call session (design D1/D2/D4, amendment §1, §3).
//
// Ordering, attempt authority, reconnect handoff and teardown live in ../call/session.ts (tested
// in node against these ports). This file only binds those ports to the pinned Hang publish/watch,
// @moq/net transport and browser media APIs. It never logs, stores or reports a secret, token or URL;
// logs are the finite codes the core passes to `log`.
import { Connection, Origin, Path } from "@moq/net";
import { Credential } from "@moq/e2ee";
import * as Publish from "@moq/publish";
import * as Watch from "@moq/watch";
import { DecryptBridge, EncryptBridge, followConnector, type BridgeEvent } from "../bridge.ts";
import { InstancePolicy } from "../reader-policy.ts";
import type { Admission } from "../call/admission.ts";
import { contextFor } from "../call/credential.ts";
import { CALL_VIDEO_CODEC, capabilities, classifyH264 } from "../call/codec-policy.ts";
import type { AudioState, VideoState } from "../call/media-state.ts";
import { CallSession as Core, type CaptureTrack, type LogCode, type Reader, type ReaderFacts, type Rendition, type SessionPorts, type SessionState } from "../call/session.ts";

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

/** Every video publisher — camera, screen share, any future rendition — is built here, with H.264. */
function h264Encoder(name: string, broadcast: Publish.Broadcast, capture: Publish.Video.Capture, enabled: boolean) {
  return new Publish.Video.Encoder(name, { broadcast, capture, enabled, config: { codec: CALL_VIDEO_CODEC } } as never);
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
    let broadcast: Publish.Broadcast | undefined;
    const remotes = new Map<string, { label: string; frames: number; codec?: string }>();
    const reportPeers = () => ev.peers([...remotes.values()].map((x) => ({ label: x.label, codec: x.codec, frames: x.frames })));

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
      reader: async (label, input, opts): Promise<Reader> => {
        const cred = credential(label);
        const opaque = String(await cred.path("call"));
        const self = opts.ownEpoch !== undefined;
        // The self reader writes into its own throwaway mirror that nothing ever reads.
        const mirrorPath = Path.from(self ? "self" : `mirror/${label}`);
        const listeners = new Set<(f: ReaderFacts) => void>();
        let metadataDifference = false;
        let dec: DecryptBridge | undefined = undefined;
        const facts = (): ReaderFacts => {
          const st = dec!.policy.status;
          return {
            playback: st.playback === "ready",
            superseded: st.superseded,
            olderStreamOnly: st.olderStreamOnly,
            retryable: st.budgetExhausted || (st.playback !== "ready" && !st.olderStreamOnly),
            metadataDifference,
          };
        };
        dec = new DecryptBridge({
          // Self: the reader policy compares the accepted (authenticated) epoch with this device's
          // producing epoch (reader-policy.ts status.superseded).
          policy: new InstancePolicy({ profile: PROFILE, kid: p.kid, label, opaque }, opts.ownEpoch),
          credential: cred,
          // Follows the CURRENT connection's input, so a reconnect resubscribes on the new one.
          connect: (epoch, signal) => {
            const i = input();
            return i ? followConnector(i, (e) => Path.from(`${label}/${opaque}/${e}`))(epoch, signal) : Promise.resolve(undefined);
          },
          local: self ? selfMirror : mirror,
          localPath: mirrorPath,
          report: (e: BridgeEvent) => {
            if (e.kind === "metadata_difference") metadataDifference = true;
            if (!dec) return;
            const f = facts();
            for (const l of listeners) l(f);
          },
        });
        const onFacts = (fn: (f: ReaderFacts) => void) => {
          listeners.add(fn);
          return () => void listeners.delete(fn);
        };
        if (self) {
          const d = dec;
          return {
            announce: (path) => void d.announce(path),
            withdraw: (path) => d.withdraw(path),
            reconcile: (active) => void d.reconcile(active),
            onFacts,
            close: () => {
              listeners.clear();
              return d.close();
            },
          };
        }
        const d = dec;
        const canvas = document.createElement("canvas");
        canvas.dataset.label = label;
        const player = new Watch.Player({ origin: mirror, name: mirrorPath, video: { canvas, backend: "2d" }, audio: { muted: !opts.audio, volume: 1 } } as never);
        // muted (no native AudioEncoder+AudioDecoder+AudioWorklet): Hang's Player neither downloads
        // audio nor connects its emitter worklet (watch/src/player.ts audio.muted, audio/emitter.ts).
        const r = { label, frames: 0, codec: undefined as string | undefined };
        remotes.set(label, r);
        ev.remoteCanvas(label, canvas);
        const tick = window.setInterval(() => {
          r.frames = (player as never as { video: { out: { stats: { peek(): { frameCount?: number } | undefined } } } }).video.out.stats.peek()?.frameCount ?? 0;
          const cat = (player as never as { broadcast?: { out?: { catalog?: { peek(): unknown } } } }).broadcast?.out?.catalog?.peek?.() as
            | { video?: { renditions?: Record<string, { codec?: string }> } }
            | undefined;
          r.codec = Object.values(cat?.video?.renditions ?? {})[0]?.codec;
          reportPeers();
        }, 500);
        return {
          announce: (path) => void d.announce(path),
          withdraw: (path) => d.withdraw(path),
          reconcile: (active) => void d.reconcile(active),
          onFacts,
          close: async () => {
            listeners.clear();
            clearInterval(tick);
            remotes.delete(label);
            (player as unknown as { close?: () => void }).close?.();
            ev.remoteCanvas(label, undefined);
            return d.close();
          },
        };
      },
      publisher: async () => {
        const own = credential(p.label);
        const opaque = String(await own.path("call"));
        const generation = credential(p.label).produce();
        const b = new Publish.Broadcast({ origin: local, enabled: true, name: LOCAL, stats: false, echoPath: undefined } as never);
        const bridge = new EncryptBridge({
          local,
          localPath: LOCAL,
          relay: relayOut,
          path: Path.from(`${p.label}/${opaque}/${generation.epoch}`),
          generation,
          report: (e: BridgeEvent) => {
            if (e.kind === "track_failed") ev.state("publish_failed");
          },
        });
        try {
          await bridge.start();
        } catch (e) {
          (b as unknown as { close?: () => void }).close?.();
          throw e;
        }
        broadcast = b;
        return {
          epoch: generation.epoch,
          retire: async () => {
            broadcast = undefined;
            const ok = await bridge.retire().catch(() => false);
            (b as unknown as { close?: () => void }).close?.();
            return ok;
          },
        };
      },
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
      video: (kind, track): Rendition => {
        if (!broadcast) throw new Error("no broadcast");
        const capture = new Publish.Video.Capture({ source: (track as Track).media } as never);
        const encoder = h264Encoder(kind === "camera" ? "video" : "screen", broadcast, capture, true);
        return {
          onCatalog: (fn) => encoder.out.catalog.subscribe((cat) => fn((cat as { codec?: string } | undefined)?.codec)),
          onError: (fn) => encoder.out.error.subscribe((err) => (err ? fn() : undefined)),
          close: () => {
            encoder.close?.();
            capture.close?.();
          },
        };
      },
      audio: (track): Rendition => {
        if (!broadcast) throw new Error("no broadcast");
        const capture = new Publish.Audio.Capture({ source: (track as Track).media } as never);
        const encoder = new Publish.Audio.Encoder("audio", { broadcast, capture, enabled: true } as never);
        return {
          onCatalog: (fn) => encoder.out.catalog.subscribe((cat) => fn(cat ? (cat as { codec?: string }).codec ?? "audio" : undefined)),
          onError: (fn) => encoder.out.error.subscribe((err) => (err ? fn() : undefined)),
          close: () => {
            encoder.close?.();
            capture.close?.();
          },
        };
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
