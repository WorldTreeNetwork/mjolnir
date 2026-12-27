// SPDX-License-Identifier: AGPL-3.0-or-later
// The allocating session ports (reader, publisher, video, audio) for the Hang adapter, review
// 07711e22 R1. Every constructor they call is injected (`HangDeps`), so node tests drive these exact
// factories, with the real lifecycle core, against constructor stubs. page/call-session.ts binds
// them to the pinned Hang publish/watch classes, the bridges and the browser.
//
// The contract (call/session.ts `Attempt`), applied at each step:
//   * `at.check()` after every await and BEFORE the next allocation: a late Credential.path result
//     after Leave allocates no Generation, Broadcast, Bridge, Player, canvas or interval.
//   * `at.own(release)` the moment a resource exists, one release per resource, so a throwing
//     release never skips the next, and a throwing constructor (Player, Encoder) leaves everything
//     built before it owned by the attempt, which the core closes on failure.
//   * EncryptBridge.retire is owned BEFORE `await bridge.start()`, so Leave or a rejection wakes the
//     pending start (retirement is the operation that does, pinned V5c), and the Broadcast is closed
//     only after retirement settles.
//   * Direct callbacks (bridge reports, Signal subscriptions, the stats interval, `remoteCanvas`) run
//     through `at.fence`, so none fires into a later page after the attempt ended.
//
// The structural types below are the subset of the pinned (moq 4a6f522) APIs this file uses. They
// are not yet compiled against the pinned Hang declarations; strict page typing is a separate item.
import { CALL_VIDEO_CODEC } from "../call/codec-policy.ts";
import { Outgoing, type OutgoingState } from "../call/media-state.ts";
import type { Attempt, CaptureTrack, Publisher, Reader, ReaderFacts, Rendition, SessionPorts } from "../call/session.ts";
import { VideoRetry, type VideoRetryState } from "./peer-view.ts";

/**
 * Pinned bridge report fields this file reads or passes on (bridge.ts `BridgeEvent`). Only `kind`
 * is acted on here; the rest is handed to `readerReport` unchanged for the page to show and log.
 */
export interface BridgeReport {
  kind: string;
  track?: string;
  error?: string;
  action?: string;
  reason?: string;
  epoch?: string;
  names?: readonly string[];
}

export interface Disposable {
  close(): void;
}

/** @moq/signals Getter subset. */
export interface Getter<T> {
  peek(): T;
  subscribe(fn: (v: T) => void): () => void;
}

export interface EncoderLike extends Disposable {
  out: {
    /** `enabled: false` while disabled, undefined until resolved (pinned EncoderOutput.catalog). */
    catalog: Getter<{ codec?: string; enabled?: boolean } | undefined>;
    error: Getter<unknown>;
    /** True while encoding: enabled, a track handed over (a subscriber), no error. Video encoder only. */
    active?: Getter<boolean>;
    /** The resolved WebCodecs config. Video encoder only. */
    resolved?: Getter<{ codec: string; width?: number; height?: number; framerate?: number } | undefined>;
    /** Running totals of what the encoder has produced (pinned EncoderOutput.stats). */
    stats?: Getter<{ frames?: number } | undefined>;
  };
}

