// Reconnect step S2: `DecryptBridge.offline()` (openspec/changes/add-call-e2ee/
// proposal-2026-12-27-reconnect-r3.md sections 4.7, 6 and 7a; finding F3 of
// reviews/2026-12-27-reconnect-r3-review.md; P1 mjolnir-wd8o of
// reviews/2026-12-27-reader-capacity-fix-review.md).
//
// The tests carry the specification's names. B1: the operation itself, with the cases round 2 gave
// it (an accepted session, a live probe, two eligible candidates) and the detached connector call.
// B2: the mjolnir-a8tt property through `offline()`. B3: handles issued before it. B4: one reader
// across two real Lite sessions. B5 is the capacity gate, in probe-capacity.pinned.test.ts; its
// case across `offline()` is here.
//
// Nothing calls `offline()` outside these tests. Real pinned DecryptBridge, EncryptBridge,
// InstancePolicy and @moq/e2ee; in-process origins, and for B4 the pinned Lite session over the
// pinned in-memory transport pair. No network, browser, relay or codec.
import "./test-writable-signal.ts"; // side-effect import (a named import would be elided)
import { test } from "node:test";
import assert from "node:assert/strict";
import { Broadcast as NetBroadcast, Origin, Path, Time } from "@moq/net";
// Session entry points are module exports of the pinned connection layer (not re-exported at the
// package index); test harness only, as in lite06.pinned.test.ts.
import { accept, connect } from "./node_modules/@moq/net/src/connection/index.ts";
import { Duration } from "@moq/clock";
import { createMockTransportPair } from "./node_modules/@moq/net/src/mock.ts";
// The reader side of a Lite session, to hold one group's stream in transit (as c4-backfill does).
import { Subscriber as WireSubscriber } from "./node_modules/@moq/net/src/lite/subscriber.ts";
import { Broadcast, Epoch, Failure } from "@moq/e2ee";
import { BRIDGE_LIMITS, DecryptBridge, EncryptBridge, followConnector, type BridgeEvent } from "./bridge.ts";
import { encodeManifest } from "./manifest.ts";
import { OwnedTrack, ProtectedReader } from "./owned-reader.ts";
import { InstancePolicy, LIMITS, TrackHandle, type Subscription } from "./reader-policy.ts";
import { MARK, cred, enc, js, manualClock, ms, readFrames, sleep, until, world } from "./pinned-support.ts";
import { CAP, GAP, MANIFEST, bound, capacity, fresh, heldTimers, list, offer, outcomeOf, scenario, spentEpoch, spyRemote, bare, type Reader } from "./support/probe-support.ts";

type Held = ReturnType<typeof heldTimers>;
const count = (r: Reader, kind: string) => r.events.filter((e) => e.kind === kind).length;
const candidate = (r: Reader, epoch: string) => r.policy.inspect().candidates.find((x) => x.epoch === epoch);

/** Everything that must stand still while the reader is offline, taken now and compared later. */
const still = (r: Reader, held: Held) => ({
  policyCalls: r.policyCalls.length,
  reports: r.events.length,
  /** With the policy's clock: a tick would move it. */
  policy: js(r.policy.inspect()),
  timersSet: held.delays.length,
  timersPending: held.pending,
  connectorCalls: r.calls.length,
  bindings: r.bindings.length,
});
function assertStill(r: Reader, held: Held, was: ReturnType<typeof still>, what: string) {
  assert.deepEqual(r.policyCalls.slice(was.policyCalls), [], `${what}: no policy call`);
  assert.deepEqual(r.events.slice(was.reports), [], `${what}: no report`);
  assert.equal(js(r.policy.inspect()), was.policy, `${what}: the policy is as it was, its clock too`);
  assert.equal(held.delays.length, was.timersSet, `${what}: no timer set`);
  assert.equal(held.pending, was.timersPending, `${what}: no timer pending that was not`);
  assert.equal(r.calls.length, was.connectorCalls, `${what}: no connector call`);
  assert.equal(r.bindings.length, was.bindings, `${what}: nothing bound`);
}

test("B1 offline() with an accepted session: the instance ends once, in one step; a second call does nothing; nothing is probed, ticked or timed until the next reconcile, a path announced in between included; then the same epoch is accepted again under the same generation, into the same mirror, above the same mark", { timeout: 60_000 }, () => scenario(async ({ clock, w, r, after, held }) => {
  held.run = true;
  const { b, epoch } = await w.startPublisher();
  after.push(() => b.retire());
  assert.equal(await offer(r, w, clock, epoch, 0), "accepted");
  await until(() => count(r, "manifest_applied") > 0, "manifest applied");
  const video = await r.mirrored("video");
  w.write("video", 10_000, 2).finish();
  assert.equal((await readFrames(video, 2)).length, 2);
  const mark = () => r.policy.inspect().tracks.find((t) => t.name === "video")?.mark;
  assert.deepEqual(mark(), { group: 10_000n, index: 1 });
  const before = { calls: r.policyCalls.length, reports: r.events.length, load: r.d.load };
  assert.ok(held.pending > 0, "online, the bridge has its kick timer pending");

  r.d.offline();
  // One step: all of this is read before anything else has run.
  assert.deepEqual(r.policyCalls.slice(before.calls), ["endInstance", "reconcile"], "C1 is told once of each");
  assert.equal(r.policyReturns[before.calls], true, "C1 ended the accepted instance");
  assert.deepEqual(r.events.slice(before.reports), [{ kind: "instance_ended", epoch }]);
  assert.equal(r.policy.acceptedEpoch, undefined);
  assert.equal(r.policy.status.playback, "none", "status is not ready");
  assert.equal(r.policy.mark, epoch, "the mark stays");
  assert.deepEqual(r.policy.inspect().candidates.map((x) => x.available), [false], "every candidate is unavailable");
  assert.equal(held.pending, 0, "no timer of the bridge is pending");
  assert.deepEqual(r.d.tracks, []);
  const load = r.d.load;
  assert.deepEqual(
    { epochs: load.epochs, generations: load.generations, media: load.media, meta: load.meta, mirrors: load.mirrors, connecting: load.connecting },
    { epochs: 1, generations: 0, media: 0, meta: before.load.meta, mirrors: before.load.mirrors, connecting: 0 },
    "the session is gone; the epoch's state, metadata and mirrors are kept",
  );

  // Twice equals once.
  const was = still(r, held);
  r.d.offline();
  assertStill(r, held, was, "a second offline()");
  // The 250 ms kick is stopped: ten minutes pass and nothing happens.
  clock.jump(600_000);
  await sleep(40);
  assertStill(r, held, was, "ten minutes offline");
  // A reconcile that C1 refuses does not bring the reader back.
  assert.throws(() => r.d.reconcile(["not a path"]), TypeError);
  // A path announced while offline is recorded by C1 and not probed.
  assert.equal(r.d.announce(w.rel(epoch)), "ok");
  clock.jump(1_000);
  await sleep(40);
  assert.deepEqual(r.policyCalls.slice(was.policyCalls), ["reconcile", "announce"]);
  assert.equal(candidate(r, epoch)?.available, true);
  assert.equal(r.calls.length, was.connectorCalls, "announced while offline: not probed");
  assert.equal(held.delays.length, was.timersSet, "and no kick scheduled");

  // The next reconcile brings the reader back.
  const from = r.events.length;
  list(r, w);
  await until(() => outcomeOf(r, from, epoch)?.kind === "accepted", "the same epoch accepted again");
  assert.ok(held.pending > 0, "the kick runs again");
  assert.deepEqual(r.bindings, [epoch], "under the consuming generation it had");
  assert.equal(r.policy.mark, epoch);
  assert.deepEqual(mark(), { group: 10_000n, index: 1 }, "above the mark it had");
  w.write("video", 11_000, 1).finish();
  const got = await readFrames(video, 1);
  assert.ok(got[0]!.startsWith(`${MARK}:video:11000:0:`), `the subscription to the mirror held since before the loss gets the new frame, got ${got[0]}`);
  assert.deepEqual(mark(), { group: 11_000n, index: 0 });
  assert.equal(count(r, "instance_ended"), 1);
  assert.equal(count(r, "accepted"), 2);
}, { held: true }));

test("B1 offline() with a live probe that reached its epoch: the probe ends once, as an end and not a failure; the epoch backs off 3 s and is not barred; it keeps its generation; no timeout is reported later; it is probed again after the backoff under the same generation", { timeout: 60_000 }, () => scenario(async ({ clock, w, r, after, held }) => {
  held.run = true;
  // A real generation whose manifest track is open and never carries a group.
  const gen = w.c.produce();
  const silent = gen.epoch as string;
  const net = new NetBroadcast.Producer();
  const bc = new Broadcast.Producer(net, gen);
  await bc.createTrack(MANIFEST, { timescale: Time.Timescale.MILLI });
  after.push(() => bc.close());
  const closes: number[] = [];
  r.plan.set(silent, async () => {
    const i = closes.push(0) - 1;
    return new Proxy(net.consume(), { get: (t, k) => (k === "close" ? () => (closes[i]!++, t.close()) : bound(t, k)) });
  });
  const t0 = clock.now();
  list(r, w, silent);
  await until(() => r.d.load.generations === 1, "the epoch is reached and bound");
  await sleep(20);
  assert.equal(r.policy.inspect().probe, silent);
  const before = { calls: r.policyCalls.length, reports: r.events.length };

  r.d.offline();
  assert.deepEqual(r.policyCalls.slice(before.calls), ["probeEnded", "reconcile"]);
  assert.equal(r.policyReturns[before.calls], true, "C1 ended the live probe");
  assert.deepEqual(r.events.slice(before.reports), [{ kind: "probe_ended", epoch: silent }]);
  const state = r.policy.inspect();
  assert.equal(state.probe, undefined, "C1 holds no probe");
  assert.deepEqual(state.candidates, [{ epoch: silent, available: false, retryAt: t0 + LIMITS.backoffBaseMs }], "the timeout rule: 3 s from the loss");
  assert.deepEqual(state.bars, [], "never a bar");
  assert.equal(closes[0], 1, "the probe's remote is closed");
  assert.equal(held.pending, 0, "the probe's timer and the kick are cleared");
  assert.deepEqual(r.bindings, [silent]);
  assert.equal(r.d.load.generations, 1, "a probe given up after its remote was returned keeps its generation");
  assert.equal(r.d.load.connecting, 0);

  // Past the probe's deadline: no timeout, no second end.
  const was = still(r, held);
  clock.jump(LIMITS.probeDeadlineMs + 10);
  await sleep(40);
  assertStill(r, held, was, "past the cut probe's deadline");
  // Offered again: not before the backoff, then under the generation it has.
  list(r, w, silent);
  await sleep(40);
  assert.equal(r.calls.length, 1, "not probed before the backoff has passed");
  clock.jump(LIMITS.backoffBaseMs - LIMITS.probeDeadlineMs - 10);
  await until(() => r.calls.length === 2, "probed again at the end of the backoff");
  await until(() => closes.length === 2, "the connector returned its remote again");
  await sleep(20);
  assert.deepEqual(r.bindings, [silent], "bound once");
  assert.deepEqual(r.events.filter((e) => e.kind === "probe_timeout" || e.kind === "probe_failed"), []);
}, { held: true }));

