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
  return { c, generation, tracks, events, pubEvents, dec, enc: enc_, mirror, readerSession, abs, close, client };
}

// Regression from independent review 5a026579: exercise both callback orders.
import { OwnedTrack } from "./owned-reader.ts";
import { Error as NetErrors, SessionCode } from "@moq/net";
for (const delayed of [false, true]) test(`S1 lite06 close is one instance end, no track charges (manifest delayed=${delayed})`, { timeout: 10000 }, async () => {
  const errors: unknown[] = [];
  const original = OwnedTrack.prototype.recvGroup;
  OwnedTrack.prototype.recvGroup = async function () {
    try { return await original.call(this); }
    catch (e) {
      errors.push(e);
      if (delayed && this.semantic === "bridge.tracks") await sleep(25);
      throw e;
    }
  };
  const s = await session("moq-lite-06");
  try {
    await until(() => s.dec.policy.inspect().tracks.length === 3, "three admitted tracks");
    await sleep(50);
    await s.client.close();
    await until(() => s.events.some(e => e.kind === "instance_ended"), "instance ended");
    await sleep(100); // allow the deliberately delayed callback to arrive stale
    assert.ok(errors.some(e => e instanceof NetErrors.Session && e.code === SessionCode.Cancel));
    assert.equal(s.events.filter(e => e.kind === "instance_ended").length, 1);
    assert.equal(s.events.filter(e => e.kind === "track_failed").length, 0);
    for (const t of s.dec.policy.inspect().tracks) assert.equal(t.resubs, 0);
  } finally {
    OwnedTrack.prototype.recvGroup = original;
    await s.close();
  }
});

import { ProtectedReader } from "./owned-reader.ts";
import { Failure } from "@moq/e2ee";
import { StreamCode } from "@moq/net";
import { world, readFrames } from "./pinned-support.ts";

for (const [label, error, ends] of [
  ["session", new NetErrors.Session(SessionCode.Cancel), true],
  ["stream session-closed", new NetErrors.Stream(StreamCode.SessionClosed), true],
  ["stream internal zero", new NetErrors.Stream(StreamCode.Internal), false],
  ["forged message", new Error("remote error: 0"), false],
  ["authentication", new Failure("authentication"), false],
  ["identity", new Failure("identity"), false],
] as const) test(`S2 open dispatch: ${label}`, { timeout: 10000 }, async () => {
  const original = ProtectedReader.prototype.open;
  let injected = false;
  ProtectedReader.prototype.open = async function (...args: Parameters<typeof original>) {
    if (args[0] === "video" && !injected) { injected = true; throw error; }
    return original.apply(this, args);
  };
  const w = await world({ tracks: { video: 1000 } });
  const { b, epoch } = await w.startPublisher();
  try {
    w.dec.announce(w.rel(epoch));
    await until(() => w.dec.policy.inspect().tracks.some(t => t.name === "video"), "video admitted");
    await until(() => ends ? w.events.filter(e => e.kind === "accepted").length === 2 : w.events.some(e => e.kind === "track_failed"), "dispatch result", 6000);
    assert.equal(w.events.filter(e => e.kind === "instance_ended").length, ends ? 1 : 0);
    assert.equal(w.dec.policy.inspect().tracks.find(t => t.name === "video")!.resubs, ends ? 0 : 1);
    const mirror = await w.mirrored("video");
    w.write("video", 10000, 1).finish();
    assert.equal((await readFrames(mirror, 1)).length, 1);
    mirror.close();
  } finally {
    ProtectedReader.prototype.open = original;
    await w.dec.close();
    await b.retire();
  }
});

test("S3 session recovery preserves an already-spent auth retry, generation, mark and held mirror", { timeout: 10000 }, async () => {
  const open = ProtectedReader.prototype.open;
  const recv = OwnedTrack.prototype.recvGroup;
  let authInjected = false;
  let sessionInjected = false;
  let receives = 0;
  let release!: () => void;
  const gate = new Promise<void>(resolve => { release = resolve; });
  const generations: unknown[] = [];
  ProtectedReader.prototype.open = async function (...args: Parameters<typeof open>) {
    if (args[0] === "video") {
      generations.push(this.generation);
      if (!authInjected) { authInjected = true; throw new Failure("authentication"); }
    }
    return open.apply(this, args);
  };
  OwnedTrack.prototype.recvGroup = async function () {
    if (this.semantic === "video" && ++receives === 2 && !sessionInjected) {
      await gate;
      sessionInjected = true;
      throw new NetErrors.Session(SessionCode.Cancel);
    }
    return recv.call(this);
  };
  const w = await world({ tracks: { video: 1000 } });
  const { b, epoch } = await w.startPublisher();
  try {
    w.dec.announce(w.rel(epoch));
    await until(() => w.events.some(e => e.kind === "track_failed"), "auth charged");
    const mirror = await w.mirrored("video");
    w.write("video", 10000, 2).finish();
    assert.equal((await readFrames(mirror, 2)).length, 2);
    const before = w.dec.policy.inspect().tracks.find(t => t.name === "video")!;
    assert.equal(before.resubs, 1);
    release();
    await until(() => w.events.filter(e => e.kind === "accepted").length === 2, "same epoch accepted", 6000);
    const after = w.dec.policy.inspect().tracks.find(t => t.name === "video")!;
    assert.deepEqual(after.mark, before.mark);
    assert.equal(after.resubs, 1);
    assert.equal(w.events.filter(e => e.kind === "instance_ended").length, 1);
    assert.equal(new Set(generations).size, 1);
    w.write("video", 11000, 1).finish();
    assert.ok((await readFrames(mirror, 1))[0].includes(":video:11000:0:"));
    mirror.close();
  } finally {
    release();
    ProtectedReader.prototype.open = open;
    OwnedTrack.prototype.recvGroup = recv;
    await w.dec.close();
    await b.retire();
  }
});
