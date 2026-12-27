// SPDX-License-Identifier: AGPL-3.0-or-later
// What the page says about a remote person (mjolnir-rurh.5.3). Transport-free; node --test and bun.
import { test } from "node:test";
import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";
import {
  ACTIONS,
  FAILURE_CODES,
  PAINTS_TO_CONFIRM,
  PeerTracks,
  PeerVideo,
  REASONS,
  RECONNECT_SHOWN_MS,
  REFUSED_CODES,
  VIDEO_RETRY_AFTER_MS,
  VIDEO_RETRY_FORGIVEN_MS,
  VIDEO_STALL_MS,
  VideoRetry,
  note,
  noteLine,
  safeReason,
  safeTrack,
  trackKind,
  type TrackStateLike,
  type TracksSample,
  type VideoSample,
} from "./peer-view.ts";
import { text } from "./copy.ts";

// ---------- remote video (review 2026-12-27, finding 1) ----------
/** A tile on screen, offered video, with `painted` as the media time of the picture last painted. */
const tile = (painted: number | undefined, over: Partial<VideoSample> = {}): VideoSample => ({ offered: true, painted, visible: true, error: false, rendition: "video", ...over });

test("video: no catalog claims nothing; a catalog with no video is off, never playing", () => {
  const v = new PeerVideo();
  assert.equal(v.update(0, tile(undefined, { offered: undefined })), undefined);
  assert.equal(v.update(500, tile(undefined, { offered: false })), "peer_video_off", "the 2026-12-26 case: Firefox sent audio and no video");
  assert.equal(v.update(60_000, tile(1_000, { offered: false })), "peer_video_off");
  assert.equal(v.paints, 0);
});

test("video (finding 1): playing is said only while new pictures are painted; input that grows with nothing painted is waiting", () => {
  const v = new PeerVideo();
  // The decoder accepts frames (the old counter grew) and the renderer paints nothing.
  for (let now = 0; now <= 60_000; now += 500) assert.equal(v.update(now, tile(undefined)), "peer_video_waiting", `at ${now}`);
  assert.equal(v.paints, 0);
  // One picture left on the canvas, never replaced: not playing, and not "waiting" over a visible
  // picture either. It is said to be a picture with no newer one seen, however long that lasts.
  const still = new PeerVideo();
  for (let now = 0; now <= 60_000; now += 500) assert.equal(still.update(now, tile(33_000)), "peer_video_still", `at ${now}`);
  assert.equal(still.paints, 0, "the picture already there when watching began is not a new one");
});

test("video: waiting until a new picture is painted, playing while they come, stalled after 3 s without one", () => {
  const v = new PeerVideo();
  assert.equal(v.update(0, tile(undefined)), "peer_video_waiting");
  assert.equal(v.update(5_000, tile(undefined)), "peer_video_waiting", "never stalled before the first picture");
  assert.equal(v.update(5_500, tile(40_000)), "peer_video_playing");
  assert.equal(v.update(5_500 + VIDEO_STALL_MS, tile(40_000)), "peer_video_playing");
  assert.equal(v.update(5_501 + VIDEO_STALL_MS, tile(40_000)), "peer_video_stalled");
  assert.equal(v.update(20_000, tile(73_000)), "peer_video_playing", "one new picture recovers");
  // A sender that started over has smaller media times: still a newly painted picture.
  assert.equal(v.update(20_500, tile(0)), "peer_video_playing");
  assert.equal(v.paints, 3);
});

test("video (second review, P1): a picture that is gone ends playing in that sample, not three seconds later", () => {
  const v = new PeerVideo();
  v.update(0, tile(undefined));
  assert.equal(v.update(500, tile(40_000)), "peer_video_playing");
  assert.equal(v.update(1_000, tile(73_000)), "peer_video_playing");
  // A decoder error cleared the tile: the canvas is black. 500 ms after a good picture.
  assert.equal(v.update(1_500, tile(undefined)), "peer_video_waiting", "the three seconds of grace are for a picture that is still there");
  for (let now = 2_000; now <= 30_000; now += 500) assert.equal(v.update(now, tile(undefined)), "peer_video_waiting", `never stalled with no picture, at ${now}`);
  assert.equal(v.paints, 2, "a picture taken away is not a picture");
  // A picture again: a new one, and playing rests on it alone.
  assert.equal(v.update(30_500, tile(90_000)), "peer_video_playing");
  assert.equal(v.update(30_500 + VIDEO_STALL_MS, tile(90_000)), "peer_video_playing", "the grace is back with the picture");
  assert.equal(v.update(30_501 + VIDEO_STALL_MS, tile(90_000)), "peer_video_stalled");
  assert.equal(v.paints, 3);
});

test("video (second review, P1): a failure the decoder or its source holds is said at once; a failure between two samples drops what was painted before it", () => {
  const v = new PeerVideo();
  v.update(0, tile(1_000, { failures: 0 }));
  assert.equal(v.update(500, tile(2_000, { failures: 0 })), "peer_video_playing");
  // The decoder holds a failure for its source (ports.ts folds decoder, source and renderer errors into `error`).
  assert.equal(v.update(1_000, tile(undefined, { failures: 1, error: true })), "peer_video_error");
  assert.equal(v.update(1_500, tile(undefined, { failures: 1 })), "peer_video_waiting", "the failure cleared, no picture yet");
  assert.equal(v.update(2_000, tile(5_000, { failures: 1 })), "peer_video_playing");
  // A failure that came and went between two samples, with a picture on the tile at both: the
  // picture now there may be the old one. It is a picture shown, and playing needs a newer one.
  assert.equal(v.update(2_500, tile(5_000, { failures: 2 })), "peer_video_still");
  assert.equal(v.update(3_000, tile(5_000, { failures: 2 })), "peer_video_still", "not playing on the strength of what was painted before the failure");
  assert.equal(v.update(3_500, tile(6_000, { failures: 2 })), "peer_video_playing");
  // Even when the picture changed across the failure, the sample that sees the failure is only a new start.
  assert.equal(v.update(4_000, tile(7_000, { failures: 3 })), "peer_video_still");
  assert.equal(v.update(4_500, tile(8_000, { failures: 3 })), "peer_video_playing");
  assert.equal(v.paints, 4);
  // A player that counts no failures (the stub of an older pin) changes nothing.
  const plain = new PeerVideo();
  plain.update(0, tile(1_000));
  assert.equal(plain.update(500, tile(2_000)), "peer_video_playing");
  assert.equal(plain.update(1_000, tile(3_000)), "peer_video_playing");
});

