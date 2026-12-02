// C2 integration (b): the PRODUCT EncryptBridge/DecryptBridge in a real browser, over a real QUIC
// WebTransport session to a disposable moq-relay (pin 4a6f522) with Mjolnir's token decider.
// Roles (query `role`): pub | sub | tap. Results are exported on `window` for the driver.
// Media is synthetic (canvas.captureStream + OscillatorNode): no camera, no fake-device flags.
import { Connection, Origin, Path, Time } from "@moq/net";
import { Credential } from "@moq/e2ee";
import * as Publish from "@moq/publish";
import * as Watch from "@moq/watch";
import { DecryptBridge, EncryptBridge, followConnector, type BridgeEvent } from "../bridge.ts";
import { InstancePolicy } from "../reader-policy.ts";

const q = new URLSearchParams(location.search);
const invite = new URLSearchParams(location.hash.slice(1));
history.replaceState(null, "", location.pathname + location.search); // scrub the invite fragment
const w = window as any;
w.logs = [];
w.events = [];
const log = (s: string) => {
  w.logs.push(s);
  console.log(s);
};
const js = (v: unknown) => JSON.stringify(v, (_, x) => (typeof x === "bigint" ? String(x) : x));
const enc = new TextEncoder();
const MARKER = "E2EE-TEST-DISPLAY-ALICE-57";
const LABEL = "alice";

function fields() {
  if (invite.get("v") !== "1" || invite.get("p") !== "moq-e2ee-01-wip") throw Error("unsupported invite");
  const token = invite.get("t") ?? "";
  const claims = JSON.parse(atob(token.split(".")[1].replaceAll("-", "+").replaceAll("_", "/")));
  const root = String(claims.root); // t/<owner>/<room>
  const parts = root.split("/");
  if (parts.length !== 3 || parts[0] !== "t") throw Error("token root");
  const k = invite.get("k");
  const raw = k ? Uint8Array.from(atob(k.replaceAll("-", "+").replaceAll("_", "/")), (c) => c.charCodeAt(0)) : undefined;
  return { token, owner: parts[1], room: parts[2], kid: Number(invite.get("kid") ?? "1"), raw };
}

async function session(token: string, opts: { publish?: Origin.Producer; consume?: Origin.Producer }) {
  const url = new URL(q.get("relay")!);
  url.searchParams.set("jwt", token);
  const versions = q.get("versions")?.split(",").filter(Boolean);
  const s = await Connection.connect({
    url,
    // With `hash` the cert is pinned by serverCertificateHashes (needs a <=14-day cert). Without
    // it the browser must already trust the relay key (driver: --ignore-certificate-errors-spki-list).
    webtransport: (q.get("hash") ? { serverCertificateHashes: [{ value: q.get("hash")! }] } : {}) as any,
    websocket: { enabled: false },
    ...(versions ? { versions } : {}),
    publish: opts.publish?.consume(),
    consume: opts.consume,
  } as any);
  log(`connected ${s.transport} ${s.version}`);
  return s;
}

async function credential(f: ReturnType<typeof fields>) {
  const secret = await crypto.subtle.importKey("raw", f.raw!, "HKDF", false, ["deriveBits"]);
  f.raw!.fill(0);
  const context = `mjolnir-call/v1/${f.owner}/${f.room}/${LABEL}`;
  return new Credential({ context: enc.encode(context), kid: f.kid, secret });
}

