import { test } from "node:test";
import assert from "node:assert/strict";
import { retiredAfter } from "./events.mjs";
import { publisherHealth } from "./events.mjs";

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
