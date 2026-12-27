// SPDX-License-Identifier: AGPL-3.0-or-later
// Video-only remote playback (C3 client review R4, mjolnir-rurh.9.12).
//
// Watch.Player always constructs Audio.Source, Audio.Decoder and Audio.Emitter; muting gates only
// downloads, and the pinned decoder's worklet effect runs even when disabled (it builds an
// AudioContext and loads the render worklet once an audio catalog shape arrives). When this page
// has no audio receive path, no audio object may exist at all.
//
// The pinned @moq/watch module documents the supported alternative: "compose Broadcast, Sync, and
// the per-track components yourself". This class does exactly that with PUBLIC exports only —
// Broadcast, Video.Source, Sync, Video.Decoder, Video.Renderer — mirroring Watch.Player's video
// wiring at moq 4a6f5224 (js/watch/src/player.ts), minus every audio and caption part:
//   * video downloads while the renderer reports the canvas visible (Player: enabled && !paused);
//   * the broadcast's tail holds while video is downloading, configured and not ended;
//   * no viewer claim (the page passes none to Player either), so the selection rate is unset.
// Nothing here reads the catalog's audio section or constructs an audio class.
//
// A video path that can be built again (mjolnir-hqdn.2). The pinned Video.Decoder keeps a failure
// for its source: the same broadcast instance, track and settings are not tried by it again, and
// the page's player reads a mirror that outlives a connection. `VideoPath` is the three video
// objects (Source, Decoder, Renderer) on a Broadcast and a Sync it does not own, so those three
// can be closed and made anew while the broadcast, the shared clock and every audio object stay.
//   * VideoOnlyPlayer.retryVideo(): closes its path and makes another.
//   * CallPlayer: Watch.Player with one addition. retryVideo() takes the canvas away from the
//     pinned player's own video path and sets its visibility to "never" (its renderer then never
//     reports visible, so its decoder is not enabled and downloads nothing; its failure stays with
//     it, unused) and puts a VideoPath on the same canvas, on the pinned player's own `broadcast`
//     and `sync`. Audio is not touched.
//     Not mirrored for a path made this way: Watch.Player's hold on a finished broadcast's tail
//     for video (a call's stream is live, and the audio hold is unchanged).
import { Effect, Signal } from "@moq/signals";
import { Broadcast, Player, Sync, Video } from "@moq/watch";
import type { Origin, Path } from "@moq/net";

export interface VideoProps {
  canvas: HTMLCanvasElement | undefined;
  backend: Video.Backend;
  /** Defaults to Watch.Player's own "20%". */
  visible?: Video.Visible;
}

export interface VideoPlayerProps {
  origin: Origin.Reader;
  name: Path.Valid;
  video: VideoProps;
}

/** Rendition choice, decoder and canvas renderer for one broadcast, on a clock shared with whoever made it. */
export class VideoPath {
  readonly source: Video.Source;
  readonly video: Video.Decoder;
  readonly renderer: Video.Renderer;
  /** Video downloads while the renderer reports the canvas visible (Player: enabled && !paused). */
  readonly enabled = new Signal(false);
  #signals = new Effect();

  constructor(props: { broadcast: Broadcast; sync: Sync; video: VideoProps }) {
    this.source = new Video.Source({ broadcast: props.broadcast, rate: undefined });
    this.#signals.cleanup(() => this.source.close());

    this.video = new Video.Decoder({ source: this.source, sync: props.sync, enabled: this.enabled });
    this.#signals.cleanup(() => this.video.close());

    this.renderer = new Video.Renderer({ decoder: this.video, canvas: props.video.canvas, visible: props.video.visible ?? "20%", backend: props.video.backend });
    this.#signals.cleanup(() => this.renderer.close());

    this.#signals.run((effect) => {
      this.enabled.set(effect.get(this.renderer.out.visible));
    });
  }

  close(): void {
    this.#signals.close();
    // Nothing follows the renderer any more: a closed path is not enabled, whatever it last saw.
    this.enabled.set(false);
  }
}

export class VideoOnlyPlayer {
  readonly broadcast: Broadcast;
  readonly sync: Sync;

  readonly #video: VideoProps;
  readonly #path: Signal<VideoPath>;
  #tail = new Signal(false);
  #signals = new Effect();

  /** The decoder and the renderer of the path in use now. */
  get video(): Video.Decoder {
    return this.#path.peek().video;
  }
  get renderer(): Video.Renderer {
    return this.#path.peek().renderer;
  }

  constructor(props: VideoPlayerProps) {
    this.#video = props.video;
    this.broadcast = new Broadcast({ origin: props.origin, name: props.name, enabled: true, tail: this.#tail });
    this.#signals.cleanup(() => this.broadcast.close());

    this.sync = new Sync({});
    this.#signals.cleanup(() => this.sync.close());

    this.#path = new Signal(new VideoPath({ broadcast: this.broadcast, sync: this.sync, video: props.video }));
    this.#signals.cleanup(() => this.#path.peek().close());

    this.#signals.run((effect) => {
      const path = effect.get(this.#path);
      this.#tail.set(effect.get(path.enabled) && effect.get(path.source.out.config) !== undefined && !effect.get(path.video.out.ended));
    });
  }

  /** Close the video path and make another on the same broadcast and clock. */
  retryVideo(): void {
    this.#path.peek().close();
    this.#path.set(new VideoPath({ broadcast: this.broadcast, sync: this.sync, video: this.#video }));
  }

  close(): void {
    this.#signals.close();
  }
}

export interface CallPlayerProps extends VideoPlayerProps {
  audio: { muted: boolean; volume: number };
}

/** Watch.Player, whose video path can be built again without touching its audio. */
export class CallPlayer {
  readonly #player: Player;
  readonly #video: VideoProps;
  /** The pinned player's own canvas and visibility: taken away for good at the first retry. */
  readonly #canvas: Signal<HTMLCanvasElement | undefined>;
  readonly #visible: Signal<Video.Visible>;
  #path: VideoPath | undefined;

  constructor(props: CallPlayerProps) {
    this.#video = props.video;
    this.#canvas = new Signal(props.video.canvas);
    this.#visible = new Signal<Video.Visible>(props.video.visible ?? "20%");
    this.#player = new Player({
      origin: props.origin,
      name: props.name,
      video: { canvas: this.#canvas, backend: props.video.backend, visible: this.#visible },
      audio: props.audio,
    });
  }

  get broadcast(): Broadcast {
    return this.#player.broadcast;
  }
  get sync(): Sync {
    return this.#player.sync;
  }
  get audio(): Player["audio"] {
    return this.#player.audio;
  }
  /** The decoder and the renderer of the path in use now: the pinned player's own until the first retry. */
  get video(): Video.Decoder {
    return this.#path?.video ?? this.#player.video;
  }
  get renderer(): Video.Renderer {
    return this.#path?.renderer ?? this.#player.renderer;
  }

  /** Take the pinned video path off the canvas, close a path made here before, and make another. */
  retryVideo(): void {
    this.#visible.set("never");
    this.#canvas.set(undefined);
    this.#path?.close();
    this.#path = new VideoPath({ broadcast: this.#player.broadcast, sync: this.#player.sync, video: this.#video });
  }

  close(): void {
    try {
      this.#path?.close();
    } finally {
      this.#player.close();
    }
  }
}