test("B1 offline() with two eligible candidates calls no connector (two withdrawals call one); and a probe that a reconcile started in the same step never reaches the connector", { timeout: 60_000 }, async () => {
  for (const how of ["two withdrawals", "offline()"] as const)
    await scenario(async ({ clock, w, r, after, held }) => {
      held.run = true;
      const a = fresh(w);
      const b = fresh(w);
      for (const e of [a, b]) r.plan.set(e, async () => undefined);
      list(r, w, a, b);
      await until(() => outcomeOf(r, 0, a) !== undefined && outcomeOf(r, 0, b) !== undefined, "both probed once");
      assert.deepEqual(r.calls, [b, a]);
      // Both become eligible again with no kick run in between.
      held.run = false;
      clock.jump(LIMITS.backoffBaseMs + 1);
      if (how === "two withdrawals") {
        // The path a page has today: the first withdrawal kicks, and the other candidate is probed.
        r.d.withdraw(w.rel(b));
        r.d.withdraw(w.rel(a));
        await sleep(20);
        assert.deepEqual(r.calls, [b, a, a], "the control: a connector call on a connection that is gone");
        return;
      }
      const attempts = r.policy.attemptCount;
      r.d.offline();
      held.run = true;
      clock.jump(60_000);
      await sleep(40);
      assert.deepEqual(r.calls, [b, a], "offline(): no connector call");
      assert.equal(r.policy.attemptCount, attempts, "and no probe charged during the outage");

      // A reconcile and the loss in one step: the probe is subscribed, its connector call only queued.
      const { b: pub, epoch } = await w.startPublisher();
      after.push(() => pub.retire());
      const at = clock.now();
      const reports = r.events.length;
      assert.equal(r.d.reconcile([w.rel(epoch)]), "complete");
      assert.equal(r.policy.inspect().probe, epoch, "the reconcile started a probe");
      r.d.offline();
      await sleep(40);
      assert.equal(r.calls.filter((e) => e === epoch).length, 0, "the queued connector call was not made");
      assert.deepEqual(r.bindings, []);
      assert.deepEqual(r.events.slice(reports), [{ kind: "probe_ended", epoch }]);
      assert.equal(r.policy.inspect().probe, undefined);
      assert.equal(candidate(r, epoch)?.retryAt, at + LIMITS.backoffBaseMs, "the stated cost: the cut probe is charged as a timeout");
      assert.equal(r.policy.attemptCount, 1);
      // Offered on the next connection after that backoff, it is accepted.
      clock.jump(LIMITS.backoffBaseMs);
      assert.equal(await offer(r, w, clock, epoch, 0), "accepted");
      assert.deepEqual(r.calls.filter((e) => e === epoch), [epoch]);
    }, { held: true });
});

test("B1 a connector call that offline() detached, settling late: during the outage and beside its replacement it closes its remote and does nothing else (no tick, no timer, no report, no policy call), and the replacement is accepted", { timeout: 60_000 }, () => scenario(async ({ clock, w, r, after, held }) => {
  held.run = true;
  // 1. It settles during the outage.
  const s1 = fresh(w);
  const spy1 = spyRemote();
  let release1!: () => void;
  r.plan.set(s1, () => new Promise<NetBroadcast.Consumer>((res) => (release1 = () => res(spy1.remote))));
  list(r, w, s1);
  await until(() => r.calls.length === 1, "the connector called");
  assert.equal(r.d.load.connecting, 1);
  r.d.offline();
  assert.equal(r.d.load.connecting, 0, "detached at once, though its promise is pending");
  assert.deepEqual(r.events.at(-1), { kind: "probe_ended", epoch: s1 });
  assert.equal(held.pending, 0);
  let was = still(r, held);
  clock.jump(800);
  release1();
  await sleep(30);
  assert.equal(spy1.state.closed, 1, "its late remote is closed, once");
  assertStill(r, held, was, "the old call settling during the outage");

  // 2. It settles while the call of the next connection is outstanding.
  clock.jump(GAP);
  const s2 = fresh(w);
  const spy2 = spyRemote();
  let release2!: () => void;
  r.plan.set(s2, () => new Promise<NetBroadcast.Consumer>((res) => (release2 = () => res(spy2.remote))));
  list(r, w, s2);
  await until(() => r.calls.length === 2, "the connector called for the second stuck epoch");
  r.d.offline();
  clock.jump(GAP);
  const { b, epoch } = await w.startPublisher();
  after.push(() => b.retire());
  let releaseNew!: () => void;
  const gate = new Promise<void>((res) => (releaseNew = res));
  r.plan.set(epoch, async (e, signal) => (await gate, r.real(e, signal)));
  const from = r.events.length;
  list(r, w, epoch);
  await until(() => r.calls.length === 3, "the healthy epoch's connector called while the old promise is pending");
  assert.deepEqual(r.calls, [s1, s2, epoch]);
  assert.equal(r.d.load.connecting, 1);
  assert.equal(r.policy.inspect().probe, epoch);
  held.run = false;
  was = still(r, held);
  release2();
  await sleep(30);
  assert.equal(spy2.state.closed, 1, "its late remote is closed, once");
  assertStill(r, held, was, "the old call settling beside its replacement");
  assert.equal(r.d.load.connecting, 1, "the replacement still holds the slot");
  assert.equal(r.policy.inspect().probe, epoch, "and its probe is live");
  releaseNew();
  await until(() => outcomeOf(r, from, epoch)?.kind === "accepted", "the replacement accepted");
  assert.deepEqual(r.bindings, [epoch], "nothing was ever bound for a stuck epoch");
}, { held: true }));

// mjolnir-lp2s, with offline() in place of close().
for (const from of ["the connector's abort listener", "the report of the acceptance"] as const)
  test(`B1 offline() called from ${from} while a probe succeeds: the instance just accepted is ended, no policy call or report follows, and the next reconcile accepts the epoch again and media plays`, { timeout: 60_000 }, () => scenario(async ({ clock, w, r, after }) => {
    const { b, epoch } = await w.startPublisher();
    after.push(() => b.retire());
    let at: { calls: number; reports: number; state: string } | undefined;
    const offlineNow = () => {
      if (at) return;
      r.d.offline();
      at = { calls: r.policyCalls.length, reports: r.events.length, state: js(r.policy.inspect()) };
    };
    if (from === "the connector's abort listener") r.plan.set(epoch, (e, signal) => (signal.addEventListener("abort", offlineNow), r.real(e, signal)));
    else r.hook.fn = (e) => void (e.kind === "accepted" && offlineNow());
    list(r, w, epoch);
    await until(() => at !== undefined, "offline() called from inside the acceptance");
    await sleep(60);
    assert.equal(count(r, "accepted"), 1);
    assert.equal(count(r, "instance_ended"), 1);
    assert.equal(r.policy.acceptedEpoch, undefined, "the policy holds no accepted instance");
    assert.equal(r.policy.mark, epoch);
    assert.deepEqual(r.policyCalls.slice(at!.calls), [], "no policy call after offline() returned");
    assert.equal(js(r.policy.inspect()), at!.state);
    assert.equal(r.events.length, at!.reports, "no report after offline() returned");
    assert.equal(r.d.load.media, 0);
    assert.equal(r.d.load.epochs, 1, "the accepted epoch's state is kept");
    // Back online.
    r.plan.delete(epoch);
    r.hook.fn = undefined;
    clock.jump(GAP);
    const reports = r.events.length;
    list(r, w, epoch);
    await until(() => outcomeOf(r, reports, epoch)?.kind === "accepted", "accepted again");
    assert.deepEqual(r.bindings, [epoch]);
    await until(() => r.events.slice(reports).some((e) => e.kind === "manifest_applied"), "manifest applied");
    const video = await r.mirrored("video");
    w.write("video", 10_000, 2).finish();
    assert.equal((await readFrames(video, 2)).length, 2);
  }));

