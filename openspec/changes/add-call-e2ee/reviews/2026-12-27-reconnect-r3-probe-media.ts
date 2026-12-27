// Round-3 probe P1 (reconnect proposal r3, P0-1; bead mjolnir-ixd1).
// Question 1 (P1a): if a renewal starts a new encrypting bridge over the SAME Hang broadcast, what does a
//   reader that only ever saw the new generation receive?
// Question 2 (P1b): if each generation gets its own Hang broadcast at its own local path, with encoder outputs
//   created only after the renewal and capture SOURCES kept, does anything stopped or captured offline arrive?
//
// Needs Hang's publish package, which is not in call-crypto's pinned test deps. Harness used (2026-12-26):
//   H=<scratch>; cp -R clients/call-crypto/node_modules/. $H/node_modules/        # pinned @moq/{net,e2ee,...}, one copy
//   for p in hang json video loc; do cp -R <moq@4a6f522>/js/$p/{package.json,src} $H/node_modules/@moq/$p/; done
//   cp -R <moq@4a6f522>/js/publish/src $H/publish/src ; cp clients/call-crypto/*.ts $H/ ; cp this file to $H/p1.test.ts
//   cd $H && bun test ./p1.test.ts
// Real: Hang Publish.Broadcast (pinned source, page options), EncryptBridge, DecryptBridge, InstancePolicy,
// @moq/e2ee. Synthetic: frames are marker strings written to the rendition tracks in place of encoder output;
// a "source" is an emitter standing in for a MediaStreamTrack. No browser, codec, relay or network.
import { test } from "bun:test";
import assert from "node:assert/strict";
import { Origin, Path, Time } from "@moq/net";
import { Broadcast as Hang } from "./publish/src/broadcast.ts";
import { DecryptBridge, EncryptBridge, followConnector, type BridgeEvent } from "./bridge.ts";
import { InstancePolicy } from "./reader-policy.ts";
import { LABEL, ROOM, SUB, cred, dec as text, enc, follow, sleep, until } from "./pinned-support.ts";

const videoConfig = { codec: "avc1.640028", container: { kind: "legacy" } } as any;
const audioConfig = { codec: "opus", sampleRate: 48000, numberOfChannels: 2, container: { kind: "legacy" } } as any;
const settle = async () => {
  for (let i = 0; i < 8; i++) await new Promise<void>((r) => queueMicrotask(r));
  await sleep(5);
};

async function rig() {
  const relay = new Origin.Producer();
  const local = new Origin.Producer();
  const c = cred();
  const opaque = String(await c.path("call"));
  const rel = (epoch: string) => `${LABEL}/${opaque}/${epoch}`;
  const abs = (epoch: string) => Path.join(ROOM, Path.from(rel(epoch)));
  /** The page's options for its Hang broadcast (page/ports.ts:319). */
  const hang = (name: string) => new Hang({ origin: local, enabled: true, name: Path.from(name), stats: false, echoPath: undefined });
  const bridge = async (localPath: string) => {
    const generation = c.produce();
    const events: BridgeEvent[] = [];
    const b = new EncryptBridge({ local, localPath: Path.from(localPath), relay, path: abs(generation.epoch), generation, refreshMs: 50, report: (e) => events.push(e) });
    await b.start();
    return { b, epoch: generation.epoch as string, events };
  };
  let readers = 0;
  /** A reader that has never seen any earlier generation: everything it gets was published under `epoch`. */
  const freshReader = async (epoch: string) => {
    const mirrors = new Origin.Producer();
    const mirrorPath = Path.from(`mirror/r${readers++}`);
    const events: BridgeEvent[] = [];
    const d = new DecryptBridge({
      policy: new InstancePolicy({ profile: "moq-e2ee-01-wip", kid: 1, label: LABEL, opaque }),
      credential: c,
      connect: followConnector(relay, abs),
      local: mirrors,
      localPath: mirrorPath,
      report: (e) => events.push(e),
    });
    d.reconcile([rel(epoch)]);
    await until(() => events.some((e) => e.kind === "accepted" && e.epoch === epoch), `accepted ${epoch}`, 6000);
    const m = await follow(mirrors, mirrorPath);
    assert.ok(m, "mirror announced");
    const absent = new Set<string>();
    /** Every frame of one mirror track until it has been quiet for `quietMs`. */
    /** Every frame of one mirror track until it has been quiet for `quietMs`; "absent" if the mirror has no such track. */
    const drain = async (name: string, quietMs = 400): Promise<string[]> => {
      const out: string[] = [];
      const sub: any = m!.track(name).subscribe(SUB);
      try {
        for (;;) {
          const g: any = await Promise.race([sub.recvGroup(), sleep(quietMs).then(() => "quiet")]);
          if (g === "quiet" || !g) break;
          for (;;) {
            const f: any = await Promise.race([g.readFrame(), sleep(quietMs).then(() => "quiet")]);
            if (f === "quiet" || !f) break;
            out.push(text.decode(f.payload));
          }
        }
      } catch (e) {
        // The mirror serves no such track: this generation never published it.
        if (!/not found/i.test(String(e))) throw e;
        absent.add(name);
      }
      sub.close();
      return out;
    };
    return { d, drain, absent };
  };
  return { relay, local, hang, bridge, freshReader };
}

