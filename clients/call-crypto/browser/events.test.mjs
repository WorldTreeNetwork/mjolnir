import { test } from "node:test";
import assert from "node:assert/strict";
import { retiredAfter } from "./events.mjs";
import { publisherHealth, finalI2Result } from "./events.mjs";

test("retire requires a new end for the active epoch, not reconnect history", () => {
  const events = [{ kind: "instance_ended", epoch: "current" }, { kind: "accepted", epoch: "current" }];
  const offset = events.length;
  assert.equal(retiredAfter(events, offset, "current"), false);
  events.push({ kind: "instance_ended", epoch: "old" });
  assert.equal(retiredAfter(events, offset, "current"), false);
  events.push({ kind: "instance_ended", epoch: "current" });
  assert.equal(retiredAfter(events, offset, "current"), true);
});

import { trustPlan } from "./events.mjs";
const day = 864e5;
const now = Date.parse("2026-12-02T10:00:00Z");
const certOf = (fromDays, toDays, san = "DNS:localhost, IP Address:127.0.0.1") => ({
  validFrom: new Date(now + fromDays * day).toUTCString(),
  validTo: new Date(now + toDays * day).toUTCString(),
  subjectAltName: san,
  fingerprint256: "AB:CD",
  spki: "SPKI=",
});

test("trustPlan pins a current <=14-day localhost/IP cert with no bypass flags", () => {
  const p = trustPlan(certOf(-1, 12), now, true);
  assert.equal(p.pinnable, true);
  assert.deepEqual(p.args, []);
  assert.equal(p.hash, "abcd");
  assert.match(p.label, /normal pinned trust/);
});

test("trustPlan refuses, under requireNormal, every non-pinnable cert (never a silent bypass)", () => {
  assert.throws(() => trustPlan(certOf(-1, 774679), now, true), /validity 774680 days > 14/);
  assert.throws(() => trustPlan(certOf(-14, -1), now, true), /not currently valid/); // expired (old hardcode)
  assert.throws(() => trustPlan(certOf(1, 10), now, true), /not currently valid/); // not yet valid
  assert.throws(() => trustPlan(certOf(-1, 12, "DNS:example.com"), now, true), /no localhost/);
  assert.throws(() => trustPlan(certOf(-1, 14), now, true), /validity 15 days > 14/);
});

test("trustPlan without requireNormal labels the bypass as a bypass, not pinning", () => {
  const p = trustPlan(certOf(-1, 774679), now, false);
  assert.equal(p.pinnable, false);
  assert.match(p.label, /^BYPASS \(not certificate validation\)/);
  assert.deepEqual(p.args, ["--ignore-certificate-errors-spki-list=SPKI=", "--webtransport-developer-mode"]);
});

import { nativeVerdict } from "./events.mjs";
const expect_ = { runId: "run-7f3a", path: "alice/OPAQUE/01a2-epoch", epoch: "01a2-epoch" };
const good = { runId: "run-7f3a", path: "alice/OPAQUE/01a2-epoch", epoch: "01a2-epoch", decodedFrames: 20, codecs: ["codec:avc1.42e01f"], manifest: ["video"] };

test("nativeVerdict accepts only a result bound to this run and publication with decode and codec", () => {
  assert.deepEqual(nativeVerdict(good, expect_), { ok: true, reasons: [], codecs: ["codec:avc1.42e01f"] });
});

test("nativeVerdict refuses stale, foreign, errored, undecoded and codec-less results", () => {
  const no = (patch, re) => {
    const v = nativeVerdict({ ...good, ...patch }, expect_);
    assert.equal(v.ok, false);
    assert.ok(v.reasons.some((r) => re.test(r)), `${JSON.stringify(patch)} -> ${v.reasons}`);
  };
  no({ runId: "run-older" }, /not this run/);
  no({ runId: undefined }, /not this run/);
  no({ path: "not-alice/not-this-opaque/not-this-epoch" }, /not this publication/); // review probe
  no({ epoch: "01a2-other" }, /epoch .* not this publication/);
  no({ error: "timeout: no decoded frames in 60 s" }, /native error/);
  no({ decodedFrames: 9 }, /decodedFrames 9 < 10/);
  no({ decodedFrames: "20" }, /decodedFrames/);
  no({ codecs: [] }, /no authenticated catalog codec/);
  no({ codecs: ["codec:"] }, /no authenticated catalog codec/);
  no({ codecs: undefined, manifest: ["codec:avc1.42001e"] }, /no authenticated catalog codec/); // codec only in manifest
  no({ codecs: [], codecError: "catalog codec not read within the bound" }, /within the bound/);
  assert.equal(nativeVerdict(null, expect_).ok, false);
  assert.equal(nativeVerdict([good], expect_).ok, false);
  assert.equal(nativeVerdict(good, { ...expect_, runId: "" }).ok, false);
});