// What a loss costs the reader in C1, beyond the 3 s of a cut probe (B1 above).
test("B1 offline() when the probe's deadline has passed and its timer has not run: C1 applies the timeout itself, the report is probe_ended, and no probe_timeout follows", { timeout: 60_000 }, () => scenario(async ({ clock, w, r, held }) => {
  held.run = true;
  const stuck = fresh(w);
  r.plan.set(stuck, (_e, signal) => new Promise((res) => signal.addEventListener("abort", () => res(undefined))));
  const t0 = clock.now();
  list(r, w, stuck);
  await until(() => r.calls.length === 1, "the connector called");
  held.run = false;
  clock.jump(LIMITS.probeDeadlineMs);
  const before = { calls: r.policyCalls.length, reports: r.events.length };
  r.d.offline();
  assert.deepEqual(r.policyCalls.slice(before.calls), ["probeEnded", "reconcile"]);
  assert.equal(r.policyReturns[before.calls], false, "C1 had applied the deadline in its own tick");
  assert.deepEqual(r.events.slice(before.reports), [{ kind: "probe_ended", epoch: stuck }]);
  assert.deepEqual(r.policy.inspect().candidates, [{ epoch: stuck, available: false, retryAt: t0 + LIMITS.probeDeadlineMs + LIMITS.backoffBaseMs }], "the same charge as a timeout");
  assert.deepEqual(r.policy.inspect().bars, []);
  assert.equal(held.pending, 0);
  held.run = true;
  clock.jump(10);
  await sleep(40);
  assert.deepEqual(r.events.slice(before.reports), [{ kind: "probe_ended", epoch: stuck }], "no timeout is reported afterwards");
  assert.deepEqual(r.bindings, []);
}, { held: true }));

test("B1 two losses within 10 s of acceptance: C1's rapid-close rule holds the accepted epoch 3 s after the second, and an instance that lasted 10 s clears it", { timeout: 60_000 }, () => scenario(async ({ clock, w, r, after }) => {
  const { b, epoch } = await w.startPublisher();
  after.push(() => b.retire());
  const accepted = async () => {
    const from = r.events.length;
    list(r, w, epoch);
    await until(() => outcomeOf(r, from, epoch)?.kind === "accepted", "accepted");
  };
  await accepted();
  // The first loss: an immediate return is allowed.
  r.d.offline();
  assert.equal(r.policy.inspect().paceRetryAt, clock.now());
  await accepted();
  // The second, again inside 10 s of the acceptance: 3 s.
  r.d.offline();
  const at = clock.now();
  assert.equal(r.policy.inspect().paceRetryAt, at + LIMITS.backoffBaseMs);
  const calls = r.calls.length;
  list(r, w, epoch);
  clock.jump(LIMITS.backoffBaseMs - 1);
  await sleep(40);
  assert.equal(r.calls.length, calls, "not probed inside the hold, on a healthy connection");
  assert.equal(r.d.capacity.refusals, 0);
  const from = r.events.length;
  clock.jump(250);
  await until(() => outcomeOf(r, from, epoch)?.kind === "accepted", "accepted by the first kick after the hold");
  // An instance that lasted 10 s is not a rapid close.
  clock.jump(LIMITS.rapidCloseMs);
  r.d.offline();
  assert.equal(r.policy.inspect().paceRetryAt, clock.now());
  await accepted();
  assert.deepEqual(r.bindings, [epoch], "one generation throughout");
  assert.equal(count(r, "instance_ended"), 3);
}));

// The order inside offline(): its own state and C1's first, other code last. Each case calls back
// into the reader from the two places offline() runs code that is not the bridge's.
for (const from of ["the connector's abort listener", "the probe_ended report"] as const)
  for (const what of ["close()", "reconcile"] as const)
    test(`B1 ${what} called from ${from} inside offline(), with an accepted session and a live probe: ${what === "close()" ? "no policy call and no report follows it, and nothing is retained" : "the reader is online with that set and nothing of it is undone"}`, { timeout: 60_000 }, () => scenario(async ({ clock, w, r, after, held }) => {
      held.run = true;
      const { b, epoch } = await w.startPublisher();
      after.push(() => b.retire());
      assert.equal(await offer(r, w, clock, epoch, 0), "accepted");
      await until(() => count(r, "manifest_applied") > 0, "manifest applied");
      const next = fresh(w);
      let at: { calls: number; reports: number } | undefined;
      let closed: Promise<boolean> | undefined;
      const inside = () => {
        if (at) return;
        if (what === "close()") closed = r.d.close();
        else assert.equal(r.d.reconcile([w.rel(next)]), "complete");
        at = { calls: r.policyCalls.length, reports: r.events.length };
      };
      r.plan.set(next, (_e, signal) => new Promise((res) => signal.addEventListener("abort", () => {
        if (from === "the connector's abort listener") inside();
        res(undefined);
      })));
      if (from === "the probe_ended report") r.hook.fn = (e) => void (e.kind === "probe_ended" && inside());
      list(r, w, next);
      await until(() => r.calls.includes(next), "the greater epoch's connector called");
      assert.equal(r.policy.inspect().probe, next);
      assert.equal(r.policy.acceptedEpoch, epoch);
      const t0 = clock.now();
      const before = { calls: r.policyCalls.length, reports: r.events.length };
      held.run = false;

      r.d.offline();
      assert.ok(at, `${from} ran inside offline()`);
      assert.deepEqual(r.policyCalls.slice(before.calls, before.calls + 3), ["probeEnded", "endInstance", "reconcile"]);
      // (The reconcile from inside kicks, and the kick asks C1 for a candidate: two calls of its own.)
      assert.equal(at!.calls - before.calls, what === "close()" ? 3 : 5, "C1 had been told everything before other code ran");
      if (what === "close()") {
        assert.deepEqual(r.policyCalls.slice(at!.calls), [], "no policy call after close() returned");
        // The report in flight when close() was called is the last one.
        assert.deepEqual(r.events.slice(before.reports).map((e) => e.kind), from === "the probe_ended report" ? ["probe_ended"] : []);
        assert.equal(await closed, true, "close() settles");
        await sleep(40);
        assert.deepEqual(r.policyCalls.slice(at!.calls), []);
        assert.equal(held.pending, 0);
        assert.deepEqual({ ...r.d.load, tasks: 0 }, { epochs: 0, generations: 0, media: 0, meta: 0, mirrors: 0, tasks: 0, connecting: 0 });
        return;
      }
      // reconcile from inside: the set it gave stands, and the reader is online.
      assert.deepEqual(r.policyCalls.slice(before.calls + 3), ["reconcile", "nextCandidate"]);
      assert.deepEqual(
        r.policy.inspect().candidates.map((x) => [x.epoch, x.available, x.retryAt]),
        [[next, true, t0 + LIMITS.backoffBaseMs]],
        "the cut probe's epoch is available again and waits out its backoff; the accepted one was not listed, and C1 forgot it as a candidate on the kick's tick (its mark and tracks stay)",
      );
      assert.equal(r.policy.inspect().probe, undefined);
      assert.equal(r.policy.acceptedEpoch, undefined);
      assert.equal(r.policy.mark, epoch);
      assert.deepEqual(r.events.slice(before.reports), [{ kind: "probe_ended", epoch: next }, { kind: "instance_ended", epoch }]);
      assert.equal(held.pending, 1, "online: the kick is pending, and nothing else");
      r.plan.set(next, async () => undefined);
      held.run = true;
      clock.jump(LIMITS.backoffBaseMs);
      await until(() => r.calls.filter((e) => e === next).length === 2, "probed again after the backoff");
    }, { held: true }));

test(`B5 across offline(): with ${CAP} spent epochs held above an accepted one and a new epoch refused, a loss and a return reset nothing: the accepted epoch is accepted again under its generation, the spent ones are still held, the new epoch is refused again in the same run`, { timeout: 180_000 }, () => scenario(async ({ clock, w, r, after }) => {
  const low = await bare(w);
  after.push(low.close);
  assert.equal(await offer(r, w, clock, low.epoch), "accepted");
  const spent: string[] = [];
  for (let i = 0; i < CAP; i++) {
    const s = await spentEpoch(w, r);
    spent.push(s.epoch);
    after.push(s.close);
    assert.equal(await offer(r, w, clock, s.epoch), "probe_failed", `spent epoch ${i}`);
  }
  const { b, epoch } = await w.startPublisher();
  after.push(() => b.retire());
  const since = clock.now();
  assert.equal(await offer(r, w, clock, epoch), "probe_refused");
  assert.deepEqual(capacity(r), { limit: CAP, held: CAP, refusedSince: since, refusals: 1, sustained: false });
  assert.deepEqual(r.bindings, [low.epoch, ...spent]);

  clock.jump(LIMITS.rapidCloseMs);
  r.d.offline();
  assert.equal(count(r, "instance_ended"), 1);
  assert.deepEqual(capacity(r), { limit: CAP, held: CAP, refusedSince: since, refusals: 1, sustained: false }, "offline() keeps the cache and the run");
  assert.equal(r.d.load.epochs, 1);

  // The next connection lists the accepted epoch and the new one.
  clock.jump(LIMITS.windowMs);
  const from = r.events.length;
  r.d.reconcile([w.rel(low.epoch), w.rel(epoch)]);
  await until(() => outcomeOf(r, from, low.epoch) !== undefined, "the accepted epoch's outcome", 6000);
  assert.deepEqual(
    r.events.slice(from).filter((e) => e.kind === "probe_refused" || e.kind === "accepted" || e.kind === "capacity_restored"),
    [
      { kind: "probe_refused", epoch, reason: "generation_limit", since, refusals: 2, sustained: true },
      { kind: "accepted", epoch: low.epoch },
    ],
    "the new epoch is refused first (it is the greater), in the run that began before the loss; then the old one is accepted again",
  );
  assert.deepEqual(r.bindings, [low.epoch, ...spent], "nothing bound anew: not for the epoch accepted again, not for any other");
  assert.deepEqual(capacity(r), { limit: CAP, held: CAP, refusedSince: since, refusals: 2, sustained: true }, "an acceptance that leaves no room does not end the run");
  assert.equal(r.policy.acceptedEpoch, low.epoch);
}));