let seq = 0n;
const put = (track: any, marker: string, atMs: number) => {
  const g = track.createGroup(seq++);
  g.writeFrame({ payload: enc.encode(marker), timestamp: Time.Timestamp.fromMillis(atMs) });
  g.finish();
};

test("P1a reproduce: a second bridge over the SAME Hang broadcast republishes a stopped screen and offline media", async () => {
  const r = await rig();
  const h = r.hang("local/cam.hang");
  const video = h.video("video");
  const screen = h.video("screen");
  const audio = h.audio("audio");
  video.config.set(videoConfig);
  screen.config.set(videoConfig);
  audio.config.set(audioConfig);
  await settle();
  const tv = video.track.peek()!, ts = screen.track.peek()!, ta = audio.track.peek()!;
  assert.ok(tv && ts && ta, "rendition tracks exist");

  const g1 = await r.bridge("local/cam.hang");
  put(tv, "before-video", 1000);
  put(ts, "before-screen", 1000);
  put(ta, "before-audio", 1000);
  await until(() => ["video", "screen", "audio"].every((n) => g1.b.snapshot.has(n)), "gen1 lists all three");

  // The drop: generation 1 is retired and screen sharing is stopped (its rendition unregistered).
  await g1.b.retire();
  screen.close();
  await settle();
  // Still offline: the camera and microphone encoders keep writing into the same broadcast.
  put(tv, "offline-video", 2000);
  put(ta, "offline-audio", 2000);

  // The renewal as r2 §5.1 described it: a new generation over the same plaintext broadcast.
  const g2 = await r.bridge("local/cam.hang");
  put(tv, "live-video", 3000);
  put(ta, "live-audio", 3000);
  await until(() => g2.b.snapshot.has("video") && g2.b.snapshot.has("audio"), "gen2 lists media");
  const reader = await r.freshReader(g2.epoch);
  const got = { video: await reader.drain("video"), screen: await reader.drain("screen"), audio: await reader.drain("audio") };
  console.log(`P1a gen2 manifest lists: ${[...g2.b.snapshot.keys()].sort().join(", ")}`);
  console.log(`P1a fresh reader of gen2 received: ${JSON.stringify(got)}`);
  const leaked = [...got.video, ...got.screen, ...got.audio].filter((m) => !m.startsWith("live-"));
  await g2.b.retire();
  await reader.d.close();
  h.close();
  // This assertion states today's (unwanted) behaviour so the reproduction is recorded as a pass.
  assert.ok(g2.b.snapshot.has("screen"), "stopped screen is listed by the new generation");
  assert.ok(leaked.includes("before-screen"), "stopped screen content republished");
  assert.ok(leaked.includes("offline-video") && leaked.includes("offline-audio"), "offline media republished");
}, 30_000);

/** Stand-in for a MediaStreamTrack: stays live across renewals; `acquired` counts permission requests. */
class Source {
  static acquired = 0;
  live = true;
  readonly sinks = new Set<(marker: string, atMs: number) => void>();
  constructor(readonly kind: string) {
    Source.acquired++;
  }
  emit(marker: string, atMs: number) {
    if (this.live) for (const s of this.sinks) s(marker, atMs);
  }
  stop() {
    this.live = false;
    this.sinks.clear();
  }
}

