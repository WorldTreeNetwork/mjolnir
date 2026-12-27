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
  ["stream unroutable", new NetErrors.Stream(StreamCode.Unroutable), true],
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

// ---------------------------------------------------------------------------------------------
// mjolnir-a8tt (review 2026-12-27 of the reconnect proposal, finding 1): a name that spent its whole
// budget is owed one clocked retry. When its instance ends first and the same epoch is accepted
// again, C1 still holds that retry and only `retryTrack` may take it. The reader's clock is manual
// and frozen while the seven failures happen, so every charge is made at one instant and the
// counts below are exact.
import { LIMITS } from "./reader-policy.ts";
import { manualClock } from "./pinned-support.ts";

const MANIFEST = "bridge.tracks";

/**
 * A reader whose `name` failed seven times, and whose instance then ended with the retry owed
 * (`end` false: the instance is left running, the retry scheduled in it).
 */
async function owedRetry(name: "video" | typeof MANIFEST, end = true) {
  const clock = manualClock();
  const open = ProtectedReader.prototype.open;
  const recv = OwnedTrack.prototype.recvGroup;
  const opens: Record<string, number> = { video: 0, [MANIFEST]: 0 };
  const generations = new Set<unknown>();
  const inject = { videoOpens: 0, manifestReceives: 0, cancelManifest: false, videoReceives: 0 };
  let release!: () => void;
  const gate = new Promise<void>((resolve) => { release = resolve; });
  ProtectedReader.prototype.open = async function (...args: Parameters<typeof open>) {
    const n = String(args[0]);
    opens[n] = (opens[n] ?? 0) + 1;
    generations.add(this.generation);
    if (n === "video" && inject.videoOpens > 0) { inject.videoOpens--; throw new Failure("authentication"); }
    return open.apply(this, args);
  };
  OwnedTrack.prototype.recvGroup = async function () {
    if (this.semantic === MANIFEST && inject.manifestReceives > 0) {
      inject.manifestReceives--;
      this.close();
      throw new Failure("authentication");
    }
    if (this.semantic === MANIFEST && inject.cancelManifest) {
      inject.cancelManifest = false;
      throw new NetErrors.Session(SessionCode.Cancel);
    }
    // The receive after video's first group is held, then fails: with an authentication failure
    // when video is the name under test, with a session close when the manifest is.
    if (this.semantic === "video" && ++inject.videoReceives === 2) {
      await gate;
      throw name === "video" ? new Failure("authentication") : new NetErrors.Session(SessionCode.Cancel);
    }
    return recv.call(this);
  };
  const w = await world({ tracks: { video: 1000 }, clock });
  const { b, epoch, generation } = await w.startPublisher();
  const path = w.rel(epoch);
  const count = (kind: string, track?: string) => w.events.filter((e) => e.kind === kind && (track === undefined || (e as { track?: string }).track === track)).length;
  const of = (n: string) => w.dec.policy.inspect().tracks.find((t) => t.name === n)!;
  const close = async () => {
    release();
    ProtectedReader.prototype.open = open;
    OwnedTrack.prototype.recvGroup = recv;
    await w.dec.close();
    await b.retire();
    clock.stop();
  };
  try {
    w.dec.announce(path);
    await until(() => w.dec.trackWindow("video") !== undefined, "video admitted");
    const mirror = await w.mirrored("video");
    w.write("video", 10000, 2).finish();
    assert.equal((await readFrames(mirror, 2)).length, 2);
    const mark = of("video").mark;
    assert.deepEqual(mark, { group: 10000n, index: 1 });
    // Seven failures at one instant: the first, and the six replacements the budget allows.
    if (name === "video") {
      inject.videoOpens = LIMITS.resubscribesPerTrack;
      release();
    } else inject.manifestReceives = LIMITS.resubscribesPerTrack + 1;
    await until(() => count("track_failed", name) === 7, "seven failures");
    const failures = w.events.filter((e) => e.kind === "track_failed" && e.track === name) as Extract<BridgeEvent, { kind: "track_failed" }>[];
    assert.deepEqual(failures.map((e) => e.action), [...Array(6).fill("resubscribe"), "unavailable_retryable"]);
    assert.equal(of(name).resubs, 6, "the budget is full");
    assert.equal(opens[name], 7);
    const retryAt = clock.now() + LIMITS.windowMs;
    if (end) {
      // The instance ends with the retry owed. The path is withdrawn so the test says when it returns.
      w.dec.withdraw(path);
      if (name === "video") inject.cancelManifest = true;
      else release();
      await until(() => count("instance_ended") === 1, "instance ended");
      assert.equal(count("track_failed", name), 7, "a session close is not a track failure");
    }
    const applied = () => count("manifest_applied");
    return {
      w, clock, opens, generations, count, of, mirror, mark, retryAt, path, close, applied, generation,
      /** The same epoch announced again and accepted. */
      reaccept: () => until(() => (w.dec.reconcile([path]), count("accepted") === 2), "the same epoch accepted again", 6000),
      state: () => w.dec.tracks.find((t) => t.name === "video"),
      /** Fresh video reaches the mirror subscription held since before the failures, and nothing older does. */
      fresh: async (recreated = false) => {
        w.write("video", 11000, 1).finish();
        const got = await readFrames(mirror, 1);
        assert.ok(got[0].includes(":video:11000:0:"), `the next frame on the held mirror is the fresh one, got ${got[0]}`);
        assert.deepEqual(of("video").mark, { group: 11000n, index: 0 });
        // The group delivered before the failures is offered to the new subscription and refused.
        // A publisher track that was taken away and made again may not offer it; then nothing is.
        const again = (w.events.filter((e) => e.kind === "frame_refused" && e.track === "video") as Extract<BridgeEvent, { kind: "frame_refused" }>[]).map((e) => [e.group, e.index]);
        if (!recreated || again.length > 0) assert.deepEqual(again, [[10000n, 0], [10000n, 1]], "nothing delivered before is delivered again");
      },
    };
  } catch (e) {
    await close();
    throw e;
  }
}

