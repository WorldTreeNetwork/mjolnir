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
import { OwnedTrack, ProtectedReader } from "./owned-reader.ts";
import { LIMITS } from "./reader-policy.ts";
import { js, readFrames, sleep, until } from "./pinned-support.ts";
import { CAP, GAP, MANIFEST, bare, bound, capacity, fresh, list, offer, outcomeOf, scenario, spentEpoch, spyRemote, type Reader, type World } from "./support/probe-support.ts";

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

/** `remote` whose `close()` closes for real and then throws, every time; `n.closed` counts them. */
function throwing<T extends object>(remote: T, n: { closed: number }): T {
  return new Proxy(remote, {
    get: (t, k) =>
      k === "close"
        ? () => {
            (t as { close(): void }).close();
            n.closed++;
            throw new Error("the remote failed to close");
          }
        : bound(t, k),
  });
}
/** A real publisher's epoch is accepted and a frame of its video is read from the mirror. */
async function plays(r: Reader, w: World, epoch: string, key: number) {
  const from = r.events.length;
  list(r, w, epoch);
  await until(() => outcomeOf(r, from, epoch)?.kind === "accepted", "the next epoch accepted");
  await until(() => r.events.slice(from).some((e) => e.kind === "manifest_applied" && e.epoch === epoch), "its manifest applied");
  await until(() => r.d.trackWindow("video") !== undefined, "video admitted");
  const video = await r.mirrored("video");
  w.write("video", key, 1).finish();
  const got = await readFrames(video, 1);
  assert.ok(got.some((x) => x.includes(`:video:${key}:0:`)) || (await readFrames(video, 1)).some((x) => x.includes(`:video:${key}:0:`)), "and video plays");
}

// mjolnir-rurh.9.2.9. A remote is the connector's code and its close() may throw after it closed.
// A release is a list of independent steps, and each is taken whatever the one before it threw.
test("X1 the previous instance's remote throws from its close() as a greater epoch is accepted: the new instance reads its manifest and plays, both connector signals are aborted, the slot is free and close() retains nothing", { timeout: 60_000 }, () => scenario(async ({ clock, w, r, after }) => {
  const a = await w.startPublisher();
  after.push(() => a.b.retire());
  const n = { closed: 0 };
  const signals = new Map<string, AbortSignal>();
  r.plan.set(a.epoch, async (e, signal) => {
    signals.set(e, signal);
    const remote = await r.real(e, signal);
    return remote && throwing(remote, n);
  });
  assert.equal(await offer(r, w, clock, a.epoch, 0), "accepted");
  await until(() => r.d.trackWindow("video") !== undefined, "video admitted under the first epoch");
  const first = await r.mirrored("video");
  w.write("video", 10_000, 1).finish();
  assert.equal((await readFrames(first, 1)).length, 1);

  const b = await w.startPublisher();
  after.push(() => b.b.retire());
  r.plan.set(b.epoch, (e, signal) => (signals.set(e, signal), r.real(e, signal)));
  const from = r.events.length;
  list(r, w, b.epoch);
  await until(() => outcomeOf(r, from, b.epoch)?.kind === "accepted", "the greater epoch accepted");
  assert.equal(n.closed, 1, "the previous remote was closed, once, and threw");
  await until(() => r.events.slice(from).some((e) => e.kind === "manifest_applied" && e.epoch === b.epoch), "the new instance's manifest is applied");
  assert.equal(signals.get(a.epoch)!.aborted, true);
  await until(() => signals.get(b.epoch)!.aborted, "the new probe's connector signal aborted after the handoff");
  assert.equal(r.policy.acceptedEpoch, b.epoch);
  assert.equal(r.d.load.connecting, 0, "the connector slot is free");
  assert.equal(count(r, "instance_ended"), 0, "nothing ended the new instance");
  const next = await r.mirrored("video");
  w.write("video", 12_000, 1).finish();
  const got = await readFrames(next, 1);
  assert.ok(got.some((x) => x.includes(":video:12000:0:")) || (await readFrames(next, 1)).some((x) => x.includes(":video:12000:0:")), "video plays under the new instance");
  assert.equal(await Promise.race([r.d.close(), sleep(5_000).then(() => "pending")]), true, "close() settles");
  assert.deepEqual({ ...r.d.load, tasks: 0 }, { epochs: 0, generations: 0, media: 0, meta: 0, mirrors: 0, tasks: 0, connecting: 0 });
}));

