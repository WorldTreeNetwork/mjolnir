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
import { Effect, Signal } from "@moq/signals";
import { Broadcast, Sync, Video } from "@moq/watch";
import type { Origin, Path } from "@moq/net";

export interface VideoPlayerProps {
  origin: Origin.Reader;
  name: Path.Valid;
  /** `visible` defaults to Watch.Player's own "20%". */
  video: { canvas: HTMLCanvasElement | undefined; backend: Video.Backend; visible?: Video.Visible };
}

export class VideoOnlyPlayer {
  readonly broadcast: Broadcast;
  readonly sync: Sync;
  readonly video: Video.Decoder;
  readonly renderer: Video.Renderer;

  #enabled = new Signal(false);
  #tail = new Signal(false);
  #signals = new Effect();

  constructor(props: VideoPlayerProps) {
    this.broadcast = new Broadcast({ origin: props.origin, name: props.name, enabled: true, tail: this.#tail });
    this.#signals.cleanup(() => this.broadcast.close());

    const source = new Video.Source({ broadcast: this.broadcast, rate: undefined });
    this.#signals.cleanup(() => source.close());

    this.sync = new Sync({});
    this.#signals.cleanup(() => this.sync.close());

    this.video = new Video.Decoder({ source, sync: this.sync, enabled: this.#enabled });
    this.#signals.cleanup(() => this.video.close());

    this.renderer = new Video.Renderer({ decoder: this.video, canvas: props.video.canvas, visible: props.video.visible ?? "20%", backend: props.video.backend });
    this.#signals.cleanup(() => this.renderer.close());

    this.#signals.run((effect) => {
      this.#tail.set(effect.get(this.#enabled) && effect.get(source.out.config) !== undefined && !effect.get(this.video.out.ended));
    });
    this.#signals.run((effect) => {
      this.#enabled.set(effect.get(this.renderer.out.visible));
    });
  }

  close(): void {
    this.#signals.close();
  }
}