export interface PlayerLike extends Disposable {
  video: {
    /**
     * `frameCount` counts encoded frames accepted for decoding, not pictures: diagnostics only.
     * `errors` counts the decoder's failures so far. `error` is a failure the decoder holds for
     * its current source (pinned watch/src/video/decoder.ts): it clears the picture and does not
     * set the renderer's own error.
     */
    out: { stats: Getter<{ frameCount?: number; errors?: number } | undefined>; error?: Getter<unknown> };
    /**
     * The rendition the player selected, by its ID in the catalog, its entry there, and why
     * selection failed (pinned watch/src/video/source.ts). The entry's `track` is the name of the
     * track it is read from, when that is not the ID (pinned hang/src/catalog/track.ts).
     */
    source?: { out?: { track?: Getter<string | undefined>; config?: Getter<{ track?: string } | undefined>; error?: Getter<unknown> } };
  };
  /**
   * The canvas renderer of both players (pinned watch/src/video/renderer.ts). `timestamp`: media
   * time of the frame painted last. `visible`: the tile is on screen in a shown tab; otherwise
   * nothing is downloaded. `error`: why drawing stopped.
   */
  renderer: { out: { timestamp: Getter<{ asMicros(): number } | undefined>; visible: Getter<boolean>; error: Getter<unknown> } };
  /** Absent on the video-only player used for the person's own stream. */
  audio?: { out: { stats: Getter<{ bytesReceived?: number } | undefined> } };
  broadcast?: { out?: { catalog?: Getter<{ video?: { renditions?: Record<string, { codec?: string; enabled?: boolean }> } } | undefined> } };
  /**
   * Close this person's video path and make another, leaving the broadcast, the clock and the audio
   * as they are (./video-player.ts). `video` and `renderer` are then other objects. Absent on a
   * player that cannot.
   */
  retryVideo?(): void;
}

export interface ReaderStatus {
  playback: string;
  superseded: boolean;
  olderStreamOnly: boolean;
  budgetExhausted: boolean;
}

/** One track as the bridge has it (bridge.ts `TrackState`); passed on to the page as read. */
export interface TrackStateLike {
  readonly name: string;
  readonly phase: string;
  readonly deliveredAt?: number | undefined;
  readonly startTimeouts?: number | undefined;
  readonly failure?: { readonly error?: string; readonly action?: string; readonly at: number } | undefined;
}

/** One remote person, as sampled twice a second and after each of their reader's reports. */
export interface PeerSample {
  label: string;
  codec?: string | undefined;
  /** Encoded frames accepted for decoding. Not pictures: shown as a diagnostic number only. */
  frames: number;
  /** The person's catalog lists an enabled video rendition; undefined until a catalog arrived. */
  video?: boolean | undefined;
  /** Audio bytes the player received so far; undefined when the player counts none. */
  audio?: number | undefined;
  /** Media time (µs) of the picture painted last on the tile; undefined when none was. */
  painted: number | undefined;
  /** The renderer reports the tile on screen in a shown tab. */
  visible: boolean;
  /** The renderer stopped drawing. */
  renderError: boolean;
  /** The decoder, or the source it reads, holds a failure: there is no picture and none is coming from it. */
  decodeError: boolean;
  /** How many times the decoder has failed so far; a rise since the last sample is a failure in between. */
  decodeFailures: number;
  /** The track name of the rendition the player selected, when known. */
  rendition: string | undefined;
  /** What the page is doing about a failure the decoder holds (peer-view.ts `VideoRetry`). */
  videoRetry: VideoRetryState;
  /** `DecryptBridge.tracks`; undefined where the bridge has none to read. */
  tracks: readonly TrackStateLike[] | undefined;
  /** `DecryptBridge.manifestRetryAt` is set. */
  manifestWaiting: boolean;
  /**
   * The reader has had no room for a new stream of this person for a minute (`DecryptBridge
   * .capacity.sustained`, mjolnir-zyuz). Read at every sample and never remembered here: it is
   * over in the sample after a stream the reader still holds was accepted.
   */
  readerFull: boolean;
}

export interface DecryptLike {
  readonly policy: { status: ReaderStatus };
  /** Read-only diagnostics (bridge.ts): a fresh copy on every read. */
  readonly tracks?: readonly TrackStateLike[];
  readonly manifestRetryAt?: number | undefined;
  readonly capacity?: { readonly sustained: boolean };
  announce(path: string): unknown;
  withdraw(path: string): void;
  reconcile(active: string[]): unknown;
  close(): Promise<boolean>;
}

export interface EncryptLike {
  start(): Promise<void>;
  retire(): Promise<boolean>;
}

export interface CredentialLike<G> {
  path(semantic: string): Promise<unknown>;
  produce(): G;
}

/** A captured track as the adapter sees it: the core's CaptureTrack plus its platform source. */
export interface MediaTrack<S> extends CaptureTrack {
  readonly media: S;
}

