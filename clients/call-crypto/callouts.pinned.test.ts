// What the reader's state is when it calls code that is not its own (the review of reconnect S2,
// openspec/changes/add-call-e2ee/reviews/2026-12-27-reconnect-s2-offline-review.md: mjolnir-gerk,
// mjolnir-oqx9, mjolnir-lbq6, mjolnir-zyuz).
//
// The bridge calls out in five ways: a report, a remote the connector returned (its close, its
// subscriptions), the listeners of the connector's abort signal, the connector itself, and the
// local origin its mirror is written to. Each of these may call back into the bridge: take it
// offline, close it, reconcile it. The rule under test is one order on every exit: the bridge's
// state and C1's are whole first, then things are closed and aborted, then the outcome is
// reported, and work that follows a callback is done only if the instance is still the live one.
// Each test calls back from one such place and reads what the callback could see and what
// happened after it returned.
//
// Real pinned DecryptBridge, EncryptBridge, InstancePolicy and @moq/e2ee; in-process origins. No
// network, browser, relay or codec.
import "./test-writable-signal.ts"; // side-effect import (a named import would be elided)
import { test } from "node:test";
import assert from "node:assert/strict";
import { Failure } from "@moq/e2ee";
import { OwnedTrack } from "./owned-reader.ts";
import { LIMITS } from "./reader-policy.ts";
import { js, readFrames, sleep, until } from "./pinned-support.ts";
import { CAP, GAP, bare, bound, capacity, fresh, list, offer, outcomeOf, scenario, spentEpoch, type Reader } from "./support/probe-support.ts";

const count = (r: Reader, kind: string) => r.events.filter((e) => e.kind === kind).length;
/** `remote` with `fn` run from inside its `close()`, after the real close, the first time. */
function closing<T extends object>(remote: T, fn: () => void): T {
  let done = false;
  return new Proxy(remote, {
    get: (t, k) =>
      k === "close"
        ? () => {
            (t as { close(): void }).close();
            if (done) return;
            done = true;
            fn();
          }
        : bound(t, k),
  });
}

