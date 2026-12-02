import { test } from "node:test";
import assert from "node:assert/strict";
import { retiredAfter } from "./events.mjs";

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
