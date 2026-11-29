import "@moq/watch/element";

const player = document.querySelector("moq-watch") as HTMLElement & {
  url: string;
  name: string;
  broadcast: { out: { catalog: { peek: () => { video?: { renditions?: Record<string, unknown> } } | undefined } } };
  video: { out: { stats: { peek: () => { frameCount?: number } | undefined } } };
  audio: { out: { context: { peek: () => AudioContext | undefined }; root: { peek: () => AudioNode | undefined }; stats: { peek: () => { frameCount?: number } | undefined } } };
  renderer: { painted: { peek: () => { timestamp?: number } | undefined } };
};

const q = new URLSearchParams(location.search);
player.url = q.get("url") ?? "";
player.name = q.get("name") ?? "";

let analyser: AnalyserNode | undefined;

function tone(): number | undefined {
  const ctx = player.audio.out.context.peek();
  const root = player.audio.out.root.peek();
  if (!ctx || !root) return undefined;
  if (!analyser || analyser.context !== ctx) {
    analyser = ctx.createAnalyser();
    analyser.fftSize = 8192;
    root.connect(analyser);
  }
  const bins = new Float32Array(analyser.frequencyBinCount);
  analyser.getFloatFrequencyData(bins);
  let peak = -Infinity;
  let at = 0;
  for (let i = 1; i < bins.length; i++) {
    if (bins[i] > peak) {
      peak = bins[i];
      at = i;
    }
  }
  if (peak < -80) return undefined;
  return (at * ctx.sampleRate) / analyser.fftSize;
}

function picture(): { w: number; h: number; left: number[]; right: number[] } | undefined {
  const canvas = player.querySelector("canvas");
  if (!canvas || canvas.width < 2) return undefined;
  const view = document.createElement("canvas");
  view.width = canvas.width;
  view.height = canvas.height;
  const g = view.getContext("2d");
  if (!g) return undefined;
  g.drawImage(canvas, 0, 0);
  const px = (x: number) => {
    const p = g.getImageData(x, Math.floor(canvas.height / 2), 1, 1).data;
    return [p[0], p[1], p[2]];
  };
  return { w: canvas.width, h: canvas.height, left: px(Math.floor(canvas.width / 4)), right: px(Math.floor((canvas.width * 3) / 4)) };
}

(window as unknown as { sample: () => unknown }).sample = () => {
  const catalog = player.broadcast.out.catalog.peek();
  return {
    catalog: catalog ? Object.keys(catalog.video?.renditions ?? {}) : [],
    renditions: Object.fromEntries(
      Object.entries(catalog?.video?.renditions ?? {}).map(([name, value]) => {
        const row = value as { codec?: string; width?: number; height?: number; description?: string; bitrate?: number };
        return [name, { codec: row.codec, width: row.width, height: row.height, bitrate: row.bitrate, description: row.description ?? null }];
      }),
    ),
    videoFrames: player.video.out.stats.peek()?.frameCount ?? 0,
    audioFrames: player.audio.out.stats.peek()?.frameCount ?? 0,
    painted: player.renderer.painted.peek()?.timestamp ?? null,
    media: String(player.renderer.out.timestamp.peek() ?? ""),
    audioState: player.audio.out.context.peek()?.state ?? null,
    toneHz: tone(),
    picture: picture(),
  };
};
