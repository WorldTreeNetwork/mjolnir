// Round-3 amendment probe P4 (reconnect proposal r3 as amended after review 19f409e9, finding F1).
// Question: within ONE fresh generation, can media from a source that was turned off before the generation was
// announced still be published? And does starting the bridge with the catalog only, then attaching, prevent it?
//
// Harness: the same as 2026-12-27-reconnect-r3-probe-media.ts (see its header); `bun test ./p4.test.ts`.
// Real: Hang Publish.Broadcast (pinned source, page options), EncryptBridge, DecryptBridge, InstancePolicy,
// @moq/e2ee. Synthetic: marker frames in place of encoder output. No browser, codec, relay or network.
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
let seq = 0n;
const put = (track: any, marker: string, atMs: number) => {
  const g = track.createGroup(seq++);
  g.writeFrame({ payload: enc.encode(marker), timestamp: Time.Timestamp.fromMillis(atMs) });
  g.finish();
};

async function rig() {
  const relay = new Origin.Producer();
  const local = new Origin.Producer();
  const c = cred();
  const opaque = String(await c.path("call"));
  const rel = (epoch: string) => `${LABEL}/${opaque}/${epoch}`;
  const abs = (epoch: string) => Path.join(ROOM, Path.from(rel(epoch)));
  const hang = (name: string) => new Hang({ origin: local, enabled: true, name: Path.from(name), stats: false, echoPath: undefined });
  const bridge = async (localPath: string) => {
    const generation = c.produce();
    const b = new EncryptBridge({ local, localPath: Path.from(localPath), relay, path: abs(generation.epoch), generation, refreshMs: 50 });
    await b.start();
    return { b, epoch: generation.epoch as string };
  };
  let readers = 0;
  /** A reader that never saw an earlier generation. Returns what each named mirror track delivered. */
  const read = async (epoch: string, names = ["video", "audio"]) => {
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
    const got: Record<string, string[] | "not served"> = {};
    for (const name of names) {
      const out: string[] = [];
      const sub: any = m!.track(name).subscribe(SUB);
      try {
        for (;;) {
          const g: any = await Promise.race([sub.recvGroup(), sleep(300).then(() => "quiet")]);
          if (g === "quiet" || !g) break;
          for (;;) {
            const f: any = await Promise.race([g.readFrame(), sleep(300).then(() => "quiet")]);
            if (f === "quiet" || !f) break;
            out.push(text.decode(f.payload));
          }
        }
        got[name] = out;
      } catch (e) {
        if (!/not found/i.test(String(e))) throw e;
        got[name] = "not served";
      }
      sub.close();
    }
    await d.close();
    return got;
  };
  return { hang, bridge, read };
}
const listed = (b: EncryptBridge) => [...b.snapshot.keys()].sort().join(", ");

test("P4a failing order (outputs first, then the bridge): media of a source turned off before the announcement is published", async () => {
  const r = await rig();
  // Generation 2 on its own path and broadcast, as r3 §2.1 required. Outputs are attached BEFORE the bridge starts.
  const h = r.hang("local/s/g2.hang");
  const video = h.video("video");
  const audio = h.audio("audio");
  video.config.set(videoConfig);
  audio.config.set(audioConfig);
  await settle();
  put(video.track.peek()!, "on-before-cam-off", 1000); // the encoder ran while the bridge was still to start
  put(audio.track.peek()!, "on-before-mute", 1000);
  // The person turns the camera off and mutes while the generation is still being built.
  video.close();
  audio.close();
  await settle();
  const g = await r.bridge("local/s/g2.hang");
  await sleep(150);
  const got = await r.read(g.epoch);
  console.log(`P4a manifest lists: ${listed(g.b)}; fresh reader received: ${JSON.stringify(got)}`);
  await g.b.retire();
  h.close();
  // Asserts the unwanted behaviour, so the reproduction is recorded as a pass.
  assert.deepEqual(got, { video: ["on-before-cam-off"], audio: ["on-before-mute"] });
}, 30_000);

/** The start sequence of the amended r3 §2.1 (M2): bridge first with the catalog only, then fenced attachment. */
function generation(r: Awaited<ReturnType<typeof rig>>, path: string) {
  const h = r.hang(path);
  let retired = false;
  let g: Awaited<ReturnType<typeof r.bridge>> | undefined;
  const outs = new Set<() => void>();
  return {
    h,
    get bridge() {
      return g!;
    },
    /** Step 1: commit the generation with no media attached. */
    start: async () => (g = await r.bridge(path)),
    /**
     * Step 2, per slot. `slot` is the session's record of one source: its revision changes on every off,
     * replacement or end. `setup` stands for the awaits of a real capture and encoder.
     */
    attach: async (slot: { wanted: boolean; live: boolean; rev: number }, name: string, kind: "video" | "audio", setup: () => Promise<void>) => {
      const rev = slot.rev;
      const current = () => !retired && g !== undefined && slot.wanted && slot.live && slot.rev === rev;
      if (!current()) return undefined;
      await setup();
      if (!current()) return undefined; // fenced after the wait: nothing was registered, nothing can be written
      const rendition = kind === "video" ? h.video(name) : h.audio(name);
      rendition.config.set(kind === "video" ? videoConfig : audioConfig);
      await settle();
      if (!current()) return void rendition.close();
      const track = rendition.track.peek()!;
      const close = () => (outs.delete(close), rendition.close());
      outs.add(close);
      return { write: (marker: string, atMs: number) => (outs.has(close) ? put(track, marker, atMs) : undefined), close };
    },
    /** Loss: outputs detached, bridge retired, in one step. Also retires a half-built generation. */
    lose: () => {
      retired = true;
      for (const o of [...outs]) o();
      const done = g?.b.retire();
      h.close();
      return done;
    },
  };
}