test("B3 the handles C1 issued before offline(), submitted after it: the accepted instance's, its tracks' and the cut probe's are each refused, and nothing in the policy changes, its clock included; after the same epoch is accepted again they are refused still", { timeout: 60_000 }, () => scenario(async ({ clock, w, r, after, held }) => {
  held.run = true;
  const { b, epoch } = await w.startPublisher();
  after.push(() => b.retire());
  assert.equal(await offer(r, w, clock, epoch, 0), "accepted");
  await until(() => r.d.trackWindow("video") !== undefined, "video admitted");
  const video = await r.mirrored("video");
  w.write("video", 10_000, 2).finish();
  assert.equal((await readFrames(video, 2)).length, 2);
  // A greater epoch, reached and silent, is being probed when the connection is lost.
  const gen = w.c.produce();
  const silent = gen.epoch as string;
  const net = new NetBroadcast.Producer();
  const bc = new Broadcast.Producer(net, gen);
  await bc.createTrack(MANIFEST, { timescale: Time.Timescale.MILLI });
  after.push(() => bc.close());
  r.plan.set(silent, async () => net.consume());
  list(r, w, silent);
  await until(() => r.d.load.generations === 1, "the greater epoch is reached");
  assert.equal(r.policy.inspect().probe, silent);
  // The handles, as C1 returned them to the bridge.
  const returned = (names: string[]) => r.policyReturns.filter((_, i) => names.includes(r.policyCalls[i]!));
  const subs = returned(["subscribe"]).filter((x) => x) as Subscription[];
  const [session, probe] = [subs.find((x) => x.epoch === epoch)!, subs.find((x) => x.epoch === silent)!];
  const handles = returned(["track", "retryTrack"]).filter((x): x is TrackHandle => x instanceof TrackHandle);
  assert.deepEqual(handles.map((h) => h.name).sort(), [MANIFEST, "catalog.json", "video"]);
  assert.ok(handles.every((h) => h.current), "every one is current before the loss");
  const videoHandle = handles.find((h) => h.name === "video")!;

  r.d.offline();
  clock.jump(5_000);
  const submit = () => {
    const now = clock.now();
    return {
      authenticated: [r.policy.authenticated(session, MANIFEST, now), r.policy.authenticated(probe, MANIFEST, now)],
      endInstance: r.policy.endInstance(session, now),
      probeEnded: r.policy.probeEnded(probe, now),
      track: r.policy.track(session, "video", videoHandle.window, videoHandle.mirror, now),
      retryTrack: r.policy.retryTrack(session, "video", now),
      current: handles.map((h) => h.current),
      // A frame of a group never seen, authenticated: it would be delivered on a current handle.
      frames: handles.map((h) => h.frame({ group: 99_999n, index: 0, authenticated: true })),
      failures: handles.map((h) => r.policy.trackFailure(h, now).kind),
    };
  };
  const refused = {
    authenticated: [false, false],
    endInstance: false,
    probeEnded: false,
    track: { kind: "stale", track: "video" },
    retryTrack: { kind: "stale", track: "video" },
    current: [false, false, false],
    frames: ["stale", "stale", "stale"],
    failures: ["ignored", "ignored", "ignored"],
  };
  const before = js(r.policy.inspect());
  assert.deepEqual(submit(), refused, "offline: every handle issued before the loss is refused");
  assert.equal(js(r.policy.inspect()), before, "and the policy did not change: no mark, budget, bar or backoff, and not its clock");

  // Back on the next connection: the same epoch is accepted again, with handles of its own.
  r.plan.delete(silent);
  const from = r.events.length;
  list(r, w);
  await until(() => outcomeOf(r, from, epoch)?.kind === "accepted", "accepted again");
  await until(() => r.d.trackWindow("video") !== undefined, "video admitted again");
  const mark = () => js(r.policy.inspect().tracks.find((t) => t.name === "video")?.mark);
  const marked = mark();
  const accepted = r.policy.acceptedEpoch;
  assert.deepEqual(submit(), refused, "the old handles do not come back to life with the epoch");
  assert.equal(mark(), marked, "the old frame handle moved no mark");
  assert.equal(r.policy.acceptedEpoch, accepted, "and the old instance handle ended nothing");
  w.write("video", 11_000, 1).finish();
  assert.ok((await readFrames(video, 1))[0]!.startsWith(`${MARK}:video:11000:0:`), "the new instance delivers");
}, { held: true }));

// mjolnir-nrtl. C1's candidate table holds LIMITS.candidates records, a limit of its own beside the
// generation cache. `offline()` withdraws them all (`reconcile([])`), and the next connection's set
// lists some again. A record listed again keeps what it had: here, the count of its timeouts.
for (const fillers of [LIMITS.candidates - 2, LIMITS.candidates - 1] as const)
  test(`B1 the candidate table ${fillers === LIMITS.candidates - 1 ? "full" : "one short of full"} (${fillers + 1} records) across a loss: an epoch that missed once, listed again beside a new greater one after its wait has run out, backs off 6 s on its second miss, not 3 s`, { timeout: 60_000 }, async () => {
    const c = cred();
    const opaque = String(await c.path("call"));
    const rel = (e: string) => `alice/${opaque}/${e}`;
    const p = new InstancePolicy({ profile: "moq-e2ee-01-wip", kid: 1, label: "alice", opaque });
    const epochs = Array.from({ length: fillers + 2 }, () => c.produce().epoch as string).sort();
    // The epoch under test is the greatest but one; the greatest is offered only after the loss.
    const [later, b] = [epochs.pop()!, epochs.pop()!];
    let now = 1_000_000;
    const missOnce = (epoch: string) => {
      assert.equal(p.nextCandidate(now), epoch);
      const sub = p.subscribe(epoch, now);
      assert.ok(sub, "probe started");
      assert.equal(p.probeEnded(sub as Subscription, now), true);
      return p.inspect().candidates.find((x) => x.epoch === epoch)!.retryAt - now;
    };
    assert.equal(p.reconcile([rel(b)]), "complete");
    assert.equal(missOnce(b), LIMITS.backoffBaseMs, "the first miss: 3 s");
    // The connection that is about to be lost lists it with the rest.
    assert.equal(p.reconcile([b, ...epochs].map(rel)), "complete");
    assert.equal(p.inspect().candidates.length, fillers + 1);
    now += LIMITS.backoffBaseMs + 1_000;
    p.tick(now);
    // The loss, as `offline()` tells C1; then the next connection's set.
    assert.equal(p.reconcile([]), "complete");
    assert.equal(p.reconcile([rel(b), rel(later)]), "complete");
    assert.equal(missOnce(later), LIMITS.backoffBaseMs, "the new epoch is the greater: probed first, its first miss");
    assert.equal(missOnce(b), 2 * LIMITS.backoffBaseMs, "the epoch listed again remembers its first miss");
  });

