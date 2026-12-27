// SPDX-License-Identifier: AGPL-3.0-or-later
// What the page says about a remote person (mjolnir-rurh.5.3). Transport-free; node --test and bun.
import { test } from "node:test";
import assert from "node:assert/strict";
import { PeerTracks, PeerVideo, RECONNECT_SHOWN_MS, SETTLE_MS, VIDEO_STALL_MS, WAITING_SHOWN_MS, note, noteLine, safeReason, safeTrack, trackKind } from "./peer-view.ts";

// ---------- remote video ----------
test("video: no catalog claims nothing; a catalog with no video is off, never playing", () => {
  const v = new PeerVideo();
  assert.equal(v.update(0, undefined, 0), undefined);
  assert.equal(v.update(500, false, 0), "peer_video_off", "the 2026-12-26 case: Firefox sent audio and no video");
  assert.equal(v.update(60_000, false, 0), "peer_video_off");
});

test("video: offered is waiting until a picture is decoded, playing while pictures arrive, stalled after 3 s without one", () => {
  const v = new PeerVideo();
  assert.equal(v.update(0, true, 0), "peer_video_waiting");
  assert.equal(v.update(5_000, true, 0), "peer_video_waiting", "never stalled before the first picture");
  assert.equal(v.update(5_500, true, 12), "peer_video_playing");
  assert.equal(v.update(5_500 + VIDEO_STALL_MS, true, 12), "peer_video_playing");
  assert.equal(v.update(5_501 + VIDEO_STALL_MS, true, 12), "peer_video_stalled");
  assert.equal(v.update(20_000, true, 13), "peer_video_playing", "one new picture recovers");
});

test("video: a camera turned off and on again waits for a new picture; old pictures do not count", () => {
  const v = new PeerVideo();
  v.update(0, true, 40);
  assert.equal(v.update(500, false, 40), "peer_video_off");
  assert.equal(v.update(1_000, true, 40), "peer_video_waiting");
  assert.equal(v.update(1_500, true, 41), "peer_video_playing");
  // Pictures already decoded when the first catalog is read count as playing.
  assert.equal(new PeerVideo().update(0, true, 7), "peer_video_playing");
});

// ---------- bridge reports ----------
test("note: only the bridge's own error forms pass; an Error message, a URL or an odd track name never does", () => {
  assert.equal(safeReason("Refused:start"), "Refused:start");
  assert.equal(safeReason("Failure:replay"), "Failure:replay");
  assert.equal(safeReason("exhausted"), "exhausted");
  for (const bad of ["WebTransport https://relay.example:443/?jwt=SENTINEL failed", "Refused:start extra", "Refused:", "a b", "", undefined, 7, "x".repeat(41)]) {
    assert.equal(safeReason(bad), "other", String(bad));
  }
  assert.equal(safeTrack("video/hd"), "video/hd");
  assert.equal(safeTrack(undefined), "");
  for (const bad of ["a b", "x\ny", "<b>", "é", "t".repeat(65), 5]) assert.equal(safeTrack(bad), "unnamed", String(bad));
  assert.deepEqual(["audio", "audio/data", "video", "video/hd", "screen", "catalog.json", ""].map(trackKind), ["audio", "audio", "video", "video", "screen", "stream", "stream"]);
});

test("note: reports the page shows or logs are kept, checked; every other report is dropped", () => {
  assert.deepEqual(note({ kind: "track_failed", track: "video", error: "Refused:start", action: "resubscribe" }), { event: "track_failed", track: "video", kind: "video", reason: "Refused:start", action: "resubscribe" });
  assert.deepEqual(note({ kind: "track_refused", track: "audio", reason: "exhausted" }), { event: "track_refused", track: "audio", kind: "audio", reason: "exhausted", action: "none" });
  assert.deepEqual(note({ kind: "track_failed", track: "audio", error: "socket closed: https://h/?jwt=SENTINEL", action: "unavailable_retryable" })!.reason, "other");
  assert.equal(note({ kind: "probe_timeout" })!.track, "");
  for (const kind of ["frame_refused", "group_ended", "track_parked", "refreshed", "metadata_difference", "anything"]) assert.equal(note({ kind, track: "video" }), undefined, kind);
});