for (const late of [false, true])
  test(`S4 video owes its clocked retry when the instance ends; the same epoch accepted again ${late ? "after" : "before"} that time: the track is ${late ? "retried at once" : "shown retrying, retried at its time"}, once, and plays`, { timeout: 20000 }, async () => {
    const s = await owedRetry("video");
    try {
      s.clock.jump(late ? LIMITS.windowMs + 1000 : 5000);
      const before = s.applied();
      await s.reaccept();
      await until(() => s.applied() > before, "manifest applied in the new instance");
      if (!late) {
        // Not eligible yet: the track is known to the session, waits, and is asked once.
        await sleep(200); // several more manifest snapshots
        assert.deepEqual({ ...s.state() }, { name: "video", phase: "retrying", deliveredAt: undefined, startTimeouts: 0, startWaitMs: 10_000, startDue: undefined, failure: undefined, retryAt: s.retryAt });
        assert.equal(s.count("track_refused", "video"), 1, "one refusal, however many snapshots list the name");
        assert.equal(s.opens.video, 7);
        assert.equal(s.of("video").resubs, 6, "nothing charged while it waits");
        s.clock.jump(s.retryAt - s.clock.now() - 100);
        await sleep(100);
        assert.equal(s.opens.video, 7, "not before C1's time");
        s.clock.jump(200);
      }
      await until(() => s.opens.video === 8, "the owed retry opened video");
      await until(() => s.state()?.phase === "idle" || s.state()?.phase === "reading", "video subscribed");
      assert.equal(s.count("track_refused", "video"), late ? 0 : 1, "a retry taken up at once is not reported as a refusal");
      assert.equal(s.of("video").resubs, 1, "the six old charges left the window; the retry is the one charge");
      assert.deepEqual(s.of("video").mark, s.mark, "the mark is the one the ended instance left");
      await s.fresh();
      await sleep(200);
      assert.equal(s.opens.video, 8, "one retry, one subscription");
      assert.equal(s.count("track_failed", "video"), 7);
      assert.equal(s.count("instance_ended"), 1);
      assert.equal(s.generations.size, 1, "one consuming generation throughout");
    } finally {
      await s.close();
    }
  });