test("video (finding 1): a tile that is not on screen is paused, never stalled; what was painted before does not count afterwards", () => {
  const v = new PeerVideo();
  v.update(0, tile(1_000));
  assert.equal(v.update(500, tile(2_000)), "peer_video_playing");
  // Scrolled out of view, or the tab in the background: the player downloads nothing.
  for (let now = 1_000; now <= 60_000; now += 500) assert.equal(v.update(now, tile(2_000, { visible: false })), "peer_video_paused", `at ${now}`);
  // Back on screen with the old picture still on the canvas: a picture is shown, not playing and not stalled.
  assert.equal(v.update(60_500, tile(2_000)), "peer_video_still");
  assert.equal(v.update(61_000, tile(2_000)), "peer_video_still");
  assert.equal(v.update(70_000, tile(2_000)), "peer_video_still", "nothing was painted since it came back: there is nothing to have stalled");
  assert.equal(v.update(70_500, tile(3_000)), "peer_video_playing");
  assert.equal(v.paints, 2);
});

test("video (finding 1): a camera turned off and on again waits for a new picture; the old one and its time do not count", () => {
  const v = new PeerVideo();
  v.update(0, tile(1_000));
  assert.equal(v.update(500, tile(40_000)), "peer_video_playing");
  assert.equal(v.update(1_000, tile(40_000, { offered: false })), "peer_video_off");
  // Offered again, the renderer still holding the last picture of the old offer.
  assert.equal(v.update(1_500, tile(40_000)), "peer_video_still");
  assert.equal(v.update(2_000, tile(40_000)), "peer_video_still", "not playing on the strength of what was painted before");
  assert.equal(v.update(2_500, tile(41_000)), "peer_video_playing");
  // The catalog going away drops what was seen as well.
  assert.equal(v.update(3_000, tile(41_000, { offered: undefined })), undefined);
  assert.equal(v.update(3_500, tile(41_000)), "peer_video_still");
});

test("video (finding 1): another rendition on the tile is a replacement; a renderer that stopped drawing is said so", () => {
  const v = new PeerVideo();
  v.update(0, tile(1_000));
  assert.equal(v.update(500, tile(2_000)), "peer_video_playing");
  // The player switched from the camera to the screen share: the first sample of it is only a start.
  assert.equal(v.update(1_000, tile(9_000, { rendition: "screen" })), "peer_video_still");
  assert.equal(v.update(1_500, tile(9_500, { rendition: "screen" })), "peer_video_playing");
  assert.equal(v.update(2_000, tile(9_900, { rendition: "screen", error: true })), "peer_video_error");
  assert.equal(v.update(2_500, tile(9_900, { rendition: "screen" })), "peer_video_still");
  assert.equal(v.paints, 2, "the count of new pictures never goes back");
});

// ---------- bridge reports (finding 7) ----------
test("note (finding 7): only typed error codes and known reason words pass; any other text, a single word included, is other", () => {
  for (const ok of ["Refused:start", "Refused:fail_closed", "Failure:authentication", "Failure:exhausted", "exhausted", "retry_wait", "reopen_rate", "track_limit", "none"]) assert.equal(safeReason(ok), ok);
  const bad = [
    "SENTINEL", // a bare word, as an Error message can be
    "secret",
    "timeout",
    "closed", // a refusal code without its class is not a reason word
    "Failure:replay", // a code the class does not have
    "Refused:SENTINEL",
    "Failure:SENTINEL",
    "Other:start",
    "WebTransport https://relay.example:443/?jwt=SENTINEL failed",
    "https://h/?jwt=SENTINEL",
    "Refused:start extra",
    "Refused:",
    "a b",
    "",
    undefined,
    7,
    "x".repeat(41),
  ];
  for (const b of bad) assert.equal(safeReason(b), "other", String(b));
  assert.equal(safeTrack("video/hd"), "video/hd");
  assert.equal(safeTrack(undefined), "");
  for (const b of ["a b", "x\ny", "<b>", "é", "t".repeat(65), 5]) assert.equal(safeTrack(b), "unnamed", String(b));
  assert.deepEqual(["audio", "audio/data", "video", "video/hd", "screen", "catalog.json", ""].map(trackKind), ["audio", "audio", "video", "video", "screen", "stream", "stream"]);
});

test("note (finding 7): the lists hold every code and reason the reader's own sources can report", () => {
  // Run from clients/call-crypto (scripts/test.sh) or from this directory.
  const here = existsSync("page/peer-view.ts") ? "page" : ".";
  const read = (rel: string) => readFileSync(join(here, rel), "utf8");
  // owned-reader.ts `RefusalCode`.
  const refusal = /export type RefusalCode = ([^;]+);/.exec(read("../owned-reader.ts"));
  assert.ok(refusal);
  assert.deepEqual([...refusal[1]!.matchAll(/"([a-z_]+)"/g)].map((m) => m[1]).sort(), [...REFUSED_CODES].sort());
  // Every `reason: "word"` literal of the reader, the manifest and the bridge; `"reason" in r` is not one.
  let found = 0;
  for (const rel of ["../bridge.ts", "../reader-policy.ts", "../manifest.ts"]) {
    for (const m of read(rel).matchAll(/reason: "([a-z_]+)"(?! in )/g)) {
      assert.ok(REASONS.includes(m[1]!), `${rel} reports reason "${m[1]}", which the page would log as other`);
      found++;
    }
  }
  assert.ok(found >= 10, `read ${found} reasons`);
  for (const m of read("../manifest.ts").matchAll(/return "([a-z_]+)";/g)) assert.ok(REASONS.includes(m[1]!), `manifest.ts refuses with "${m[1]}"`);
  // What the reader does next: reader-policy.ts decision kinds.
  for (const m of read("../reader-policy.ts").matchAll(/kind: "([a-z_]+)"/g)) assert.ok(ACTIONS.includes(m[1]!), `reader-policy.ts decides "${m[1]}"`);
  assert.deepEqual([...FAILURE_CODES].sort(), ["authentication", "exhausted", "identity", "invalid_secret", "oversize", "reuse"], "@moq/e2ee Failure codes at the pin");
});

