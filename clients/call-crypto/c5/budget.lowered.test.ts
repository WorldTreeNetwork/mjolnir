// C5 key-budget exhaustion on the PRODUCT bridges, run only inside the lowered harness tree built by
// scripts/lowered-budget.sh (pinned @moq/e2ee with MAX_INVOCATIONS 16, MAX_PLAINTEXT_BYTES 4096).
// The product sources there are byte-identical copies; only the pinned constants differ.
import "./test-writable-signal.ts";
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { Broadcast as NetBroadcast, Origin, Path, Time } from "@moq/net";
import { Broadcast } from "@moq/e2ee";
import { MAX_INVOCATIONS, MAX_PLAINTEXT_BYTES } from "./node_modules/@moq/e2ee/src/limits.ts";
import { DecryptBridge, type BridgeEvent } from "./bridge.ts";
import { InstancePolicy } from "./reader-policy.ts";
import { cred, editTrack, enc, ms, sleep, until, world } from "./pinned-support.ts";

const INV = 16;
const BYTES = 4096;
// Publisher: per-group `group_refused` with Failure:exhausted. Reader (since 9.7): one
// `track_exhausted` for the name (permanent for the epoch's generation).
const exhausted = (events: BridgeEvent[], track: string) =>
  events.filter(
    (e) =>
      (e.kind === "group_refused" && e.track === track && e.error === "Failure:exhausted") ||
      (e.kind === "track_exhausted" && e.track === track),
  );

test("K0 harness: lowered constants are live here and only here", () => {
  assert.equal(MAX_INVOCATIONS, INV);
  assert.equal(MAX_PLAINTEXT_BYTES, BYTES);
  // scripts/lowered-budget.sh runs bun inside lowered/, so the main tree is ../node_modules.
  const main = readFileSync("../node_modules/@moq/e2ee/src/limits.ts", "utf8");
  assert.match(main, /^export const MAX_INVOCATIONS = 2 \*\* 24;$/m);
  assert.match(main, /^export const MAX_PLAINTEXT_BYTES = 2 \*\* 36;$/m);
});

const markOf = (w: any, name: string) => w.dec.policy.inspect().tracks.find((t: any) => t.name === name)?.mark;

test("K1 publisher seal-invocation exhaustion: 16 frames delivered and marked, later groups refused; no crash; retire settles", { timeout: 20_000 }, async () => {
  const w = await world({ tracks: { video: 1000 }, refreshMs: 60_000 });
  const { b, epoch } = await w.startPublisher();
  w.dec.announce(w.rel(epoch));
  await until(() => w.events.some((e) => e.kind === "manifest_applied" && e.names.includes("video")), "manifest");
  for (let i = 0; i < INV + 4; i++) {
    w.write("video", 10_000 + i * 10, 1).finish();
    await sleep(15);
  }
  await until(() => exhausted(w.pubEvents, "video").length >= 4, "publisher refusals");
  await sleep(200);
  // The C1 mark advances only in the same step as a mirror write: the 16th group is the last.
  assert.deepEqual(markOf(w, "video"), { group: BigInt(10_000 + (INV - 1) * 10), index: 0 });
  assert.equal(exhausted(w.pubEvents, "video").length, 4, "one refusal per group past the budget");
  assert.equal(w.dec.policy.inspect().tracks.find((t) => t.name === "video")!.resubs, 0);
  assert.equal(await b.retire(), true);
  await w.dec.close();
});

test("K2 publisher plaintext-byte exhaustion: 4 x 1000 B fit in 4096, the 5th frame is refused", { timeout: 20_000 }, async () => {
  const w = await world({ tracks: { video: 1000 }, refreshMs: 60_000 });
  const { b, epoch } = await w.startPublisher();
  w.dec.announce(w.rel(epoch));
  await until(() => w.events.some((e) => e.kind === "manifest_applied" && e.names.includes("video")), "manifest");
  for (let i = 0; i < 6; i++) {
    const g = w.local.video.createGroup(BigInt(20_000 + i));
    g.writeFrame({ payload: new Uint8Array(1000).fill(65 + i), timestamp: ms(20_000 + i) });
    g.finish();
    await sleep(15);
  }
  await until(() => exhausted(w.pubEvents, "video").length >= 2, "byte refusals");
  await sleep(200);
  assert.deepEqual(markOf(w, "video"), { group: 20_003n, index: 0 });
  assert.equal(exhausted(w.pubEvents, "video").length, 2);
  assert.equal(await b.retire(), true);
  await w.dec.close();
});

