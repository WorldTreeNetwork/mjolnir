// C2 integration proof (a): a real moq-lite session between the product EncryptBridge and
// DecryptBridge. Pinned moq 4a6f522 `connect`/`accept` run the actual lite wire codec (setup,
// announce, subscribe, TRACK_INFO, groups) over the pinned in-memory transport pair; nothing is
// modelled above the transport. Lite-05/06 put a scale-less track's timescale on the wire as 1000
// (pinned lite/version.ts `wireTimescale`); lite-07 carries none.
import "./test-writable-signal.ts"; // side-effect import (a named import would be elided)
import { test } from "node:test";
import assert from "node:assert/strict";
import { Origin, Path, Time } from "@moq/net";
// Session entry points are module exports of the pinned connection layer (not re-exported at the
// package index); test harness only.
import { accept, connect } from "./node_modules/@moq/net/src/connection/index.ts";
import { Duration } from "@moq/clock";
import { createMockTransportPair } from "./node_modules/@moq/net/src/mock.ts";
import { DecryptBridge, EncryptBridge, followConnector, type BridgeEvent } from "./bridge.ts";
import { InstancePolicy } from "./reader-policy.ts";
import { cred, enc, sleep, until } from "./pinned-support.ts";

const SUB = { delay: { max: Duration.millis(60_000) } };
const ROOM = Path.from("t/owner/room");
const LOCAL = Path.from("local/cam");
const MIRROR = Path.from("mirror/alice");

async function session(alpn: string) {
  const c = cred();
  const opaque = String(await c.path("call"));
  const abs = (e: string) => Path.join(ROOM, Path.from(`alice/${opaque}/${e}`));
  // Publisher page: plaintext local origin -> EncryptBridge -> its session-facing origin.
  const pubLocal = new Origin.Producer();
  const pubSession = new Origin.Producer();
  const plain = pubLocal.route(LOCAL, { hidden: true });
  const tracks: Record<string, any> = {
    data: plain.broadcast.createTrack("data", { timescale: null }), // scale-less media
    clock: plain.broadcast.createTrack("clock", { timescale: Time.Timescale.MILLI }), // positive control
  };
  plain.announce();
  const generation = c.produce();
  const pubEvents: BridgeEvent[] = [];
  const enc_ = new EncryptBridge({ local: pubLocal, localPath: LOCAL, relay: pubSession, path: abs(generation.epoch), generation, refreshMs: 50, report: (e) => pubEvents.push(e) });
  await enc_.start();
  // The wire: publisher serves its session origin; the reader's session origin receives it.
  const pair = createMockTransportPair(alpn);
  const readerSession = new Origin.Producer();
  const url = new URL("https://localhost/room");
  const [client, server] = await Promise.all([
    connect({ url, transport: pair.client as any, consume: readerSession }),
    accept({ url, transport: pair.server as any, publish: pubSession.consume() }),
  ]);
  // Reader page.
  const subLocal = new Origin.Producer();
  const events: BridgeEvent[] = [];
  const dec = new DecryptBridge({
    policy: new InstancePolicy({ profile: "moq-e2ee-01-wip", kid: 1, label: "alice", opaque }),
    credential: c,
    connect: followConnector(readerSession, abs),
    local: subLocal,
    localPath: MIRROR,
    report: (e) => events.push(e),
  });
  dec.announce(`alice/${opaque}/${generation.epoch}`);
  await until(() => events.some((e) => e.kind === "manifest_applied" && e.names.includes("data")), "manifest over session", 6000);
  const mirror = async (name: string) => {
    const req = subLocal.follow(MIRROR);
    for (let i = 0; i < 100 && !req.active.peek(); i++) await sleep(10);
    return req.active.peek()!.track(name).subscribe(SUB);
  };
  const close = async () => {
    await dec.close();
    await enc_.retire();
    // Session teardown rejects pending session promises with "session closed"; expected here.
    await Promise.allSettled([Promise.resolve().then(() => client.close()), Promise.resolve().then(() => server.close())]);
    await sleep(50);
  };
  return { c, generation, tracks, events, pubEvents, dec, enc: enc_, mirror, readerSession, abs, close };
}
const diffs = (events: BridgeEvent[], name: string) =>
  events.filter((e): e is Extract<BridgeEvent, { kind: "metadata_difference" }> => e.kind === "metadata_difference" && e.track === name);
async function frames(sub: any, n: number) {
  const out: string[] = [];
  const end = Date.now() + 4000;
  while (out.length < n && Date.now() < end) {
    const g = await Promise.race([sub.recvGroup(), sleep(1000).then(() => undefined)]);
    if (!g) break;
    for (let f = await g.readFrame(); f; f = await g.readFrame()) out.push(new TextDecoder().decode(f.payload));
  }
  return out;
}