test("note: reports the page shows or logs are kept, checked; every other report is dropped", () => {
  assert.deepEqual(note({ kind: "track_failed", track: "video", error: "Refused:start", action: "resubscribe" }), { event: "track_failed", track: "video", kind: "video", reason: "Refused:start", action: "resubscribe" });
  assert.deepEqual(note({ kind: "track_refused", track: "audio", reason: "exhausted" }), { event: "track_refused", track: "audio", kind: "audio", reason: "exhausted", action: "none" });
  assert.deepEqual(note({ kind: "track_failed", track: "audio", error: "socket closed: https://h/?jwt=SENTINEL", action: "unavailable_retryable" })!.reason, "other");
  assert.equal(note({ kind: "probe_timeout" })!.track, "");
  assert.equal(note({ kind: "track_refreshed", track: "video" })!.event, "track_refreshed");
  // The stream's epoch is kept to tell one stream from another, checked like every field, and has no console line.
  assert.equal(note({ kind: "accepted", epoch: "0198c2d4-7b1e-7000-8000-00000000abcd" })!.epoch, "0198c2d4-7b1e-7000-8000-00000000abcd");
  assert.equal(note({ kind: "accepted", epoch: "https://h/?jwt=SENTINEL" })!.epoch, "other");
  assert.equal(note({ kind: "accepted" })!.epoch, "other");
  assert.equal(noteLine("alice", note({ kind: "accepted", epoch: "0198c2d4" })!), undefined);
  assert.equal("epoch" in note({ kind: "track_failed", track: "video", epoch: "0198c2d4" })!, false);
  for (const kind of ["frame_refused", "group_ended", "track_parked", "refreshed", "metadata_difference", "anything"]) assert.equal(note({ kind, track: "video" }), undefined, kind);
});

test("console line (finding 7): names the person, the event, the track, the reason and what happens next; nothing else", () => {
  const n = note({ kind: "track_failed", track: "video", error: "Refused:start", action: "resubscribe" })!;
  assert.equal(noteLine("guest-Ab12", n), "call: remote guest-Ab12 track_failed track=video reason=Refused:start next=resubscribe");
  assert.equal(noteLine("guest-Ab12", note({ kind: "probe_timeout" })!), "call: remote guest-Ab12 probe_timeout reason=none");
  assert.equal(noteLine("guest-Ab12", note({ kind: "track_refreshed", track: "video" })!), "call: remote guest-Ab12 track_refreshed track=video reason=none");
  assert.equal(noteLine("a b\n", n), "call: remote unnamed track_failed track=video reason=Refused:start next=resubscribe");
  const leak = noteLine("g", note({ kind: "track_failed", track: "t?jwt=SENTINEL", error: "https://h/?jwt=SENTINEL", action: "x y" })!)!;
  assert.ok(!/SENTINEL|https|jwt/.test(leak), leak);
  // The review's case: a message that is one short word, in each free-text field.
  const word = noteLine("g", note({ kind: "track_failed", track: "video", error: "SENTINEL", action: "SENTINEL" })!)!;
  assert.equal(word, "call: remote g track_failed track=video reason=other next=other");
  assert.equal(noteLine("g", note({ kind: "track_refused", track: "video", reason: "SENTINEL" })!), "call: remote g track_refused track=video reason=other");
  assert.equal(noteLine("g", note({ kind: "track_reopened", track: "video" })!), undefined, "a track coming back is not a warning");
  assert.equal(noteLine("g", note({ kind: "accepted" })!), undefined);
});

// ---------- per-person track trouble (finding 5) ----------
/** One track as the bridge states it. Times are the bridge's clock. */
const st = (name: string, phase: string, over: Partial<TrackStateLike> & { failedAt?: number } = {}): TrackStateLike => {
  const { failedAt, ...rest } = over;
  return { name, phase, deliveredAt: undefined, startTimeouts: 0, failure: failedAt === undefined ? undefined : { error: "Refused:start", action: "resubscribe", at: failedAt }, ...rest };
};
const of = (tracks: TrackStateLike[] | undefined, over: Partial<TracksSample> = {}): TracksSample => ({ tracks, manifestWaiting: false, selected: "video", visible: true, picture: true, paints: 0, ...over });
const codes = (t: PeerTracks, now: number) => t.current(now).map((x) => `${x.kind}:${x.code}`);
const refused = (track: string, reason: string) => note({ kind: "track_refused", track, reason })!;

test("tracks: a stream with no failure has nothing to say in any phase; a muted microphone is not trouble", () => {
  const t = new PeerTracks();
  t.sample(0, of([st("audio", "idle"), st("video", "reading", { deliveredAt: 5 }), st("screen", "starting"), st("catalog.json", "opening"), st("old", "parked")]));
  assert.deepEqual(codes(t, 0), []);
  assert.deepEqual(codes(t, 3_600_000), []);
  t.sample(0, of(undefined));
  t.sample(0, of([]));
  assert.deepEqual(codes(t, 0), []);
});

test("tracks (finding 5): a failed track is reconnecting, then unconfirmed; it is never dropped because time passed", () => {
  const t = new PeerTracks();
  const failed = [st("audio", "reading", { failedAt: 100, deliveredAt: 90 })];
  t.sample(1_000, of(failed));
  assert.deepEqual(t.current(1_000), [{ kind: "audio", code: "peer_track_reconnecting", reason: "Refused:start" }]);
  assert.deepEqual(codes(t, 1_000 + RECONNECT_SHOWN_MS), ["audio:peer_track_reconnecting"]);
  // Subscribed again and silent: muted, or not recovered. The page cannot tell and says so.
  assert.deepEqual(codes(t, 1_001 + RECONNECT_SHOWN_MS), ["audio:peer_track_unconfirmed"]);
  for (const now of [60_000, 3_600_000]) {
    t.sample(now, of(failed));
    assert.deepEqual(codes(t, now), ["audio:peer_track_unconfirmed"], `at ${now}`);
  }
  // Idle after a failure (subscribed, nothing sent) is the same.
  const idle = new PeerTracks();
  idle.sample(0, of([st("audio", "idle", { failedAt: 100 })]));
  assert.deepEqual(codes(idle, RECONNECT_SHOWN_MS + 1), ["audio:peer_track_unconfirmed"]);
});