test("K3 reader open exhaustion via replays: refused before AES-GCM, never mirrored or marked, never charged", { timeout: 30_000 }, async () => {
  const w = await world({ tracks: { video: 1000, audio: 1000 }, refreshMs: 60_000 });
  const { b, epoch } = await w.startPublisher();
  w.dec.announce(w.rel(epoch));
  await until(() => w.events.some((e) => e.kind === "manifest_applied" && e.names.includes("video")), "manifest");
  w.write("video", 30_000, 8); // 8 seals, group left open (live group is replayed on resubscribe)
  await until(() => markOf(w, "video")?.index === 7, "8 frames opened");
  // Camera toggles: each re-listing re-opens the subscription; the relay replays the live group,
  // so every replayed frame is opened (spent) and refused by C1 as a duplicate.
  for (let i = 0; i < 4 && exhausted(w.events, "video").length === 0; i++) {
    w.local.video.abort(new Error("camera off"));
    await until(() => w.events.filter((e) => e.kind === "track_parked").length > i, `parked ${i}`);
    w.local.video = w.plain.broadcast.createTrack("video", { timescale: 1000 as Time.Timescale });
    await until(() => w.events.filter((e) => e.kind === "track_reopened").length > i, `reopened ${i}`);
    await sleep(300);
  }
  await until(() => exhausted(w.events, "video").length >= 1, "reader exhausted");
  assert.equal(exhausted(w.pubEvents, "video").length, 0, "publisher still within budget: exhaustion is the reader's");
  const markAtExhaustion = markOf(w, "video");
  const resubs = w.dec.policy.inspect().tracks.find((t) => t.name === "video")!.resubs;
  // The reader stopped the exhausted track; a fresh authentic group (publisher seal 9) is never
  // opened, marked or mirrored, and re-listing is refused for the epoch.
  w.write("video", 40_000, 1).finish();
  await sleep(500);
  assert.deepEqual(markOf(w, "video"), markAtExhaustion, "nothing marked (and so nothing mirrored) after exhaustion");
  assert.equal(w.dec.policy.inspect().tracks.find((t) => t.name === "video")!.resubs, resubs, "exhaustion is not a track failure");
  assert.equal(resubs, 0);
  assert.equal(await b.retire(), true);
  await w.dec.close();
});

test("K4 a spent probe key stays spent across re-announcement (no rebinding): 16 bad-tag probes, then `exhausted`", { timeout: 30_000 }, async () => {
  const c = cred();
  const gen = c.produce();
  const opaque = String(await c.path("call"));
  const net = new NetBroadcast.Producer();
  const bc = new Broadcast.Producer(net, gen);
  const out = await bc.createTrack("bridge.tracks", { timescale: Time.Timescale.MILLI });
  const g = out.createGroup(10n);
  await g.writeFrame(ms(10), enc.encode("{}"));
  g.finish();
  const physical = String(await gen.name("bridge.tracks"));
  let now = 0;
  const events: BridgeEvent[] = [];
  const bindings: unknown[] = [];
  const credential = new Proxy(c, {
    get(t, k) {
      const v = Reflect.get(t, k, t);
      if (k !== "consume") return typeof v === "function" ? v.bind(t) : v;
      return (epoch: any) => {
        const x = t.consume(epoch);
        bindings.push(x);
        return x;
      };
    },
  });
  const flip = (f: any) => {
    if (!f) return f;
    const payload = f.payload.slice();
    payload[0] ^= 1;
    return { ...f, payload };
  };
  const d = new DecryptBridge({
    credential,
    policy: new InstancePolicy({ profile: "moq-e2ee-01-wip", kid: 1, label: "alice", opaque }),
    local: new Origin.Producer(),
    localPath: Path.from("mirror"),
    connect: async () => editTrack(net.consume(), () => physical, flip),
    now: () => now,
    timers: { set: () => undefined, clear() {} },
    report: (e) => events.push(e),
  });
  const path = `alice/${opaque}/${gen.epoch}`;
  const outcomes: string[] = [];
  for (let i = 0; i < INV + 2; i++) {
    const n = events.length;
    d.announce(path);
    await until(() => events.slice(n).some((e) => e.kind === "probe_failed" || e.kind === "probe_ended"), `probe ${i}`);
    outcomes.push(events.slice(n).find((e) => e.kind === "probe_failed" || e.kind === "probe_ended")!.kind);
    d.withdraw(path);
    now += 61_000;
  }
  // 16 failed opens spend the manifest key; later probes are refused before any AES-GCM runs.
  assert.deepEqual(outcomes, [...Array(INV).fill("probe_failed"), "probe_ended", "probe_ended"]);
  assert.equal(bindings.length, 1, "one generation for the epoch, never rebound");
  assert.equal(await d.close(), true);
  bc.close();
});