test("P4b passing order (bridge with the catalog only, then attach): nothing from a source that is off; each slot separately", async () => {
  const r = await rig();
  const cam = { wanted: false, live: true, rev: 1 };
  const mic = { wanted: false, live: true, rev: 1 };
  const gen = generation(r, "local/s/g2.hang");
  await gen.start();
  await sleep(100);
  const empty = await r.read(gen.bridge.epoch);
  console.log(`P4b started empty: manifest lists: ${listed(gen.bridge.b)}; fresh reader: ${JSON.stringify(empty)}`);
  assert.equal(listed(gen.bridge.b), "catalog.json");
  assert.deepEqual(empty, { video: "not served", audio: "not served" });

  // Camera on: attached to the committed generation, then it writes.
  cam.wanted = true;
  const v = await gen.attach(cam, "video", "video", async () => {});
  v!.write("on-after-toggle", 2000);
  await until(() => gen.bridge.b.snapshot.has("video"), "video listed");
  const camOnly = await r.read(gen.bridge.epoch);
  console.log(`P4b camera enabled: manifest lists: ${listed(gen.bridge.b)}; fresh reader: ${JSON.stringify(camOnly)}`);
  assert.deepEqual(camOnly, { video: ["on-after-toggle"], audio: "not served" });

  // Microphone on, separately.
  mic.wanted = true;
  const a = await gen.attach(mic, "audio", "audio", async () => {});
  a!.write("mic-after-unmute", 3000);
  await until(() => gen.bridge.b.snapshot.has("audio"), "audio listed");
  const both = await r.read(gen.bridge.epoch);
  console.log(`P4b microphone enabled: fresh reader: ${JSON.stringify(both)}`);
  assert.deepEqual(both, { video: ["on-after-toggle"], audio: ["mic-after-unmute"] });
  await gen.lose();
}, 30_000);

test("P4c fenced attachment: off, replacement and loss during the wait attach nothing; a half-built generation is retired", async () => {
  const r = await rig();
  const gate = () => {
    let open!: () => void;
    const p = new Promise<void>((res) => (open = res));
    return { p, open };
  };
  // (1) Camera turned off, (2) microphone replaced by another device, while their attachments wait.
  const cam = { wanted: true, live: true, rev: 1 };
  const mic = { wanted: true, live: true, rev: 1 };
  const gen = generation(r, "local/s/g3.hang");
  await gen.start();
  const [w1, w2] = [gate(), gate()];
  const pv = gen.attach(cam, "video", "video", () => w1.p);
  const pa = gen.attach(mic, "audio", "audio", () => w2.p);
  cam.wanted = false; // off during the wait
  cam.rev++;
  mic.rev++; // the source was replaced during the wait: the old attachment is obsolete
  w1.open();
  w2.open();
  const [v, a] = [await pv, await pa];
  await sleep(100);
  const got = await r.read(gen.bridge.epoch);
  console.log(`P4c off and replaced during the wait: attach results ${v === undefined && a === undefined ? "none" : "ATTACHED"}; manifest lists: ${listed(gen.bridge.b)}; fresh reader: ${JSON.stringify(got)}`);
  assert.ok(v === undefined && a === undefined);
  assert.equal(listed(gen.bridge.b), "catalog.json");
  assert.deepEqual(got, { video: "not served", audio: "not served" });
  // The replacement microphone is attached by the current generation under its new revision.
  const a2 = await gen.attach(mic, "audio", "audio", async () => {});
  a2!.write("mic-replacement", 4000);
  await until(() => gen.bridge.b.snapshot.has("audio"), "audio listed");
  assert.deepEqual(await r.read(gen.bridge.epoch), { video: "not served", audio: ["mic-replacement"] });

  // (3) A second drop while an attachment waits: the half-built generation is retired; the late attachment does nothing.
  cam.wanted = true;
  cam.rev++;
  const w3 = gate();
  const pv3 = gen.attach(cam, "video", "video", () => w3.p);
  const epoch = gen.bridge.epoch;
  await gen.lose();
  w3.open();
  const v3 = await pv3;
  assert.equal(v3, undefined);
  a2!.write("after-loss", 5000); // a write through a detached output is dropped
  // (4) The next generation is on a new path and carries nothing of the previous one.
  const next = generation(r, "local/s/g4.hang");
  await next.start();
  const v4 = await next.attach(cam, "video", "video", async () => {});
  v4!.write("g4-video", 6000);
  await until(() => next.bridge.b.snapshot.has("video"), "g4 video listed");
  const got4 = await r.read(next.bridge.epoch);
  console.log(`P4c loss during the wait: late attach ${v3 === undefined ? "none" : "ATTACHED"}; next generation lists: ${listed(next.bridge.b)}; fresh reader: ${JSON.stringify(got4)}`);
  assert.ok(next.bridge.epoch > epoch);
  assert.deepEqual(got4, { video: ["g4-video"], audio: "not served" });
  await next.lose();
}, 30_000);