test("tracks (finding 5): trouble ends when the bridge delivered a frame of that same track after its failure, and on nothing else", () => {
  const t = new PeerTracks();
  t.sample(0, of([st("audio", "reading", { failedAt: 100, deliveredAt: 90 })]));
  // A frame at the very clock of the failure is not after it.
  t.sample(500, of([st("audio", "reading", { failedAt: 100, deliveredAt: 100 })]));
  assert.deepEqual(codes(t, 500), ["audio:peer_track_reconnecting"]);
  // A track reopened, or the same stream accepted again, is not evidence (mjolnir-a8tt).
  t.report(600, note({ kind: "track_reopened", track: "audio" })!);
  t.report(600, note({ kind: "accepted", epoch: "e1" })!);
  t.sample(700, of([st("audio", "reading", { failedAt: 100, deliveredAt: 100 })]));
  assert.deepEqual(codes(t, 700), ["audio:peer_track_reconnecting"]);
  t.sample(1_000, of([st("audio", "reading", { failedAt: 100, deliveredAt: 101 })]));
  assert.deepEqual(codes(t, 1_000), []);
  // Recovered stays recovered while the failure on record is the same one.
  t.sample(1_500, of([st("audio", "idle", { failedAt: 100, deliveredAt: 101 })]));
  assert.deepEqual(codes(t, 60_000), []);
  // A new failure of the same track is new trouble.
  t.sample(2_000, of([st("audio", "reading", { failedAt: 900, deliveredAt: 101 })]));
  assert.deepEqual(codes(t, 2_000), ["audio:peer_track_reconnecting"]);
});

test("tracks (finding 5): the rendition on the tile clears only through pictures painted after its frames came back", () => {
  const t = new PeerTracks();
  const back = [st("video", "reading", { failedAt: 100, deliveredAt: 200 })];
  t.sample(0, of([st("video", "starting", { failedAt: 100 })], { paints: 40 }));
  assert.deepEqual(codes(t, 0), ["video:peer_track_reconnecting"]);
  // Frames are delivered again; the tile has painted nothing new.
  t.sample(500, of(back, { paints: 40 }));
  t.sample(1_000, of(back, { paints: 40 }));
  assert.deepEqual(codes(t, 1_000), ["video:peer_track_reconnecting"], "delivery alone does not clear the picture the person is looking at");
  assert.deepEqual(codes(t, 1_000 + RECONNECT_SHOWN_MS), ["video:peer_track_unconfirmed"], "a decoder that gives no picture never clears it");
  t.sample(1_500, of(back, { paints: 40 + PAINTS_TO_CONFIRM - 1 }));
  assert.deepEqual(codes(t, 1_500), ["video:peer_track_reconnecting"]);
  t.sample(2_000, of(back, { paints: 40 + PAINTS_TO_CONFIRM }));
  assert.deepEqual(codes(t, 2_000), []);
  // Pictures painted before the frames came back are not counted: they were in hand already.
  const early = new PeerTracks();
  early.sample(0, of([st("video", "reading", { failedAt: 100, deliveredAt: 50 })], { paints: 10 }));
  early.sample(500, of([st("video", "reading", { failedAt: 100, deliveredAt: 50 })], { paints: 30 }));
  assert.deepEqual(codes(early, 500), ["video:peer_track_reconnecting"]);
  early.sample(1_000, of(back, { paints: 30 }));
  assert.deepEqual(codes(early, 1_000), ["video:peer_track_reconnecting"]);
  early.sample(1_500, of(back, { paints: 30 + PAINTS_TO_CONFIRM }));
  assert.deepEqual(codes(early, 1_500), []);
  // The player has not chosen a rendition yet (the catalog has only just come back): a picture
  // track still clears through pictures, not through delivery alone. Audio is not a picture.
  const unchosen = new PeerTracks();
  const both = [st("video", "reading", { failedAt: 100, deliveredAt: 200 }), st("audio", "reading", { failedAt: 100, deliveredAt: 200 })];
  unchosen.sample(0, of(both, { selected: undefined, paints: 0 }));
  assert.deepEqual(codes(unchosen, 0), ["video:peer_track_reconnecting"]);
  unchosen.sample(500, of(both, { selected: "video", paints: PAINTS_TO_CONFIRM }));
  assert.deepEqual(codes(unchosen, 500), []);
  // A tile that is not on screen paints nothing: there the bridge's delivery is the evidence.
  const hidden = new PeerTracks();
  hidden.sample(0, of(back, { visible: false, paints: 0 }));
  assert.deepEqual(codes(hidden, 0), []);
  // Once recovered, the same failure is not examined again when the tile comes back on screen.
  hidden.sample(500, of(back, { visible: true, paints: 0 }));
  assert.deepEqual(codes(hidden, 500), []);
});

test("tracks (finding 5): camera, screen share, audio and the catalog each recover on their own evidence", () => {
  const t = new PeerTracks();
  const all = (camera: number, screen: number, audio: number, catalog: number) => [
    st("video", "reading", { failedAt: 100, deliveredAt: camera }),
    st("screen", "reading", { failedAt: 100, deliveredAt: screen }),
    st("audio", "reading", { failedAt: 100, deliveredAt: audio }),
    st("catalog.json", "reading", { failedAt: 100, deliveredAt: catalog }),
  ];
  // The screen share is on the tile and plays; the camera, audio and catalog have delivered nothing.
  t.sample(0, of(all(50, 200, 50, 50), { selected: "screen", paints: 0 }));
  t.sample(500, of(all(50, 200, 50, 50), { selected: "screen", paints: PAINTS_TO_CONFIRM }));
  assert.deepEqual(codes(t, 500), ["audio:peer_track_reconnecting", "video:peer_track_reconnecting", "stream:peer_track_reconnecting"], "pictures of the screen share clear the screen share only");
  // A new catalog delivered after the catalog's own failure clears the catalog.
  t.sample(1_000, of(all(50, 200, 50, 300), { selected: "screen", paints: 9 }));
  assert.deepEqual(codes(t, 1_000), ["audio:peer_track_reconnecting", "video:peer_track_reconnecting"]);
  // The camera is not on the tile: its own delivered frames are its evidence.
  t.sample(1_500, of(all(300, 200, 50, 300), { selected: "screen", paints: 9 }));
  assert.deepEqual(codes(t, 1_500), ["audio:peer_track_reconnecting"]);
  // A muted microphone never delivers: unconfirmed, beside video that plays.
  assert.deepEqual(t.current(1_501 + RECONNECT_SHOWN_MS), [{ kind: "audio", code: "peer_track_unconfirmed", reason: "Refused:start" }]);
  t.sample(20_000, of(all(300, 200, 400, 300), { selected: "screen", paints: 9 }));
  assert.deepEqual(codes(t, 20_000), []);
});

