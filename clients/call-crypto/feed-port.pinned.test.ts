// Reconnect r3 step S3, F3: the reader port of call/feed.ts as the real DecryptBridge answers it.
// call/feed.test.ts drives the module with fake readers; here one label's reader is the pinned
// bridge with the real policy, so that what the module passes is what C1 takes, what the bridge
// returns is what the module records, and a cut and a new install do to a real reader what the
// fakes say they do. In-process origins; no network, browser, relay or codec.
import "./test-writable-signal.ts"; // side-effect import (a named import would be elided)
import { test } from "node:test";
import assert from "node:assert/strict";
import { EPOCH_RE, FEED_LIMITS, Feed, Opaques, Readers, type FeedReader } from "./call/feed.ts";
import { InstancePolicy, LIMITS } from "./reader-policy.ts";
import { LABEL, readFrames, sleep, until } from "./pinned-support.ts";
import { fresh, scenario, type Clock, type Reader, type World } from "./support/probe-support.ts";

const count = (r: Reader, kind: string) => r.events.filter((e) => e.kind === kind).length;
/** The session's parts around one real reader, on the scenario's manual clock. */
function session(w: World, r: Reader, clock: Clock) {
  // The bridge has the port's two calls as they are: this assignment is the check, at compile time.
  const port: Pick<FeedReader, "reconcile" | "offline"> = r.d;
  const answers: string[] = [];
  let builds = 0;
  const opaques = new Opaques(async () => w.opaque, clock.timers);
  const readers = new Readers({
    timers: clock.timers,
    build: async () => (builds++, { reconcile: (set) => (answers.push(port.reconcile(set)), answers.at(-1) as "complete" | "incomplete"), offline: () => port.offline(), release: () => r.d.close() }),
  });
  const feed = async (...paths: string[]) => {
    const f = new Feed({ opaques, removed: () => false });
    for (const p of paths) f.offer(p, true);
    await sleep(5);
    clock.jump(0);
    await sleep(5);
    f.markSynced();
    return f;
  };
  return { readers, feed, answers, builds: () => builds };
}

test("FP1 a feed's set installed on the real bridge is accepted and plays; the loss step ends the instance; a delayed set of the old feed does not bring the reader back; the next feed does, on the same reader", { timeout: 60_000 }, () => scenario(async ({ clock, w, r, after }) => {
  const { b, epoch } = await w.startPublisher();
  after.push(() => b.retire());
  const s = session(w, r, clock);
  const a = await s.feed(w.rel(epoch));
  assert.deepEqual(a.paths(LABEL), [w.rel(epoch)]);
  assert.equal(s.readers.install(a), true);
  await until(() => count(r, "accepted") === 1, "accepted from the feed's set");
  assert.deepEqual(s.answers, ["complete"]);
  assert.deepEqual(s.readers.view(), [{ label: LABEL, phase: "ready", unreconciled: false, waiting: false }]);
  await until(() => r.d.trackWindow("video") !== undefined, "video admitted");
  const video = await r.mirrored("video");
  w.write("video", 10_000, 1).finish();
  assert.equal((await readFrames(video, 1)).length, 1);
  // The loss step: the feed is closed, the reader cut.
  a.close();
  s.readers.cut();
  assert.equal(count(r, "instance_ended"), 1);
  assert.equal(r.policy.acceptedEpoch, undefined);
  // A set of the old feed that arrives now, and at the time a timed re-offer would have been made.
  const calls = r.policyCalls.length;
  a.offer(w.rel(epoch), false);
  a.offer(w.rel(epoch), true);
  clock.jump(FEED_LIMITS.retryMs + 1);
  await sleep(60);
  assert.deepEqual(r.policyCalls.slice(calls), [], "nothing reached C1");
  assert.equal(count(r, "accepted"), 1);
  // The next connection's feed.
  const next = await s.feed(w.rel(epoch));
  assert.equal(s.readers.install(next), true);
  await until(() => count(r, "accepted") === 2, "accepted again from the new feed's set");
  assert.equal(s.builds(), 1, "the same reader");
  w.write("video", 11_000, 1).finish();
  const got: string[] = [];
  while (got.length < 3 && !got.some((x) => x.includes(":video:11000:0:"))) got.push(...(await readFrames(video, 1)));
  assert.ok(got.some((x) => x.includes(":video:11000:0:")), `video plays on the mirror held since before, got ${got}`);
}));

test("FP2 a set with more epochs than C1 offers is answered incomplete by the real bridge and recorded as unreconciled; it is offered again after 10 s, and when the set fits it is complete", { timeout: 60_000 }, () => scenario(async ({ clock, w, r }) => {
  const s = session(w, r, clock);
  const epochs = Array.from({ length: LIMITS.candidates + 1 }, () => fresh(w)).sort();
  const f = await s.feed(...epochs.map(w.rel));
  assert.equal(f.paths(LABEL).length, LIMITS.candidates + 1);
  assert.equal(s.readers.install(f), true);
  await sleep(10);
  assert.deepEqual(s.answers, ["incomplete"]);
  assert.deepEqual(s.readers.view(), [{ label: LABEL, phase: "ready", unreconciled: true, waiting: true }]);
  assert.equal(r.policy.inspect().candidates.length, LIMITS.candidates, "C1 took the greatest it offers");
  clock.jump(FEED_LIMITS.retryMs + 1);
  await sleep(10);
  assert.deepEqual(s.answers, ["incomplete", "incomplete"], "offered again, with no event");
  f.offer(w.rel(epochs[0]!), false);
  assert.deepEqual(s.answers, ["incomplete", "incomplete", "complete"], "the set fits: the change offers it at once");
  assert.deepEqual(s.readers.view(), [{ label: LABEL, phase: "ready", unreconciled: false, waiting: false }]);
  assert.equal(s.builds(), 1);
}));

test("FP3 the feed's epoch rule is C1's: every string the feed would pass on is one C1 takes, and the other way round", () => {
  const opaque = "o".repeat(22);
  const policy = new InstancePolicy({ profile: "moq-e2ee-01-wip", kid: 1, label: "alice", opaque });
  const good = "0190abcd-1234-7abc-8def-0123456789ab";
  const candidates = [
    good, good.toUpperCase(), good.replace("-7", "-4"), good.replace("-8", "-c"), good.replace("-8", "-7"), good.slice(1), good + "0", "",
    good.replace("-8def", "-9def"), good.replace("-8def", "-adef"), good.replace("-8def", "-bdef"), good.replace(/-/g, ""), " " + good, good + "\n",
    "ffffffff-ffff-7fff-bfff-ffffffffffff", "00000000-0000-7000-8000-000000000000", "0190abcd-1234-7abc-8def-0123456789ag",
  ];
  let taken = 0;
  for (const e of candidates) {
    const c1 = policy.announce(`alice/${opaque}/${e}`) !== "invalid";
    assert.equal(EPOCH_RE.test(e), c1, JSON.stringify(e));
    if (c1) taken++;
  }
  assert.ok(taken >= 5 && taken < candidates.length, "the table has both kinds");
});