// B2. mjolnir-a8tt through offline(): a name that failed until its budget was spent is owed one
// clocked retry, and that retry must not be lost when the instance ends by a loss of the connection
// and the epoch is accepted again. The fixture is that of session-close.pinned.test.ts (S4, S5) with
// the number of failures as a parameter and the instance ended by `offline()`; the reader's clock is
// manual and frozen while the failures happen, so the counts are exact. Four counters are kept
// apart and never compared with one another: connector calls that returned a remote, manifest
// opens, video opens, and retries C1 charged (`retryTrack` calls that returned a handle).
type Name = "video" | typeof MANIFEST;
type World = Awaited<ReturnType<typeof world>>;
type Clock = ReturnType<typeof manualClock>;
/** `onEvent`, if given, runs inside every report of the reader, after the report is recorded. */
async function owed(name: Name, failures: 6 | 7, onEvent?: (e: BridgeEvent, w: World, clock: Clock) => void) {
  const clock = manualClock();
  const open = ProtectedReader.prototype.open;
  const recv = OwnedTrack.prototype.recvGroup;
  const opens: Record<string, number> = { video: 0, [MANIFEST]: 0 };
  const generations = new Set<unknown>();
  const inject = { videoOpens: 0, manifestReceives: 0, videoReceives: 0 };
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
    if (this.semantic === MANIFEST && inject.manifestReceives > 0) { inject.manifestReceives--; this.close(); throw new Failure("authentication"); }
    // The receive after video's first group is held, then fails, when video is the name under test.
    if (name === "video" && this.semantic === "video" && ++inject.videoReceives === 2) { await gate; throw new Failure("authentication"); }
    return recv.call(this);
  };
  const w = await world({ tracks: { video: 1000 }, clock });
  if (onEvent) {
    const push = w.events.push.bind(w.events);
    w.events.push = (...es: BridgeEvent[]) => {
      const n = push(...es);
      for (const e of es) onEvent(e, w, clock);
      return n;
    };
  }
  const counters = { connector: 0, charged: { video: 0, [MANIFEST]: 0 } as Record<string, number> };
  w.setEdit((remote: unknown) => (counters.connector++, remote));
  const retryTrack = InstancePolicy.prototype.retryTrack;
  Object.defineProperty(w.dec.policy, "retryTrack", {
    value: function (this: InstancePolicy, ...a: Parameters<typeof retryTrack>) {
      const x = retryTrack.apply(this, a);
      if (x instanceof TrackHandle) counters.charged[a[1]] = (counters.charged[a[1]] ?? 0) + 1;
      return x;
    },
  });
  const pub = await w.startPublisher();
  const path = w.rel(pub.epoch);
  const count = (kind: string, track?: string) => w.events.filter((e) => e.kind === kind && (track === undefined || (e as { track?: string }).track === track)).length;
  const of = (n: string) => w.dec.policy.inspect().tracks.find((t) => t.name === n);
  const retire: (() => unknown)[] = [() => pub.b.retire()];
  const close = async () => {
    release();
    ProtectedReader.prototype.open = open;
    OwnedTrack.prototype.recvGroup = recv;
    await w.dec.close();
    for (const f of retire) await f();
    clock.stop();
  };
  try {
    w.dec.announce(path);
    await until(() => w.dec.trackWindow("video") !== undefined, "video admitted");
    const mirror = await w.mirrored("video");
    w.write("video", 10000, 2).finish();
    assert.equal((await readFrames(mirror, 2)).length, 2);
    assert.deepEqual(of("video")!.mark, { group: 10000n, index: 1 });
    // The failures, all at one instant: the first, and replacements as far as the budget allows.
    if (name === "video") {
      inject.videoOpens = failures - 1;
      release();
    } else inject.manifestReceives = failures;
    await until(() => count("track_failed", name) === failures, `${failures} failures`);
    const actions = (w.events.filter((e) => e.kind === "track_failed" && e.track === name) as Extract<BridgeEvent, { kind: "track_failed" }>[]).map((e) => e.action);
    assert.deepEqual(actions, failures === 7 ? [...Array(6).fill("resubscribe"), "unavailable_retryable"] : Array(6).fill("resubscribe"));
    await until(() => opens[name] === 7, "the seventh subscription of the name");
    assert.equal(of(name)!.resubs, 6, "the budget is full");
    await sleep(30);
    const retryAt = clock.now() + LIMITS.windowMs;
    /** The four counters, and what C1 holds in the present window. */
    const read = () => ({ connector: counters.connector, manifestOpens: opens[MANIFEST], videoOpens: opens.video, charged: { ...counters.charged }, inWindow: { video: of("video")?.resubs, [MANIFEST]: of(MANIFEST)?.resubs } });
    return {
      w, clock, pub, path, mirror, retryAt, count, of, read, close, generations, retire,
      state: () => w.dec.tracks.find((t) => t.name === "video"),
      /** The same epoch listed on the next connection and accepted, for the `n`th time in all. */
      reaccept: (n: number) => until(() => (w.dec.reconcile([path]), count("accepted") === n), `acceptance ${n} of the same epoch`, 6000),
      /** A frame never written before reaches the mirror subscription held since before the failures; nothing older does. */
      fresh: async () => {
        w.write("video", 11000, 1).finish();
        const got = await readFrames(mirror, 1);
        assert.ok(got[0]!.includes(":video:11000:0:"), `the next frame on the held mirror is the fresh one, got ${got[0]}`);
        assert.deepEqual(of("video")!.mark, { group: 11000n, index: 0 }, "the mark went up, from where it was");
        // The group delivered before the failures is offered to every later subscription of the
        // name and refused each time (with six failures the seventh subscription saw it too).
        const again = (w.events.filter((e) => e.kind === "frame_refused" && e.track === "video") as Extract<BridgeEvent, { kind: "frame_refused" }>[]).map((e) => `${e.group}:${e.index}`);
        assert.deepEqual([...new Set(again)], ["10000:0", "10000:1"], "what was delivered before the loss is offered again and refused");
        assert.equal(generations.size, 1, "one consuming generation throughout");
      },
    };
  } catch (e) {
    await close();
    throw e;
  }
}

/**
 * The counters once the name plays again, by name, failures and whether the epoch came back before
 * or after the retry's time. Seven failures: the values the review of 2026-12-27 measured on S4 and
 * S5 (video opens 8 and 8, manifest opens 9 and 8, one retry charged in the new window). Six: no
 * retry is owed, the new instance starts the name free, and C1 still shows the six old charges.
 */
const B2: Record<Name, Record<6 | 7, Record<"early" | "late", object>>> = {
  video: {
    6: {
      early: { connector: 2, manifestOpens: 2, videoOpens: 8, charged: { video: 0, [MANIFEST]: 0 }, inWindow: { video: 6, [MANIFEST]: 0 } },
      late: { connector: 2, manifestOpens: 2, videoOpens: 8, charged: { video: 0, [MANIFEST]: 0 }, inWindow: { video: 6, [MANIFEST]: 0 } },
    },
    7: {
      early: { connector: 2, manifestOpens: 2, videoOpens: 8, charged: { video: 1, [MANIFEST]: 0 }, inWindow: { video: 1, [MANIFEST]: 0 } },
      late: { connector: 2, manifestOpens: 2, videoOpens: 8, charged: { video: 1, [MANIFEST]: 0 }, inWindow: { video: 1, [MANIFEST]: 0 } },
    },
  },
  [MANIFEST]: {
    6: {
      early: { connector: 2, manifestOpens: 8, videoOpens: 2, charged: { video: 0, [MANIFEST]: 0 }, inWindow: { video: 0, [MANIFEST]: 6 } },
      late: { connector: 2, manifestOpens: 8, videoOpens: 2, charged: { video: 0, [MANIFEST]: 0 }, inWindow: { video: 0, [MANIFEST]: 6 } },
    },
    7: {
      early: { connector: 2, manifestOpens: 9, videoOpens: 2, charged: { video: 0, [MANIFEST]: 1 }, inWindow: { video: 0, [MANIFEST]: 1 } },
      late: { connector: 2, manifestOpens: 8, videoOpens: 2, charged: { video: 0, [MANIFEST]: 1 }, inWindow: { video: 0, [MANIFEST]: 1 } },
    },
  },
};
const playing = (s: Awaited<ReturnType<typeof owed>>) => until(() => s.state()?.phase === "idle" || s.state()?.phase === "reading", "video subscribed");

for (const name of ["video", MANIFEST] as Name[])
  for (const failures of [6, 7] as const)
    for (const when of ["early", "late"] as const)
      test(`B2 ${name} failed ${failures} times, the connection is lost (offline()) and the same epoch is accepted again ${when === "early" ? "5 s later" : "after the budget's window"}: ${failures === 7 ? (when === "early" ? "the owed retry waits for its time and is taken once" : "the owed retry is taken at once, once") : "no retry is owed and the name starts again"}; fresh video plays into the same mirror`, { timeout: 30_000 }, async () => {
        const s = await owed(name, failures);
        try {
          const before = s.read();
          s.w.dec.offline();
          assert.equal(s.count("instance_ended"), 1);
          assert.deepEqual(s.read(), before, "offline() opens nothing and charges nothing");
          assert.deepEqual(s.w.dec.tracks, []);
          assert.equal(s.w.dec.manifestRetryAt, undefined);
          s.clock.jump(when === "late" ? LIMITS.windowMs + 1000 : 5000);
          await sleep(40);
          assert.deepEqual(s.read(), before, "nothing is retried while offline, the retry's time passed or not");
          await s.reaccept(2);
          if (failures === 7 && when === "early") {
            // The retry is still owed and not yet due: the name waits, shown as waiting, uncharged.
            await sleep(200);
            if (name === "video") {
              assert.deepEqual({ ...s.state() }, { name: "video", phase: "retrying", deliveredAt: undefined, startTimeouts: 0, startWaitMs: 10_000, startDue: undefined, failure: undefined, retryAt: s.retryAt });
              assert.equal(s.read().videoOpens, 7);
            } else {
              assert.equal(s.w.dec.manifestRetryAt, s.retryAt);
              assert.deepEqual(s.w.dec.tracks, []);
              assert.equal(s.read().manifestOpens, 8, "the probe's subscription, and no other");
            }
            assert.equal(s.count("track_refused", name), 1, "refused once while it waits");
            assert.deepEqual(s.read().charged, { video: 0, [MANIFEST]: 0 });
            s.clock.jump(s.retryAt - s.clock.now() - 100);
            await sleep(100);
            assert.deepEqual(s.read().charged, { video: 0, [MANIFEST]: 0 }, "not before C1's time");
            s.clock.jump(200);
          }
          await playing(s);
          await s.fresh();
          await sleep(200);
          assert.deepEqual(s.read(), B2[name][failures][when]);
          assert.equal(s.count("track_failed", name), failures, "the loss is not a failure of the name");
          assert.equal(s.count("instance_ended"), 1);
          assert.equal(s.count("accepted"), 2);
        } finally {
          await s.close();
        }
      });

// mjolnir-oqx9: the loss comes from inside a report. A report's callback is the caller's code, and
// the loss step may run in it. What follows the report in the bridge must then not happen: no timer
// for the instance that ended, no second charge; and C1's retry is still there for the next.
for (const name of ["video", MANIFEST] as Name[])
  test(`B2 ${name} fails a seventh time and the reader is taken offline from that track_failed report: no timer is set for the instance that ended, and the retry C1 owes is taken once, at its time, on the next connection`, { timeout: 30_000 }, async () => {
    let cut: { timers: number; retryAt: number | undefined; delay: number | undefined; now: number } | undefined;
    const s = await owed(name, 7, (e, w, clock) => {
      if (cut || e.kind !== "track_failed" || e.track !== name || e.action !== "unavailable_retryable") return;
      // What the report's callback can read before it does anything: the retry's time is in the
      // reader's state already, and its timer is the last one set.
      const retryAt = name === "video" ? w.dec.tracks.find((t) => t.name === "video")?.retryAt : w.dec.manifestRetryAt;
      const delay = clock.delays.at(-1);
      w.dec.offline();
      cut = { timers: clock.delays.length, retryAt, delay, now: clock.now() };
    });
    try {
      assert.ok(cut, "offline() was called from the report");
      assert.equal(cut.retryAt, s.retryAt, "the retry's time was recorded before the report was made");
      assert.equal(cut.delay, s.retryAt - cut.now + 1, "and its timer was set before the report: the callback found it, and offline() cancelled it");
      assert.equal(s.count("instance_ended"), 1);
      assert.deepEqual(s.w.dec.tracks, []);
      const before = s.read();
      s.clock.jump(5000);
      await sleep(60);
      assert.equal(s.clock.delays.length, cut.timers, "no timer was set after offline() returned: not the retry's, not any other");
      assert.deepEqual(s.read(), before, "and nothing was opened or charged");
      await s.reaccept(2);
      await sleep(200);
      assert.equal(name === "video" ? s.state()?.retryAt : s.w.dec.manifestRetryAt, s.retryAt, "the retry C1 kept is met by the next instance, at the time it had");
      assert.deepEqual(s.read().charged, { video: 0, [MANIFEST]: 0 });
      s.clock.jump(s.retryAt - s.clock.now() + 100);
      await playing(s);
      await s.fresh();
      await sleep(200);
      assert.deepEqual(s.read(), B2[name][7].early, "the counters of a loss that came after the report");
      assert.equal(s.count("track_failed", name), 7);
      assert.equal(s.count("instance_ended"), 1);
      assert.equal(s.count("accepted"), 2);
    } finally {
      await s.close();
    }
  });