test("tracks: each phase of the bridge's state reads as what the reader is doing", () => {
  const one = (track: TrackStateLike, report?: ReturnType<typeof refused>) => {
    const t = new PeerTracks();
    if (report) t.report(0, report);
    t.sample(0, of([track]));
    return codes(t, 0);
  };
  assert.deepEqual(one(st("video", "ended", { failedAt: 1 })), ["video:peer_track_failed"]);
  assert.deepEqual(one(st("video", "ended")), ["video:peer_track_failed"], "a spent key needs no failure on record");
  assert.deepEqual(one(st("video", "retrying", { failedAt: 1 })), ["video:peer_track_waiting"]);
  assert.deepEqual(one(st("video", "retrying")), ["video:peer_track_waiting"], "a retry owed from an earlier instance of the stream");
  assert.deepEqual(one(st("video", "opening", { failedAt: 1 })), ["video:peer_track_reconnecting"]);
  assert.deepEqual(one(st("video", "starting", { failedAt: 1 })), ["video:peer_track_reconnecting"]);
  // Review of the repair, P1: a third start that is open now is not a scheduled retry.
  assert.deepEqual(one(st("video", "starting", { failedAt: 1, startTimeouts: 2 })), ["video:peer_track_starting"], "it timed out starting twice in a row; a subscription is open and has not started");
  assert.deepEqual(one(st("video", "opening", { failedAt: 1, startTimeouts: 2 })), ["video:peer_track_starting"]);
  assert.deepEqual(one(st("video", "starting", { failedAt: 1, startTimeouts: 1 })), ["video:peer_track_reconnecting"]);
  // The worse of two tracks of one kind: a scheduled wait outranks an open start.
  const two = new PeerTracks();
  two.sample(0, of([st("video", "starting", { failedAt: 1, startTimeouts: 2 }), st("video/hd", "retrying", { failedAt: 1 })]));
  assert.deepEqual(codes(two, 0), ["video:peer_track_waiting"]);
  assert.deepEqual(one(st("video", "opening", { failedAt: 1 }), refused("video", "reopen_rate")), ["video:peer_track_failed"]);
  assert.deepEqual(one(st("video", "opening", { failedAt: 1 }), refused("video", "retry_wait")), ["video:peer_track_waiting"]);
  assert.deepEqual(one(st("video", "parked", { failedAt: 1 })), [], "the person no longer lists it");
  assert.deepEqual(one(st("video", "parked"), refused("video", "reopen_rate")), ["video:peer_track_failed"], "listed again and the reopen was refused");
  assert.deepEqual(one(st("video", "some_new_phase", { failedAt: 1 })), [], "a phase this page does not know claims nothing");
  // Starting never turns unconfirmed with time: the bridge states that it has not started.
  const t = new PeerTracks();
  t.sample(0, of([st("video", "starting", { failedAt: 1 })]));
  t.sample(60_000, of([st("video", "starting", { failedAt: 1 })]));
  assert.deepEqual(codes(t, 60_000), ["video:peer_track_reconnecting"]);
});

test("tracks: a refusal lasts until the track is seen subscribed, a manifest drops it, or a stream is accepted", () => {
  const t = new PeerTracks();
  // The reader refused to admit a listed name: it has no state at all, only the report.
  t.report(0, refused("screen", "track_limit"));
  t.sample(0, of([st("video", "reading")]));
  assert.deepEqual(t.current(0), [{ kind: "screen", code: "peer_track_failed", reason: "track_limit" }]);
  t.sample(3_600_000, of([st("video", "reading")]));
  assert.deepEqual(codes(t, 3_600_000), ["screen:peer_track_failed"]);
  t.report(0, note({ kind: "manifest_applied", names: ["video", "screen"] })!);
  t.sample(0, of([st("video", "reading")]));
  assert.deepEqual(codes(t, 0), ["screen:peer_track_failed"], "still listed");
  t.report(0, note({ kind: "manifest_applied", names: ["video"] })!);
  t.sample(0, of([st("video", "reading")]));
  assert.deepEqual(codes(t, 0), []);
  // Seen subscribed.
  t.report(0, refused("video", "reopen_rate"));
  t.sample(0, of([st("video", "opening")]));
  assert.deepEqual(codes(t, 0), ["video:peer_track_failed"]);
  t.sample(500, of([st("video", "idle")]));
  t.sample(1_000, of([st("video", "opening")]));
  assert.deepEqual(codes(t, 1_000), [], "the old refusal does not come back");
  // A stream accepted: every refusal that still holds is reported again by the reader.
  t.report(0, refused("screen", "track_limit"));
  t.report(0, note({ kind: "accepted", epoch: "e2" })!);
  t.sample(0, of([st("video", "reading")]));
  assert.deepEqual(codes(t, 0), []);
  // A refusal with a name the page will not show is not kept under a made-up name.
  t.report(0, refused("a b", "track_limit"));
  t.sample(0, of([]));
  assert.deepEqual(codes(t, 0), []);
});

test("tracks: the list of tracks itself waiting or refused is trouble of the stream", () => {
  const t = new PeerTracks();
  t.sample(0, of([], { manifestWaiting: true }));
  assert.deepEqual(t.current(0), [{ kind: "stream", code: "peer_track_waiting", reason: "retry_wait" }]);
  t.report(0, refused("bridge.tracks", "retry_wait"));
  t.sample(500, of([], { manifestWaiting: false }));
  assert.deepEqual(codes(t, 500), [], "the retry was taken up");
  t.report(600, refused("bridge.tracks", "unavailable_retryable"));
  t.sample(1_000, of([]));
  assert.deepEqual(codes(t, 1_000), ["stream:peer_track_failed"]);
  t.report(1_100, note({ kind: "manifest_applied", names: [] })!);
  assert.deepEqual(codes(t, 1_100), []);
});

test("tracks: a track that fails again and again does not start over as reconnecting each time", () => {
  const t = new PeerTracks();
  t.sample(0, of([st("audio", "reading", { failedAt: 100 })]));
  t.sample(8_000, of([st("audio", "reading", { failedAt: 7_000 })]));
  assert.deepEqual(codes(t, 8_000), ["audio:peer_track_reconnecting"]);
  assert.deepEqual(codes(t, RECONNECT_SHOWN_MS + 1), ["audio:peer_track_unconfirmed"], "10 s from the first failure of the run");
  t.sample(16_000, of([st("audio", "reading", { failedAt: 15_000 })]));
  assert.deepEqual(codes(t, 16_000), ["audio:peer_track_unconfirmed"]);
  // Recovered in between: the next failure is a new run.
  t.sample(17_000, of([st("audio", "reading", { failedAt: 15_000, deliveredAt: 15_500 })]));
  t.sample(30_000, of([st("audio", "reading", { failedAt: 29_000, deliveredAt: 15_500 })]));
  assert.deepEqual(codes(t, 30_000), ["audio:peer_track_reconnecting"]);
});