/** The MediaStreamTrack subset PlatformTrack uses. */
export interface TrackSource {
  readonly muted: boolean;
  stop(): void;
  addEventListener(type: "ended" | "mute" | "unmute", fn: () => void): void;
  removeEventListener(type: "ended" | "mute" | "unmute", fn: () => void): void;
}

/** A browser capture track: `ended` (incl. the browser's own stop-sharing control) and mute/unmute. */
export class PlatformTrack<T extends TrackSource> implements MediaTrack<T> {
  readonly media: T;
  constructor(media: T) {
    this.media = media;
  }
  stop() {
    this.media.stop();
  }
  onEnded(fn: () => void) {
    const h = () => fn();
    this.media.addEventListener("ended", h);
    return () => this.media.removeEventListener("ended", h);
  }
  onMuted(fn: (muted: boolean) => void) {
    const on = () => fn(true);
    const off = () => fn(false);
    this.media.addEventListener("mute", on);
    this.media.addEventListener("unmute", off);
    if (this.media.muted) fn(true);
    return () => {
      this.media.removeEventListener("mute", on);
      this.media.removeEventListener("unmute", off);
    };
  }
}

/**
 * The concrete types an instantiation binds: page/call-session.ts binds the pinned Hang, bridge and
 * DOM types (so tsc checks every real constructor against the props passed here); tests bind stubs.
 */
export interface HangTypes {
  /** Origin producer (relay, local plaintext, mirrors). */
  origin: unknown;
  /** Broadcast path (Path.Valid). */
  path: unknown;
  /** A producing generation. */
  generation: { readonly epoch: string };
  /** A connection's consume input. */
  input: unknown;
  credential: CredentialLike<this["generation"]>;
  policy: unknown;
  broadcast: Disposable;
  videoCapture: Disposable;
  audioCapture: Disposable;
  /** The captured platform track (the core's track media). */
  source: TrackSource;
  /** The same track, narrowed to the kind Video.Capture / Audio.Capture accept. */
  videoSource: unknown;
  audioSource: unknown;
  /** What a DecryptBridge connect resolves to (NetBroadcast.Consumer). */
  consumer: unknown;
  canvas: unknown;
}

export interface HangDeps<T extends HangTypes> {
  profile: string;
  kid: number;
  label: string;
  credential(label: string): T["credential"];
  path(s: string): T["path"];
  origins: { relayOut: T["origin"]; local: T["origin"]; mirror: T["origin"]; selfMirror: T["origin"] };
  localPath: T["path"];
  Broadcast: new (props: { origin: T["origin"]; enabled: boolean; name: T["path"]; stats: boolean; echoPath: undefined }) => T["broadcast"];
  EncryptBridge: new (o: { local: T["origin"]; localPath: T["path"]; relay: T["origin"]; path: T["path"]; generation: T["generation"]; report(e: BridgeReport): void }) => EncryptLike;
  DecryptBridge: new (o: {
    policy: T["policy"];
    credential: T["credential"];
    connect(epoch: string, signal: AbortSignal): Promise<T["consumer"] | undefined>;
    local: T["origin"];
    localPath: T["path"];
    report(e: BridgeReport): void;
  }) => DecryptLike;
  InstancePolicy: new (scope: { profile: string; kid: number; label: string; opaque: string }, ownEpoch: string | undefined) => T["policy"];
  /** followConnector(input, pathFor) from bridge.ts. */
  connector(input: T["input"], pathFor: (epoch: string) => T["path"]): (epoch: string, signal: AbortSignal) => Promise<T["consumer"] | undefined>;
  Player: new (props: { origin: T["origin"]; name: T["path"]; video: { canvas: T["canvas"]; backend: "2d" }; audio: { muted: boolean; volume: number } }) => PlayerLike;
  /**
   * Video-only remote playback (R4, ./video-player.ts): used whenever the audio receive gate is
   * closed, so no Audio.Source/Decoder/Emitter, AudioContext or worklet is ever constructed.
   */
  VideoPlayer: new (props: { origin: T["origin"]; name: T["path"]; video: { canvas: T["canvas"]; backend: "2d" } }) => PlayerLike;
  /** The track as a video / audio capture source, or undefined when its kind differs (refused, never cast). */
  videoSource(s: T["source"]): T["videoSource"] | undefined;
  audioSource(s: T["source"]): T["audioSource"] | undefined;
  VideoCapture: new (props: { source: T["videoSource"] }) => T["videoCapture"];
  VideoEncoder: new (name: string, props: { broadcast: T["broadcast"]; capture: T["videoCapture"]; enabled: boolean; config: { codec: typeof CALL_VIDEO_CODEC } }) => EncoderLike;
  AudioCapture: new (props: { source: T["audioSource"] }) => T["audioCapture"];
  AudioEncoder: new (name: string, props: { broadcast: T["broadcast"]; capture: T["audioCapture"]; enabled: boolean }) => EncoderLike;
  canvas(label: string): T["canvas"];
  /**
   * The real-encode gate over this page's `VideoEncoder` (./encoder-gate.ts), when the browser has
   * one. `begin` opens the record of one video publishing attempt: the answers the gate gives from
   * then on are that attempt's, and no other's.
   */
  gate?: { begin(): { verdict(): Promise<"supported" | "unsupported" | "encoder_error" | "inconclusive">; end(): void } };
  setInterval(fn: () => void, ms: number): unknown;
  clearInterval(h: unknown): void;
  /** The clock the video retries are counted on; `Date.now` when absent. */
  now?(): number;
}