test("P1b design: one Hang broadcast, local path and set of encoder outputs PER GENERATION; sources kept", async () => {
  const r = await rig();
  Source.acquired = 0;
  const camera = new Source("video");
  let mic: Source | undefined = new Source("audio");
  let screen: Source | undefined = new Source("screen");
  let n = 0;
  /** What slice 1 builds after an install: clean outputs for the sources that are live and wanted NOW. */
  const generation = async () => {
    const path = `local/g${++n}.hang`;
    const h = r.hang(path);
    const outs: (() => void)[] = [];
    const attach = async (src: Source | undefined, name: string, kind: "video" | "audio") => {
      if (!src?.live) return;
      const rendition = kind === "video" ? h.video(name) : h.audio(name);
      rendition.config.set(kind === "video" ? videoConfig : audioConfig);
      await settle();
      const track = rendition.track.peek()!;
      const sink = (marker: string, atMs: number) => put(track, marker, atMs);
      src.sinks.add(sink);
      outs.push(() => (src.sinks.delete(sink), rendition.close()));
    };
    await attach(camera, "video", "video");
    await attach(screen, "screen", "video");
    await attach(mic, "audio", "audio");
    const g = await r.bridge(path);
    /** The loss step, synchronous: outputs detached, bridge retired, this generation's broadcast closed. */
    const lose = () => {
      for (const o of outs) o();
      const retired = g.b.retire();
      h.close();
      return retired;
    };
    return { ...g, lose, path };
  };
  const emitAll = (tag: string, atMs: number) => {
    camera.emit(`${tag}-video`, atMs);
    screen?.emit(`${tag}-screen`, atMs);
    mic?.emit(`${tag}-audio`, atMs);
  };
  const read = async (g: { b: EncryptBridge; epoch: string }) => {
    const reader = await r.freshReader(g.epoch);
    const got = [...(await reader.drain("video")), ...(await reader.drain("screen", 250)), ...(await reader.drain("audio"))];
    await reader.d.close();
    return { got, absent: [...reader.absent].sort() };
  };

  const g1 = await generation();
  emitAll("g1", 1000);
  await until(() => ["video", "screen", "audio"].every((x) => g1.b.snapshot.has(x)), "g1 lists all three");

  // Drop 1: loss step; screen sharing is stopped for good (needs a new gesture). Camera and mic keep capturing.
  const r1 = g1.lose();
  screen.stop();
  screen = undefined;
  emitAll("offline1", 2000);
  await r1;
  emitAll("offline1b", 2100);
  const g2 = await generation();
  emitAll("g2", 3000);
  await until(() => g2.b.snapshot.has("video") && g2.b.snapshot.has("audio"), "g2 lists media");
  const { got: got2, absent: absent2 } = await read(g2);
  console.log(`P1b gen2 manifest lists: ${[...g2.b.snapshot.keys()].sort().join(", ")}`);
  console.log(`P1b fresh reader of gen2 received: ${JSON.stringify(got2)}; tracks the mirror does not serve: ${absent2.join(", ")}`);
  assert.deepEqual([...g2.b.snapshot.keys()].filter((k) => k === "screen"), [], "no screen track in gen2");
  assert.deepEqual(got2.sort(), ["g2-audio", "g2-video"], "gen2 carries only media captured after the renewal");

  // Drop 2: the person mutes the microphone while offline. Repeated renewal.
  const r2 = g2.lose();
  emitAll("offline2", 4000);
  mic!.stop();
  mic = undefined;
  await r2;
  const g3 = await generation();
  emitAll("g3", 5000);
  await until(() => g3.b.snapshot.has("video"), "g3 lists video");
  const { got: got3, absent: absent3 } = await read(g3);
  console.log(`P1b gen3 manifest lists: ${[...g3.b.snapshot.keys()].sort().join(", ")}`);
  console.log(`P1b fresh reader of gen3 received: ${JSON.stringify(got3)}; tracks the mirror does not serve: ${absent3.join(", ")}; sources acquired in total: ${Source.acquired}`);
  assert.ok(!g3.b.snapshot.has("audio") && !g3.b.snapshot.has("screen"), "muted mic and stopped screen are absent from gen3");
  assert.deepEqual(got3, ["g3-video"]);
  assert.equal(Source.acquired, 3, "camera, microphone and screen were each acquired once: no second permission request");
  assert.ok(g1.epoch < g2.epoch && g2.epoch < g3.epoch, "epochs increase");
  await g3.lose();
}, 30_000);

test("P1c why the local path is per generation: the same path held by two Hang broadcasts at once", async () => {
  // Today the previous Broadcast is closed only after its retirement settles (page/ports.ts:321-326), so on a
  // quick renewal the next one can be constructed on the same local name while the previous is still open.
  const r = await rig();
  const old = r.hang("local/cam.hang");
  const v1 = old.video("video");
  v1.config.set(videoConfig);
  await settle();
  put(v1.track.peek()!, "old-video", 1000);
  // Exactly the factory's order (page/ports.ts:319-349): construct the Broadcast, construct the bridge and
  // call start() in the same synchronous step. Renditions are registered afterwards.
  const next = r.hang("local/cam.hang");
  let started = "started";
  let g: Awaited<ReturnType<typeof r.bridge>> | undefined;
  try {
    g = await r.bridge("local/cam.hang");
  } catch (e) {
    started = `start() rejected: ${String(e)}`;
  }
  console.log(`P1c bridge started on a local path still held by the previous broadcast: ${started}`);
  assert.match(started, /broadcast is closed/, "the new bridge bound the previous generation's broadcast");
  await g?.b.retire();
  next.close();
  old.close();
}, 30_000);