test("tracks (repair review, P1): a failure with no recovery is kept across a reconnection of the same stream", () => {
  const accepted = (epoch: string) => note({ kind: "accepted", epoch })!;
  // The review's model: a failed track, the same stream accepted again, a fresh starting row.
  const t = new PeerTracks();
  t.report(0, accepted("e1"));
  t.sample(1_000, of([st("video", "reading", { failedAt: 100, deliveredAt: 90 }), st("audio", "reading", { failedAt: 100, deliveredAt: 90 })]));
  assert.deepEqual(codes(t, 1_000), ["audio:peer_track_reconnecting", "video:peer_track_reconnecting"]);
  // The connection is replaced: the reader has no tracks for a while.
  t.sample(1_500, of([]));
  assert.deepEqual(t.current(1_500), [
    { kind: "audio", code: "peer_track_reconnecting", reason: "Refused:start" },
    { kind: "video", code: "peer_track_reconnecting", reason: "Refused:start" },
  ]);
  t.sample(1_700, of(undefined));
  assert.deepEqual(codes(t, 1_700), ["audio:peer_track_reconnecting", "video:peer_track_reconnecting"]);
  // The same stream again. Its rows are new: no failure on record, nothing delivered.
  t.report(2_000, accepted("e1"));
  t.sample(2_000, of([st("video", "starting"), st("audio", "opening")]));
  assert.deepEqual(codes(t, 2_000), ["audio:peer_track_reconnecting", "video:peer_track_reconnecting"], "nothing was delivered: the line stays");
  t.sample(2_500, of([st("video", "reading"), st("audio", "idle")], { paints: 5 }));
  assert.deepEqual(codes(t, 2_500), ["audio:peer_track_reconnecting", "video:peer_track_reconnecting"], "subscribed is not delivered");
  assert.deepEqual(codes(t, 1_001 + RECONNECT_SHOWN_MS), ["audio:peer_track_unconfirmed", "video:peer_track_unconfirmed"], "the time runs from when the failure was first seen");
  // Each ends on its own evidence, as before the reconnection: audio on a frame, video on painted pictures.
  t.sample(3_000, of([st("video", "reading", { deliveredAt: 2_900 }), st("audio", "reading", { deliveredAt: 2_900 })], { paints: 5 }));
  assert.deepEqual(codes(t, 3_000), ["video:peer_track_reconnecting"]);
  t.sample(3_500, of([st("video", "reading", { deliveredAt: 3_400 }), st("audio", "reading", { deliveredAt: 3_400 })], { paints: 5 + PAINTS_TO_CONFIRM }));
  assert.deepEqual(codes(t, 3_500), []);
  // Recovered, the fresh rows have nothing left to keep.
  t.sample(4_000, of([]));
  assert.deepEqual(codes(t, 4_000), []);

  // A second start timeout on the new row reads as waiting, a retry as waiting, an ended track as failed.
  const p = new PeerTracks();
  p.report(0, accepted("e1"));
  p.sample(0, of([st("video", "reading", { failedAt: 100 })]));
  p.sample(100, of([st("video", "starting", { startTimeouts: 2 })]));
  assert.deepEqual(p.current(100), [{ kind: "video", code: "peer_track_starting", reason: "Refused:start" }]);
  p.sample(200, of([st("video", "retrying")]));
  assert.deepEqual(p.current(200), [{ kind: "video", code: "peer_track_waiting", reason: "Refused:start" }]);
  p.sample(300, of([st("video", "ended")]));
  assert.deepEqual(codes(p, 300), ["video:peer_track_failed"]);

  // Given up on three things only. Another stream:
  const other = new PeerTracks();
  other.report(0, accepted("e1"));
  other.sample(0, of([st("audio", "reading", { failedAt: 100 })]));
  other.sample(100, of([]));
  other.report(200, accepted("e2"));
  other.sample(200, of([st("audio", "starting")]));
  assert.deepEqual(codes(other, 200), [], "a new stream's tracks start over");
  // The person no longer lists the track (a manifest without it, or a parked row):
  const gone = new PeerTracks();
  gone.report(0, accepted("e1"));
  gone.sample(0, of([st("audio", "reading", { failedAt: 100 }), st("screen", "reading", { failedAt: 100 }), st("video", "reading", { failedAt: 100 })]));
  gone.report(100, note({ kind: "manifest_applied", names: ["audio", "video"] })!);
  gone.sample(100, of([st("audio", "reading", { failedAt: 100 }), st("video", "parked")]));
  assert.deepEqual(codes(gone, 100), ["audio:peer_track_reconnecting"], "the withdrawn screen share and the parked camera are not expected any more");
  gone.sample(200, of([st("audio", "reading", { failedAt: 100 }), st("video", "reading")]));
  assert.deepEqual(codes(gone, 200), ["audio:peer_track_reconnecting"], "listed again later, the camera starts over");
  // A refusal reported for a missing row is said once, as the refusal.
  const both = new PeerTracks();
  both.report(0, accepted("e1"));
  both.sample(0, of([st("audio", "reading", { failedAt: 100 })]));
  both.report(50, refused("audio", "exhausted"));
  both.sample(100, of([]));
  assert.deepEqual(both.current(100), [{ kind: "audio", code: "peer_track_failed", reason: "exhausted" }]);
});

