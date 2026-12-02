// Diff check 4 probes against clients/call-crypto/reader-policy.ts at 2aed6c6c.
// Not auto-discovered (no .test suffix). Run: node --test openspec/changes/add-call-e2ee/reviews/2026-12-01-c1-round4-probe.ts
// Each row asserts the defect as observed; after a fix the row should be inverted into the C1 table.
import { test } from "node:test";
import assert from "node:assert/strict";
import { InstancePolicy, TrackHandle, LIMITS } from "../../../../clients/call-crypto/reader-policy.ts";
const epoch = (n: number) => `${n.toString(16).padStart(8, "0")}-0000-7000-8000-000000000000`;
const E1 = epoch(1);
const scope = { profile: "moq-e2ee-01-wip", kid: 1, label: "alice", opaque: "A".repeat(22) };
const path = (e: string) => `alice/${scope.opaque}/${e}`;
function accept(p: any, e: string, now: number) {
  p.announce(path(e));
  assert.equal(p.nextCandidate(now), e);
  const s = p.subscribe(e, now);
  assert(s);
  assert.equal(p.authenticated(s, "bridge.tracks", now), "accepted");
  return s;
}
const maxRolling = (ts: number[]) =>
  Math.max(...ts.map((t) => ts.filter((u) => u > t - LIMITS.windowMs && u <= t).length));

test("G1 a delayed charged start without now is stamped at the last clocked call: 7 real starts in a rolling minute", () => {
  const p: any = new InstancePolicy(scope);
  const s = accept(p, E1, 1);
  let h = p.track(s, "audio", 120n, undefined, 1); // first start, free
  const real: number[] = [];
  for (const t of [2, 3, 4, 5, 6]) {
    assert.equal(p.trackFailure(h, t).kind, "resubscribe");
    h = p.track(s, "audio", 120n, undefined, t);
    real.push(t);
  }
  assert.equal(p.trackFailure(h, 7).kind, "resubscribe");
  h = p.track(s, "audio", 120n); // transport really starts it at 50000; optional now omitted
  assert(h instanceof TrackHandle);
  real.push(50000);
  for (let t = 60003; ; t++) {
    if (p.trackFailure(h, t).kind !== "resubscribe") break;
    h = p.track(s, "audio", 120n, undefined, t);
    real.push(t);
  }
  assert.deepEqual(real, [2, 3, 4, 5, 6, 50000, 60003, 60004, 60005, 60006, 60007, 60008]);
  assert.equal(maxRolling(real), 7); // (50000, 60008] holds seven charged starts
});

test("G2 an accessor scope passes validation and freezes a numeric label", () => {
  let reads = 0;
  const sc: any = {
    profile: "moq-e2ee-01-wip",
    kid: 1,
    opaque: "A".repeat(22),
    get label() {
      return reads++ < 2 ? "alice" : 123;
    },
  };
  const p = new InstancePolicy(sc);
  assert.equal(typeof p.scope!.label, "number");
});

test("G3 nit: after re-acceptance an exhausted name's track() refusal carries a retryAt already past", () => {
  const p: any = new InstancePolicy(scope);
  const s = accept(p, E1, 0);
  let h = p.track(s, "audio", 120n, undefined, 0);
  let r: any;
  for (let t = 1; ; t++) {
    r = p.trackFailure(h, t);
    if (r.kind !== "resubscribe") break;
    h = p.track(s, "audio", 120n, undefined, t);
  }
  assert.equal(r.retryAt, 60001);
  assert(p.endInstance(s, 70000));
  p.announce(path(E1));
  const again = p.subscribe(E1, 70000);
  assert.equal(p.authenticated(again, "bridge.tracks", 70000), "accepted");
  const t = p.track(again, "audio", 120n, undefined, 70000);
  assert.equal(t.reason, "retry_wait");
  assert.equal(t.retryAt, 60001); // in the past; retryTrack at 70000 succeeds
  assert(p.retryTrack(again, "audio", 70000) instanceof TrackHandle);
});