test("X2 a probe whose manifest fails authentication and whose remote throws from its close(): the signal is aborted, probe_failed is reported, the epoch is barred, and the next epoch is probed, accepted and plays", { timeout: 60_000 }, () => scenario(async ({ clock, w, r, after }) => {
  const sp = await spentEpoch(w, r);
  after.push(sp.close);
  const corrupt = r.plan.get(sp.epoch)!;
  const n = { closed: 0 };
  let signal: AbortSignal | undefined;
  r.plan.set(sp.epoch, async (e, s) => ((signal = s), throwing((await corrupt(e, s))!, n)));
  assert.equal(await offer(r, w, clock, sp.epoch), "probe_failed");
  assert.equal(n.closed, 1);
  assert.equal(signal!.aborted, true, "the abort follows the close that threw");
  assert.deepEqual(r.policy.inspect().bars.map((x) => x.epoch), [sp.epoch]);
  assert.equal(r.policy.inspect().probe, undefined);
  assert.equal(r.d.load.connecting, 0);
  const { b, epoch } = await w.startPublisher();
  after.push(() => b.retire());
  await plays(r, w, epoch, 10_000);
}));

test("X3 a working remote returned at the probe's deadline that throws from its close(): the signal is aborted and probe_timeout is reported, once", { timeout: 60_000 }, () => scenario(async ({ clock, w, r, after }) => {
  const { b, epoch } = await w.startPublisher();
  after.push(() => b.retire());
  let release!: () => void;
  const gate = new Promise<void>((res) => (release = res));
  const n = { closed: 0 };
  let signal: AbortSignal | undefined;
  r.plan.set(epoch, async (e, s) => {
    signal = s;
    await gate;
    const remote = await r.real(e, s);
    return remote && throwing(remote, n);
  });
  list(r, w, epoch);
  await until(() => r.calls.length === 1, "the connector called");
  clock.jump(LIMITS.probeDeadlineMs);
  release();
  await until(() => n.closed === 1, "the late remote closed");
  await until(() => count(r, "probe_timeout") === 1, "the timeout is reported although the close threw");
  assert.equal(signal!.aborted, true);
  await sleep(40);
  assert.deepEqual(r.events, [{ kind: "probe_timeout", epoch }]);
  assert.equal(r.d.load.connecting, 0);
  assert.deepEqual(r.bindings, []);
}));

test("X4 a connector that ignores the signal and yields, after the probe was given up, a remote that throws from its close(): the remote is closed once, the slot is freed, and the next epoch is probed, accepted and plays", { timeout: 60_000 }, () => scenario(async ({ clock, w, r, after }) => {
  const late = fresh(w);
  const spy = spyRemote();
  const n = { closed: 0 };
  let release: (() => void) | undefined;
  r.plan.set(late, () => new Promise((res) => (release = () => res(throwing(spy.remote, n)))));
  const unhandled: unknown[] = [];
  const onUnhandled = (e: unknown) => void unhandled.push(e);
  process.on("unhandledRejection", onUnhandled);
  after.push(() => void process.off("unhandledRejection", onUnhandled));
  list(r, w, late);
  await until(() => release !== undefined, "the connector called");
  clock.jump(LIMITS.probeDeadlineMs + 2);
  await until(() => count(r, "probe_timeout") === 1, "the probe timed out");
  assert.equal(r.d.load.connecting, 1, "the call is still outstanding");
  release!();
  await until(() => n.closed === 1, "the late remote closed");
  await until(() => r.d.load.connecting === 0, "the slot is freed although the close threw");
  assert.equal(spy.state.closed, 1);
  list(r, w);
  clock.jump(GAP);
  const { b, epoch } = await w.startPublisher();
  after.push(() => b.retire());
  await plays(r, w, epoch, 10_000);
  await sleep(20);
  assert.deepEqual(unhandled, [], "and no rejection is left unhandled");
}));