test("tracks (repair review, P1): pictures of the outgoing rendition do not clear the one the player switched to", () => {
  // The review's model: the camera is on the tile and paints; the screen share failed. The player
  // chooses the screen share, and the pinned decoder goes on painting the camera until it catches up.
  const rows = (screen: number | undefined, camera = 1_000) => [st("video", "reading", { deliveredAt: camera }), st("screen", "reading", { failedAt: 100, deliveredAt: screen })];
  const t = new PeerTracks();
  t.sample(0, of(rows(undefined), { selected: "video", paints: 10 }));
  assert.deepEqual(codes(t, 0), ["screen:peer_track_reconnecting"]);
  t.sample(500, of(rows(undefined), { selected: "screen", paints: 11 }));
  // One frame of the screen share is delivered; the camera paints two more pictures.
  t.sample(1_000, of(rows(200, 1_500), { selected: "screen", paints: 12 }));
  t.sample(1_500, of(rows(200, 2_000), { selected: "screen", paints: 13 }));
  t.sample(2_000, of(rows(200, 2_500), { selected: "screen", paints: 14 }));
  assert.deepEqual(codes(t, 2_000), ["screen:peer_track_reconnecting"], "two more camera pictures after one screen frame prove nothing about the screen share");
  assert.deepEqual(codes(t, 1 + RECONNECT_SHOWN_MS), ["screen:peer_track_unconfirmed"]);
  // mjolnir-hqdn.6 (review of the second repair, P1): the screen share goes on delivering, sample
  // after sample, and cannot paint yet; the camera goes on painting. Frames that arrive are not
  // pictures, and the pictures are the camera's: nothing is cleared, however long it lasts.
  for (let i = 0; i < 40; i++) {
    const at = 2_500 + i * 500;
    t.sample(at, of(rows(300 + i * 100, 3_000 + i * 500), { selected: "screen", paints: 15 + i }));
    assert.deepEqual(codes(t, at), [at > RECONNECT_SHOWN_MS ? "screen:peer_track_unconfirmed" : "screen:peer_track_reconnecting"], `sample ${i}: a newer screen frame beside a new picture proves nothing about whose picture it is`);
  }
  // The tile empties: no outgoing rendition is painted any more. Pictures painted up to the
  // sample that finds it empty do not count either; those after it are the screen share's.
  t.sample(22_500, of(rows(4_400, 23_000), { selected: "screen", paints: 60, picture: false }));
  assert.deepEqual(codes(t, 22_500), ["screen:peer_track_unconfirmed"], "pictures painted before the tile emptied were painted while it was not known whose they were");
  t.sample(23_000, of(rows(4_500, 23_000), { selected: "screen", paints: 60 + PAINTS_TO_CONFIRM - 1 }));
  assert.deepEqual(codes(t, 23_000), ["screen:peer_track_unconfirmed"]);
  t.sample(23_500, of(rows(4_600, 23_000), { selected: "screen", paints: 60 + PAINTS_TO_CONFIRM }));
  assert.deepEqual(codes(t, 23_500), [], "painted on an emptied tile: the screen share's own pictures");

  // The count starts again at the switch: pictures counted for the track before it are not carried over.
  const base = new PeerTracks();
  const late = (camera: number) => [st("video", "reading", { failedAt: 100, deliveredAt: camera }), st("screen", "reading", { deliveredAt: 50 })];
  base.sample(0, of(late(200), { selected: "video", paints: 0 }));
  base.sample(500, of(late(300), { selected: "video", paints: 1 }));
  base.sample(1_000, of(late(400), { selected: "screen", paints: 2 }));
  assert.deepEqual(codes(base, 1_000), [], "no longer on the tile: its own delivery is its evidence");
  const back = new PeerTracks();
  back.sample(0, of(late(50), { selected: "screen", paints: 0 }));
  back.sample(500, of(late(200), { selected: "video", paints: 1 }));
  back.sample(1_000, of(late(200), { selected: "video", paints: 2 }));
  back.sample(1_500, of(late(200), { selected: "video", paints: 3 }));
  assert.deepEqual(codes(back, 1_500), ["video:peer_track_reconnecting"], "switched to: pictures alone, with no newer frame of it, are the other rendition's");
  back.sample(2_000, of(late(300), { selected: "video", paints: 4 }));
  back.sample(2_500, of(late(400), { selected: "video", paints: 5 }));
  assert.deepEqual(codes(back, 2_500), ["video:peer_track_reconnecting"], "and with newer frames of it, they may still be the other rendition's");
  // A tile that goes off screen ends it as an empty tile does: nothing is painted there.
  back.sample(3_000, of(late(500), { selected: "video", paints: 6, visible: false }));
  assert.deepEqual(codes(back, 3_000), [], "off screen: its own delivery is its evidence");

  // Off screen ends a switch for a track that has delivered nothing yet as well: when the tile
  // is shown again, the pictures on it are the chosen track's and count.
  const hidden = new PeerTracks();
  const silent = (at?: number) => [st("video", "reading"), st("screen", "reading", { failedAt: 100, ...(at === undefined ? {} : { deliveredAt: at }) })];
  hidden.sample(0, of(silent(), { selected: "video", paints: 0 }));
  hidden.sample(500, of(silent(), { selected: "screen", paints: 5 }));
  hidden.sample(1_000, of(silent(), { selected: "screen", paints: 10, visible: false }));
  hidden.sample(1_500, of(silent(200), { selected: "screen", paints: 10 }));
  hidden.sample(2_000, of(silent(300), { selected: "screen", paints: 10 + PAINTS_TO_CONFIRM }));
  assert.deepEqual(codes(hidden, 2_000), [], "shown again after being off screen: what is painted is the chosen track's");

  // Switched there and back while a picture stayed on the tile. Each track was off the tile for
  // a sample, where its own delivery is its evidence; the one switched to is not cleared by pictures.
  const twice = new PeerTracks();
  const both = (camera: number, screen: number) => [st("video", "reading", { failedAt: 100, deliveredAt: camera }), st("screen", "reading", { failedAt: 100, deliveredAt: screen })];
  twice.sample(0, of(both(0, 0), { selected: "video", paints: 0 }));
  twice.sample(500, of(both(0, 300), { selected: "screen", paints: 3 }));
  twice.sample(1_000, of(both(0, 400), { selected: "screen", paints: 6 }));
  assert.deepEqual(codes(twice, 1_000), ["video:peer_track_reconnecting", "screen:peer_track_reconnecting"], "the camera has delivered nothing; the screen share's pictures may be the camera's");
  twice.sample(1_500, of(both(500, 400), { selected: "video", paints: 9 }));
  assert.deepEqual(codes(twice, 1_500), ["video:peer_track_reconnecting"], "the screen share left the tile having delivered; the camera is switched to with a picture there");
  twice.sample(2_000, of(both(600, 400), { selected: "video", paints: 12 }));
  assert.deepEqual(codes(twice, 2_000), ["video:peer_track_reconnecting"]);

  // A tile with no picture has no outgoing rendition painting: from there pictures count as before.
  const cleared = new PeerTracks();
  cleared.sample(0, of(rows(undefined), { selected: "video", paints: 10 }));
  cleared.sample(500, of(rows(200), { selected: "screen", paints: 10, picture: false }));
  cleared.sample(1_000, of(rows(200), { selected: "screen", paints: 11 }));
  assert.deepEqual(codes(cleared, 1_000), ["screen:peer_track_reconnecting"]);
  cleared.sample(1_500, of(rows(200), { selected: "screen", paints: 12 }));
  assert.deepEqual(codes(cleared, 1_500), [], "no newer frame is needed: the pictures are evidence enough here");
  // A first choice is not a switch: with none chosen, the player was painting no rendition.
  const first = new PeerTracks();
  first.sample(0, of(rows(200), { selected: undefined, paints: 0 }));
  first.sample(500, of(rows(200), { selected: "screen", paints: 1 }));
  first.sample(1_000, of(rows(200), { selected: "screen", paints: 2 }));
  assert.deepEqual(codes(first, 1_000), []);
});