test(`B2 ${MANIFEST} owes its retry, and the reader is taken offline from the track_refused report of the next acceptance: no timer is set for that instance, and the retry is taken once, at its time, by the one after`, { timeout: 30_000 }, async () => {
  let armed = false;
  let cut: { timers: number } | undefined;
  const s = await owed(MANIFEST, 7, (e, w, clock) => {
    if (!armed || cut || e.kind !== "track_refused" || e.track !== MANIFEST) return;
    w.dec.offline();
    cut = { timers: clock.delays.length };
  });
  try {
    s.w.dec.offline();
    s.clock.jump(5000);
    armed = true;
    s.w.dec.reconcile([s.path]);
    await until(() => cut !== undefined, "the second acceptance refused the manifest its handle, and the report took the reader offline");
    await sleep(100);
    assert.equal(s.count("accepted"), 2);
    assert.equal(s.count("instance_ended"), 2);
    assert.equal(s.clock.delays.length, cut!.timers, "no timer was set after offline() returned");
    assert.equal(s.w.dec.manifestRetryAt, undefined);
    assert.deepEqual(s.read().charged, { video: 0, [MANIFEST]: 0 });
    s.clock.jump(s.retryAt - s.clock.now() + 100);
    await s.reaccept(3);
    await playing(s);
    await s.fresh();
    await sleep(200);
    assert.deepEqual(s.read().charged, { video: 0, [MANIFEST]: 1 }, "one retry charged, in the third instance");
    assert.equal(s.count("track_failed", MANIFEST), 7);
  } finally {
    await s.close();
  }
});

for (const name of ["video", MANIFEST] as Name[])
  test(`B2 ${name} owes its retry, the connection is lost, the same epoch is accepted again and the connection is lost a second time during the wait: the retry is still taken at its time, once, and video plays`, { timeout: 30_000 }, async () => {
    const s = await owed(name, 7);
    try {
      s.w.dec.offline();
      s.clock.jump(5000);
      await s.reaccept(2);
      await sleep(100);
      assert.equal(name === "video" ? s.state()?.retryAt : s.w.dec.manifestRetryAt, s.retryAt, "waiting in the second instance");
      // The second loss, while the retry waits. Two instances that ended at once: C1 holds the epoch 3 s.
      s.w.dec.offline();
      assert.equal(s.count("instance_ended"), 2);
      assert.deepEqual(s.read().charged, { video: 0, [MANIFEST]: 0 });
      s.clock.jump(LIMITS.backoffBaseMs);
      await s.reaccept(3);
      await sleep(100);
      assert.equal(name === "video" ? s.state()?.retryAt : s.w.dec.manifestRetryAt, s.retryAt, "waiting in the third instance, for the same time");
      assert.deepEqual(s.read().charged, { video: 0, [MANIFEST]: 0 });
      s.clock.jump(s.retryAt - s.clock.now() + 100);
      await playing(s);
      await s.fresh();
      await sleep(200);
      // One more manifest open per acceptance; the name's own count is the single-loss one.
      assert.deepEqual(
        s.read(),
        name === "video"
          ? { connector: 3, manifestOpens: 3, videoOpens: 8, charged: { video: 1, [MANIFEST]: 0 }, inWindow: { video: 1, [MANIFEST]: 0 } }
          : { connector: 3, manifestOpens: 10, videoOpens: 2, charged: { video: 0, [MANIFEST]: 1 }, inWindow: { video: 0, [MANIFEST]: 1 } },
      );
      assert.equal(s.count("track_failed", name), 7);
    } finally {
      await s.close();
    }
  });

for (const name of ["video", MANIFEST] as Name[])
  test(`B2 ${name} owes its retry, the connection is lost and the publisher returns under a greater epoch: that epoch is accepted, the name starts in it uncharged, and video plays`, { timeout: 30_000 }, async () => {
    const s = await owed(name, 7);
    try {
      const before = s.read();
      s.w.dec.offline();
      await s.pub.b.retire();
      const next = await s.w.startPublisher();
      s.retire.push(() => next.b.retire());
      assert.ok(next.epoch > s.pub.epoch);
      s.clock.jump(5000);
      const applied = s.count("manifest_applied");
      s.w.dec.reconcile([s.w.rel(next.epoch)]);
      await until(() => s.count("accepted") === 2, "the greater epoch accepted", 6000);
      assert.equal(s.w.dec.policy.acceptedEpoch, next.epoch);
      await until(() => s.count("manifest_applied") > applied, "its manifest applied");
      await playing(s);
      // A new epoch has marks of its own: the publisher's source still holds the group written
      // before the loss, the new generation publishes it again, and it is delivered again. (What a
      // returning publisher may republish is the publisher's rule, M1 to M6, not the reader's.)
      // That group is read before a newer one is written: a mirror reader's delay budget is zero
      // here, so a newer group that reached it first would rightly end the older one (the race of
      // mjolnir-rurh.9.15).
      const mirror = await s.w.mirrored("video");
      const got = await readFrames(mirror, 2);
      s.w.write("video", 11000, 1).finish();
      got.push(...(await readFrames(mirror, 1)));
      assert.deepEqual(got.map((x) => x.split(":").slice(1, 4).join(":")).sort(), ["video:10000:0", "video:10000:1", "video:11000:0"]);
      await sleep(100);
      assert.deepEqual(s.read(), {
        connector: before.connector + 1, manifestOpens: before.manifestOpens + 1, videoOpens: before.videoOpens + 1,
        charged: { video: 0, [MANIFEST]: 0 }, inWindow: { video: 0, [MANIFEST]: 0 },
      }, "one open of each name in the new epoch, no retry taken, nothing charged: the old epoch's budget went with its mark");
      assert.equal(s.generations.size, 2, "the new epoch has its own generation");
      assert.equal(s.count("track_refused"), 0);
      assert.equal(s.w.dec.manifestRetryAt, undefined);
    } finally {
      await s.close();
    }
  });

// B4. One reader across a loss of its connection, on the real Lite session (the harness of
// lite06.pinned.test.ts with the session pair made replaceable): the publisher's side serves one
// origin throughout, the reader's connector follows the origin of the session pair that is current.
// The same-epoch continuation and the greater-epoch reset are separate tests.
const ROOM = Path.from("t/owner/room");
const LOCAL = Path.from("local/cam");
const MIRROR = Path.from("mirror/alice");
const HOLD = { delay: { max: Duration.millis(60_000) } };

async function lite(alpn = "moq-lite-06") {
  const c = cred();
  const opaque = String(await c.path("call"));
  const rel = (e: string) => `alice/${opaque}/${e}`;
  const abs = (e: string) => Path.join(ROOM, Path.from(rel(e)));
  const pubSession = new Origin.Producer();
  const closers: (() => unknown)[] = [];
  /** A publisher instance with a source of its own: `tag` says which instance wrote a frame. */
  const publisher = async (tag: string, maxAgeMs?: number) => {
    const pubLocal = new Origin.Producer();
    const plain = pubLocal.route(LOCAL, { hidden: true });
    // With a max age the publisher keeps finished groups that long and offers them to a new
    // subscription; without one (the pin's default, zero) only the newest group is offered.
    const clock = plain.broadcast.createTrack("clock", { timescale: Time.Timescale.MILLI, ...(maxAgeMs === undefined ? {} : { maxAge: Duration.millis(maxAgeMs) }) });
    plain.announce();
    const generation = c.produce();
    const b = new EncryptBridge({ local: pubLocal, localPath: LOCAL, relay: pubSession, path: abs(generation.epoch), generation, refreshMs: 50 });
    await b.start();
    closers.push(() => b.retire());
    const group = (start: number) => clock.createGroup(BigInt(start));
    const frame = (g: ReturnType<typeof group>, start: number, index: number) => g.writeFrame({ payload: enc.encode(`${tag}:${start}:${index}`), timestamp: Time.Timestamp.fromMillis(start + index) });
    return { epoch: generation.epoch as string, group, frame };
  };
  /** A Lite session pair. Its reader side is the origin the reader's connector follows. */
  const link = async () => {
    const pair = createMockTransportPair(alpn);
    const readerSession = new Origin.Producer();
    const url = new URL("https://localhost/room");
    const [client, server] = await Promise.all([
      connect({ url, transport: pair.client as any, consume: readerSession }),
      accept({ url, transport: pair.server as any, publish: pubSession.consume() }),
    ]);
    // Session teardown rejects pending session promises with "session closed"; expected here.
    const close = () => Promise.allSettled([Promise.resolve().then(() => client.close()), Promise.resolve().then(() => server.close())]);
    closers.push(close);
    return { readerSession, close };
  };
  const state = { current: undefined as Awaited<ReturnType<typeof link>> | undefined };
  /** Epochs the connector was called for, and epochs a generation was bound for, in order. */
  const calls: string[] = [];
  const bindings: string[] = [];
  const events: BridgeEvent[] = [];
  const subLocal = new Origin.Producer();
  const dec = new DecryptBridge({
    policy: new InstancePolicy({ profile: "moq-e2ee-01-wip", kid: 1, label: "alice", opaque }),
    credential: new Proxy(c, { get: (t, k) => (k === "consume" ? (e: any) => (bindings.push(String(e)), t.consume(e)) : bound(t, k)) }),
    connect: (epoch, signal) => (calls.push(epoch), state.current ? followConnector(state.current.readerSession, abs)(epoch, signal) : Promise.resolve(undefined)),
    local: subLocal,
    localPath: MIRROR,
    report: (e) => events.push(e),
  });
  /** Every frame the local mirror's `clock` track delivers from now on, in arrival order. */
  const collect = async () => {
    const req = subLocal.follow(MIRROR);
    for (let i = 0; i < 300 && !req.active.peek(); i++) await sleep(10);
    const sub = req.active.peek()!.track("clock").subscribe(HOLD);
    const got: string[] = [];
    void (async () => {
      for (let g = await sub.recvGroup(); g; g = await sub.recvGroup()) {
        const group = g;
        // A mirror group that the transport expired wakes its reader with an error: not a frame.
        void (async () => { for (let f = await group.readFrame(); f; f = await group.readFrame()) got.push(new TextDecoder().decode(f.payload)); })().catch(() => {});
      }
    })().catch(() => {});
    return got;
  };
  const count = (kind: string) => events.filter((e) => e.kind === kind).length;
  const refused = () => (events.filter((e) => e.kind === "frame_refused" && e.track === "clock") as Extract<BridgeEvent, { kind: "frame_refused" }>[]).map((e) => `${e.group}:${e.index}:${e.result}`);
  const close = async () => {
    await dec.close();
    for (const f of closers.reverse()) await f();
    await sleep(50);
  };
  /** The loss step, in its order: the connection's lifetime is closed and the reader taken offline in one step. */
  const lose = async () => {
    const closing = state.current!.close();
    state.current = undefined;
    dec.offline();
    await closing;
  };
  return { rel, publisher, link, state, calls, bindings, events, dec, collect, count, refused, close, lose };
}