for (const late of [false, true])
  test(`S5 the manifest owes its clocked retry when the instance ends; the same epoch accepted again ${late ? "after" : "before"} that time: the instance is kept${late ? " and reads on" : ", waits, and reads from that time"}`, { timeout: 20000 }, async () => {
    const s = await owedRetry(MANIFEST);
    try {
      s.clock.jump(late ? LIMITS.windowMs + 1000 : 5000);
      const before = s.applied();
      await s.reaccept();
      if (!late) {
        await sleep(200);
        assert.equal(s.count("instance_ended"), 1, "the accepted instance is not ended for a retry that is owed");
        assert.equal(s.count("accepted"), 2);
        assert.equal(s.w.dec.manifestRetryAt, s.retryAt);
        assert.equal(s.applied(), before, "no manifest frame is taken before C1's time");
        assert.equal(s.w.dec.tracks.length, 0);
        assert.equal(s.opens[MANIFEST], 8, "the probe's subscription, and no other");
        assert.equal(s.of(MANIFEST).resubs, 6, "nothing charged while it waits");
        s.clock.jump(s.retryAt - s.clock.now() - 100);
        await sleep(100);
        assert.equal(s.applied(), before, "not before C1's time");
        s.clock.jump(200);
      }
      await until(() => s.applied() > before, "manifest applied in the new instance");
      assert.equal(s.w.dec.manifestRetryAt, undefined);
      assert.equal(s.of(MANIFEST).resubs, 1, "the six old charges left the window; the retry is the one charge");
      // After its time the probe's own subscription is read on; before it, a new one is opened then.
      assert.equal(s.opens[MANIFEST], late ? 8 : 9);
      await until(() => s.opens.video === 2, "video subscribed in the new instance");
      assert.equal(s.of("video").resubs, 0, "video starts uncharged in a new instance");
      assert.deepEqual(s.of("video").mark, s.mark, "the mark is the one the ended instance left");
      await until(() => s.state()?.phase === "idle" || s.state()?.phase === "reading", "video subscribed");
      await s.fresh();
      await sleep(200);
      assert.equal(s.count("instance_ended"), 1);
      assert.equal(s.count("accepted"), 2);
      assert.equal(s.count("track_failed", MANIFEST), 7);
      assert.equal(s.generations.size, 1, "one consuming generation throughout");
    } finally {
      await s.close();
    }
  });

test("S6 video is taken off the manifest while its owed retry waits in a new instance: no subscription at its time; listed again, it is subscribed once and plays", { timeout: 20000 }, async () => {
  const s = await owedRetry("video");
  try {
    s.clock.jump(5000);
    const before = s.applied();
    await s.reaccept();
    await until(() => s.applied() > before, "manifest applied in the new instance");
    assert.equal(s.state()?.phase, "retrying");
    s.w.local.video.abort(new Error("off"));
    await until(() => s.state() === undefined, "no longer listed: not waiting");
    s.clock.jump(s.retryAt - s.clock.now() + 100);
    await sleep(200);
    assert.equal(s.opens.video, 7, "a name that is not listed is not subscribed");
    s.w.local.video = s.w.plain.broadcast.createTrack("video", { timescale: 1000 as Time.Timescale });
    await until(() => s.opens.video === 8, "listed again: subscribed");
    await until(() => s.state()?.phase === "idle" || s.state()?.phase === "reading", "video subscribed");
    assert.equal(s.of("video").resubs, 1);
    await s.fresh(true);
    await sleep(200);
    assert.equal(s.opens.video, 8);
    assert.equal(s.count("instance_ended"), 1);
    assert.equal(s.generations.size, 1);
  } finally {
    await s.close();
  }
});