// mjolnir-gerk. A greater epoch B is accepted while A is the accepted instance. A's reader is closed
// in that step, and A's remote is the connector's code.
for (const what of ["offline()", "close()"] as const)
  test(`G1 ${what} called from the previous instance's remote, closed as a greater epoch is accepted: the new instance is ended with it, nothing reads or reports afterwards, video moves no mark${what === "offline()" ? ", and the epoch is accepted again on the next reconcile with a new connector call" : ", close() settles and nothing is retained"}`, { timeout: 60_000 }, () => scenario(async ({ clock, w, r, after, held }) => {
    held.run = true;
    const a = await w.startPublisher();
    after.push(() => a.b.retire());
    let inside: (() => void) | undefined;
    r.plan.set(a.epoch, async (e, signal) => {
      const remote = await r.real(e, signal);
      return remote && closing(remote, () => inside?.());
    });
    assert.equal(await offer(r, w, clock, a.epoch, 0), "accepted");
    await until(() => r.d.trackWindow("video") !== undefined, "video admitted under the first epoch");
    const video = await r.mirrored("video");
    w.write("video", 10_000, 1).finish();
    assert.equal((await readFrames(video, 1)).length, 1);

    const b = await w.startPublisher();
    after.push(() => b.b.retire());
    assert.ok(b.epoch > a.epoch);
    let at: { calls: number; reports: number; pending: number; media: number; epochs: number; accepted: string | undefined; tracks: number } | undefined;
    let closed: Promise<boolean> | undefined;
    inside = () => {
      if (what === "offline()") r.d.offline();
      else closed = r.d.close();
      at = { calls: r.policyCalls.length, reports: r.events.length, pending: held.pending, media: r.d.load.media, epochs: r.d.load.epochs, accepted: r.policy.acceptedEpoch, tracks: r.d.tracks.length };
    };
    const before = { calls: r.policyCalls.length, reports: r.events.length };
    list(r, w, b.epoch);
    await until(() => at !== undefined, "the previous instance's remote closed");
    await sleep(80);

    // C1 had made the switch, and the call from inside ended the instance that replaced the old one.
    const during = r.policyCalls.slice(before.calls, at!.calls);
    assert.deepEqual(during.slice(-(what === "offline()" ? 3 : 2)), what === "offline()" ? ["authenticated", "endInstance", "reconcile"] : ["authenticated", "endInstance"]);
    assert.equal(r.policyReturns[before.calls + during.lastIndexOf("endInstance")], true, "C1 ended the new instance: it was the bridge's session when the old remote was closed");
    assert.deepEqual({ pending: at!.pending, media: at!.media, accepted: at!.accepted, tracks: at!.tracks }, { pending: 0, media: 0, accepted: undefined, tracks: 0 }, "what the call found when it returned");
    assert.deepEqual(r.policyCalls.slice(at!.calls), [], "no policy call afterwards");
    assert.equal(r.policy.acceptedEpoch, undefined);
    assert.equal(held.pending, 0, "no timer afterwards");
    assert.equal(r.d.load.media, 0);
    assert.deepEqual(r.d.tracks, []);
    // The previous instance may report on its own until it is replaced (its publisher refreshes its
    // manifest), so what is read here is what was reported about the new epoch, and anything at
    // all after the call from inside returned.
    const about = r.events.slice(before.reports).filter((e) => "epoch" in e && e.epoch === b.epoch);
    assert.deepEqual(r.events.slice(at!.reports), [], "nothing is reported after the call returned");
    if (what === "offline()") {
      assert.deepEqual(about, [{ kind: "instance_ended", epoch: b.epoch }], "the one report: the instance offline() ended. No acceptance is reported after it");
      assert.equal(r.d.load.epochs, 1, "the new epoch's state is kept, the old one's released");
    } else {
      assert.deepEqual(about, [], "a closed bridge reports nothing");
      assert.equal(await Promise.race([closed!, sleep(5_000).then(() => "pending")]), true, "close() settles");
      assert.deepEqual({ ...r.d.load, tasks: 0 }, { epochs: 0, generations: 0, media: 0, meta: 0, mirrors: 0, tasks: 0, connecting: 0 }, "nothing is retained, and nothing comes back");
    }
    // Video goes on at the publishers. This reader reads none of it.
    const state = js(r.policy.inspect());
    w.write("video", 11_000, 2).finish();
    await sleep(200);
    assert.equal(js(r.policy.inspect()), state, "video written afterwards moves no mark and nothing else in the policy");
    assert.deepEqual(r.policyCalls.slice(at!.calls), []);
    if (what === "close()") return;

    // A second offline() does nothing, and the next reconcile reads the epoch on a new input.
    const reports = r.events.length;
    r.d.offline();
    assert.equal(r.events.length, reports);
    assert.deepEqual(r.policyCalls.slice(at!.calls), []);
    clock.jump(GAP);
    list(r, w, b.epoch);
    await until(() => outcomeOf(r, reports, b.epoch)?.kind === "accepted", "the greater epoch accepted on the next reconcile");
    assert.equal(r.calls.filter((e) => e === b.epoch).length, 2, "by a second connector call");
    assert.deepEqual(r.bindings, [a.epoch, b.epoch], "under the generation it had");
    await until(() => r.d.trackWindow("video") !== undefined, "video admitted under the greater epoch");
    const next = await r.mirrored("video");
    w.write("video", 12_000, 1).finish();
    const got = await readFrames(next, 1);
    assert.ok(got.some((x) => x.includes(":video:12000:0:")) || (await readFrames(next, 1)).some((x) => x.includes(":video:12000:0:")), "and video plays");
  }, { held: true }));