// mjolnir-rurh.9.2.10. The set given to reconcile() is the caller's, and reading it runs the
// caller's code. A loss, a close or another reconcile made from there overtakes the call.
for (const [start, when] of [["online", "before"], ["offline", "before"], ["offline", "after"]] as const)
  test(`R1 a set whose iterator takes the reader offline ${when === "before" ? "and then yields a valid path" : "in its last step, after it yielded a valid path"}, read by a reader that was ${start}: nothing is published to C1, no connector is called, no timer is set, the answer is incomplete, and the next reconcile reads the epoch`, { timeout: 60_000 }, () => scenario(async ({ w, r, after, held }) => {
    held.run = true;
    const { b, epoch } = await w.startPublisher();
    after.push(() => b.retire());
    if (start === "offline") r.d.offline();
    const before = js(r.policy.inspect());
    let inside: { state: string; pending: number } | undefined;
    const answer = r.d.reconcile((function* () {
      if (when === "after") yield w.rel(epoch);
      r.d.offline();
      inside = { state: js(r.policy.inspect()), pending: held.pending };
      if (when === "before") yield w.rel(epoch);
    })());
    assert.equal(answer, "incomplete", "this set was not taken");
    assert.equal(inside!.pending, 0);
    assert.equal(js(r.policy.inspect()), inside!.state, "C1 is as offline() left it: the path was not published");
    assert.equal(inside!.state, before, "which is as it was: no candidate");
    assert.equal(held.pending, 0, "no wake is left");
    await sleep(60);
    assert.deepEqual(r.calls, [], "no connector call");
    assert.deepEqual(r.events, []);
    assert.equal(held.pending, 0);
    assert.ok(!r.policyCalls.includes("nextCandidate"), "and C1 was not asked for a candidate");
    await plays(r, w, epoch, 10_000);
  }, { held: true }));

test("R2 a set whose iterator closes the reader and then yields a valid path: nothing is published to C1 after the close, no connector is called, no timer is set, and close() settles", { timeout: 60_000 }, () => scenario(async ({ w, r, after, held }) => {
  held.run = true;
  const { b, epoch } = await w.startPublisher();
  after.push(() => b.retire());
  let closed: Promise<boolean> | undefined;
  let inside: string | undefined;
  const answer = r.d.reconcile((function* () {
    closed = r.d.close();
    inside = js(r.policy.inspect());
    yield w.rel(epoch);
  })());
  assert.equal(answer, "incomplete");
  assert.equal(js(r.policy.inspect()), inside, "the policy of a closed reader is not written to");
  assert.deepEqual(r.policy.inspect().candidates, []);
  assert.equal(held.pending, 0);
  assert.equal(await Promise.race([closed!, sleep(5_000).then(() => "pending")]), true);
  await sleep(60);
  assert.deepEqual(r.calls, []);
  assert.deepEqual(r.events, []);
  assert.equal(held.pending, 0);
}, { held: true }));

test("R3 a set whose iterator reconciles the reader with another set and then yields its own path: the set given from inside stands, whole; the outer one changes nothing and answers incomplete", { timeout: 60_000 }, () => scenario(async ({ w, r, after, held }) => {
  held.run = true;
  const a = await w.startPublisher();
  after.push(() => a.b.retire());
  const b = await w.startPublisher();
  after.push(() => b.b.retire());
  assert.ok(b.epoch > a.epoch);
  let inner: string | undefined;
  let inside: string | undefined;
  // The outer set lists the greater epoch, the inner one only the lower.
  const answer = r.d.reconcile((function* () {
    inner = r.d.reconcile([w.rel(a.epoch)]);
    inside = js(r.policy.inspect().candidates);
    yield w.rel(b.epoch);
  })());
  assert.equal(inner, "complete");
  assert.equal(answer, "incomplete");
  assert.equal(js(r.policy.inspect().candidates.map((c) => c.epoch)), js([a.epoch]), "only the inner set's epoch is a candidate");
  assert.ok(inside!.includes(a.epoch));
  await until(() => outcomeOf(r, 0, a.epoch)?.kind === "accepted", "the inner set's epoch is probed and accepted");
  await sleep(60);
  assert.deepEqual(r.calls, [a.epoch], "the outer set's epoch was never dialed");
  assert.equal(r.policy.acceptedEpoch, a.epoch);
}, { held: true }));

test("R5 a set that is overtaken is not read further: after the step in which its iterator took the reader offline, it is asked for nothing more", { timeout: 60_000 }, () => scenario(async ({ w, r, after, held }) => {
  const { b, epoch } = await w.startPublisher();
  after.push(() => b.retire());
  let pulled = 0;
  const answer = r.d.reconcile((function* () {
    pulled++;
    yield w.rel(epoch);
    r.d.offline();
    for (;;) {
      pulled++;
      if (pulled > 1_000) return;
      yield w.rel(epoch);
    }
  })());
  assert.equal(answer, "incomplete");
  assert.equal(pulled, 2, "the element that came with the loss is the last one asked for");
  assert.deepEqual(r.policy.inspect().candidates, []);
  assert.equal(held.pending, 0);
}, { held: true }));

