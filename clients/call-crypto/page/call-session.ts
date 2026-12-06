// SPDX-License-Identifier: AGPL-3.0-or-later
// The protected call session: relay connection, H.264 publisher behind EncryptBridge, and one
// DecryptBridge + Watch.Player per remote label (design D1/D2/D4, amendment §1, §3).
// Loaded only after bootstrap (dynamic import from boot.ts). Reports state through callbacks; it
// never logs, stores or reports a secret, token or URL.
import { Connection, Origin, Path } from "@moq/net";
import { Credential } from "@moq/e2ee";
import * as Publish from "@moq/publish";
import * as Watch from "@moq/watch";
import { DecryptBridge, EncryptBridge, followConnector, type BridgeEvent } from "../bridge.ts";
import { InstancePolicy } from "../reader-policy.ts";
import { Admission } from "../call/admission.ts";
import { contextFor } from "../call/credential.ts";
import { CALL_VIDEO_CODEC, capabilities, classifyH264 } from "../call/codec-policy.ts";
import { AudioAvailability, VideoAvailability, captureFailure, type AudioState, type VideoState } from "../call/media-state.ts";
import { admissionUrl, redact } from "../call/relay-config.ts";

const PROFILE = "moq-e2ee-01-wip";
const enc = new TextEncoder();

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
  state(code: string): void;
  video(kind: "camera" | "screen", s: VideoState): void;
  audio(s: AudioState): void;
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

interface VideoSlot {
  avail: VideoAvailability;
  encoder?: Publish.Video.Encoder;
  capture?: Publish.Video.Capture;
  track?: MediaStreamTrack;
  dispose: (() => void)[];
}

interface Remote {
  label: string;
  dec: DecryptBridge;
  player: Watch.Player;
  canvas: HTMLCanvasElement;
  frames: number;
  codec?: string;
}

export class CallSession {
  readonly #p: SessionParams;
  readonly #ev: SessionEvents;
  #session: { close(): void; closed: PromiseLike<unknown> } | undefined;
  #relayOut = new Origin.Producer(); // what we publish (EncryptBridge writes here only)
  #relayIn = new Origin.Producer(); // what we consume (announcements + remote media)
  #local = new Origin.Producer(); // plaintext, never attached to a session
  #mirror = new Origin.Producer(); // decrypted remote media, never attached to a session
  #broadcast?: Publish.Broadcast;
  #bridge?: EncryptBridge;
  #camera: VideoSlot;
  #screen: VideoSlot;
  #audio = new AudioAvailability((s) => this.#ev.audio(s));
  #audioAttempt = 0;
  #audioTrack?: MediaStreamTrack;
  #audioEncoder?: Publish.Audio.Encoder;
  #remotes = new Map<string, Remote>();
  #closed = false;
  #timers: number[] = [];

  constructor(p: SessionParams, ev: SessionEvents) {
    this.#p = p;
    this.#ev = ev;
    const timers = { set: (fn: () => void, ms: number) => setTimeout(fn, ms), clear: (h: unknown) => clearTimeout(h as number) };
    this.#camera = { avail: new VideoAvailability(timers, (s) => ev.video("camera", s)), dispose: [] };
    this.#screen = { avail: new VideoAvailability(timers, (s) => ev.video("screen", s)), dispose: [] };
    // Hosted, same-origin worklets/workers from the versioned directory this chunk was loaded from.
    const base = new URL("./", import.meta.url);
    Publish.assets(base);
    Watch.assets(base);
  }

