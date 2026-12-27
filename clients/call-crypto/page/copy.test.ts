// SPDX-License-Identifier: AGPL-3.0-or-later
// Every code the page can show has text (mjolnir-rurh.5.3: a guest saw the raw name `guest_ready`).
// The compiler checks the same through `StatusCode`; this reads the sources, so it also holds where
// types are stripped, and it names the code that is missing. Transport-free; node --test and bun.
import { test } from "node:test";
import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { KIND_TEXT, REASON_TEXT, STATE_TEXT, text, trackText, type StatusCode } from "./copy.ts";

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