test("R4 sets C1 refuses are refused as before, in C1's words, and one whose iterator throws leaves the reader as it was", { timeout: 60_000 }, () => scenario(async ({ w, r, after, held }) => {
  const { b, epoch } = await w.startPublisher();
  after.push(() => b.retire());
  r.d.offline();
  const before = js(r.policy.inspect());
  for (const bad of [null, undefined, 7, "a/b/c", {}] as unknown[])
    assert.throws(() => r.d.reconcile(bad as Iterable<string>), /reconcile needs the iterable active set/, String(bad));
  assert.throws(() => r.d.reconcile([w.rel(epoch), "not a path"]), /malformed path/);
  assert.throws(() => r.d.reconcile((function* () {
    yield w.rel(epoch);
    throw new Error("the set failed");
  })()), /the set failed/);
  assert.equal(js(r.policy.inspect()), before);
  assert.equal(held.pending, 0, "still offline: no wake");
  await sleep(40);
  assert.deepEqual(r.calls, []);
}, { held: true }));

test("X5 the previous epoch's local route throws from withdraw() as a greater epoch is accepted, and again at close(): the new instance reads its manifest and plays, and close() retains nothing", { timeout: 60_000 }, () => scenario(async ({ clock, w, r, after }) => {
  const a = await w.startPublisher();
  after.push(() => a.b.retire());
  assert.equal(await offer(r, w, clock, a.epoch, 0), "accepted");
  await until(() => r.d.trackWindow("video") !== undefined, "video admitted under the first epoch");
  assert.deepEqual({ made: r.routes.made, withdrawn: r.routes.withdrawn }, { made: 1, withdrawn: 0 });
  r.routes.failing = true;
  const b = await w.startPublisher();
  after.push(() => b.b.retire());
  await plays(r, w, b.epoch, 12_000);
  assert.deepEqual({ made: r.routes.made, withdrawn: r.routes.withdrawn }, { made: 2, withdrawn: 1 }, "the lower epoch's route was withdrawn, and threw");
  assert.equal(r.policy.acceptedEpoch, b.epoch);
  assert.equal(count(r, "instance_ended"), 0);
  assert.equal(await Promise.race([r.d.close(), sleep(5_000).then(() => "pending")]), true, "close() settles");
  assert.equal(r.routes.withdrawn, 2);
  assert.deepEqual({ ...r.d.load, tasks: 0 }, { epochs: 0, generations: 0, media: 0, meta: 0, mirrors: 0, tasks: 0, connecting: 0 });
}));

// mjolnir-rurh.9.2.11. Calls into the remote that the pinned library makes on its own.
/**
 * `remote` with `on.track` run from its `track()` once it has the track, and `on.closed` run from
 * the `close()` of each raw subscription it hands out, before the real close, with what the pin
 * passed. `n` counts what was forwarded to the remote.
 */
function tapped<T extends object>(remote: T, on: { track?: () => void; closed?: (error: unknown) => void }) {
  const n = { tracks: 0, subscribes: 0 };
  const out = new Proxy(remote, {
    get(t, k) {
      if (k !== "track") return bound(t, k);
      return (name: string) => {
        n.tracks++;
        const track = (t as any).track(name);
        on.track?.();
        return new Proxy(track, {
          get(tt, kk) {
            if (kk !== "subscribe") return bound(tt, kk);
            return (x: unknown) => {
              n.subscribes++;
              return new Proxy(tt.subscribe(x), {
                get: (st, sk) => (sk !== "close" ? bound(st, sk) : (error?: unknown) => (on.closed?.(error), st.close(error))),
              });
            };
          },
        });
      };
    },
  });
  return { remote: out, n };
}