// mjolnir-oqx9, the exits of a probe. The outcome is C1's before the probe's reader is closed.
test("O1 a probe whose manifest fails authentication, and whose remote takes the reader offline from its close(): the epoch is barred, the report is probe_failed and comes after the close, and no timeout backoff replaces the bar", { timeout: 60_000 }, () => scenario(async ({ w, r, after, held }) => {
  const sp = await spentEpoch(w, r);
  after.push(sp.close);
  const corrupt = r.plan.get(sp.epoch)!;
  let at: { calls: number; reports: number } | undefined;
  r.plan.set(sp.epoch, async (e, signal) => closing((await corrupt(e, signal))!, () => {
    r.d.offline();
    at = { calls: r.policyCalls.length, reports: r.events.length };
  }));
  let closedAtReport: boolean | undefined;
  r.hook.fn = (e) => {
    if (e.kind === "probe_failed") closedAtReport = at !== undefined;
  };
  list(r, w, sp.epoch);
  await until(() => at !== undefined, "the probe's remote closed");
  await sleep(40);
  assert.deepEqual(r.policyCalls, ["reconcile", "nextCandidate", "subscribe", "rejectCandidate", "reconcile"], "C1 heard the failure before the reader was closed; the reconcile is offline()'s");
  assert.equal(r.policyReturns[3], true, "and took it");
  assert.equal(at!.calls, 5);
  assert.deepEqual(r.events, [{ kind: "probe_failed", epoch: sp.epoch }]);
  assert.equal(closedAtReport, true, "the outcome is reported after the probe's reader was closed, not before");
  const state = r.policy.inspect();
  assert.deepEqual(state.bars.map((x) => x.epoch), [sp.epoch], "barred");
  assert.deepEqual(state.candidates, [{ epoch: sp.epoch, available: false, retryAt: 0 }], "no timeout backoff");
  assert.equal(state.probe, undefined);
  assert.equal(held.pending, 0);
  assert.deepEqual(r.bindings, [sp.epoch]);
}, { held: true }));

test("O2 a working remote returned at the probe's deadline, which takes the reader offline from its close(): C1 has applied the timeout before the remote is closed, nothing calls C1 after offline() returned, and the report is one probe_timeout", { timeout: 60_000 }, () => scenario(async ({ clock, w, r, after, held }) => {
  const { b, epoch } = await w.startPublisher();
  after.push(() => b.retire());
  let release!: () => void;
  const gate = new Promise<void>((res) => (release = res));
  let at: { calls: number; probe: string | undefined } | undefined;
  r.plan.set(epoch, async (e, signal) => {
    await gate;
    const remote = await r.real(e, signal);
    return remote && closing(remote, () => {
      const probe = r.policy.inspect().probe;
      r.d.offline();
      at = { calls: r.policyCalls.length, probe };
    });
  });
  const started = clock.now();
  list(r, w, epoch);
  await until(() => r.calls.length === 1, "the connector called");
  clock.jump(LIMITS.probeDeadlineMs);
  release();
  await until(() => at !== undefined, "the late remote closed");
  await sleep(40);
  assert.deepEqual(r.policyCalls, ["reconcile", "nextCandidate", "subscribe", "tick", "reconcile"], "the tick that applies the deadline comes before the close; the reconcile is offline()'s");
  assert.equal(at!.probe, undefined, "C1 held no probe when the remote was closed");
  assert.equal(at!.calls, 5, "and nothing called C1 after offline() returned");
  assert.deepEqual(r.events, [{ kind: "probe_timeout", epoch }]);
  assert.deepEqual(r.policy.inspect().candidates, [{ epoch, available: false, retryAt: started + LIMITS.probeDeadlineMs + LIMITS.backoffBaseMs }]);
  assert.deepEqual(r.bindings, []);
  assert.equal(held.pending, 0);
}, { held: true }));

