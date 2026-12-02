// C2 integration proof (a): a real moq-lite session between the product EncryptBridge and
// DecryptBridge. Pinned moq 4a6f522 `connect`/`accept` run the actual lite wire codec (setup,
// announce, subscribe, TRACK_INFO, groups) over the pinned in-memory transport pair; nothing is
// modelled above the transport. Lite-05/06 put a scale-less track's timescale on the wire as 1000
// (pinned lite/version.ts `wireTimescale`); lite-07 carries none.
import "../../../../clients/call-crypto/test-writable-signal.ts"; // side-effect import (a named import would be elided)
import { test } from "node:test";
import assert from "node:assert/strict";
import { Origin, Path, Time } from "../../../../clients/call-crypto/node_modules/@moq/net/src/index.ts";
// Session entry points are module exports of the pinned connection layer (not re-exported at the
// package index); test harness only.
import { accept, connect } from "../../../../clients/call-crypto/node_modules/@moq/net/src/connection/index.ts";
import { Duration } from "../../../../clients/call-crypto/node_modules/@moq/clock/src/index.ts";
import { createMockTransportPair } from "../../../../clients/call-crypto/node_modules/@moq/net/src/mock.ts";
import { DecryptBridge, EncryptBridge, followConnector, type BridgeEvent } from "../../../../clients/call-crypto/bridge.ts";
import { InstancePolicy } from "../../../../clients/call-crypto/reader-policy.ts";
import { cred, enc, sleep, until } from "../../../../clients/call-crypto/pinned-support.ts";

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

// Review-only observation: actual lite codec over mock transport, no QUIC/browser rerun.
import { OwnedTrack } from "../../../../clients/call-crypto/owned-reader.ts";
import { Error as NetErrors, SessionCode, StreamCode } from "../../../../clients/call-crypto/node_modules/@moq/net/src/index.ts";
const errors: unknown[] = [];
let delayManifest = false;
const original = OwnedTrack.prototype.recvGroup;
OwnedTrack.prototype.recvGroup = async function () {
  try { return await original.call(this); }
  catch (e) {
    errors.push({ track: this.semantic, type: (e as Error).constructor.name, code: (e as any).code,
      session: e instanceof NetErrors.Session, stream: e instanceof NetErrors.Stream, message: (e as Error).message });
    if (delayManifest && this.semantic === "bridge.tracks") await sleep(25);
    throw e;
  }
};
for (const delayed of [false, true]) test(`review: lite06 close, manifest delayed=${delayed}`, { timeout: 10000 }, async () => {
  errors.length = 0;
  delayManifest = delayed;
  const s = await session("moq-lite-06");
  try {
    await until(() => s.dec.policy.inspect().tracks.length === 3, "three admitted tracks");
    await sleep(50);
    await s.client.close();
    await until(() => s.events.some(e => e.kind === "instance_ended"), "instance ended");
    const charged = s.events.filter(e => e.kind === "track_failed");
    console.log("CLOSE", JSON.stringify({errors, charged, tracks: s.dec.policy.inspect().tracks}, (_, x) => typeof x === "bigint" ? String(x) : x));
    assert.ok(errors.some((e: any) => e.session && e.code === SessionCode.Cancel));
    if (delayed) {
      assert.ok(charged.some(e => e.kind === "track_failed" && e.action === "unavailable_retryable"), "defect: terminal transport retries burn the whole budget");
      for (const t of s.dec.policy.inspect().tracks.filter(t => t.name !== "bridge.tracks")) assert.equal(t.resubs, 6);
    } // Natural ordering is intentionally observational: manifest-first may charge zero.
    assert.equal(StreamCode.Internal, 0);
    assert.equal(SessionCode.Cancel, 0);
  } finally { await s.close(); }
});