test("console line: names the person, the event, the track, the reason and what happens next; nothing else", () => {
  const n = note({ kind: "track_failed", track: "video", error: "Refused:start", action: "resubscribe" })!;
  assert.equal(noteLine("guest-Ab12", n), "call: remote guest-Ab12 track_failed track=video reason=Refused:start next=resubscribe");
  assert.equal(noteLine("guest-Ab12", note({ kind: "probe_timeout" })!), "call: remote guest-Ab12 probe_timeout reason=none");
  assert.equal(noteLine("a b\n", n), "call: remote unnamed track_failed track=video reason=Refused:start next=resubscribe");
  const leak = noteLine("g", note({ kind: "track_failed", track: "t?jwt=SENTINEL", error: "https://h/?jwt=SENTINEL", action: "x y" })!)!;
  assert.ok(!/SENTINEL|https|jwt/.test(leak), leak);
  assert.equal(noteLine("g", note({ kind: "track_reopened", track: "video" })!), undefined, "a track coming back is not a warning");
  assert.equal(noteLine("g", note({ kind: "accepted" })!), undefined);
});

// ---------- per-person track trouble ----------
const failed = (track: string, action = "resubscribe") => note({ kind: "track_failed", track, error: "Refused:start", action })!;
const codes = (t: PeerTracks, now: number) => t.current(now).map((x) => `${x.kind}:${x.code}`);

test("tracks: a replaced subscription is reconnecting for 10 s; with nothing arriving it becomes silent and is never dropped", () => {
  const t = new PeerTracks();
  assert.deepEqual(t.current(0), []);
  t.report(1_000, failed("video"));
  assert.deepEqual(t.current(1_000), [{ kind: "video", code: "peer_track_reconnecting", reason: "Refused:start" }]);
  t.report(9_000, failed("video"));
  assert.deepEqual(codes(t, 9_000 + RECONNECT_SHOWN_MS), ["video:peer_track_reconnecting"], "a repeat failure restarts the time");
  assert.deepEqual(codes(t, 9_001 + RECONNECT_SHOWN_MS), ["video:peer_track_silent"]);
  // mjolnir-a8tt: a retry may never happen. With no pictures counted, a day later it still says so.
  for (let now = 20_000; now < 86_400_000; now += 3_600_000) t.media(now, "video", 500);
  assert.deepEqual(codes(t, 86_400_000), ["video:peer_track_silent"]);
});

test("tracks: trouble ends when media of that kind is counted after the failure, not by media from before it", () => {
  const t = new PeerTracks();
  t.report(10_000, failed("video"));
  t.report(10_000, failed("audio"));
  // Pictures still leaving the player's buffer just after the failure prove nothing.
  t.media(10_500, "video", 101);
  t.media(11_000, "video", 104);
  t.media(10_000 + SETTLE_MS - 1, "video", 110);
  assert.deepEqual(codes(t, 12_000), ["audio:peer_track_reconnecting", "video:peer_track_reconnecting"]);
  // The first sample after the settle time is only the starting count.
  t.media(10_000 + SETTLE_MS, "video", 110);
  t.media(12_500, "video", 110);
  assert.deepEqual(codes(t, 12_500), ["audio:peer_track_reconnecting", "video:peer_track_reconnecting"]);
  t.media(13_000, "video", 111);
  assert.deepEqual(codes(t, 13_000), ["audio:peer_track_reconnecting"], "video came back; audio is judged by its own count");
  // A counter that starts again from zero (a new player) is a new starting count, not a recovery.
  t.media(13_000, "audio", 9_000);
  t.media(13_500, "audio", 0);
  assert.deepEqual(codes(t, 13_500), ["audio:peer_track_reconnecting"]);
  t.media(14_000, "audio", 320);
  assert.deepEqual(codes(t, 14_000), []);
  // A later failure needs later media.
  t.report(20_000, failed("audio"));
  t.media(20_100, "audio", 640);
  assert.deepEqual(codes(t, 20_100), ["audio:peer_track_reconnecting"]);
});