test("publisherHealth: an injected/real publisher failure fails the run even without any announcement", () => {
  const failed = { runId: "r1", ok: false, final: false, failures: ["task panicked: injected publisher panic after listing catalog.json (negative control)"] };
  const v = publisherHealth(failed, "r1");
  assert.equal(v.ok, false);
  assert.match(v.reasons.join(" "), /injected publisher panic/);
  assert.equal(publisherHealth({ runId: "other", ok: true, final: true, failures: [] }, "r1").ok, false, "foreign run");
  assert.equal(publisherHealth({ runId: "r1", ok: true, final: false, failures: [] }, "r1", { requireFinal: true }).ok, false, "not final");
  assert.equal(publisherHealth(undefined, "r1", { requireFinal: true }).ok, false, "missing final file");
  assert.equal(publisherHealth("x", "r1").ok, false);
});

test("publisherHealth: absent mid-run is not-yet-failed (not proof); a clean final file passes", () => {
  const mid = publisherHealth(undefined, "r1");
  assert.equal(mid.ok, true);
  assert.match(mid.note, /no publisher failure reported/);
  assert.equal(publisherHealth({ runId: "r1", ok: true, final: true, failures: [], refusedGroups: 0 }, "r1", { requireFinal: true }).ok, true);
});

const RUN = "r9";
const PUB = { path: "alice/OPAQUE/01a2", epoch: "01a2" };
const goodNative = { runId: RUN, path: PUB.path, epoch: PUB.epoch, decodedFrames: 20, codecs: ["codec:avc1.42e01e"], readerTaskFailures: [] };
const goodObs = { runId: RUN, provisional: true, publication: PUB, contentKeyLeaks: 0, observationOk: true };
const goodPub = { runId: RUN, ok: true, final: true, failures: [], readerFailures: [] };
const fin = (o) => finalI2Result({ runId: RUN, crossExit: 0, publisher: goodPub, observation: goodObs, native: goodNative, ...o });

test("finalI2Result: everything bound and clean is the only final success", () => {
  assert.deepEqual(fin({}), { ok: true, reasons: [], codecs: ["codec:avc1.42e01e"] });
});

test("finalI2Result: a LATE fault after a valid native result never yields final ok", () => {
  // The driver saw a valid native result and no publisher file yet; teardown then records a fault.
  assert.equal(publisherHealth(undefined, RUN).ok, true, "mid-run absence is only provisional");
  const late = { ...goodPub, ok: false, failures: ["copy video group 9: task panicked: x"] };
  assert.equal(fin({ publisher: late }).ok, false);
  assert.equal(fin({ publisher: { ...goodPub, ok: false, readerFailures: ["reader: track video: group: reset"] } }).ok, false);
  assert.equal(fin({ crossExit: 101 }).ok, false, "cross exit");
  assert.equal(fin({ publisher: undefined }).ok, false, "no final file");
  assert.equal(fin({ publisher: { ...goodPub, final: false } }).ok, false, "early file only");
  assert.equal(fin({ native: { ...goodNative, readerTaskFailures: ["track video: subscribe: x"] } }).ok, false);
});

test("finalI2Result: binding, observation and decode/codec predicates are not weakened", () => {
  assert.equal(fin({ observation: { ...goodObs, runId: "old" } }).ok, false);
  assert.equal(fin({ observation: { ...goodObs, provisional: undefined } }).ok, false);
  assert.equal(fin({ observation: { ...goodObs, contentKeyLeaks: 1 } }).ok, false);
  assert.equal(fin({ observation: { ...goodObs, error: "pub: x" } }).ok, false);
  assert.equal(fin({ observation: { ...goodObs, observationOk: false } }).ok, false);
  assert.equal(fin({ native: { ...goodNative, epoch: "other" } }).ok, false);
  assert.equal(fin({ native: { ...goodNative, decodedFrames: 9 } }).ok, false);
  assert.equal(fin({ native: { ...goodNative, codecs: [] } }).ok, false);
  assert.equal(fin({ native: { ...goodNative, error: "timeout" } }).ok, false);
});
