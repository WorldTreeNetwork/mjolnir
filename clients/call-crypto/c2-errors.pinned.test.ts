// Regressions for review fdb3eccd (mjolnir-rurh.9.7): group-error mirror cleanup (R1) and
// one-frame timestamp refusal (R2), on the product bridges with real pinned crypto.
import "./test-writable-signal.ts";
import { test } from "node:test";
import assert from "node:assert/strict";
import { Error as NetErrors, StreamCode, Time } from "@moq/net";
import { Failure } from "@moq/e2ee";
import { OwnedGroup } from "./owned-reader.ts";
import { editTrack, sleep, until, world } from "./pinned-support.ts";

const dec = new TextDecoder();
const markOf = (w: any, n: string) => w.dec.policy.inspect().tracks.find((t: any) => t.name === n)?.mark;
const resubsOf = (w: any, n: string) => w.dec.policy.inspect().tracks.find((t: any) => t.name === n)?.resubs;

/** Throw `error` from the SECOND read of input group `start` (after one real decrypted frame). */
function injectAfterFirst(start: bigint, error: unknown) {
  const original = OwnedGroup.prototype.read;
  const seen = new WeakSet<object>();
  OwnedGroup.prototype.read = async function (this: OwnedGroup) {
    if (this.start === start && seen.has(this)) throw error;
    const f = await original.call(this);
    if (this.start === start && f) seen.add(this);
    return f;
  };
  return () => (OwnedGroup.prototype.read = original);
}

const cases: [string, () => unknown, string][] = [
  ["old (typed StreamCode.Old)", () => new NetErrors.Stream(StreamCode.Old), "old"],
  ["transport", () => new Error("transport broke"), "transport"],
  ["forged '52' text is transport, not old", () => new Error("remote error: 52"), "transport"],
  ["oversize", () => new Failure("oversize"), "oversize"],
];
for (const [label, make, cause] of cases)
  test(`G1 ${label}: held mirror reader wakes with the error; no C1 charge; mark kept; next group delivers`, { timeout: 15_000 }, async () => {
    const restore = injectAfterFirst(10_000n, make());
    const w = await world({ tracks: { video: 1000 } });
    const { b, epoch } = await w.startPublisher();
    try {
      w.dec.announce(w.rel(epoch));
      await until(() => w.dec.trackWindow("video") !== undefined, "track");
      const sub = await w.mirrored("video");
      w.write("video", 10_000, 2).finish();
      const g = (await sub.recvGroup())!;
      assert.ok(await g.readFrame(), "frame 0 mirrored");
      await until(() => w.events.some((e) => e.kind === "group_ended"), "group_ended");
      const next = await Promise.race([g.readFrame().then(() => "ended", (e: Error) => `rejected:${e.message}`), sleep(200).then(() => "pending")]);
      assert.match(String(next), /^rejected:/, "held mirror reader woke with the error");
      const ended = w.events.find((e) => e.kind === "group_ended") as any;
      assert.equal(ended.cause, cause);
      assert.equal(resubsOf(w, "video"), 0);
      assert.ok(!w.events.some((e) => e.kind === "track_failed"));
      assert.deepEqual(markOf(w, "video"), { group: 10_000n, index: 0 });
      // The track stays valid: a later group is delivered into a new mirror group.
      restore();
      w.write("video", 10_010, 1).finish();
      const g2 = (await sub.recvGroup())!;
      assert.equal(g2.start, 10_010n);
      assert.ok(dec.decode((await g2.readFrame())!.payload).includes(":video:10010:0:"));
      sub.close();
    } finally {
      restore();
      await w.dec.close();
      await b.retire();
    }
  });

test("G2 exhausted: mirror group ends, track stops (no charge), never re-opened in the epoch", { timeout: 15_000 }, async () => {
  const restore = injectAfterFirst(10_000n, new Failure("exhausted"));
  const w = await world({ tracks: { video: 1000 } });
  const { b, epoch } = await w.startPublisher();
  try {
    w.dec.announce(w.rel(epoch));
    await until(() => w.dec.trackWindow("video") !== undefined, "track");
    const sub = await w.mirrored("video");
    w.write("video", 10_000, 2).finish();
    const g = (await sub.recvGroup())!;
    assert.ok(await g.readFrame());
    await until(() => w.events.some((e) => e.kind === "track_exhausted"), "track_exhausted");
    const next = await Promise.race([g.readFrame().then(() => "ended", () => "rejected"), sleep(200).then(() => "pending")]);
    assert.equal(next, "rejected");
    restore();
    w.write("video", 10_010, 1).finish();
    await sleep(300);
    assert.deepEqual(markOf(w, "video"), { group: 10_000n, index: 0 }, "no further group opened");
    assert.equal(resubsOf(w, "video"), 0);
    // Removal + re-listing is refused for the exhausted name.
    w.local.video.abort(new Error("off"));
    await until(() => w.events.some((e) => e.kind === "track_parked"), "parked");
    w.local.video = w.plain.broadcast.createTrack("video", { timescale: 1000 as Time.Timescale });
    await until(() => w.events.some((e) => e.kind === "track_refused" && e.reason === "exhausted"), "reopen refused");
    sub.close();
  } finally {
    restore();
    await w.dec.close();
    await b.retire();
  }
});

for (const kind of ["overflow", "unscaled"] as const)
  test(`G3 unrepresentable timestamp (${kind}) on frame 0: that frame is refused before the mark, frame 1 of the same group delivers`, { timeout: 15_000 }, async () => {
    const w = await world({ tracks: { video: 1_000_000 } });
    const { b, epoch, generation } = await w.startPublisher();
    const physical = String(await generation.name("video"));
    w.setEdit((remote: any) =>
      editTrack(remote, () => physical, (f: any) =>
        !f || f.index !== 0
          ? f
          : { ...f, timestamp: kind === "overflow" ? new Time.Timestamp(Number.MAX_SAFE_INTEGER, Time.Timescale.SECOND) : Time.Timestamp.unscaled(10_000n) },
      ),
    );
    try {
      w.dec.announce(w.rel(epoch));
      await until(() => w.dec.trackWindow("video") !== undefined, "track");
      const sub = await w.mirrored("video");
      w.write("video", 10_000, 2).finish();
      await until(() => markOf(w, "video")?.index === 1, "frame 1 marked");
      assert.ok(w.events.some((e) => e.kind === "frame_refused" && e.index === 0 && e.result === "timestamp"));
      assert.ok(!w.events.some((e) => e.kind === "group_ended" || e.kind === "track_failed"));
      const g = (await sub.recvGroup())!;
      const f = (await g.readFrame())!;
      assert.ok(dec.decode(f.payload).includes(":video:10000:1:"), "only frame 1 mirrored");
      sub.close();
    } finally {
      await w.dec.close();
      await b.retire();
    }
  });

test("G4 typed authentication failure with a forged '52' message is still charged (classification by type)", { timeout: 15_000 }, async () => {
  const err = new Failure("authentication");
  err.message = "remote error: 52";
  const restore = injectAfterFirst(10_000n, err);
  const w = await world({ tracks: { video: 1000 } });
  const { b, epoch } = await w.startPublisher();
  try {
    w.dec.announce(w.rel(epoch));
    await until(() => w.dec.trackWindow("video") !== undefined, "track");
    w.write("video", 10_000, 2).finish();
    await until(() => w.events.some((e) => e.kind === "track_failed"), "charged");
    assert.ok(!w.events.some((e) => e.kind === "group_ended"));
  } finally {
    restore();
    await w.dec.close();
    await b.retire();
  }
});