export interface FactoryEvents<C = unknown> {
  /** Every remote reader, twice a second, and once more after a reader reported something. */
  peers(labels: PeerSample[]): void;
  remoteCanvas(label: string, canvas: C | undefined): void;
  /** Every report of a remote reader's DecryptBridge, as emitted (mjolnir-rurh.5.3). Read only. */
  readerReport?(label: string, e: BridgeReport): void;
  /**
   * Whether this browser is producing encoded audio for the microphone it publishes, when that
   * changes (mjolnir-hqdn.3); "unknown" when the microphone's encoder is gone.
   */
  outgoingAudio?(s: OutgoingState): void;
}

type Factories<T extends HangTypes> = Pick<SessionPorts<T["input"], MediaTrack<T["source"]>>, "reader" | "publisher" | "video" | "audio" | "classify"> & {
  /**
   * The person pressed Reconnect: every remote person's video that failed in this browser and was
   * given up on is built again (mjolnir-hqdn.2). Nothing for a video that holds no failure.
   */
  retryPeerVideo(): void;
};

/** Subscribe to a Signal through the attempt's fence. */
const watch = <T>(at: Attempt, s: Getter<T>, fn: (v: T) => void) => s.subscribe(at.fence(fn));
/** The same, delivering the current value first (a Signal's subscribe fires only on change). */
const watchNow = <T>(at: Attempt, s: Getter<T>, fn: (v: T) => void) => {
  const f = at.fence(fn);
  f(s.peek());
  return s.subscribe(f);
};
/** A track of the wrong kind never reaches a Capture: the attempt fails before anything is allocated. */
const kinded = <S>(s: S | undefined): S => {
  if (s === undefined) throw new Error("track_kind");
  return s;
};
/** How often the microphone's encoder is asked how many frames it has produced. */
export const OUTGOING_SAMPLE_MS = 1_000;
/** How long a video path that was just built may go without having said where its tile is. */
export const VISIBLE_UNKNOWN_MS = 2_000;
/** A resolved config's identity: codec, size and frame rate. Bitrate (grants) is never an input. */
const configKey = (c: { codec: string; width?: number; height?: number; framerate?: number } | undefined) =>
  c ? `${c.codec}/${c.width ?? 0}x${c.height ?? 0}@${c.framerate ?? 0}` : undefined;

