// SPDX-License-Identifier: AGPL-3.0-or-later
// Every code the page can show has text (mjolnir-rurh.5.3: a guest saw the raw name `guest_ready`).
// The compiler checks the same through `StatusCode`; this reads the sources, so it also holds where
// types are stripped, and it names the code that is missing. Transport-free; node --test and bun.
import { test } from "node:test";
import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { KIND_TEXT, REASON_TEXT, SCREEN_TEXT, STATE_TEXT, text, trackText, videoLine, type StatusCode } from "./copy.ts";

// Run from clients/call-crypto (scripts/test.sh) or from this directory.
const here = existsSync("page/copy.ts") ? "page" : ".";
const source = (rel: string) => readFileSync(join(here, rel), "utf8");
const literals = (s: string) => [...s.matchAll(/"([a-z][a-z0-9_]*)"/g)].map((m) => m[1]!);
/** The string members of `export type <name> = ...;` in a source file. */
function union(rel: string, name: string): string[] {
  const m = new RegExp(`export type ${name} =([^;]*);`).exec(source(rel));
  assert.ok(m, `${rel} declares ${name}`);
  const members = literals(m[1]!);
  assert.ok(members.length > 0, `${name} has string members`);
  return members;
}
const table: Record<string, string> = STATE_TEXT;

test("copy: every code of every typed set the page shows has text", () => {
  const sets: [string, string][] = [
    ["../call/session.ts", "SessionState"],
    ["../call/media-state.ts", "VideoCode"],
    ["../call/media-state.ts", "AudioCode"],
    ["../call/admission.ts", "RefreshError"],
    ["../call/invite.ts", "InviteError"],
    ["../call/credential.ts", "ImportError"],
    ["../call/owner-token.ts", "OwnerMintError"],
    ["../call/owner-invites.ts", "OwnerInviteError"],
    ["../call/relay-config.ts", "RelayError"],
    ["./peer-view.ts", "PeerVideoCode"],
    ["./peer-view.ts", "TrackCode"],
    ["./copy.ts", "PageCode"],
    ["./copy.ts", "PeerCode"],
    ["./copy.ts", "ReceiveCode"],
  ];
  let checked = 0;
  for (const [rel, name] of sets) {
    for (const code of union(rel, name)) {
      assert.ok(Object.hasOwn(table, code), `${name} "${code}" (${rel}) has no text in copy.ts`);
      checked++;
    }
  }
  assert.ok(checked >= 60, `read ${checked} codes`);
  for (const reason of union("../call/media-state.ts", "VideoReason")) assert.ok(Object.hasOwn(REASON_TEXT, reason), `VideoReason "${reason}" has no text`);
});

test("copy: every code-shaped word in the page's own sources has text, so none is shown as its raw name", () => {
  // In app.ts and call-session.ts a quoted word with an underscore is a code: element ids use hyphens.
  // The exceptions are named: a start-state kind, and the session's console-only log codes.
  const notShown: Record<string, string[]> = {
    "./app.ts": ["invite_error"],
    "./call-session.ts": ["relay_connect_failed", "reader_failed", "rendition_failed"],
  };
  for (const [rel, skip] of Object.entries(notShown)) {
    const codes = literals(source(rel)).filter((w) => w.includes("_") && !skip.includes(w));
    assert.ok(codes.length > 0, `${rel} was read`);
    for (const code of codes) assert.ok(Object.hasOwn(table, code), `${rel} uses "${code}", which has no text in copy.ts`);
  }
  assert.ok(literals(source("./app.ts")).includes("guest_ready"), "the code that was once shown raw is among those read");
});