// mjolnir-7xer (review 2026-12-27 of the follow-ups, P2): the same wait in the instance the failures
// happened in. A name that is off the manifest is not subscribed, so its retry is not taken and
// C1 is not charged until it is listed.
test("S7 video waits for its clocked retry in its own instance and is taken off the manifest across that time: no retry is taken and nothing is charged; listed again after the time, it is subscribed at once", { timeout: 20000 }, async () => {
  const s = await owedRetry("video", false);
  try {
    s.w.local.video.abort(new Error("off"));
    await until(() => s.state()?.phase === "parked", "parked");
    assert.equal(s.state()?.retryAt, undefined);
    s.clock.jump(s.retryAt - s.clock.now() + 100);
    await sleep(200);
    assert.equal(s.opens.video, 7, "a name that is not listed is not subscribed");
    assert.equal(s.of("video").resubs, 6, "C1 was not asked: the six charges are as they were");
    assert.equal(s.state()?.phase, "parked");
    const refused = s.count("track_refused", "video");
    s.w.local.video = s.w.plain.broadcast.createTrack("video", { timescale: 1000 as Time.Timescale });
    await until(() => s.opens.video === 8, "listed again after its time: subscribed");
    assert.equal(s.of("video").resubs, 1, "the retry is the one charge, made when the name is listed");
    assert.equal(s.count("track_refused", "video"), refused, "a retry taken up at once is not reported as a refusal");
    await until(() => s.state()?.phase === "idle" || s.state()?.phase === "reading", "video subscribed");
    await s.fresh(true);
    await sleep(200);
    assert.equal(s.opens.video, 8);
    assert.equal(s.count("instance_ended"), 0);
    assert.equal(s.generations.size, 1, "one consuming generation throughout");
  } finally {
    await s.close();
  }
});

test("S10 video waits for its clocked retry in its own instance, is taken off the manifest and listed again before that time: it is listed and waiting, refused once, and subscribed at its time", { timeout: 20000 }, async () => {
  const s = await owedRetry("video", false);
  try {
    // On the frozen clock a retry timer is the only one set for the whole window and 1 ms.
    const timers = () => s.clock.delays.filter((n) => n === LIMITS.windowMs + 1).length;
    assert.equal(timers(), 1);
    s.w.local.video.abort(new Error("off"));
    await until(() => s.state()?.phase === "parked", "parked");
    const refused = s.count("track_refused", "video");
    s.w.local.video = s.w.plain.broadcast.createTrack("video", { timescale: 1000 as Time.Timescale });
    await until(() => s.state()?.phase === "retrying", "listed again: waiting for its retry");
    assert.equal(s.state()?.retryAt, s.retryAt);
    await sleep(200); // several more manifest snapshots
    assert.equal(s.count("track_refused", "video"), refused + 1, "one refusal, however many snapshots list the name");
    assert.equal(timers(), 2, "the timer cancelled when it was delisted, and one more when it was listed");
    assert.equal(s.opens.video, 7);
    assert.equal(s.of("video").resubs, 6, "nothing charged while it waits");
    s.clock.jump(s.retryAt - s.clock.now() - 100);
    await sleep(100);
    assert.equal(s.opens.video, 7, "not before C1's time");
    s.clock.jump(200);
    await until(() => s.opens.video === 8, "subscribed at the retry");
    assert.equal(s.of("video").resubs, 1);
    await s.fresh(true);
    await sleep(200);
    assert.equal(s.opens.video, 8);
    assert.equal(s.count("instance_ended"), 0);
    assert.equal(s.generations.size, 1, "one consuming generation throughout");
  } finally {
    await s.close();
  }
});

// ---------------------------------------------------------------------------------------------
// mjolnir-3yr3 (review 2026-12-27 of the follow-ups, P1): the first manifest group is the one the
// probe took. A stream error while the rest of it is read must be handled as the same error on
// any later manifest group is: the instance ends, and the epoch is probed and accepted again.
import { editTrack } from "./pinned-support.ts";

/** The manifest's physical track, with the end of the next group read replaced by a stream reset, once per `arm()`. */
function resetManifestTail(w: Awaited<ReturnType<typeof world>>, physical: string) {
  let armed = false;
  w.setEdit((remote: any) =>
    editTrack(remote, () => physical, (f: any) => {
      if (f !== undefined || !armed) return f;
      armed = false;
      throw new NetErrors.Stream(StreamCode.Internal);
    }),
  );
  return { arm: () => void (armed = true), spent: () => !armed };
}