test("tracks: one line per kind, the worst of its tracks; names the page will not show are skipped; probe reports change nothing shown", () => {
  const t = new PeerTracks();
  t.sample(0, of([st("video", "starting", { failedAt: 1 }), st("video/hd", "ended"), st("audio", "retrying"), st("a b", "ended"), st("video", "ended")]));
  assert.deepEqual(codes(t, 0), ["audio:peer_track_waiting", "video:peer_track_failed"]);
  const quiet = new PeerTracks();
  for (const kind of ["probe_failed", "probe_timeout", "probe_refused", "manifest_refused", "track_failed", "track_refreshed"]) quiet.report(0, note({ kind, track: kind.startsWith("track") ? "video" : undefined, error: "Refused:start", action: "resubscribe" })!);
  quiet.sample(0, of([st("video", "reading")]));
  assert.deepEqual(codes(quiet, 0), [], "what is shown comes from the bridge's state; a report alone starts nothing");
});

// ---------- mjolnir-hqdn.2: a person's video that failed in this browser ----------

test("video retry: a held failure is built again after 1 s, 5 s and 15 s from the sample that saw it, then given up; a press gives the tries back", () => {
  assert.deepEqual([...VIDEO_RETRY_AFTER_MS], [1_000, 5_000, 15_000]);
  const v = new VideoRetry();
  assert.equal(v.sample(0, false), false);
  assert.equal(v.state, "none");
  let at = 10_000;
  for (const wait of VIDEO_RETRY_AFTER_MS) {
    assert.equal(v.sample(at, true), false, "seen: not built in the same sample");
    assert.equal(v.state, "trying");
    assert.equal(v.sample(at + wait - 1, true), false);
    assert.equal(v.sample(at + wait, true), true, `built ${wait} ms after it was seen`);
    assert.equal(v.state, "none", "the path that held the failure is gone");
    at += wait + 500;
    assert.equal(v.sample(at - 250, false), false, "the new path, before it fails");
  }
  assert.equal(v.sample(at, true), false);
  assert.equal(v.state, "given_up");
  assert.equal(v.sample(at + 3_600_000, true), false, "never by itself");
  assert.equal(v.state, "given_up");
  // The person asks.
  v.again(at + 3_600_001);
  assert.equal(v.state, "trying");
  assert.equal(v.sample(at + 3_600_001, true), true, "at the next sample");
  // That was the first try of a new round: the next waits five seconds, the one after fifteen.
  assert.equal(v.sample(at + 3_600_500, true), false);
  assert.equal(v.state, "trying");
  assert.equal(v.sample(at + 3_605_499, true), false);
  assert.equal(v.sample(at + 3_605_500, true), true);
  assert.equal(v.sample(at + 3_606_000, true), false);
  assert.equal(v.sample(at + 3_621_000, true), true);
  assert.equal(v.sample(at + 3_621_500, true), false);
  assert.equal(v.state, "given_up");
});

test("video retry: a failure that goes by itself costs no try; a press with nothing held builds nothing; tries are forgotten after 30 s clear", () => {
  const v = new VideoRetry();
  // The pin cleared the failure itself (a new stream) before the wait was over.
  assert.equal(v.sample(0, true), false);
  assert.equal(v.sample(500, false), false);
  assert.equal(v.state, "none");
  assert.equal(v.sample(900, true), false);
  assert.equal(v.sample(1_899, true), false, "the wait is counted from when this failure was seen, not the earlier one");
  assert.equal(v.sample(1_900, true), true);
  // One try used. Clear for less than the time: the next is the second (five seconds).
  assert.equal(v.sample(2_000, false), false);
  assert.equal(v.sample(2_000 + VIDEO_RETRY_FORGIVEN_MS - 1, false), false);
  assert.equal(v.sample(40_000, true), false);
  assert.equal(v.sample(44_999, true), false);
  assert.equal(v.sample(45_000, true), true);
  // Clear for the whole time: the next is the first again.
  assert.equal(v.sample(45_500, false), false);
  assert.equal(v.sample(45_500 + VIDEO_RETRY_FORGIVEN_MS, false), false);
  assert.equal(v.sample(80_000, true), false);
  assert.equal(v.sample(81_000, true), true);
  // A press with nothing held.
  v.again(82_000);
  assert.equal(v.state, "none");
  assert.equal(v.sample(82_000, false), false);
});

test("video (mjolnir-hqdn.2): the line for a failure says whether it is being tried again, was given up, or is not one this page can try", () => {
  const v = new PeerVideo();
  assert.equal(v.update(0, tile(undefined, { error: true, retry: "trying" })), "peer_video_retrying");
  assert.equal(v.update(500, tile(undefined, { error: true, retry: "given_up" })), "peer_video_gave_up");
  assert.equal(v.update(1_000, tile(undefined, { error: true, retry: "none" })), "peer_video_error");
  assert.equal(v.update(1_500, tile(undefined, { error: true })), "peer_video_error");
  // Off, and off screen, outrank it as before: nothing is said about a failure there.
  assert.equal(v.update(2_000, tile(undefined, { error: true, retry: "trying", offered: false })), "peer_video_off");
  assert.equal(v.update(2_500, tile(undefined, { retry: "trying", visible: false })), "peer_video_paused");
  // With no error the retry state says nothing: the picture decides.
  assert.equal(v.update(3_000, tile(1_000, { retry: "trying" })), "peer_video_still");
  assert.equal(v.update(3_500, tile(2_000, { retry: "trying" })), "peer_video_playing");
  assert.notEqual(text("peer_video_retrying"), text("peer_video_gave_up"));
  assert.match(text("peer_video_gave_up"), /Reconnect/);
  assert.doesNotMatch(text("peer_video_error"), /Reconnect/, "nothing is promised for a failure this page does not try");
});