test("copy: text is words for a person, never the code, and only the receive-ok state is silent", () => {
  for (const [code, words] of Object.entries(table)) {
    if (code === "audio_receive_ok") {
      assert.equal(words, "");
      continue;
    }
    assert.ok(words.length >= 8 && /^[A-Z]/.test(words), `${code}: "${words}"`);
    assert.ok(!/[a-z]_[a-z]/.test(words.replace(/`[^`]*`/g, "")), `${code}: text holds a raw code: "${words}"`);
    assert.notEqual(words, code);
  }
  assert.equal(text("guest_ready"), "Ready. Join the call when you want to.");
  assert.match(text("owner_ready"), /^Ready\. /, "the owner's and the guest's lines open the same way");
  assert.equal(text("bogus_code" as StatusCode), "bogus_code", "an unknown code is at least visible, not blank");
});

test("copy: a missing remote video and a failing track read differently from video that plays", () => {
  const video = [text("peer_video_off"), text("peer_video_waiting"), text("peer_video_stalled"), text("peer_video_paused"), text("peer_video_error"), text("peer_video_playing"), text("ready")];
  assert.equal(new Set(video).size, video.length);
  assert.ok(!/play/i.test(text("ready")), "a connected stream is not called playing: its video may be missing");
  assert.match(text("peer_video_off"), /No video/);
  assert.match(text("video_codec_unsupported"), /cannot be sent from this browser/);
  for (const kind of Object.keys(KIND_TEXT) as (keyof typeof KIND_TEXT)[]) {
    for (const code of ["peer_track_reconnecting", "peer_track_waiting", "peer_track_unconfirmed", "peer_track_failed"] as const) {
      const words = trackText({ kind, code });
      assert.ok(words.includes(KIND_TEXT[kind]) && !words.includes("%s"), words);
    }
  }
  // Review 2026-12-27. A track with no evidence either way is not called broken, and names what
  // else it may be (finding 5). Only the browser's own refusal reads as "cannot encode" (finding 2).
  assert.match(text("peer_track_unconfirmed"), /has not been seen to recover.*muted or idle/);
  assert.ok(!/stopped|failed|No /.test(text("peer_track_unconfirmed")));
  assert.match(text("video_encoder_error"), /not being sent.*encoder reported an error/);
  assert.ok(!/H\.264|cannot encode|could not encode/.test(text("video_encoder_error")));
  assert.match(text("video_unavailable"), /not being sent right now/);
  assert.ok(!/encode|H\.264|browser/.test(text("video_unavailable")), "missing output and a timer never read as a codec problem");
  assert.ok(!/play/i.test(text("peer_video_paused") + text("peer_video_stalled") + text("peer_video_waiting")));
});

// ---------- review of the repair, P1: every line is true of the state it is shown in ----------
const VIDEO_CODES = union("../call/media-state.ts", "VideoCode");

test("copy (repair review): the screen share's line never speaks of the camera, and the camera's never of the screen", () => {
  for (const code of VIDEO_CODES) {
    assert.ok(Object.hasOwn(SCREEN_TEXT, code), `screen share has no text for ${code}`);
    const [camera, screen] = [videoLine("camera", code as never), videoLine("screen", code as never)];
    assert.ok(!/camera/i.test(screen), `${code}, screen share: "${screen}"`);
    assert.ok(!/screen|shar/i.test(camera), `${code}, camera: "${camera}"`);
    if (code !== "video_idle") assert.notEqual(screen, camera, `${code}: the two lines stand side by side and must differ`);
  }
  // The line the review saw beside "Camera live (H.264)." after a refused screen share.
  assert.equal(videoLine("screen", "video_permission_denied"), "Screen sharing was not allowed, or the picker was closed.");
  assert.equal(videoLine("camera", "video_permission_denied"), "Camera permission was denied.");
  // A screen share that works, one that was stopped, and one that timed out, beside a live camera.
  assert.equal(videoLine("screen", "video_live"), "Sharing your screen (H.264).");
  assert.equal(videoLine("screen", "video_disabled"), "Screen sharing stopped.");
  assert.equal(videoLine("screen", "video_unavailable", "startup_timeout"), "Your screen share is not being sent right now. It did not start within 10 seconds.");
  assert.equal(videoLine("camera", "video_unavailable", "startup_timeout"), "Your camera video is not being sent right now. It did not start within 10 seconds.");
  // Nothing was ever shared: no line, and no reason dangling after an empty one.
  assert.equal(videoLine("screen", "video_idle"), "");
  assert.equal(videoLine("screen", "video_idle", "unknown"), "");
});

test("copy (repair review): a camera that is switched off says so, not that it is muted", () => {
  assert.equal(videoLine("camera", "video_disabled"), "Camera off: you switched it off.");
  assert.ok(!/muted/i.test(videoLine("camera", "video_disabled")), "the device is not held at all");
});

test("copy (repair review): a refused codec names the settings that were tried; a setup failure does not blame the encoder", () => {
  for (const slot of ["camera", "screen"] as const) {
    const refusedLine = videoLine(slot, "video_codec_unsupported");
    assert.match(refusedLine, /refused every H\.264 setting this page tried/, slot);
    assert.ok(!/could not encode/.test(refusedLine), "it says what was refused, not what the browser can do in general");
    const setup = videoLine(slot, "video_unavailable", "setup_failed");
    assert.match(setup, /It could not be set up in this browser\.$/, slot);
    assert.ok(!/encoder/i.test(setup), `${slot}: no encoder existed to report anything: "${setup}"`);
    assert.match(videoLine(slot, "video_encoder_error"), /video encoder reported an error/);
  }
});

test("copy (repair review): no connection is said only of having none; a publishing failure says watching goes on", () => {
  assert.match(text("reconnect_failed"), /^No connection to the relay\./);
  assert.match(text("publish_failed"), /could not be published/);
  assert.match(text("publish_failed"), /You can still watch\./);
  assert.ok(!/no connection/i.test(text("publish_failed")));
  assert.match(text("reconnect_kept"), /current connection is still active/);
});

test("copy (repair review): a track that is starting is not said to wait for a retry, and neither line counts failures", () => {
  const starting = trackText({ kind: "video", code: "peer_track_starting" });
  const waiting = trackText({ kind: "screen", code: "peer_track_waiting" });
  assert.equal(starting, "Waiting for this person's video to start.");
  assert.equal(waiting, "Waiting to retry this person's screen share.");
  for (const line of [starting, waiting]) assert.ok(!/several|times|again and again|failed/i.test(line), `"${line}" claims a history the state does not hold`);
  assert.equal(trackText({ kind: "stream", code: "peer_track_waiting" }), "Waiting to retry this person's stream.");
});