test("W1 a probe whose manifest fails authentication, with the reader taken offline from the raw subscription's close(error), which the pinned library calls before the read rejects: the loss wins (probe_ended, the timeout backoff, no bar), the failure that follows changes nothing, and the epoch is barred when it fails again", { timeout: 60_000 }, () => scenario(async ({ clock, w, r, after, held }) => {
  held.run = true;
  const sp = await spentEpoch(w, r);
  after.push(sp.close);
  const corrupt = r.plan.get(sp.epoch)!;
  let lose = true;
  let at: { error: unknown; calls: number; reports: number } | undefined;
  r.plan.set(sp.epoch, async (e, signal) => tapped((await corrupt(e, signal))!, {
    closed: (error) => {
      if (!lose || at || error === undefined) return;
      r.d.offline();
      at = { error, calls: r.policyCalls.length, reports: r.events.length };
    },
  }).remote);
  const started = clock.now();
  list(r, w, sp.epoch);
  await until(() => at !== undefined, "the raw subscription closed with the failure");
  await sleep(60);
  assert.ok(at!.error instanceof Failure && at!.error.code === "authentication", "the pin closed it with the authentication failure, which the reader had not seen yet");
  assert.deepEqual(r.policyCalls, ["reconcile", "nextCandidate", "subscribe", "probeEnded", "reconcile"], "offline() ended the probe; the failure that arrived afterwards reached C1 not at all");
  assert.deepEqual(r.events, [{ kind: "probe_ended", epoch: sp.epoch }]);
  const state = r.policy.inspect();
  assert.deepEqual(state.bars, [], "no bar");
  assert.deepEqual(state.candidates, [{ epoch: sp.epoch, available: false, retryAt: started + LIMITS.backoffBaseMs }], "the timeout backoff");
  assert.equal(held.pending, 0);
  // The next connection: the same epoch fails again, nobody interferes, and it is barred.
  lose = false;
  clock.jump(LIMITS.backoffBaseMs + 1);
  const from = r.events.length;
  list(r, w, sp.epoch);
  await until(() => outcomeOf(r, from, sp.epoch) !== undefined, "the second probe's outcome");
  assert.equal(outcomeOf(r, from, sp.epoch)!.kind, "probe_failed");
  assert.deepEqual(r.policy.inspect().bars.map((x) => x.epoch), [sp.epoch]);
}, { held: true }));

test("W2 a remote that takes the reader offline from its track(), after it got the track: subscribe() is not forwarded to it, the probe ends once, no timer is left, and the next reconcile accepts the epoch and plays", { timeout: 60_000 }, () => scenario(async ({ clock, w, r, after, held }) => {
  held.run = true;
  const { b, epoch } = await w.startPublisher();
  after.push(() => b.retire());
  let lose = true;
  let n: { tracks: number; subscribes: number } | undefined;
  r.plan.set(epoch, async (e, signal) => {
    const remote = await r.real(e, signal);
    if (!remote || !lose) return remote;
    const t = tapped(remote, { track: () => r.d.offline() });
    n = t.n;
    return t.remote;
  });
  list(r, w, epoch);
  await until(() => n?.tracks === 1, "the pinned library asked the remote for the manifest track");
  await sleep(60);
  assert.deepEqual(n, { tracks: 1, subscribes: 0 }, "nothing was subscribed on the remote of a reader that was offline by then");
  assert.deepEqual(r.events, [{ kind: "probe_ended", epoch }]);
  assert.deepEqual(r.policyCalls, ["reconcile", "nextCandidate", "subscribe", "probeEnded", "reconcile"]);
  assert.equal(r.policy.inspect().probe, undefined);
  assert.equal(held.pending, 0);
  assert.equal(r.d.load.connecting, 0);
  await until(() => r.d.load.tasks === 0, "no task is left");
  lose = false;
  clock.jump(GAP);
  await plays(r, w, epoch, 10_000);
}, { held: true }));

// mjolnir-rurh.9.2.12. close() ends the probe in C1, as offline() does.
test("C1 close() with a probe pending: C1 holds no probe when the connector's signal is aborted, nor afterwards, and close() settles", { timeout: 60_000 }, () => scenario(async ({ w, r }) => {
  const epoch = fresh(w);
  let inside: { probe: unknown; calls: string[] } | undefined;
  r.plan.set(epoch, (_e, signal) => new Promise<undefined>((res) => signal.addEventListener("abort", () => {
    inside = { probe: r.policy.inspect().probe, calls: [...r.policyCalls] };
    res(undefined);
  }, { once: true })));
  list(r, w, epoch);
  await until(() => r.calls.length === 1, "the connector called");
  assert.equal(r.policy.inspect().probe, epoch, "the control: C1 holds the probe");
  const closed = r.d.close();
  assert.equal(inside?.probe, undefined, "inside the abort listener");
  assert.deepEqual(inside?.calls, ["reconcile", "nextCandidate", "subscribe", "probeEnded"]);
  assert.equal(await Promise.race([closed, sleep(5_000).then(() => "pending")]), true);
  assert.equal(r.policy.inspect().probe, undefined);
  assert.deepEqual(r.policyCalls, ["reconcile", "nextCandidate", "subscribe", "probeEnded"], "and nothing called C1 after close()");
  assert.deepEqual(r.events, []);
}));