// mjolnir-oqx9, the end of an instance by the bridge's own finding.
test("O3 the publisher retires and the reader is taken offline from the instance_ended report: C1 hears one endInstance and one instance_ended is reported", { timeout: 60_000 }, () => scenario(async ({ clock, w, r, held }) => {
  held.run = true;
  const { b, epoch } = await w.startPublisher();
  assert.equal(await offer(r, w, clock, epoch, 0), "accepted");
  await until(() => r.d.trackWindow("video") !== undefined, "video admitted");
  let at: { calls: number; reports: number; pending: number; accepted: string | undefined; tracks: number } | undefined;
  r.hook.fn = (e) => {
    if (e.kind !== "instance_ended" || at) return;
    const seen = { pending: held.pending, accepted: r.policy.acceptedEpoch, tracks: r.d.tracks.length };
    r.d.offline();
    at = { calls: r.policyCalls.length, reports: r.events.length, ...seen };
  };
  held.run = false;
  const before = { calls: r.policyCalls.length, reports: r.events.length };
  await b.retire();
  await until(() => at !== undefined, "the instance ended");
  await sleep(40);
  const calls = r.policyCalls.slice(before.calls);
  assert.equal(calls.filter((k) => k === "endInstance").length, 1, `one endInstance, got ${calls}`);
  assert.deepEqual(calls.slice(-2), ["endInstance", "reconcile"], "then offline()'s reconcile, which found no instance to end");
  assert.deepEqual(r.events.slice(before.reports).filter((e) => e.kind === "instance_ended"), [{ kind: "instance_ended", epoch }]);
  assert.deepEqual({ pending: at!.pending, accepted: at!.accepted, tracks: at!.tracks }, { pending: 1, accepted: undefined, tracks: 0 }, "what the report's callback could see: the wake and no timer of the instance, no accepted epoch, no track");
  assert.deepEqual(r.policyCalls.slice(at!.calls), []);
  assert.equal(held.pending, 0);
}, { held: true }));

// mjolnir-oqx9, offline() itself: both sides are detached before either is released.
test("O4 offline() with an accepted instance and a greater epoch's probe pending: the probe's abort listener finds no timer of the instance pending, no track and no session", { timeout: 60_000 }, () => scenario(async ({ clock, w, r, after, held }) => {
  held.run = true;
  const { b, epoch } = await w.startPublisher();
  after.push(() => b.retire());
  assert.equal(await offer(r, w, clock, epoch, 0), "accepted");
  await until(() => r.d.trackWindow("video") !== undefined, "video admitted");
  // A subscribed track keeps a timer for its quiet and loss rules: with the wake, two.
  await until(() => held.pending >= 2, "a timer of the instance is pending");
  const next = fresh(w);
  let seen: { pending: number; tracks: number; media: number; accepted: string | undefined; probe: string | undefined } | undefined;
  r.plan.set(next, (_e, signal) => new Promise((res) => signal.addEventListener("abort", () => {
    seen = { pending: held.pending, tracks: r.d.tracks.length, media: r.d.load.media, accepted: r.policy.acceptedEpoch, probe: r.policy.inspect().probe };
    res(undefined);
  })));
  list(r, w, next);
  await until(() => r.calls.includes(next), "the greater epoch's connector called");
  held.run = false;
  assert.ok(held.pending >= 3, `a timer of the instance, the probe's and the wake are pending before, got ${held.pending}`);
  r.d.offline();
  assert.deepEqual(seen, { pending: 0, tracks: 0, media: 0, accepted: undefined, probe: undefined });
  assert.equal(held.pending, 0);
}, { held: true }));