test("L1 lite-06: TRACK_INFO 1000 vs authenticated null is reported; manifest stays authoritative (window 0); same-group frames deliver", { timeout: 20_000 }, async () => {
  const s = await session("moq-lite-06");
  // Wire introspection: the reader-side session's TRACK_INFO for the protected scale-less track.
  const physical = String(await s.c.consume(s.generation.epoch as any).name("data"));
  const wireInfo = await (await (async () => {
    const req = s.readerSession.follow(s.abs(s.generation.epoch));
    for (let i = 0; i < 100 && !req.active.peek(); i++) await sleep(10);
    return req.active.peek()!.track(physical).subscribe(SUB);
  })()).info();
  assert.equal(wireInfo.timescale, 1000, "lite-06 wire timescale for a scale-less track");
  // The bridge reports the difference (timescale only), never substitutes it.
  await until(() => diffs(s.events, "data").length > 0, "metadata_difference for data");
  assert.deepEqual(diffs(s.events, "data").map((d) => d.fields), [["timescale"]]);
  // Authoritative metadata on the local mirror: null, not 1000.
  const data = await s.mirror("data");
  assert.equal((await data.info()).timescale, null, "mirror built from the manifest, not TRACK_INFO");
  // Same-group increasing indices deliver (window 0 still continues the current group).
  const g = s.tracks.data.createGroup(5n);
  for (let i = 0; i < 3; i++) g.writeFrame({ payload: enc.encode(`d5:${i}`), timestamp: Time.Timestamp.unscaled(5n) });
  g.finish();
  const got = await frames(data, 3);
  if (got.length !== 3) console.log("L1 events", JSON.stringify(s.events.filter((e) => e.kind !== "manifest_applied"), (_, x) => (typeof x === "bigint" ? String(x) : x)));
  assert.deepEqual(got, ["d5:0", "d5:1", "d5:2"]);
  await s.close();
});

test("L2a lite-06: C1 tracker windows come from the manifest (null -> 0), not TRACK_INFO (1000 -> would be 120)", { timeout: 20_000 }, async () => {
  const s = await session("moq-lite-06");
  await until(() => s.dec.trackWindow("data") !== undefined && s.dec.trackWindow("clock") !== undefined, "tracks admitted");
  assert.equal(s.dec.trackWindow("data"), 0n);
  assert.equal(s.dec.trackWindow("clock"), 120n);
  await s.close();
});

test("L2b lite-06: a superseded group expired by the transport (StreamCode.Old) is not a track failure", { timeout: 20_000 }, async () => {
  const s = await session("moq-lite-06");
  const clock = await s.mirror("clock");
  await until(() => ["data", "clock"].every((n) => s.dec.policy.inspect().tracks.some((t) => t.name === n)), "tracks admitted");
  // Behaviour: allocate an older group first, deliver a newer one, then write the older frame.
  const base = BigInt(Date.now());
  const plan = [
    ["data", s.tracks.data, 8n, 10n, (k: bigint) => Time.Timestamp.unscaled(k)],
    ["clock", s.tracks.clock, base, base + 2n, (k: bigint) => Time.Timestamp.fromMillis(Number(k))],
  ] as const;
  const older = plan.map(([, track, o]) => track.createGroup(o));
  await sleep(50);
  for (const [name, track, , n, ts] of plan) {
    const newer = track.createGroup(n);
    newer.writeFrame({ payload: enc.encode(`${name}:new`), timestamp: ts(n) });
    newer.finish();
  }
  await until(() => plan.every(([name, , , n]) => s.dec.policy.inspect().tracks.find((t) => t.name === name)?.mark?.group === n), "newer marked");
  plan.forEach(([name, , o, , ts], i) => {
    older[i].writeFrame({ payload: enc.encode(`${name}:old`), timestamp: ts(o) });
    older[i].finish();
  });
  await sleep(800);
  const fate = (name: string, o: bigint) => ({
    publisher: s.pubEvents.filter((e) => e.kind === "group_refused" && e.track === name && e.start === o).map((e: any) => e.error),
    reader: s.events.filter((e) => (e.kind === "frame_refused" || e.kind === "group_ended") && e.track === name && ("group" in e ? e.group === o : false)).map((e: any) => e.result ?? e.error),
  });
  const result = { data: fate("data", 8n), clock: fate("clock", base), clockMirror: await frames(clock, 2) };
  console.log("L2", JSON.stringify(result));
  // No stale-group outcome may charge C1's per-track failure budget.
  for (const n of ["data", "clock"]) assert.equal(s.dec.policy.inspect().tracks.find((t) => t.name === n)!.resubs, 0, `${n} charged`);
  assert.ok(!s.events.some((e) => e.kind === "track_failed"), "no track failure");
  await s.close();
});

test("L3 lite-07 control: no wire timescale for a scale-less track, so no difference is reported", { timeout: 20_000 }, async () => {
  const s = await session("moq-lite-07-wip");
  await sleep(300);
  const data = await s.mirror("data");
  assert.equal((await data.info()).timescale, null);
  const g = s.tracks.data.createGroup(5n);
  g.writeFrame({ payload: enc.encode("d"), timestamp: Time.Timestamp.unscaled(5n) });
  g.finish();
  assert.deepEqual(await frames(data, 1), ["d"]);
  assert.equal(diffs(s.events, "data").length, 0);
  await s.close();
});