test("S8 a stream error after the first frame of the probe's manifest group: the instance ends like on any later group, the epoch is accepted again, and snapshots and media go on", { timeout: 20000 }, async () => {
  const w = await world({ tracks: { video: 1000 } });
  const { b, epoch, generation } = await w.startPublisher();
  const count = (kind: string) => w.events.filter((e) => e.kind === kind).length;
  try {
    const tail = resetManifestTail(w, String(await generation.name(MANIFEST)));
    tail.arm();
    w.dec.announce(w.rel(epoch));
    await until(() => count("accepted") >= 1 && tail.spent(), "accepted, and the first group's end was reset");
    await until(() => count("instance_ended") === 1, "the instance ended");
    await until(() => count("accepted") === 2, "the epoch accepted again", 6000);
    const before = count("manifest_applied");
    await until(() => count("manifest_applied") >= before + 3, "snapshots go on");
    const mirror = await w.mirrored("video");
    w.write("video", 10000, 1).finish();
    assert.ok((await readFrames(mirror, 1))[0].includes(":video:10000:0:"));
    assert.equal(count("instance_ended"), 1);
    assert.equal(count("track_failed"), 0, "a stream error on the manifest is not a track failure");
    mirror.close();
  } finally {
    await w.dec.close();
    await b.retire();
  }
});

test("S9 the same error when the epoch is accepted again with the manifest's retry due and the probe's frame a duplicate: the instance ends, the retry stays spent, the next acceptance reads on and video plays", { timeout: 20000 }, async () => {
  const s = await owedRetry(MANIFEST);
  try {
    const tail = resetManifestTail(s.w, String(await s.generation.name(MANIFEST)));
    s.clock.jump(LIMITS.windowMs + 1000);
    const before = s.applied();
    tail.arm();
    await s.reaccept();
    await until(() => tail.spent(), "the first group's end was reset");
    await until(() => s.count("instance_ended") === 2, "the instance accepted second ended");
    assert.equal(s.applied(), before, "the probe's frame was the snapshot already applied");
    assert.equal(s.of(MANIFEST).resubs, 1, "the owed retry was taken, once");
    // The second end inside 10 s is paced by C1: 3 s.
    s.clock.jump(LIMITS.backoffBaseMs + 100);
    await until(() => (s.w.dec.reconcile([s.path]), s.count("accepted") === 3), "accepted a third time", 6000);
    await until(() => s.applied() > before, "a fresh snapshot is applied");
    assert.equal(s.of(MANIFEST).resubs, 1, "a new instance starts the manifest uncharged");
    await until(() => s.state()?.phase === "idle" || s.state()?.phase === "reading", "video subscribed");
    await s.fresh();
    assert.equal(s.count("instance_ended"), 2);
    assert.equal(s.generations.size, 1, "one consuming generation throughout");
  } finally {
    await s.close();
  }
});

// ---------------------------------------------------------------------------------------------
// mjolnir-hqdn.10: the sender replaces its connection. The relay announces the same path again and
// then resets every subscription served from the old connection with stream code Unroutable, in no
// set order. Taken as a failure of the one track, that spent the whole budget on a broadcast that
// had ended, in a few milliseconds, and the epoch accepted again kept the 60 s wait.

/**
 * A reader whose accepted instance's broadcast goes away when `reset()` is called: every
 * subscription of a listed name, and every later open of any name, fails with Unroutable, and the
 * manifest's own subscription only `manifestAfterMs` later. A reader made after that is served.
 * With `every`, that holds for each instance in turn: `video` is reset as soon as it is received.
 */
async function goneBroadcast(opts: { manifestAfterMs?: number; every?: boolean } = {}) {
  const clock = manualClock();
  const open = ProtectedReader.prototype.open;
  const recv = OwnedTrack.prototype.recvGroup;
  const unroutable = () => new NetErrors.Stream(StreamCode.Unroutable);
  const generations = new Set<unknown>();
  const old = new WeakSet<OwnedTrack>();
  let first: ProtectedReader | undefined;
  let gone = false;
  let reset!: () => void;
  const lost = new Promise<void>((resolve) => { reset = () => { gone = true; resolve(); }; });
  ProtectedReader.prototype.open = async function (...args: Parameters<typeof open>) {
    first ??= this;
    generations.add(this.generation);
    if (this !== first) return open.apply(this, args);
    if (gone) throw unroutable();
    const t = await open.apply(this, args);
    old.add(t);
    return t;
  };
  OwnedTrack.prototype.recvGroup = async function () {
    if (opts.every && this.semantic === "video") throw unroutable();
    if (!old.has(this)) return recv.call(this);
    const wait = this.semantic === MANIFEST ? (opts.manifestAfterMs ?? 0) : 0;
    const failed = lost.then(() => sleep(wait)).then(() => { throw unroutable(); });
    failed.catch(() => {});
    return Promise.race([recv.call(this), failed]);
  };
  const w = await world({ tracks: { video: 1000, "catalog.json": 1000 }, clock });
  const { b, epoch } = await w.startPublisher();
  const count = (kind: string) => w.events.filter((e) => e.kind === kind).length;
  return {
    w, clock, reset, count, generations,
    of: (n: string) => w.dec.policy.inspect().tracks.find((t) => t.name === n)!,
    start: () => w.dec.announce(w.rel(epoch)),
    close: async () => {
      ProtectedReader.prototype.open = open;
      OwnedTrack.prototype.recvGroup = recv;
      await w.dec.close();
      await b.retire();
      clock.stop();
    },
  };
}