// mjolnir-rurh.9.2.13. A thrown value is read once, before the bridge commits to anything for it.
/** An Error whose message runs `fn` the first time it is read. */
function reading(fn: () => void): Error {
  const e = new Error("unread");
  let read = false;
  Object.defineProperty(e, "message", {
    get() {
      if (!read) {
        read = true;
        fn();
      }
      return "the message was read";
    },
  });
  return e;
}

test("E1 the manifest's replacement fails to open with an error whose message takes the reader offline when read: C1 is not charged for it and nothing is reported after instance_ended", { timeout: 60_000 }, () => scenario(async ({ clock, w, r, after }) => {
  const recv = OwnedTrack.prototype.recvGroup;
  const open = ProtectedReader.prototype.open;
  let fail = false;
  let at: { calls: number; reports: number } | undefined;
  OwnedTrack.prototype.recvGroup = function (this: OwnedTrack) {
    if (!fail || this.semantic !== MANIFEST) return recv.call(this);
    fail = false;
    return Promise.reject(new Failure("authentication"));
  };
  let opens = 0;
  ProtectedReader.prototype.open = function (this: ProtectedReader, semantic: string, sub?: any) {
    if (semantic !== MANIFEST || ++opens !== 2) return open.call(this, semantic, sub);
    return Promise.reject(reading(() => {
      r.d.offline();
      at = { calls: r.policyCalls.length, reports: r.events.length };
    }));
  };
  try {
    const { b, epoch } = await w.startPublisher();
    after.push(() => b.retire());
    assert.equal(await offer(r, w, clock, epoch, 0), "accepted");
    await until(() => r.d.trackWindow("video") !== undefined, "video admitted");
    fail = true;
    await until(() => at !== undefined, "the replacement's error was read");
    await sleep(80);
    assert.equal(r.events.filter((e) => e.kind === "track_failed" && e.track === MANIFEST).length, 1, "the first failure, of the subscription, is the only one reported");
    assert.deepEqual(r.events.slice(at!.reports - 1), [{ kind: "instance_ended", epoch }], "offline() reported the end, and nothing follows it");
    assert.equal(r.policyCalls.filter((k) => k === "trackFailure").length, 1, "C1 was charged for the first failure only");
    assert.deepEqual(r.policyCalls.slice(at!.calls), [], "and nothing called C1 after offline() returned");
  } finally {
    OwnedTrack.prototype.recvGroup = recv;
    ProtectedReader.prototype.open = open;
  }
}));

test("E2 a video group ends with an error whose message takes the reader offline when read: no group_ended follows instance_ended and no loss is recorded", { timeout: 60_000 }, () => scenario(async ({ clock, w, r, after }) => {
  const recv = OwnedTrack.prototype.recvGroup;
  let fail = false;
  let at: { calls: number; reports: number } | undefined;
  OwnedTrack.prototype.recvGroup = async function (this: OwnedTrack) {
    const g = await recv.call(this);
    if (!g || !fail || this.semantic !== "video") return g;
    fail = false;
    g.read = () => Promise.reject(reading(() => {
      r.d.offline();
      at = { calls: r.policyCalls.length, reports: r.events.length };
    }));
    return g;
  };
  try {
    const { b, epoch } = await w.startPublisher();
    after.push(() => b.retire());
    assert.equal(await offer(r, w, clock, epoch, 0), "accepted");
    await until(() => r.d.trackWindow("video") !== undefined, "video admitted");
    const video = await r.mirrored("video");
    w.write("video", 10_000, 1).finish();
    assert.equal((await readFrames(video, 1)).length, 1);
    fail = true;
    w.write("video", 10_500, 1).finish();
    await until(() => at !== undefined, "the group's error was read");
    await sleep(80);
    assert.deepEqual(r.events.slice(at!.reports - 1), [{ kind: "instance_ended", epoch }], "nothing follows the end offline() reported");
    assert.equal(count(r, "group_ended"), 0);
    assert.deepEqual(r.policyCalls.slice(at!.calls), []);
  } finally {
    OwnedTrack.prototype.recvGroup = recv;
  }
}));