export function hangFactories<T extends HangTypes>(d: HangDeps<T>, ev: FactoryEvents<T["canvas"]>): Factories<T> {
  /** The live generation's Broadcast, cleared by the generation's own release. */
  let broadcast: T["broadcast"] | undefined;
  const remotes = new Map<string, PeerSample>();
  const reportPeers = () => ev.peers([...remotes.values()].map((x) => ({ ...x })));
  /** One per remote reader that has a player: what a press of Reconnect does for its video. */
  const again = new Set<() => void>();
  const now = () => d.now?.() ?? Date.now();

  const reader = async (label: string, input: () => T["input"] | undefined, opts: { audio: boolean; ownEpoch?: string }, at: Attempt): Promise<Reader> => {
    const cred = d.credential(label);
    const opaque = String(await cred.path("call"));
    at.check(); // nothing below is allocated for a reader whose attempt ended during derivation
    const self = opts.ownEpoch !== undefined;
    const mirrorPath = d.path(self ? "self" : `mirror/${label}`);
    const listeners = new Set<(f: ReaderFacts) => void>();
    at.own(() => listeners.clear());
    let metadataDifference = false;
    let dec: DecryptLike | undefined = undefined;
    /** Take a sample of this person once the current report has been handled; set once a player exists. */
    let sampleSoon: (() => void) | undefined;
    let queued = false;
    const facts = (st: ReaderStatus): ReaderFacts => ({
      playback: st.playback === "ready",
      superseded: st.superseded,
      olderStreamOnly: st.olderStreamOnly,
      retryable: st.budgetExhausted || (st.playback !== "ready" && !st.olderStreamOnly),
      metadataDifference,
    });
    dec = new d.DecryptBridge({
      // Self: the policy compares the accepted (authenticated) epoch with this device's producing epoch.
      policy: new d.InstancePolicy({ profile: d.profile, kid: d.kid, label, opaque }, opts.ownEpoch),
      credential: cred,
      // Follows the CURRENT connection's input, so a reconnect resubscribes on the new one.
      connect: (epoch, signal) => {
        const i = input();
        return i === undefined ? Promise.resolve(undefined) : d.connector(i, (e) => d.path(`${label}/${opaque}/${e}`))(epoch, signal);
      },
      local: self ? d.origins.selfMirror : d.origins.mirror,
      localPath: mirrorPath,
      report: at.fence((e: BridgeReport) => {
        if (e.kind === "metadata_difference") metadataDifference = true;
        if (!self) ev.readerReport?.(label, e);
        sampleSoon?.();
        if (!dec) return;
        const f = facts(dec.policy.status);
        for (const l of listeners) l(f);
      }),
    });
    const bridge = dec;
    at.own(() => bridge.close());
    const handle: Reader = {
      announce: (path) => void bridge.announce(path),
      withdraw: (path) => bridge.withdraw(path),
      reconcile: (active) => void bridge.reconcile(active),
      onFacts: (fn) => {
        listeners.add(fn);
        return () => void listeners.delete(fn);
      },
    };
    if (self) return handle; // the self reader has no player: this device never renders its own media

    const canvas = d.canvas(label);
    // A throwing constructor leaves the DecryptBridge above owned: the core closes the attempt.
    // R4: muting Watch.Player does not stop its audio graph, so without the audio receive gate
    // the reader is the video-only composition and no audio object exists at all.
    const video = { canvas, backend: "2d" as const };
    const player = opts.audio
      ? new d.Player({ origin: d.origins.mirror, name: mirrorPath, video, audio: { muted: false, volume: 1 } })
      : new d.VideoPlayer({ origin: d.origins.mirror, name: mirrorPath, video });
    at.own(() => player.close());
    const r: PeerSample = { label, frames: 0, codec: undefined, video: undefined, audio: undefined, painted: undefined, visible: false, renderError: false, decodeError: false, decodeFailures: 0, rendition: undefined, videoRetry: "none", tracks: undefined, manifestWaiting: false, readerFull: false };
    // A failure the decoder holds is tried again by building the video path anew, a bounded number
    // of times and once more per press of Reconnect (mjolnir-hqdn.2). Decided on samples only.
    const retry = new VideoRetry();
    /** Failures and frames counted by video paths that were closed: what the page sees never goes down. */
    let failuresBefore = 0;
    let framesBefore = 0;
    /** Building the path again threw: there is no video path, and no further try. */
    let unbuilt = false;
    /**
     * A renderer that was just made reports the tile off screen until its observer has looked.
     * Until it has reported, and for no longer than this, the tile is where the path before it
     * last saw it: a rebuilt video is not called "not on screen" for being new.
     */
    let visibleUnknownUntil: number | undefined;
    let visibleBefore = false;
    /**
     * A rendition the player chose before this reader had its track. A person's catalog and the
     * list of their tracks arrive on two streams, in either order, and the mirror refuses a track
     * it does not have yet. The pinned player reads that refusal as the end of the rendition: it
     * reports no error and does not ask again. So the video path is built anew, once, when the
     * track is there. It happens when a camera comes back with another H.264 profile: the pinned
     * publisher gives new media a new track name (`video/1`).
     */
    let askedTooEarly: string | undefined;
    let asked: string | undefined;
    /** A bridge that does not say which tracks it has is taken to have it: then nothing is built. */
    const hasTrack = (name: string) => bridge.tracks?.some((t) => t.name === name) ?? true;
    /** The name of the track the chosen rendition is read from: what the bridge knows it by. */
    const chosenTrack = (): string | undefined => {
      const out = player.video.source?.out;
      const id = out?.track?.peek();
      return id === undefined ? undefined : (out?.config?.peek()?.track ?? id);
    };
    const chose = () => {
      const name = chosenTrack();
      if (name === asked) return; // the same track with other settings: it was asked for before
      asked = name;
      askedTooEarly = name !== undefined && !hasTrack(name) ? name : undefined;
    };
    let unbind: (() => void) | undefined;
    at.own(() => unbind?.());
    remotes.set(label, r);
    at.own(() => {
      if (remotes.get(label) === r) remotes.delete(label);
    });
    at.fence(() => ev.remoteCanvas(label, canvas))();
    at.own(() => ev.remoteCanvas(label, undefined));
    // A picture taken off the tile, and a failure of the renderer, the decoder or its source, are
    // sampled when they happen: "Video playing." must not outlast the picture by half a second.
    // They are watched on the video path in use, so again after each retry.
    const bind = () => {
      const offs = [
        watch(at, player.renderer.out.timestamp, (t) => t === undefined && r.painted !== undefined && sampleSoon?.()),
        watch(at, player.renderer.out.error, () => sampleSoon?.()),
        // The renderer's own report of where the tile is ends the doubt about a new path.
        watch(at, player.renderer.out.visible, () => void (visibleUnknownUntil = undefined)),
      ];
      if (player.video.out.error) offs.push(watch(at, player.video.out.error, () => sampleSoon?.()));
      const sourceError = player.video.source?.out?.error;
      if (sourceError) offs.push(watch(at, sourceError, () => sampleSoon?.()));
      asked = askedTooEarly = undefined;
      chose();
      const source = player.video.source?.out;
      if (source?.track) offs.push(watch(at, source.track, chose));
      if (source?.config) offs.push(watch(at, source.config, chose));
      unbind = () => {
        for (const off of offs) off();
      };
    };
    const framesNow = () => framesBefore + (player.video.out.stats.peek()?.frameCount ?? 0);
    const failuresNow = () => {
      const n = player.video.out.stats.peek()?.errors;
      return failuresBefore + (typeof n === "number" && Number.isFinite(n) ? n : 0);
    };
    const sample = at.fence(() => {
      // Only the decoder's own failure is tried again. A source with no rendition this browser can
      // play says so itself whenever the catalog changes; another decoder would be told the same.
      // First in the sample: everything below is then read from the path in use.
      const failed = player.retryVideo !== undefined && !unbuilt && retry.sample(now(), player.video.out.error?.peek() !== undefined);
      // Not a failure of the decoder, and not counted as one: at most once per choice of a rendition.
      const trackCame = askedTooEarly !== undefined && hasTrack(askedTooEarly);
      if (player.retryVideo && !unbuilt && (failed || trackCame)) {
        failuresBefore = failuresNow();
        framesBefore = framesNow();
        unbind?.();
        unbind = undefined;
        try {
          player.retryVideo();
          bind();
          visibleUnknownUntil = now() + VISIBLE_UNKNOWN_MS;
        } catch {
          unbuilt = true;
        }
      }
      r.videoRetry = retry.state;
      r.frames = framesNow();
      const catalog = player.broadcast?.out?.catalog?.peek();
      const renditions = Object.values(catalog?.video?.renditions ?? {});
      r.codec = renditions[0]?.codec;
      r.video = catalog ? renditions.some((v) => v.enabled !== false) : undefined;
      r.audio = player.audio?.out.stats.peek()?.bytesReceived;
      // Pictures, as opposed to input: what the renderer painted, and whether it is painting at all.
      const painted = player.renderer.out.timestamp.peek()?.asMicros();
      r.painted = typeof painted === "number" && Number.isFinite(painted) ? painted : undefined;
      const visible = player.renderer.out.visible.peek() === true;
      if (visible || (visibleUnknownUntil !== undefined && now() >= visibleUnknownUntil)) visibleUnknownUntil = undefined;
      r.visible = visibleUnknownUntil === undefined ? visible : visibleBefore;
      visibleBefore = r.visible;
      r.renderError = unbuilt || player.renderer.out.error.peek() !== undefined;
      r.decodeError = player.video.out.error?.peek() !== undefined || player.video.source?.out?.error?.peek() !== undefined;
      r.decodeFailures = failuresNow();
      r.rendition = chosenTrack();
      // The bridge's own state for each track (mjolnir-rurh.9.2.7): read on a timer, because a
      // wait that ends with nothing to report changes it silently, and after each report.
      r.tracks = bridge.tracks;
      r.manifestWaiting = bridge.manifestRetryAt !== undefined;
      // Also on a timer: a run of refusals grows old with no report.
      r.readerFull = bridge.capacity?.sustained === true;
      reportPeers();
    });
    sampleSoon = () => {
      if (queued) return;
      queued = true;
      // After the bridge finished the step it is reporting from, never inside it.
      queueMicrotask(() => {
        queued = false;
        sample();
      });
    };
    const tick = d.setInterval(sample, 500);
    at.own(() => d.clearInterval(tick));
    bind();
    const pressed = () => {
      retry.again(now());
      sampleSoon?.();
    };
    again.add(pressed);
    at.own(() => void again.delete(pressed));
    return handle;
  };

  const publisher = async (at: Attempt): Promise<Publisher> => {
    const own = d.credential(d.label);
    const opaque = String(await own.path("call"));
    at.check(); // fence BEFORE the Generation, Broadcast and Bridge exist
    const generation = own.produce();
    const b = new d.Broadcast({ origin: d.origins.local, enabled: true, name: d.localPath, stats: false, echoPath: undefined });
    let retiring: Promise<unknown> | undefined;
    // Runs last (registered first): close the Broadcast only once retirement has settled.
    at.own(() =>
      (retiring ?? Promise.resolve()).finally(() => {
        b.close();
      }),
    );
    broadcast = b;
    at.own(() => {
      if (broadcast === b) broadcast = undefined;
    });
    let failed = false;
    const failures = new Set<() => void>();
    const bridge = new d.EncryptBridge({
      local: d.origins.local,
      localPath: d.localPath,
      relay: d.origins.relayOut,
      path: d.path(`${d.label}/${opaque}/${generation.epoch}`),
      generation,
      report: at.fence((e: BridgeReport) => {
        if (e.kind !== "track_failed") return;
        failed = true;
        for (const f of failures) f();
      }),
    });
    // Registered BEFORE awaiting start: Leave or a rejection retires (and so wakes) the pending start.
    at.own(() => (retiring = bridge.retire().catch(() => false)));
    await bridge.start();
    at.check();
    return {
      epoch: generation.epoch,
      onFailed: (fn) => {
        if (failed) fn();
        failures.add(fn);
        return () => void failures.delete(fn);
      },
    };
  };

  /** Capture, then Encoder: each owned as soon as it exists, so an Encoder throw closes the Capture. */
  const rendition = <C extends Disposable>(at: Attempt, makeCapture: () => C, makeEncoder: (b: T["broadcast"], c: C) => EncoderLike, codecOf: (cat: { codec?: string; enabled?: boolean } | undefined) => string | undefined): Rendition => {
    const b = broadcast;
    if (!b) throw new Error("no broadcast");
    const capture = makeCapture();
    at.own(() => capture.close());
    const encoder = makeEncoder(b, capture);
    at.own(() => encoder.close());
    const { active, resolved } = encoder.out;
    return {
      // A catalog reporting the rendition disabled counts as withdrawn.
      onCatalog: (fn) => watch(at, encoder.out.catalog, (cat) => fn(cat?.enabled === false ? undefined : codecOf(cat))),
      onError: (fn) => watch(at, encoder.out.error, (err) => (err ? fn() : undefined)),
      // Audio encoders expose neither: demand is then always on and no config input exists.
      onActive: (fn) => (active ? watchNow(at, active, fn) : (fn(true), () => {})),
      onConfig: (fn) => (resolved ? watchNow(at, resolved, (c) => fn(configKey(c))) : () => {}),
    };
  };

  /**
   * The gate's record of each video publishing attempt, by its capture track. A track is acquired
   * for one attempt and stopped with it, so the key cannot outlive or be shared between attempts.
   */
  const gated = new WeakMap<object, { verdict(): ReturnType<Factories<T>["classify"]> }>();

  return {
    reader,
    publisher,
    retryPeerVideo: () => {
      for (const pressed of [...again]) pressed();
    },
    // Every video publisher — camera, screen share, any future rendition — is H.264 (USER decision).
    video: (kind, track, at) => {
      // Before Hang's encoder exists, so every question it asks falls inside this attempt; ended
      // with the attempt, which also stops a probe that is still running (review 2026-12-27, 3 and 6).
      const record = d.gate?.begin();
      if (record) {
        at.own(() => record.end());
        gated.set(track, record);
      }
      return rendition(
        at,
        () => new d.VideoCapture({ source: kinded(d.videoSource(track.media)) }),
        (broadcast, capture) => new d.VideoEncoder(kind === "camera" ? "video" : "screen", { broadcast, capture, enabled: true, config: { codec: CALL_VIDEO_CODEC } }),
        (cat) => cat?.codec,
      );
    },
    // R5: the page cannot derive Hang's coded size, so it never builds probes of its own. The gate
    // saw the exact probes Hang sent for this attempt and answers from those alone: `unsupported`
    // only when the browser itself refused every candidate, `encoder_error` when encoders reported
    // errors, `inconclusive` whenever neither can be shown (call/encode-probe.ts).
    classify: (track) => gated.get(track)?.verdict() ?? Promise.resolve("inconclusive"),
    audio: (track, at) =>
      rendition(
        at,
        // A bare track, never `{ track, kind: "voice" }`: the pinned encoder sends nothing while a
        // voice is silent, and `Outgoing` reads a count that stands still as a fault.
        () => new d.AudioCapture({ source: kinded(d.audioSource(track.media)) }),
        (broadcast, capture) => {
          const encoder = new d.AudioEncoder("audio", { broadcast, capture, enabled: true });
          // Whether encoded audio goes on being produced (mjolnir-hqdn.3), for as long as this
          // attempt lives. Registered before the timer exists, so it is said last: "unknown".
          const outgoing = new Outgoing();
          let said: OutgoingState = "unknown";
          const say = (s: OutgoingState) => {
            if (s === said) return;
            said = s;
            ev.outgoingAudio?.(s);
          };
          at.own(() => say("unknown"));
          const look = at.fence(() => say(outgoing.sample(now(), encoder.out.stats?.peek()?.frames)));
          const tick = d.setInterval(look, OUTGOING_SAMPLE_MS);
          at.own(() => d.clearInterval(tick));
          look();
          return encoder;
        },
        (cat) => (cat ? (cat.codec ?? "audio") : undefined),
      ),
  };
}