test("O7 the publisher retires and the instance's remote takes the reader offline from its close(): C1 hears one endInstance, before the remote is closed, and one instance_ended is reported, after it", { timeout: 60_000 }, () => scenario(async ({ clock, w, r, held }) => {
  held.run = true;
  const { b, epoch } = await w.startPublisher();
  let at: { calls: number; accepted: string | undefined; pending: number } | undefined;
  r.plan.set(epoch, async (e, signal) => {
    const remote = await r.real(e, signal);
    return remote && closing(remote, () => {
      const accepted = r.policy.acceptedEpoch;
      r.d.offline();
      at = { calls: r.policyCalls.length, accepted, pending: held.pending };
    });
  });
  assert.equal(await offer(r, w, clock, epoch, 0), "accepted");
  await until(() => r.d.trackWindow("video") !== undefined, "video admitted");
  let closedAtReport: boolean | undefined;
  r.hook.fn = (e) => {
    if (e.kind === "instance_ended") closedAtReport = at !== undefined;
  };
  held.run = false;
  const before = { calls: r.policyCalls.length, reports: r.events.length };
  await b.retire();
  await until(() => at !== undefined, "the instance's remote closed");
  await sleep(60);
  const calls = r.policyCalls.slice(before.calls);
  assert.equal(calls.filter((k) => k === "endInstance").length, 1, `one endInstance, got ${calls}`);
  assert.equal(r.policyReturns[before.calls + calls.indexOf("endInstance")], true, "and C1 took it");
  assert.deepEqual(calls.slice(-2), ["endInstance", "reconcile"], "then offline()'s reconcile, which found no instance to end");
  assert.equal(at!.accepted, undefined, "C1 held no instance when the remote was closed");
  assert.equal(at!.pending, 0, "and no timer was pending when offline() returned there");
  assert.deepEqual(r.events.slice(before.reports).filter((e) => e.kind === "instance_ended"), [{ kind: "instance_ended", epoch }], "reported once");
  assert.equal(closedAtReport, true, "after the reader was closed");
  assert.deepEqual(r.policyCalls.slice(at!.calls), [], "no policy call afterwards");
  assert.equal(held.pending, 0);
  assert.deepEqual(r.d.tracks, []);
}, { held: true }));

test("O8 offline() with an accepted instance whose remote looks from its close(): no timer of the instance is pending there, no track is held, and C1 holds no instance", { timeout: 60_000 }, () => scenario(async ({ clock, w, r, after, held }) => {
  held.run = true;
  const { b, epoch } = await w.startPublisher();
  after.push(() => b.retire());
  let seen: { pending: number; tracks: number; media: number; accepted: string | undefined } | undefined;
  r.plan.set(epoch, async (e, signal) => {
    const remote = await r.real(e, signal);
    return remote && closing(remote, () => {
      seen = { pending: held.pending, tracks: r.d.tracks.length, media: r.d.load.media, accepted: r.policy.acceptedEpoch };
    });
  });
  assert.equal(await offer(r, w, clock, epoch, 0), "accepted");
  await until(() => r.d.trackWindow("video") !== undefined, "video admitted");
  // A subscribed track keeps a timer for its quiet and loss rules: with the wake, two.
  await until(() => held.pending >= 2, "a timer of the instance is pending");
  held.run = false;
  assert.ok(held.pending >= 2, `a timer of the instance and the wake are pending before, got ${held.pending}`);
  assert.ok(r.d.tracks.length >= 1);
  r.d.offline();
  assert.deepEqual(seen, { pending: 0, tracks: 0, media: 0, accepted: undefined });
  assert.equal(held.pending, 0);
}, { held: true }));

// mjolnir-oqx9, work after a report: the replacement of a failed track.
test("O9 video fails authentication once and the reader is taken offline from that track_failed report: C1 is not asked for the replacement it allowed, nothing is reported afterwards, and the next instance plays", { timeout: 60_000 }, () => scenario(async ({ clock, w, r, after }) => {
  const recv = OwnedTrack.prototype.recvGroup;
  let fail = false;
  OwnedTrack.prototype.recvGroup = function (this: OwnedTrack) {
    if (!fail || this.semantic !== "video") return recv.call(this);
    fail = false;
    return Promise.reject(new Failure("authentication"));
  };
  try {
    const { b, epoch } = await w.startPublisher();
    after.push(() => b.retire());
    assert.equal(await offer(r, w, clock, epoch, 0), "accepted");
    await until(() => r.d.trackWindow("video") !== undefined, "video admitted");
    const video = await r.mirrored("video");
    let at: { calls: number; reports: number; action: string } | undefined;
    r.hook.fn = (e) => {
      if (e.kind !== "track_failed" || e.track !== "video" || at) return;
      r.d.offline();
      at = { calls: r.policyCalls.length, reports: r.events.length, action: e.action };
    };
    w.write("video", 10_000, 1).finish();
    assert.equal((await readFrames(video, 1)).length, 1);
    // The next receive video asks for fails. A second group brings the read loop round to one, if
    // it is not waiting in one already.
    fail = true;
    w.write("video", 10_500, 1).finish();
    await until(() => at !== undefined, "video failed and the report took the reader offline");
    await sleep(100);
    assert.equal(at!.action, "resubscribe", "C1 allowed a replacement");
    assert.deepEqual(r.policyCalls.slice(at!.calls), [], "and is not asked for it by an instance that is over");
    assert.deepEqual(r.events.slice(at!.reports), [], "nothing is reported after offline() returned");
    assert.equal(count(r, "track_refused"), 0);
    assert.equal(count(r, "instance_ended"), 1);
    assert.deepEqual(r.d.tracks, []);
    // The next connection: accepted again, and video plays on the mirror held since before.
    r.hook.fn = undefined;
    clock.jump(GAP);
    const reports = r.events.length;
    list(r, w, epoch);
    await until(() => outcomeOf(r, reports, epoch)?.kind === "accepted", "accepted again");
    await until(() => r.d.trackWindow("video") !== undefined, "video admitted in the second instance");
    w.write("video", 11_000, 1).finish();
    // The second group may have been delivered before the failure or be offered again now.
    const got: string[] = [];
    while (got.length < 3 && !got.some((x) => x.includes(":video:11000:0:"))) got.push(...(await readFrames(video, 1)));
    assert.ok(got.some((x) => x.includes(":video:11000:0:")), `the fresh frame on the held mirror, got ${got}`);
    assert.equal(new Set(got).size, got.length, "and nothing twice");
  } finally {
    OwnedTrack.prototype.recvGroup = recv;
  }
}));