test("B4 one reader across two real Lite sessions, the same epoch: an equal group number continues after the loss, a frame delivered before it is not delivered twice, nothing is probed during the outage, and generation, mirror and budget are the ones it had", { timeout: 30_000 }, async () => {
  const x = await lite();
  try {
    const p = await x.publisher("P");
    x.state.current = await x.link();
    x.dec.reconcile([x.rel(p.epoch)]);
    await until(() => x.events.some((e) => e.kind === "manifest_applied" && e.names.includes("clock")), "manifest over the first session", 6000);
    const got = await x.collect();
    const base = 1_000_000;
    const g0 = p.group(base);
    p.frame(g0, base, 0);
    g0.finish();
    await until(() => got.length === 1, "the first group");
    const g10 = p.group(base + 10);
    p.frame(g10, base + 10, 0);
    p.frame(g10, base + 10, 1);
    await until(() => got.length === 3, "two frames of the group that stays open");
    const clock = () => x.dec.policy.inspect().tracks.find((t) => t.name === "clock")!;
    assert.deepEqual(clock().mark, { group: BigInt(base + 10), index: 1 });

    await x.lose();
    assert.equal(x.count("instance_ended"), 1, "ended once, by offline(): the dying transport does not end it a second time");
    // The publisher goes on while this reader is away.
    p.frame(g10, base + 10, 2);
    await sleep(300);
    assert.deepEqual(x.calls, [p.epoch], "nothing is probed during the outage");
    assert.equal(got.length, 3);
    assert.equal(x.count("instance_ended"), 1);

    x.state.current = await x.link();
    x.dec.reconcile([x.rel(p.epoch)]);
    await until(() => x.count("accepted") === 2, "the same epoch accepted over the second session", 6000);
    await until(() => got.length === 4, "the group continues");
    g10.finish();
    const g20 = p.group(base + 20);
    p.frame(g20, base + 20, 0);
    g20.finish();
    await until(() => got.length === 5, "a new group");
    await sleep(300);
    assert.deepEqual(got, [`P:${base}:0`, `P:${base + 10}:0`, `P:${base + 10}:1`, `P:${base + 10}:2`, `P:${base + 20}:0`], "each frame once, on the mirror subscription held since before the loss");
    // The second session offered the open group from its start: its two delivered frames were refused.
    assert.deepEqual(x.refused(), [`${base + 10}:0:duplicate`, `${base + 10}:1:duplicate`]);
    assert.deepEqual(x.bindings, [p.epoch], "one consuming generation");
    assert.deepEqual(x.calls, [p.epoch, p.epoch], "one connector call per connection");
    assert.deepEqual(clock().mark, { group: BigInt(base + 20), index: 0 });
    assert.equal(clock().resubs, 0, "nothing charged");
    assert.equal(x.count("track_failed"), 0);
  } finally {
    await x.close();
  }
});

test("B4 one reader across two real Lite sessions, the publisher back under a greater epoch: it is accepted with the old path still listed, group numbers already delivered under the old epoch are delivered again under the new one, and the lower epoch delivers nothing afterwards and is not probed", { timeout: 30_000 }, async () => {
  const x = await lite();
  try {
    const old = await x.publisher("OLD");
    x.state.current = await x.link();
    x.dec.reconcile([x.rel(old.epoch)]);
    await until(() => x.events.some((e) => e.kind === "manifest_applied" && e.names.includes("clock")), "manifest over the first session", 6000);
    const before = await x.collect();
    const base = 1_000_000;
    const g = old.group(base);
    old.frame(g, base, 0);
    old.frame(g, base, 1);
    g.finish();
    await until(() => before.length === 2, "two frames under the old epoch");

    await x.lose();
    const next = await x.publisher("NEW");
    assert.ok(next.epoch > old.epoch);
    x.state.current = await x.link();
    // The old instance still serves its path, and the new connection's set lists both.
    const applied = x.count("manifest_applied");
    assert.equal(x.dec.reconcile([x.rel(old.epoch), x.rel(next.epoch)]), "complete");
    await until(() => x.count("accepted") === 2, "the greater epoch accepted", 6000);
    assert.equal(x.dec.policy.acceptedEpoch, next.epoch);
    await until(() => x.count("manifest_applied") > applied, "its manifest applied");
    const after = await x.collect();
    // The reset: the same group number and indices as before, under a fresh generation.
    const n = next.group(base);
    next.frame(n, base, 0);
    next.frame(n, base, 1);
    n.finish();
    await until(() => after.length === 2, "the same group number under the new epoch");
    assert.deepEqual(after, [`NEW:${base}:0`, `NEW:${base}:1`]);
    assert.deepEqual(x.refused(), [], "nothing was refused: the old epoch's marks went with it");

    // The lower epoch afterwards: its publisher writes, and it is offered alone.
    const late = old.group(base + 30);
    old.frame(late, base + 30, 0);
    late.finish();
    assert.equal(x.dec.reconcile([x.rel(old.epoch)]), "complete");
    await sleep(400);
    const m = next.group(base + 40);
    next.frame(m, base + 40, 0);
    m.finish();
    await until(() => after.length === 3, "the accepted epoch goes on");
    assert.deepEqual(after, [`NEW:${base}:0`, `NEW:${base}:1`, `NEW:${base + 40}:0`], "nothing of the lower epoch is delivered");
    assert.deepEqual(before, [`OLD:${base}:0`, `OLD:${base}:1`], "not on the mirror subscription of before the loss either");
    assert.deepEqual(x.calls, [old.epoch, next.epoch], "the lower epoch was never probed again");
    assert.deepEqual(x.bindings, [old.epoch, next.epoch]);
    assert.equal(x.dec.policy.acceptedEpoch, next.epoch);
    assert.equal(x.count("instance_ended"), 1);
  } finally {
    await x.close();
  }
});

// The fourth clause of B4: media not yet seen and inside the accepted epoch's window is delivered
// even when it is late, here late by a whole connection (mjolnir-ujhd; the review of S2 showed the
// case). The publisher keeps its groups for 30 s. One group's stream is held in transit on the
// first session and is still held when that session is lost; the second session's subscription is
// offered the publisher's cached groups, the held one among them, below the mark and inside the
// window. A reader that resumed at its mark, not at the mark less the window, would never read it.
test("B4 one reader across two real Lite sessions, a group delayed across the loss: with the publisher keeping its groups 30 s, a group whose stream was in transit when the connection was lost is delivered on the next connection, below the mark and inside the window, once, into the mirror held since before", { timeout: 30_000 }, async () => {
  const runGroup = WireSubscriber.prototype.runGroup;
  const late = new Map<bigint, Promise<void>>();
  WireSubscriber.prototype.runGroup = function (this: WireSubscriber, group, stream) {
    const wait = late.get(group.key);
    return wait && late.delete(group.key) ? wait.then(() => runGroup.call(this, group, stream)) : runGroup.call(this, group, stream);
  };
  const x = await lite();
  try {
    const p = await x.publisher("P", 30_000);
    x.state.current = await x.link();
    x.dec.reconcile([x.rel(p.epoch)]);
    await until(() => x.events.some((e) => e.kind === "manifest_applied" && e.names.includes("clock")), "manifest over the first session", 6000);
    const got = await x.collect();
    const base = 1_000_000;
    const one = (start: number) => {
      const g = p.group(start);
      p.frame(g, start, 0);
      g.finish();
    };
    one(base);
    await until(() => got.length === 1, "the first group");
    // The middle group leaves the publisher in order and does not arrive: its stream is held.
    let arrive!: () => void;
    late.set(BigInt(base + 10), new Promise((res) => (arrive = res)));
    one(base + 10);
    one(base + 20);
    await until(() => got.length === 2, "the group after it");
    assert.deepEqual(got, [`P:${base}:0`, `P:${base + 20}:0`]);
    const clock = () => x.dec.policy.inspect().tracks.find((t) => t.name === "clock")!;
    assert.deepEqual(clock().mark, { group: BigInt(base + 20), index: 0 });
    const window = x.dec.trackWindow("clock")!;
    assert.ok(window >= 10n, `the held group is inside the window below the mark (window ${window})`);

    await x.lose();
    // What was in transit on the lost connection arrives nowhere.
    arrive();
    await sleep(200);
    assert.equal(got.length, 2);
    assert.deepEqual(x.calls, [p.epoch], "nothing is probed during the outage");

    x.state.current = await x.link();
    x.dec.reconcile([x.rel(p.epoch)]);
    await until(() => x.count("accepted") === 2, "the same epoch accepted over the second session", 6000);
    await until(() => got.length === 3, "the delayed group, from the publisher's cache");
    await sleep(300);
    assert.deepEqual(got, [`P:${base}:0`, `P:${base + 20}:0`, `P:${base + 10}:0`], "each group once, the late one last, on the mirror subscription held since before the loss");
    assert.deepEqual(clock().mark, { group: BigInt(base + 20), index: 0 }, "the mark does not go back");
    assert.equal(x.dec.trackWindow("clock"), window, "the window is the one the name had");
    // The second session offered the other two cached groups too. Each is refused before C1 is
    // asked: its mirror group was finished when it was delivered, and the mirror takes a group
    // number once (`mirror_group`; a group still open in the mirror is refused by C1 as `duplicate`,
    // as in the test above).
    assert.deepEqual(x.refused().sort(), [`${base}:0:mirror_group`, `${base + 20}:0:mirror_group`]);
    assert.deepEqual(x.bindings, [p.epoch], "one consuming generation");
    assert.equal(clock().resubs, 0, "nothing charged");
    assert.equal(x.count("track_failed"), 0);
    assert.equal(x.count("instance_ended"), 1);
  } finally {
    WireSubscriber.prototype.runGroup = runGroup;
    await x.close();
  }
});

