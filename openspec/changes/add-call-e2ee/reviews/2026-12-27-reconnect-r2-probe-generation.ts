// Round-2 reconnect proposal probe (proposal-2026-12-27-reconnect-r2.md, runs E1 and E2). Not a product test.
// Run: copy into clients/call-crypto/ as e1e2.test.ts, then `bun test ./e1e2.test.ts` (pinned deps installed).
import "./test-writable-signal.ts";
import { test } from "node:test";
import assert from "node:assert/strict";
import { world, until, readFrames, cred } from "./pinned-support.ts";

test("E1 same-module epochs stay increasing across a backwards clock step", () => {
  const c = cred();
  const real = Date.now;
  try {
    const a = c.produce().epoch as string;
    Date.now = () => real() - 5 * 60_000; // wall clock stepped back five minutes
    const b = c.produce().epoch as string;
    const d = c.produce().epoch as string;
    Date.now = real;
    const e = c.produce().epoch as string;
    console.log("E1", { a, b, d, e });
    assert.ok(a < b && b < d && d < e, "strictly increasing");
  } finally { Date.now = real; }
});

for (const variant of ["overlap: old generation left announced and live", "old generation retired first"] as const)
test("E2 fresh generation over the same live local broadcast: " + variant, { timeout: 15000 }, async () => {
  const w = await world({ tracks: { video: 1000 } });
  const g1 = await w.startPublisher();
  w.dec.announce(w.rel(g1.epoch));
  await until(() => w.dec.policy.inspect().tracks.some((t: any) => t.name === "video"), "video admitted on g1");
  let mirror = await w.mirrored("video");
  w.write("video", 10000, 2).finish();
  const first = await readFrames(mirror, 2);
  assert.equal(first.length, 2);
  mirror.close();
  if (variant.startsWith("old")) await g1.b.retire();
  // A second EncryptBridge, new generation, over the SAME plaintext broadcast and tracks.
  const g2 = await w.startPublisher();
  assert.ok(g2.epoch > g1.epoch, "fresh epoch sorts above the old one");
  // The reader hears only a NEW path. The old path is never withdrawn.
  const t0 = Date.now();
  w.dec.announce(w.rel(g2.epoch));
  await until(() => w.events.some((e: any) => e.kind === "accepted" && e.epoch === g2.epoch), "g2 accepted", 8000);
  const took = Date.now() - t0;
  await until(() => w.dec.policy.inspect().tracks.some((t: any) => t.name === "video"), "video admitted on g2");
  await until(() => (w.dec as any).trackWindow("video") !== undefined, "video subscribed on g2");
  mirror = await w.mirrored("video");
  w.write("video", 20000, 2).finish();
  const second = await readFrames(mirror, 4);
  console.log("E2", variant, { tookMs: took, second, kinds: w.events.map((e: any) => e.kind).filter((k: string) => ["accepted","instance_ended","probe_timeout","probe_ended","probe_failed","track_failed"].includes(k)) });
  assert.equal(second.filter((f) => f.includes(":video:20000:")).length, 2, "both frames written after the swap arrive");
  assert.equal(new Set(second).size, second.length, "no duplicate delivery within the new epoch");
  assert.equal(w.dec.policy.status.playback, "ready");
  mirror.close();
  await w.dec.close();
  await g2.b.retire();
  if (!variant.startsWith("old")) await g1.b.retire();
});