test("E4 a video group ends with an error that throws when its message is read: the group's end is reported under the name \"error\" and the instance reads on", { timeout: 60_000 }, () => scenario(async ({ clock, w, r, after }) => {
  const recv = OwnedTrack.prototype.recvGroup;
  let fail = false;
  OwnedTrack.prototype.recvGroup = async function (this: OwnedTrack) {
    const g = await recv.call(this);
    if (!g || !fail || this.semantic !== "video") return g;
    fail = false;
    const e = new Error("unread");
    Object.defineProperty(e, "message", { get: () => { throw new Error("the message cannot be read"); } });
    g.read = () => Promise.reject(e);
    return g;
  };
  try {
    const { b, epoch } = await w.startPublisher();
    after.push(() => b.retire());
    assert.equal(await offer(r, w, clock, epoch, 0), "accepted");
    await until(() => r.d.trackWindow("video") !== undefined, "video admitted");
    const video = await r.mirrored("video");
    w.write("video", 10_000, 1).finish();
    assert.equal((await readFrames(video, 1)).length, 1);
    fail = true;
    w.write("video", 10_500, 1).finish();
    await until(() => count(r, "group_ended") === 1, "the group's end is reported");
    const ended = r.events.find((e) => e.kind === "group_ended") as Extract<(typeof r.events)[number], { kind: "group_ended" }>;
    assert.deepEqual({ track: ended.track, group: ended.group, cause: ended.cause, error: ended.error }, { track: "video", group: 10_500n, cause: "transport", error: "error" });
    assert.equal(r.policy.acceptedEpoch, epoch);
    assert.equal(count(r, "instance_ended"), 0);
  } finally {
    OwnedTrack.prototype.recvGroup = recv;
  }
}));

test("E3 a video subscription is replaced while its TRACK_INFO is on the way, and the info then differs from the manifest: no metadata_difference is reported for the subscription that is gone", { timeout: 60_000 }, () => scenario(async ({ clock, w, r, after }) => {
  const recv = OwnedTrack.prototype.recvGroup;
  const info = OwnedTrack.prototype.info;
  let fail = false;
  let release: ((i: unknown) => void) | undefined;
  let infos = 0;
  OwnedTrack.prototype.recvGroup = function (this: OwnedTrack) {
    if (!fail || this.semantic !== "video") return recv.call(this);
    fail = false;
    return Promise.reject(new Failure("authentication"));
  };
  OwnedTrack.prototype.info = function (this: OwnedTrack) {
    if (this.semantic !== "video" || ++infos !== 1) return info.call(this);
    return new Promise((res) => (release = res as (i: unknown) => void));
  } as typeof info;
  try {
    const { b, epoch } = await w.startPublisher();
    after.push(() => b.retire());
    assert.equal(await offer(r, w, clock, epoch, 0), "accepted");
    await until(() => release !== undefined, "the first video subscription asked for its info");
    const video = await r.mirrored("video");
    w.write("video", 10_000, 1).finish();
    assert.equal((await readFrames(video, 1)).length, 1);
    fail = true;
    w.write("video", 10_500, 1).finish();
    await until(() => infos === 2, "video was replaced, and the replacement asked for its own info");
    assert.equal(r.events.filter((e) => e.kind === "track_failed" && e.track === "video").length, 1);
    const from = r.events.length;
    release!({ timescale: 7, maxAge: undefined, priority: 99 });
    await sleep(80);
    assert.deepEqual(r.events.slice(from).filter((e) => e.kind === "metadata_difference"), [], "the old subscription's info says nothing about the live one");
    assert.equal(count(r, "metadata_difference"), 0, "whose own info agrees with the manifest");
    assert.equal(r.policy.acceptedEpoch, epoch);
  } finally {
    OwnedTrack.prototype.recvGroup = recv;
    OwnedTrack.prototype.info = info;
  }
}));