async function pub() {
  const f = fields();
  const control = q.get("control") === "plaintext";
  const relay = new Origin.Producer();
  w.session = await session(f.token, { publish: relay });
  // Plaintext control publishes the same media DIRECTLY on the relay origin (positive control for
  // the capture scan). The product path publishes on a LOCAL origin that is never attached to a
  // session, and only EncryptBridge writes to the relay origin.
  const local = control ? relay : new Origin.Producer();
  const LOCAL = Path.from(control ? `${LABEL}/plain` : "local");
  const canvas = document.createElement("canvas");
  canvas.width = 320;
  canvas.height = 180;
  document.body.append(canvas);
  const ctx = canvas.getContext("2d")!;
  let n = 0;
  setInterval(() => {
    ctx.fillStyle = `hsl(${(n++ * 7) % 360} 100% 50%)`;
    ctx.fillRect(0, 0, 320, 180);
    ctx.fillStyle = "black";
    ctx.fillRect(n % 280, 30, 40, 60);
  }, 33);
  const video = canvas.captureStream(30).getVideoTracks()[0];
  const ac = new AudioContext({ sampleRate: 48000 });
  await ac.resume();
  const osc = ac.createOscillator();
  osc.frequency.value = 440;
  const dst = ac.createMediaStreamDestination();
  osc.connect(dst);
  osc.start();
  const capture = new Publish.Video.Capture({ source: video });
  const broadcast = new Publish.Broadcast({ origin: local, enabled: true, name: LOCAL, display: capture.out.display, rotation: capture.out.rotation, stats: false, echoPath: undefined } as any);
  broadcast.catalog.mutate((c: any) => {
    c.spike = { displayName: MARKER };
  });
  const codec = q.get("codec") ?? "vp8";
  const ve = new Publish.Video.Encoder("video", { broadcast, capture, enabled: true, config: { codec } } as any);
  w.publisher = { broadcast, ve, ac };
  // Scale-less extra track (null timescale), for the wire TRACK_INFO 1000-vs-null check.
  const dataTrack = async () => {
    let net = broadcast.net.peek();
    for (let i = 0; i < 100 && !net; i++) {
      await new Promise((r) => setTimeout(r, 50));
      net = broadcast.net.peek();
    }
    const t = net!.createTrack("data", { timescale: null });
    let k = 0n;
    w.dataTimer = setInterval(() => {
      const g = t.createGroup(k++);
      g.writeFrame({ payload: enc.encode(`DATA-MARKER-${k}`), timestamp: Time.Timestamp.unscaled(k - 1n) });
      g.finish();
    }, 200);
  };
  await dataTrack();
  // Late audio: the audio encoder starts after the first manifest has been published.
  const lateMs = Number(q.get("lateAudio") ?? "3000");
  setTimeout(() => {
    const audioCapture = new Publish.Audio.Capture({ source: dst.stream.getAudioTracks()[0] });
    w.publisher.ae = new Publish.Audio.Encoder("audio", { broadcast, capture: audioCapture, enabled: true } as any);
    log(`audio started after ${lateMs} ms`);
  }, lateMs);
  if (control) {
    w.info = { path: String(LOCAL), physical: { "catalog.json": "catalog.json", video: "video", audio: "audio", data: "data" } };
    w.ready = true;
    return;
  }
  const cred = await credential(f);
  const generation = cred.produce();
  const opaque = String(await cred.path("call"));
  const path = Path.from(`${LABEL}/${opaque}/${generation.epoch}`);
  const pubEvents: BridgeEvent[] = [];
  const bridge = new EncryptBridge({ local, localPath: LOCAL, relay, path, generation, report: (e) => pubEvents.push(e) });
  await bridge.start();
  w.pubEvents = pubEvents;
  w.bridge = bridge;
  w.physical = async () => {
    const out: Record<string, string> = {};
    for (const name of ["bridge.tracks", "catalog.json", "video", "audio", "data"]) out[name] = String(await generation.name(name));
    return out;
  };
  w.info = { path: String(path), epoch: generation.epoch, physical: await w.physical() };
  w.retire = async () => {
    const settled = await bridge.retire();
    clearInterval(w.dataTimer);
    return settled;
  };
  log(`published ${path}`);
  w.ready = true;
}