// mjolnir-oqx9, work after a report.
test("O5 the reader is taken offline from the manifest_applied report: none of the snapshot's names is admitted, C1 is not called again, nothing is refused and no mirror is announced", { timeout: 60_000 }, () => scenario(async ({ w, r, after }) => {
  const { b, epoch } = await w.startPublisher();
  after.push(() => b.retire());
  let at: { calls: number; reports: number } | undefined;
  r.hook.fn = (e) => {
    if (e.kind !== "manifest_applied" || at) return;
    r.d.offline();
    at = { calls: r.policyCalls.length, reports: r.events.length };
  };
  list(r, w, epoch);
  await until(() => at !== undefined, "the first snapshot reported");
  await sleep(150);
  assert.deepEqual(r.policyCalls.slice(at!.calls), [], "no policy call after offline() returned");
  assert.deepEqual(r.events.slice(at!.reports), [], "and no report");
  assert.equal(count(r, "track_refused"), 0);
  assert.deepEqual({ media: r.d.load.media, meta: r.d.load.meta, mirrors: r.d.load.mirrors }, { media: 0, meta: 0, mirrors: 0 });
  assert.equal(await r.mirror(), undefined, "no mirror is announced");
  // The next reconcile applies the publisher's next snapshot and admits its names.
  r.hook.fn = undefined;
  const reports = r.events.length;
  list(r, w, epoch);
  await until(() => outcomeOf(r, reports, epoch)?.kind === "accepted", "accepted again");
  await until(() => r.d.trackWindow("video") !== undefined, "video admitted in the second instance");
  assert.ok(await r.mirror(), "and the mirror is announced");
}));

// The optional finding of mjolnir-oqx9: an observer that throws.
test("O6 a report callback that throws on the acceptance: the connector's signal is aborted all the same, the exception goes nowhere, and the instance reads its manifest and plays", { timeout: 60_000 }, () => scenario(async ({ w, r, after }) => {
  const { b, epoch } = await w.startPublisher();
  after.push(() => b.retire());
  let signal: AbortSignal | undefined;
  r.plan.set(epoch, (e, s) => ((signal = s), r.real(e, s)));
  let thrown = 0;
  r.hook.fn = (e) => {
    if (e.kind !== "accepted" && e.kind !== "manifest_applied") return;
    thrown++;
    throw new Error("the observer failed");
  };
  list(r, w, epoch);
  await until(() => count(r, "accepted") === 1, "accepted");
  await until(() => signal?.aborted === true, "the probe's connector signal aborted after the handoff");
  await until(() => r.d.trackWindow("video") !== undefined, "the snapshot is applied although its report threw");
  assert.ok(thrown >= 2);
  const video = await r.mirrored("video");
  w.write("video", 10_000, 2).finish();
  assert.equal((await readFrames(video, 2)).length, 2);
  assert.equal(r.policy.acceptedEpoch, epoch);
}));