// mjolnir-oqi4. A manifest subscription that failed is released, like a media one.
test("M1 the manifest fails authentication five times, across two of C1's windows: after each one the reader holds one subscription per name and the remote one live subscription per name, and none after close()", { timeout: 90_000 }, () => scenario(async ({ clock, w, r, after }) => {
  const recv = OwnedTrack.prototype.recvGroup;
  const open = ProtectedReader.prototype.open;
  const readers = new Set<ProtectedReader>();
  let fail = false;
  OwnedTrack.prototype.recvGroup = function (this: OwnedTrack) {
    if (!fail || this.semantic !== MANIFEST) return recv.call(this);
    fail = false;
    // The failure only: the subscription is left as it is, for the bridge to let go of.
    return Promise.reject(new Failure("authentication"));
  };
  ProtectedReader.prototype.open = function (this: ProtectedReader, semantic: string, sub?: any) {
    readers.add(this);
    return open.call(this, semantic, sub);
  };
  try {
    const { b, epoch } = await w.startPublisher();
    after.push(() => b.retire());
    // Live raw subscriptions on the remote, per physical name.
    const live = new Map<string, number>();
    r.plan.set(epoch, async (e, signal) => {
      const remote = await r.real(e, signal);
      return remote && new Proxy(remote, {
        get: (t, k) => k !== "track" ? bound(t, k) : (name: string) => new Proxy((t as any).track(name), {
          get: (tt, kk) => kk !== "subscribe" ? bound(tt, kk) : (x: unknown) => {
            let open = true;
            live.set(name, (live.get(name) ?? 0) + 1);
            return new Proxy(tt.subscribe(x), {
              get: (st, sk) => sk !== "close" ? bound(st, sk) : (error?: unknown) => {
                if (open) live.set(name, live.get(name)! - 1);
                open = false;
                return st.close(error);
              },
            });
          },
        }),
      });
    });
    assert.equal(await offer(r, w, clock, epoch, 0), "accepted");
    await until(() => r.d.trackWindow("video") !== undefined, "video admitted");
    const held = () => [...readers].reduce((n, x) => n + x.tracks, 0);
    const steady = () => held() === 3 && live.size === 3 && [...live.values()].every((n) => n === 1);
    await until(steady, "three names, one subscription each: the manifest, video and the catalog");
    const failures = () => r.events.filter((e) => e.kind === "track_failed" && e.track === MANIFEST).length;
    for (let i = 1; i <= 5; i++) {
      if (i === 4) clock.jump(LIMITS.windowMs + 1_000);
      fail = true;
      await until(() => failures() === i, `manifest failure ${i}`);
      await until(steady, `after failure ${i}: one subscription per name, in the reader and on the remote (reader ${held()}, remote ${js([...live.values()])})`);
    }
    assert.equal(r.policy.acceptedEpoch, epoch, "the instance went on");
    assert.equal(count(r, "instance_ended"), 0);
    assert.equal(await r.d.close(), true);
    assert.equal(held(), 0);
    assert.deepEqual([...live.values()], [0, 0, 0]);
  } finally {
    OwnedTrack.prototype.recvGroup = recv;
    ProtectedReader.prototype.open = open;
  }
}));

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
  assert.equal(r.routes.made, 0, "and no route was made on the local origin, announced or not");
  // The next reconcile applies the publisher's next snapshot and admits its names.
  r.hook.fn = undefined;
  const reports = r.events.length;
  list(r, w, epoch);
  await until(() => outcomeOf(r, reports, epoch)?.kind === "accepted", "accepted again");
  await until(() => r.d.trackWindow("video") !== undefined, "video admitted in the second instance");
  assert.ok(await r.mirror(), "and the mirror is announced");
  assert.equal(r.routes.made, 1, "on the one route of the epoch");
}));

test("O5b the reader is closed from the manifest_applied report: no route is made on the local origin afterwards, nothing is admitted and close() retains nothing", { timeout: 60_000 }, () => scenario(async ({ w, r, after }) => {
  const { b, epoch } = await w.startPublisher();
  after.push(() => b.retire());
  let at: { calls: number; reports: number } | undefined;
  let closed: Promise<boolean> | undefined;
  r.hook.fn = (e) => {
    if (e.kind !== "manifest_applied" || at) return;
    closed = r.d.close();
    at = { calls: r.policyCalls.length, reports: r.events.length };
  };
  list(r, w, epoch);
  await until(() => at !== undefined, "the first snapshot reported");
  assert.equal(await Promise.race([closed!, sleep(5_000).then(() => "pending")]), true);
  await sleep(100);
  assert.equal(r.routes.made, 0, "no route is made by a closed reader");
  assert.deepEqual(r.policyCalls.slice(at!.calls), []);
  assert.deepEqual(r.events.slice(at!.reports), []);
  assert.deepEqual({ ...r.d.load, tasks: 0 }, { epochs: 0, generations: 0, media: 0, meta: 0, mirrors: 0, tasks: 0, connecting: 0 });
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