// What `offline()` must leave alone, each read across it (mjolnir-tpwg; three changes that reset
// retained state passed every test above).
test("B1 offline() keeps C1's bar on a greater epoch and the accepted epoch's manifest gate: both are read the same in the step after it, the barred epoch is not probed on the next connection, and the snapshot already applied is not applied a second time", { timeout: 60_000 }, () => scenario(async ({ clock, w, r, after }) => {
  const low = await bare(w);
  after.push(low.close);
  assert.equal(await offer(r, w, clock, low.epoch, 0), "accepted");
  await until(() => r.d.applied(low.epoch) === 100n, "the bare epoch's one snapshot applied");
  const high = await spentEpoch(w, r);
  after.push(high.close);
  assert.equal(await offer(r, w, clock, high.epoch, 0), "probe_failed");
  const bars = r.policy.inspect().bars;
  assert.deepEqual(bars.map((x) => x.epoch), [high.epoch]);
  const until0 = bars[0]!.until;
  assert.equal(until0, clock.now() + LIMITS.barMs);

  r.d.offline();
  assert.deepEqual(r.policy.inspect().bars, bars, "the bar stands, with its time");
  assert.equal(r.d.applied(low.epoch), 100n, "the manifest gate of the accepted epoch stands");
  assert.equal(r.d.load.generations, 1, "and the barred epoch keeps its generation");

  // The next connection lists both, well inside the bar.
  clock.jump(GAP);
  const calls = r.calls.length;
  const applied = count(r, "manifest_applied");
  const from = r.events.length;
  r.d.reconcile([w.rel(low.epoch), w.rel(high.epoch)]);
  await until(() => outcomeOf(r, from, low.epoch)?.kind === "accepted", "the accepted epoch again");
  await sleep(300);
  assert.deepEqual(r.calls.slice(calls), [low.epoch], "the barred epoch is not probed");
  assert.deepEqual(r.policy.inspect().bars, bars);
  assert.equal(r.d.applied(low.epoch), 100n);
  assert.equal(count(r, "manifest_applied"), applied, "the snapshot the gate holds is offered again by the new subscription and not applied again");
  // The bar ends at its time, not sooner and not later for the loss.
  clock.jump(until0 - clock.now() + 1);
  await until(() => r.calls.length === calls + 2, "probed again when the bar has run out");
  assert.equal(r.calls.at(-1), high.epoch);
}));

/** A hand-driven publisher (that of c2-review W2): manifest snapshots under the test's control. */
async function manual(w: World) {
  const gen = w.c.produce();
  const route = w.relay.route(w.abs(gen.epoch), { hidden: true, instance: { id: Epoch.instance(gen.epoch), epoch: 0n } });
  const bc = new Broadcast.Producer(route.broadcast, gen);
  const manifest = await bc.createTrack(MANIFEST, { timescale: Time.Timescale.MILLI });
  await bc.createTrack("video", { timescale: Time.Timescale.MILLI });
  route.announce();
  let n = 100;
  const snapshot = async (on: boolean) => {
    const at = n++;
    const g = manifest.createGroup(BigInt(at));
    await g.writeFrame(ms(at), encodeManifest(new Map(on ? [["video", { timescale: 1000, maxAgeMs: null, priority: 0 }]] : [])));
    g.finish();
    await until(() => w.dec.applied(gen.epoch) === BigInt(at), `snapshot ${at}`);
  };
  return { epoch: gen.epoch as string, snapshot, close: () => (bc.close(), route.withdraw()) };
}

test(`B1 offline() keeps the epoch's re-open history: a name parked and listed again ${BRIDGE_LIMITS.reopensPerWindow} times before the loss is refused its next re-open in the instance after it, inside the same minute`, { timeout: 60_000 }, async () => {
  const w = await world({ tracks: {} });
  const m = await manual(w);
  const kinds = (kind: string, reason?: string) => w.events.filter((e) => e.kind === kind && (reason === undefined || (e as { reason?: string }).reason === reason)).length;
  try {
    w.dec.announce(w.rel(m.epoch));
    await m.snapshot(true);
    for (let i = 0; i < BRIDGE_LIMITS.reopensPerWindow; i++) {
      await m.snapshot(false);
      await m.snapshot(true);
    }
    await until(() => kinds("track_reopened") === BRIDGE_LIMITS.reopensPerWindow, "the re-opens the minute allows");
    assert.equal(kinds("track_refused", "reopen_rate"), 0);

    w.dec.offline();
    assert.equal(kinds("instance_ended"), 1);
    w.dec.reconcile([w.rel(m.epoch)]);
    await until(() => kinds("accepted") === 2, "the same epoch accepted again");
    // A fresh snapshot lists the name in the new instance; then it is parked and listed once more.
    await m.snapshot(true);
    await until(() => w.dec.trackWindow("video") !== undefined, "video admitted in the second instance");
    await m.snapshot(false);
    await until(() => kinds("track_parked") === BRIDGE_LIMITS.reopensPerWindow + 1, "parked in the second instance");
    await m.snapshot(true);
    await until(() => kinds("track_refused", "reopen_rate") === 1, "refused: the minute's re-opens were spent before the loss");
    assert.equal(kinds("track_reopened"), BRIDGE_LIMITS.reopensPerWindow, "not re-opened a seventh time");
  } finally {
    await w.dec.close();
    m.close();
  }
});

// A failure that arrives late (mjolnir-ujhd; C1 would take an authentication failure for a probe
// that was never accepted for a minute after its start, by design). The bridge does not pass one on
// for a probe it gave up: the probe ended as an end, and a bar must not follow it.
test("B3 a probe cut by offline() whose pending manifest read then fails authentication: C1 is not called, no bar is set and nothing is reported; the epoch keeps the timeout backoff it was given", { timeout: 60_000 }, () => scenario(async ({ clock, w, r, after, held }) => {
  const recv = OwnedTrack.prototype.recvGroup;
  let fail: ((e: unknown) => void) | undefined;
  OwnedTrack.prototype.recvGroup = function (this: OwnedTrack) {
    if (this.semantic !== MANIFEST || fail) return recv.call(this);
    return new Promise((_res, rej) => (fail = rej));
  };
  try {
    held.run = true;
    const { b, epoch } = await w.startPublisher();
    after.push(() => b.retire());
    const t0 = clock.now();
    list(r, w, epoch);
    await until(() => fail !== undefined, "the probe waits on its manifest subscription");
    assert.equal(r.policy.inspect().probe, epoch);
    assert.deepEqual(r.bindings, [epoch]);

    r.d.offline();
    assert.deepEqual(r.events, [{ kind: "probe_ended", epoch }]);
    const was = { calls: r.policyCalls.length, reports: r.events.length, state: js(r.policy.inspect()) };
    clock.jump(1_000);
    fail!(new Failure("authentication"));
    await sleep(60);
    assert.deepEqual(r.policyCalls.slice(was.calls), [], "C1 is not told of the late failure");
    assert.deepEqual(r.events.slice(was.reports), [], "and nothing is reported");
    assert.equal(js(r.policy.inspect()), was.state, "the policy is as offline() left it, its clock too");
    assert.deepEqual(r.policy.inspect().bars, [], "no bar");
    assert.deepEqual(r.policy.inspect().candidates, [{ epoch, available: false, retryAt: t0 + LIMITS.backoffBaseMs }]);
    assert.equal(held.pending, 0);
    // After the backoff the epoch is probed and accepted: nothing bars it.
    clock.jump(LIMITS.backoffBaseMs);
    const from = r.events.length;
    list(r, w, epoch);
    await until(() => outcomeOf(r, from, epoch)?.kind === "accepted", "accepted after the backoff");
    assert.deepEqual(r.bindings, [epoch], "under the generation the cut probe bound");
  } finally {
    OwnedTrack.prototype.recvGroup = recv;
  }
}, { held: true }));
