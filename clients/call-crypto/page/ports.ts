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
import type { Attempt, CaptureTrack, Publisher, Reader, ReaderFacts, Rendition, SessionPorts } from "../call/session.ts";

/** Pinned bridge report kinds this file reads (bridge.ts `BridgeEvent`). */
export interface BridgeReport {
  kind: string;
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
  };
}

export interface PlayerLike extends Disposable {
  video: { out: { stats: Getter<{ frameCount?: number } | undefined> } };
  broadcast?: { out?: { catalog?: Getter<{ video?: { renditions?: Record<string, { codec?: string }> } } | undefined> } };
}

export interface ReaderStatus {
  playback: string;
  superseded: boolean;
  olderStreamOnly: boolean;
  budgetExhausted: boolean;
}

export interface DecryptLike {
  readonly policy: { status: ReaderStatus };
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
  produce(): G & { readonly epoch: string };
}

/** A captured track as the adapter sees it: the core's CaptureTrack plus the platform track. */
export interface MediaTrack extends CaptureTrack {
  readonly media: unknown;
}

/** The MediaStreamTrack subset PlatformTrack uses. */
export interface TrackSource {
  readonly muted: boolean;
  stop(): void;
  addEventListener(type: "ended" | "mute" | "unmute", fn: () => void): void;
  removeEventListener(type: "ended" | "mute" | "unmute", fn: () => void): void;
}

/** A browser capture track: `ended` (incl. the browser's own stop-sharing control) and mute/unmute. */
export class PlatformTrack<T extends TrackSource> implements MediaTrack {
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

export interface HangDeps<O, P, G, In> {
  profile: string;
  kid: number;
  label: string;
  credential(label: string): CredentialLike<G>;
  path(s: string): P;
  origins: { relayOut: O; local: O; mirror: O; selfMirror: O };
  localPath: P;
  Broadcast: new (props: { origin: O; enabled: boolean; name: P; stats: boolean; echoPath: undefined }) => Disposable;
  EncryptBridge: new (o: { local: O; localPath: P; relay: O; path: P; generation: G; report(e: BridgeReport): void }) => EncryptLike;
  DecryptBridge: new (o: {
    policy: unknown;
    credential: CredentialLike<G>;
    connect(epoch: string, signal: AbortSignal): Promise<unknown>;
    local: O;
    localPath: P;
    report(e: BridgeReport): void;
  }) => DecryptLike;
  InstancePolicy: new (scope: { profile: string; kid: number; label: string; opaque: string }, ownEpoch: string | undefined) => unknown;
  /** followConnector(input, pathFor) from bridge.ts. */
  connector(input: In, pathFor: (epoch: string) => P): (epoch: string, signal: AbortSignal) => Promise<unknown>;
  Player: new (props: { origin: O; name: P; video: { canvas: unknown; backend: "2d" }; audio: { muted: boolean; volume: number } }) => PlayerLike;
  VideoCapture: new (props: { source: unknown }) => Disposable;
  VideoEncoder: new (name: string, props: { broadcast: Disposable; capture: Disposable; enabled: boolean; config: { codec: string } }) => EncoderLike;
  AudioCapture: new (props: { source: unknown }) => Disposable;
  AudioEncoder: new (name: string, props: { broadcast: Disposable; capture: Disposable; enabled: boolean }) => EncoderLike;
  canvas(label: string): unknown;
  setInterval(fn: () => void, ms: number): unknown;
  clearInterval(h: unknown): void;
}

export interface FactoryEvents {
  peers(labels: { label: string; codec?: string; frames: number }[]): void;
  remoteCanvas(label: string, canvas: unknown): void;
}

type Factories<In> = Pick<SessionPorts<In>, "reader" | "publisher" | "video" | "audio">;

/** Subscribe to a Signal through the attempt's fence. */
const watch = <T>(at: Attempt, s: Getter<T>, fn: (v: T) => void) => s.subscribe(at.fence(fn));
/** The same, delivering the current value first (a Signal's subscribe fires only on change). */
const watchNow = <T>(at: Attempt, s: Getter<T>, fn: (v: T) => void) => {
  const f = at.fence(fn);
  f(s.peek());
  return s.subscribe(f);
};
/** A resolved config's identity: codec, size and frame rate. Bitrate (grants) is never an input. */
const configKey = (c: { codec: string; width?: number; height?: number; framerate?: number } | undefined) =>
  c ? `${c.codec}/${c.width ?? 0}x${c.height ?? 0}@${c.framerate ?? 0}` : undefined;

export function hangFactories<O, P, G, In>(d: HangDeps<O, P, G, In>, ev: FactoryEvents): Factories<In> {
  /** The live generation's Broadcast, cleared by the generation's own release. */
  let broadcast: Disposable | undefined;
  const remotes = new Map<string, { label: string; frames: number; codec?: string }>();
  const reportPeers = () => ev.peers([...remotes.values()].map((x) => ({ label: x.label, codec: x.codec, frames: x.frames })));

  const reader = async (label: string, input: () => In | undefined, opts: { audio: boolean; ownEpoch?: string }, at: Attempt): Promise<Reader> => {
    const cred = d.credential(label);
    const opaque = String(await cred.path("call"));
    at.check(); // nothing below is allocated for a reader whose attempt ended during derivation
    const self = opts.ownEpoch !== undefined;
    const mirrorPath = d.path(self ? "self" : `mirror/${label}`);
    const listeners = new Set<(f: ReaderFacts) => void>();
    at.own(() => listeners.clear());
    let metadataDifference = false;
    let dec: DecryptLike | undefined = undefined;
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
    const player = new d.Player({ origin: d.origins.mirror, name: mirrorPath, video: { canvas, backend: "2d" }, audio: { muted: !opts.audio, volume: 1 } });
    at.own(() => player.close());
    const r = { label, frames: 0, codec: undefined as string | undefined };
    remotes.set(label, r);
    at.own(() => {
      if (remotes.get(label) === r) remotes.delete(label);
    });
    at.fence(() => ev.remoteCanvas(label, canvas))();
    at.own(() => ev.remoteCanvas(label, undefined));
    const tick = d.setInterval(
      at.fence(() => {
        r.frames = player.video.out.stats.peek()?.frameCount ?? 0;
        r.codec = Object.values(player.broadcast?.out?.catalog?.peek()?.video?.renditions ?? {})[0]?.codec;
        reportPeers();
      }),
      500,
    );
    at.own(() => d.clearInterval(tick));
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
  const rendition = (at: Attempt, makeCapture: () => Disposable, makeEncoder: (b: Disposable, c: Disposable) => EncoderLike, codecOf: (cat: { codec?: string; enabled?: boolean } | undefined) => string | undefined): Rendition => {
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

  return {
    reader,
    publisher,
    // Every video publisher — camera, screen share, any future rendition — is H.264 (USER decision).
    video: (kind, track, at) =>
      rendition(
        at,
        () => new d.VideoCapture({ source: (track as MediaTrack).media }),
        (broadcast, capture) => new d.VideoEncoder(kind === "camera" ? "video" : "screen", { broadcast, capture, enabled: true, config: { codec: CALL_VIDEO_CODEC } }),
        (cat) => cat?.codec,
      ),
    audio: (track, at) =>
      rendition(
        at,
        () => new d.AudioCapture({ source: (track as MediaTrack).media }),
        (broadcast, capture) => new d.AudioEncoder("audio", { broadcast, capture, enabled: true }),
        (cat) => (cat ? (cat.codec ?? "audio") : undefined),
      ),
  };
}