async function sub() {
  const f = fields();
  const cred = await credential(f);
  const opaque = String(await cred.path("call"));
  // The relay origin the bridge follows. On reconnect it is swapped; followConnector reads it per probe.
  let relay = new Origin.Producer();
  w.session = await session(f.token, { consume: relay });
  const local = new Origin.Producer();
  const MIRROR = Path.from("mirror");
  const events: BridgeEvent[] = [];
  w.events = events;
  const dec = new DecryptBridge({
    policy: new InstancePolicy({ profile: "moq-e2ee-01-wip", kid: f.kid, label: LABEL, opaque }),
    credential: cred,
    connect: (epoch, signal) => followConnector(relay, (e) => Path.from(`${LABEL}/${opaque}/${e}`))(epoch, signal),
    local,
    localPath: MIRROR,
    report: (e) => {
      events.push(e);
      if (e.kind !== "frame_refused") log(`event ${js(e)}`);
    },
  });
  w.dec = dec;
  // Announcement feed from the relay session into C1 (label/opaque/epoch relative to the room root).
  const feed = async (origin: Origin.Producer) => {
    const ann = origin.announced();
    for (let ev = await ann.next(); ev; ev = await ann.next()) {
      const parts = String(ev.prefix).split("/");
      if (parts.length !== 3 || parts[0] !== LABEL) continue;
      if (ev.kind === "present" || ev.kind === "available") dec.announce(String(ev.prefix));
      else dec.withdraw(String(ev.prefix));
    }
  };
  void feed(relay);
  const canvas = document.createElement("canvas");
  document.body.append(canvas);
  const player = new Watch.Player({ origin: local, name: MIRROR, video: { canvas, backend: "2d" }, audio: { muted: false, volume: 0 } } as any);
  w.player = player;
  // Metrics: distinct painted frames, audio energy and dominant frequency.
  const checks = new Set<number>();
  let analyser: AnalyserNode | undefined;
  let samples = 0;
  let energy = 0;
  let peak = 0;
  let peakHz = 0;
  w.metrics = {};
  w.sample = async () => {
    if (canvas.width && canvas.height) {
      const d = canvas.getContext("2d")!.getImageData(0, 0, canvas.width, canvas.height).data;
      let sum = 0;
      for (let j = 0; j < d.length; j += 4) sum = (sum + d[j] * 3 + d[j + 1] * 5 + d[j + 2] * 7) % 1000000007;
      if (sum) checks.add(sum);
    }
    const root = player.audio.out.root.peek();
    const ctx = player.audio.out.context.peek();
    if (ctx) await ctx.resume();
    if (root && !analyser) {
      analyser = root.context.createAnalyser();
      analyser.fftSize = 8192;
      root.connect(analyser);
    }
    if (analyser) {
      const a = new Float32Array(analyser.fftSize);
      analyser.getFloatTimeDomainData(a);
      for (const x of a) {
        energy += x * x;
        peak = Math.max(peak, Math.abs(x));
        samples++;
      }
      const bins = new Float32Array(analyser.frequencyBinCount);
      analyser.getFloatFrequencyData(bins);
      let best = -Infinity;
      let at = 0;
      for (let i = 1; i < bins.length; i++) if (bins[i] > best) ((best = bins[i]), (at = i));
      if (best > -80) peakHz = (at * analyser.context.sampleRate) / analyser.fftSize;
    }
    w.metrics = {
      uniqueFrames: checks.size,
      samples,
      rms: Math.sqrt(energy / Math.max(1, samples)),
      peak,
      peakHz,
      decodedVideo: player.video.out.stats.peek()?.frameCount ?? 0,
      videoError: String(player.video.out.error?.peek?.() ?? ""),
    };
    return w.metrics;
  };
  w.resetMetrics = () => {
    checks.clear();
    samples = 0;
    energy = 0;
    peak = 0;
    peakHz = 0;
  };
  setInterval(() => void w.sample(), 100);
  // Reconnect: drop the relay session, open a new one into a NEW relay origin. The same bridge (same
  // policy, consuming generation, marks and mirror) re-probes the same epoch through it.
  w.reconnect = async () => {
    // Make-before-break: the new session and its origin are in place BEFORE the old session
    // closes, so the bridge's re-probe (on instance end) follows the live origin.
    const next = new Origin.Producer();
    const fresh = await session(f.token, { consume: next });
    const old = w.session;
    relay = next;
    w.session = fresh;
    void feed(next);
    old.close();
    return true;
  };
  w.trackWindow = (n: string) => String(dec.trackWindow(n));
  // Sum of C1's charged per-track resubscriptions (for the zero-additional-charge reconnect check).
  w.resubs = () => dec.policy.inspect().tracks.reduce((n: number, t: { resubs: number }) => n + t.resubs, 0);
  // I2: the codec the publisher actually emitted, read from the DECRYPTED catalog in the mirror.
  w.codecs = () => {
    const c = (player as any).broadcast?.out?.catalog?.peek?.();
    const pick = (sec: any) => Object.fromEntries(Object.entries(sec?.renditions ?? {}).map(([k, v]: any) => [k, v?.codec]));
    return c ? { video: pick(c.video), audio: pick(c.audio) } : undefined;
  };
  w.ready = true;
}

// Token-only tap: a relay participant WITHOUT the content credential. Records what it can read.
async function tap() {
  const f = fields();
  const relay = new Origin.Producer();
  w.session = await session(f.token, { consume: relay });
  w.announced = [];
  void (async () => {
    const ann = relay.announced();
    for (let ev = await ann.next(); ev; ev = await ann.next()) w.announced.push(`${ev.kind} ${ev.prefix}`);
  })();
  w.tapData = {};
  w.tapErrors = {};
  w.startTap = async (info: { path: string; physical: Record<string, string> }) => {
    const follow = relay.follow(Path.from(info.path));
    let remote = follow.active.peek();
    while (!remote) {
      await follow.active.changed();
      remote = follow.active.peek();
    }
    for (const [semantic, physical] of Object.entries(info.physical)) {
      w.tapData[semantic] = [];
      void (async () => {
        const s = remote!.track(physical).subscribe({});
        w.tapData[semantic + ":info"] = await s.info().then((i: any) => ({ timescale: i.timescale ?? null }), (e: any) => String(e));
        for (;;) {
          const g = await s.recvGroup();
          if (!g) return;
          void (async () => {
            for (let fr = await g.readFrame(); fr; fr = await g.readFrame())
              if (w.tapData[semantic].length < 400) w.tapData[semantic].push(btoa(String.fromCharCode(...fr.payload)));
          })().catch((e) => (w.tapErrors[semantic] = String(e)));
        }
      })().catch((e) => (w.tapErrors[semantic] = String(e)));
    }
  };
  w.ready = true;
}

const role = q.get("role");
(role === "pub" ? pub() : role === "sub" ? sub() : tap()).catch((e) => {
  // Firefox's Error.stack omits the message: record both so a failure is quotable.
  w.error = `${String(e)}${e?.cause ? ` (cause: ${String(e.cause)})` : ""}\n${e?.stack ?? ""}`;
  log("ERROR " + w.error);
});