test("S11 the broadcast goes away track by track, the manifest last: one instance end, no track is charged or made to wait, and the same epoch plays on in the same mirrors", { timeout: 20000 }, async () => {
  const s = await goneBroadcast({ manifestAfterMs: 150 });
  const { w } = s;
  try {
    s.start();
    await until(() => w.dec.trackWindow("video") !== undefined && w.dec.trackWindow("catalog.json") !== undefined, "both admitted");
    const video = await w.mirrored("video");
    const catalog = await w.mirrored("catalog.json");
    w.write("video", 10000, 2).finish();
    w.write("catalog.json", 10000, 1).finish();
    assert.equal((await readFrames(video, 2)).length, 2);
    assert.equal((await readFrames(catalog, 1)).length, 1);
    const marks = ["video", "catalog.json"].map((n) => s.of(n).mark);
    // The clock stands still: whatever has to wait for a time never comes.
    s.reset();
    await until(() => s.count("accepted") === 2, "the same epoch accepted again");
    await until(() => w.dec.tracks.filter((t) => t.phase === "idle" || t.phase === "reading").length === 2, "both subscribed again");
    await sleep(250); // the old manifest's own reset arrives, stale
    assert.equal(s.count("instance_ended"), 1);
    assert.equal(s.count("accepted"), 2);
    assert.equal(s.count("track_failed"), 0);
    assert.equal(s.count("track_refused"), 0);
    for (const [i, n] of ["video", "catalog.json"].entries()) {
      assert.equal(s.of(n).resubs, 0, `${n} is charged nothing`);
      assert.deepEqual(s.of(n).mark, marks[i], `${n} keeps its mark`);
    }
    w.write("video", 11000, 1).finish();
    w.write("catalog.json", 11000, 1).finish();
    assert.ok((await readFrames(video, 1))[0].includes(":video:11000:0:"));
    assert.ok((await readFrames(catalog, 1))[0].includes(":catalog.json:11000:0:"));
    assert.equal(s.generations.size, 1, "one consuming generation throughout");
    video.close();
    catalog.close();
  } finally {
    await s.close();
  }
});

test("S12 a track answered Unroutable in every instance does not make the reader spin: ends are paced as any rapid close is, 3 s and then doubling", { timeout: 20000 }, async () => {
  const s = await goneBroadcast({ every: true });
  try {
    s.start();
    await until(() => s.count("instance_ended") === 2, "the first end is followed at once by a second instance");
    await sleep(300);
    assert.equal(s.count("accepted"), 2, "and that one by none while the clock stands still");
    s.clock.jump(2_900);
    await sleep(300);
    assert.equal(s.count("accepted"), 2, "not before 3 s");
    s.clock.jump(400); // past the reader's own 250 ms look
    await until(() => s.count("instance_ended") === 3, "a third after 3 s");
    s.clock.jump(5_900);
    await sleep(300);
    assert.equal(s.count("accepted"), 3, "not before 6 s more");
    s.clock.jump(400); // past the reader's own 250 ms look
    await until(() => s.count("instance_ended") === 4, "a fourth after 6 s more");
    assert.equal(s.count("track_failed"), 0);
    assert.equal(s.generations.size, 1, "one consuming generation throughout");
  } finally {
    await s.close();
  }
});