// mjolnir-lbq6 and mjolnir-zyuz at a full cache (the fixture of B5: CAP spent epochs held above an
// accepted one). A refusal with no room happens in the step that starts the probe.
test(`B5 at a full cache: a refusal leaves one wake pending and offline() none; offline() from the probe_refused report leaves none; and when a held epoch is accepted with the reader taken offline from the accepted report, the run is already over there and no capacity_restored follows the loss`, { timeout: 180_000 }, () => scenario(async ({ clock, w, r, after, held }) => {
  held.run = true;
  const low = await bare(w);
  after.push(low.close);
  assert.equal(await offer(r, w, clock, low.epoch), "accepted");
  const spent: Awaited<ReturnType<typeof spentEpoch>>[] = [];
  for (let i = 0; i < CAP; i++) {
    const s = await spentEpoch(w, r);
    after.push(s.close);
    spent.push(s);
    assert.equal(await offer(r, w, clock, s.epoch), "probe_failed");
  }
  assert.equal(r.d.load.generations, CAP);
  await sleep(20);
  held.run = false;
  clock.jump(LIMITS.windowMs);

  // 1. One refusal, in the step that reconciles: one wake stands, and offline() clears it.
  const epoch = fresh(w);
  assert.equal(held.pending, 1, "before: the wake, and nothing else (the accepted epoch lists no track)");
  let reports = r.events.length;
  r.d.reconcile([w.rel(low.epoch), w.rel(epoch)]);
  assert.deepEqual(r.events.slice(reports).map((e) => e.kind), ["probe_refused"], "refused before the reconcile returned");
  const since = clock.now();
  assert.equal(held.pending, 1, "one wake after a refusal");
  r.d.offline();
  assert.equal(held.pending, 0, "none after offline()");
  assert.deepEqual(capacity(r), { limit: CAP, held: CAP, refusedSince: since, refusals: 1, sustained: false });

  // 2. The same refusal, with the reader taken offline from its report.
  clock.jump(LIMITS.backoffBaseMs + 1);
  let inside: number | undefined;
  r.hook.fn = (e) => {
    if (e.kind !== "probe_refused") return;
    r.d.offline();
    inside = held.pending;
  };
  reports = r.events.length;
  r.d.reconcile([w.rel(epoch)]);
  r.hook.fn = undefined;
  assert.deepEqual(r.events.slice(reports).map((e) => e.kind), ["probe_refused"]);
  assert.equal(inside, 0, "no timer when offline() returned inside the report");
  assert.equal(held.pending, 0, "and none when the reconcile returned");
  assert.equal(capacity(r).refusals, 2);

  // 3. The greatest held epoch heals and is accepted: that releases every held epoch below it, and
  // the run is over. The acceptance's callback reads that, and takes the reader offline.
  const top = spent.at(-1)!;
  top.heal();
  clock.jump(LIMITS.windowMs);
  let seen: ReturnType<typeof capacity> | undefined;
  r.hook.fn = (e) => {
    if (e.kind !== "accepted" || seen) return;
    seen = capacity(r);
    r.d.offline();
  };
  reports = r.events.length;
  held.run = true;
  r.d.reconcile([w.rel(top.epoch)]);
  await until(() => seen !== undefined, "the healed epoch accepted");
  await sleep(40);
  assert.deepEqual(seen, { limit: CAP, held: 0, refusedSince: undefined, refusals: 0, sustained: false }, "inside the accepted report the run is over already");
  assert.deepEqual(r.events.slice(reports), [{ kind: "accepted", epoch: top.epoch }, { kind: "instance_ended", epoch: top.epoch }], "and no capacity_restored is reported after the loss");
  assert.deepEqual(capacity(r), { limit: CAP, held: 0, refusedSince: undefined, refusals: 0, sustained: false });
}, { held: true }));