test("tracks: held for a retry is waiting, then silent; refused or exhausted is failed; a reopened track is only reconnecting again", () => {
  const t = new PeerTracks();
  t.report(0, failed("audio", "unavailable_retryable"));
  assert.deepEqual(t.current(RECONNECT_SHOWN_MS + 1), [{ kind: "audio", code: "peer_track_waiting", reason: "Refused:start" }]);
  assert.deepEqual(codes(t, WAITING_SHOWN_MS + 1), ["audio:peer_track_silent"]);
  t.report(0, note({ kind: "track_refused", track: "audio", reason: "retry_wait" })!);
  assert.deepEqual(codes(t, 1), ["audio:peer_track_waiting"], "a refusal that schedules a retry is not final");
  t.report(0, note({ kind: "track_refused", track: "video", reason: "exhausted" })!);
  t.report(0, note({ kind: "track_exhausted", track: "audio" })!);
  assert.deepEqual(t.current(3_600_000), [
    { kind: "audio", code: "peer_track_failed", reason: "exhausted" },
    { kind: "video", code: "peer_track_failed", reason: "exhausted" },
  ]);
  t.report(3_600_001, note({ kind: "track_reopened", track: "video" })!);
  assert.deepEqual(codes(t, 3_600_001), ["audio:peer_track_failed", "video:peer_track_reconnecting"]);
  assert.deepEqual(codes(t, 3_600_002 + RECONNECT_SHOWN_MS), ["audio:peer_track_failed", "video:peer_track_silent"]);
  // A track that was never in trouble and is reopened (camera off, then on) shows nothing.
  t.report(3_700_000, note({ kind: "track_reopened", track: "screen" })!);
  assert.equal(codes(t, 3_700_000).includes("screen:peer_track_reconnecting"), false);
});

test("tracks: the same stream accepted again ends nothing (mjolnir-a8tt); a stream with another epoch starts over", () => {
  const t = new PeerTracks();
  t.report(0, note({ kind: "accepted", epoch: "E1" })!);
  t.report(1_000, note({ kind: "track_exhausted", track: "video" })!);
  t.report(1_000, failed("audio", "unavailable_retryable"));
  t.report(5_000, note({ kind: "accepted", epoch: "E1" })!);
  assert.deepEqual(codes(t, 5_000), ["audio:peer_track_reconnecting", "video:peer_track_reconnecting"]);
  assert.deepEqual(codes(t, 5_001 + RECONNECT_SHOWN_MS), ["audio:peer_track_silent", "video:peer_track_silent"], "the retry that never ran stays visible");
  t.media(8_000, "audio", 10);
  t.media(8_500, "audio", 20);
  assert.deepEqual(codes(t, 5_001 + RECONNECT_SHOWN_MS), ["video:peer_track_silent"]);
  t.report(60_000, note({ kind: "accepted", epoch: "E2" })!);
  assert.deepEqual(codes(t, 60_000), []);
  // An accepted report with no epoch cannot be the same stream.
  t.report(61_000, failed("video"));
  t.report(62_000, note({ kind: "accepted" })!);
  assert.deepEqual(codes(t, 62_000), []);
});

test("tracks: a manifest ends trouble for tracks it no longer lists and for the manifest track; a catalog without video ends video trouble", () => {
  const t = new PeerTracks();
  t.report(0, note({ kind: "track_exhausted", track: "screen" })!);
  t.report(0, note({ kind: "track_exhausted", track: "video" })!);
  t.report(0, note({ kind: "track_refused", track: "bridge.tracks", reason: "ended" })!);
  assert.deepEqual(codes(t, 0), ["video:peer_track_failed", "screen:peer_track_failed", "stream:peer_track_failed"]);
  t.report(1, note({ kind: "manifest_applied", names: ["audio", "video", "catalog.json"] })!);
  assert.deepEqual(codes(t, 1), ["video:peer_track_failed"], "still listed, still failed");
  t.withdrawn("video");
  assert.deepEqual(codes(t, 1), []);
  assert.deepEqual(note({ kind: "manifest_applied", names: ["audio", "a b", 7 as unknown as string] })!.names, ["audio", "unnamed", "unnamed"]);
  assert.deepEqual(note({ kind: "manifest_applied" })!.names, []);
});

test("tracks: one line per kind, the worst of its tracks; stream-level probe reports change nothing shown", () => {
  const t = new PeerTracks();
  t.report(0, failed("video/hd"));
  t.report(0, note({ kind: "track_refused", track: "video/sd", reason: "reopen_rate" })!);
  t.report(0, note({ kind: "probe_timeout" })!);
  t.report(0, note({ kind: "manifest_refused", reason: "stale" })!);
  assert.deepEqual(t.current(0), [{ kind: "video", code: "peer_track_failed", reason: "reopen_rate" }]);
});