  #credential(label: string) {
    return new Credential({ context: enc.encode(contextFor(this.#p.owner, this.#p.room, label)), kid: this.#p.kid, secret: this.#p.secret });
  }

  async connect(): Promise<boolean> {
    const c = caps();
    if (!c.transport) {
      this.#ev.state("transport_api_missing");
      return false;
    }
    this.#ev.state("connecting");
    for (const relay of this.#p.relays) {
      try {
        const s = await Connection.connect({
          url: new URL(admissionUrl(relay, this.#p.admission.token)),
          websocket: { enabled: false },
          publish: this.#relayOut.consume(),
          consume: this.#relayIn,
        } as never);
        this.#session = s as never;
        void (s as unknown as { closed: PromiseLike<unknown> }).closed.then(() => {
          if (!this.#closed) this.#ev.state("reconnect_failed");
        });
        this.#ev.state("connected");
        void this.#feed(this.#relayIn);
        return true;
      } catch (e) {
        // Bounded, redacted: never the URL (it carries the admission token) or the error object.
        console.warn(`call: relay connect failed: ${redact(String((e as Error)?.name ?? "error"))}`);
      }
    }
    this.#ev.state("reconnect_failed");
    return false;
  }

  /** Reconnect with the CURRENT admission token (a refresh paste only changes that token). */
  async reconnect(): Promise<boolean> {
    const old = this.#session;
    const next = new Origin.Producer();
    this.#relayIn = next;
    const ok = await this.connect();
    old?.close();
    return ok;
  }

  async startPublishing() {
    const opaque = String(await this.#credential(this.#p.label).path("call"));
    const generation = this.#credential(this.#p.label).produce();
    const LOCAL = Path.from("local");
    this.#broadcast = new Publish.Broadcast({ origin: this.#local, enabled: true, name: LOCAL, stats: false, echoPath: undefined } as never);
    this.#bridge = new EncryptBridge({
      local: this.#local,
      localPath: LOCAL,
      relay: this.#relayOut,
      path: Path.from(`${this.#p.label}/${opaque}/${generation.epoch}`),
      generation,
      report: (e: BridgeEvent) => {
        if (e.kind === "track_failed") this.#ev.state("publish_track_failed");
      },
    });
    await this.#bridge.start();
    await Promise.all([this.camera(true), this.microphone(true)]);
  }

  // ---- video (camera / screen): independent capture, explicit-evidence states ----
  async #startVideo(slot: VideoSlot, name: string, acquire: () => Promise<MediaStream>) {
    // No rendition without the encrypted broadcast: a catalog with nowhere to publish is not "live".
    if (!this.#broadcast || this.#closed) return;
    const attempt = slot.avail.newAttempt();
    slot.avail.conditions(attempt, { enabled: true });
    const c = caps();
    if (!c.videoPublish) return slot.avail.failed(attempt, "api_missing");
    let track: MediaStreamTrack;
    try {
      track = (await acquire()).getVideoTracks()[0];
      if (!track) throw Object.assign(new Error("no track"), { name: "NotFoundError" });
    } catch (e) {
      const f = captureFailure(e);
      return slot.avail.failed(attempt, f === "api_missing" ? "api_missing" : f);
    }
    if (attempt !== slot.avail.attempt) return track.stop();
    slot.track = track;
    slot.capture = new Publish.Video.Capture({ source: track } as never);
    slot.encoder = h264Encoder(name, this.#broadcast!, slot.capture, true);
    const enc = slot.encoder;
    slot.dispose.push(
      enc.out.catalog.subscribe((cat) => {
        const codec = (cat as { codec?: string } | undefined)?.codec;
        if (codec) slot.avail.emitted(attempt, codec);
      }),
      enc.out.error.subscribe((err) => {
        if (err) slot.avail.failed(attempt, "encoder_error");
      }),
    );
    // Demand: the EncryptBridge is this rendition's consumer once started; capture is ready now.
    slot.avail.conditions(attempt, { captureReady: true, demand: this.#bridge !== undefined });
    // Explicit capability evidence, in parallel with Hang's own probes (never from a timer).
    const s = track.getSettings();
    const verdict = await classifyH264(g.VideoEncoder ? (cfg) => (g.VideoEncoder as typeof VideoEncoder).isConfigSupported(cfg as never) : undefined, {
      width: 16 * Math.max(1, Math.floor((s.width ?? 640) / 16)),
      height: 16 * Math.max(1, Math.floor((s.height ?? 480) / 16)),
      framerate: s.frameRate ?? 30,
    });
    if (verdict === "unsupported") slot.avail.failed(attempt, "codec_unsupported");
  }

  #stopVideo(slot: VideoSlot, why: "mute" | "replace" | "leave") {
    slot.avail.fence(why);
    for (const d of slot.dispose.splice(0)) d();
    slot.encoder?.close?.();
    slot.capture?.close?.();
    slot.track?.stop();
    slot.encoder = slot.capture = slot.track = undefined;
  }

  async camera(on: boolean) {
    this.#stopVideo(this.#camera, on ? "replace" : "mute");
    if (on) await this.#startVideo(this.#camera, "video", () => navigator.mediaDevices.getUserMedia({ video: true, audio: false }));
  }

  async screen(on: boolean) {
    this.#stopVideo(this.#screen, on ? "replace" : "mute");
    if (on) await this.#startVideo(this.#screen, "screen", () => navigator.mediaDevices.getDisplayMedia({ video: true, audio: false }));
  }

  // ---- audio: its own capture and capability gate, before any audio path is constructed ----
  async microphone(on: boolean) {
    this.#audioEncoder?.close?.();
    this.#audioTrack?.stop();
    this.#audioEncoder = this.#audioTrack = undefined;
    if (!on) return this.#audio.fence("mute");
    if (!this.#broadcast || this.#closed) return;
    const attempt = (this.#audioAttempt = this.#audio.newAttempt());
    if (!caps().audioPublish) return this.#audio.failed(attempt, "api_missing");
    try {
      this.#audioTrack = (await navigator.mediaDevices.getUserMedia({ audio: true, video: false })).getAudioTracks()[0];
      if (!this.#audioTrack) throw Object.assign(new Error("no track"), { name: "NotFoundError" });
    } catch (e) {
      return this.#audio.failed(attempt, captureFailure(e));
    }
    const capture = new Publish.Audio.Capture({ source: this.#audioTrack } as never);
    this.#audioEncoder = new Publish.Audio.Encoder("audio", { broadcast: this.#broadcast, capture, enabled: true } as never);
    this.#audioEncoder.out?.catalog?.subscribe?.((cat: unknown) => {
      if (cat) this.#audio.live(attempt);
    });
  }

  // ---- remote labels ----
  async #feed(origin: Origin.Producer) {
    const ann = origin.announced();
    for (let ev = await ann.next(); ev && !this.#closed; ev = await ann.next()) {
      const parts = String(ev.prefix).split("/");
      if (parts.length !== 3) continue;
      const [label] = parts;
      if (label === this.#p.label || this.#p.removedLabels.includes(label)) continue;
      const remote = await this.#remote(label);
      if (ev.kind === "present" || ev.kind === "available") remote.dec.announce(String(ev.prefix));
      else remote.dec.withdraw(String(ev.prefix));
    }
  }

  async #remote(label: string): Promise<Remote> {
    const have = this.#remotes.get(label);
    if (have) return have;
    const credential = this.#credential(label);
    const opaque = String(await credential.path("call"));
    const mirror = Path.from(`mirror/${label}`);
    const dec = new DecryptBridge({
      policy: new InstancePolicy({ profile: PROFILE, kid: this.#p.kid, label, opaque }),
      credential,
      connect: (epoch, signal) => followConnector(this.#relayIn, (e) => Path.from(`${label}/${opaque}/${e}`))(epoch, signal),
      local: this.#mirror,
      localPath: mirror,
      report: () => {},
    });
    const canvas = document.createElement("canvas");
    canvas.dataset.label = label;
    const player = new Watch.Player({ origin: this.#mirror, name: mirror, video: { canvas, backend: "2d" }, audio: { muted: false, volume: 1 } } as never);
    const r: Remote = { label, dec, player, canvas, frames: 0 };
    this.#remotes.set(label, r);
    this.#ev.remoteCanvas(label, canvas);
    const tick = window.setInterval(() => {
      r.frames = (player as never as { video: { out: { stats: { peek(): { frameCount?: number } | undefined } } } }).video.out.stats.peek()?.frameCount ?? 0;
      const cat = (player as never as { broadcast?: { out?: { catalog?: { peek(): unknown } } } }).broadcast?.out?.catalog?.peek?.() as
        | { video?: { renditions?: Record<string, { codec?: string }> } }
        | undefined;
      r.codec = Object.values(cat?.video?.renditions ?? {})[0]?.codec;
      this.#ev.peers([...this.#remotes.values()].map((x) => ({ label: x.label, codec: x.codec, frames: x.frames })));
    }, 500);
    this.#timers.push(tick);
    return r;
  }

  /** Leave: stop media, close bridges and session, drop references. Never reused after. */
  async leave() {
    if (this.#closed) return;
    this.#closed = true;
    for (const t of this.#timers.splice(0)) clearInterval(t);
    this.#stopVideo(this.#camera, "leave");
    this.#stopVideo(this.#screen, "leave");
    this.#audioEncoder?.close?.();
    this.#audioTrack?.stop();
    this.#audio.fence("leave");
    for (const r of this.#remotes.values()) {
      r.player.close?.();
      await r.dec.close().catch(() => false);
      this.#ev.remoteCanvas(r.label, undefined);
    }
    this.#remotes.clear();
    await this.#bridge?.retire().catch(() => false);
    this.#broadcast?.close?.();
    this.#session?.close();
    this.#session = undefined;
  }
}
