// SPDX-License-Identifier: AGPL-3.0-or-later
// Every code the page can show has text (mjolnir-rurh.5.3: a guest saw the raw name `guest_ready`).
// The compiler checks the same through `StatusCode`; this reads the sources, so it also holds where
// types are stripped, and it names the code that is missing. Transport-free; node --test and bun.
import { test } from "node:test";
import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { BUTTON_TEXT, JOIN_NOTICE, KIND_TEXT, PHASE_TEXT, REASON_TEXT, SCREEN_TEXT, STATE_TEXT, deviceButton, deviceLine, text, trackText, videoLine, type StatusCode } from "./copy.ts";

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
    ["./copy.ts", "LimitCode"],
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

// ---------- mjolnir-hqdn.5: a device's line and button, for every phase and every code ----------
// Review of repair 2, P0: "Microphone off." was shown while the microphone was acquired. The words
// are chosen by the phase (call/media-state.ts, DevicePhase); these tests go through every phase
// with every code and reason, including pairs the session never produces together.

const PHASES = union("../call/media-state.ts", "DevicePhase");
const AUDIO_CODES = union("../call/media-state.ts", "AudioCode");
const REASONS = [undefined, ...union("../call/media-state.ts", "VideoReason")];
/** The words claim the device is off. "Switching off" and "stopping" are not that claim. */
const saysOff = (words: string) => /\boff\b|\bmuted\b|^Screen sharing stopped\.$/i.test(words.replace(/switching off/gi, ""));
const saysLive = (words: string) => /\blive\b|^Sharing your screen/i.test(words);
function everyLine(fn: (at: { kind: "camera" | "microphone" | "screen"; phase: string; code: string; line: string; button: string }) => void) {
  let rows = 0;
  for (const kind of ["camera", "microphone", "screen"] as const)
    for (const phase of PHASES)
      for (const code of kind === "microphone" ? AUDIO_CODES : VIDEO_CODES)
        for (const reason of kind === "microphone" ? [undefined] : REASONS) {
          fn({ kind, phase, code, line: deviceLine(kind, phase as never, code as never, reason as never), button: BUTTON_TEXT[kind][phase as never] });
          rows += 1;
        }
  assert.equal(rows, 6 * (10 * 7 + 7 + 10 * 7));
}

test("copy (mjolnir-hqdn.5): the Join screen says in plain words that both devices turn on", () => {
  assert.equal(JOIN_NOTICE, "When you join, your camera and microphone turn on. You can switch either one off with its button as soon as you have pressed Join.");
});

test("copy (mjolnir-hqdn.5): the starting, waiting and switching-off words, exactly", () => {
  assert.deepEqual(PHASE_TEXT, {
    camera: { waiting: "Camera on, not started yet. It starts as soon as this device can send to the call.", starting: "Camera starting…", stopping: "Camera switching off…" },
    microphone: { waiting: "Microphone on, not started yet. It starts as soon as this device can send to the call.", starting: "Microphone starting…", stopping: "Microphone switching off…" },
    screen: { waiting: "Screen share starting…", starting: "Screen share starting…", stopping: "Screen share stopping…" },
  });
  assert.deepEqual(BUTTON_TEXT, {
    camera: { off: "Camera: off", waiting: "Camera: on, not started", starting: "Camera: starting…", live: "Camera: live", stopping: "Camera: switching off…", failed: "Camera: on, not sending" },
    microphone: { off: "Microphone: off", waiting: "Microphone: on, not started", starting: "Microphone: starting…", live: "Microphone: live", stopping: "Microphone: switching off…", failed: "Microphone: on, not sending" },
    screen: { off: "Screen share: off", waiting: "Screen share: starting…", starting: "Screen share: starting…", live: "Screen share: live", stopping: "Screen share: stopping…", failed: "Screen share: on, not sending" },
  });
  // What the review saw for 4.5 s, with the code still idle: now it is the phase that speaks.
  assert.equal(deviceLine("microphone", "starting", "audio_idle"), "Microphone starting…");
  assert.equal(deviceLine("camera", "starting", "video_idle"), "Camera starting…");
  assert.equal(deviceLine("camera", "starting", "video_starting"), "Camera starting…");
  assert.equal(deviceLine("screen", "starting", "video_idle"), "Screen share starting…");
});

test("copy (mjolnir-hqdn.5): no line and no button says off outside the off phase, whatever the code", () => {
  everyLine(({ kind, phase, code, line, button }) => {
    if (phase !== "off") assert.ok(!saysOff(line), `${kind} ${phase} ${code}: "${line}"`);
    assert.equal(saysOff(button), phase === "off", `${kind} ${phase}: "${button}"`);
    // In the off phase the camera and the microphone say so, whatever their last attempt reported.
    if (phase === "off" && kind !== "screen") assert.ok(saysOff(line), `${kind} off ${code}: "${line}"`);
    // Nothing is starting once a device is off or switching off.
    if (phase === "off" || phase === "stopping") assert.ok(!/starting/i.test(line + button), `${kind} ${phase} ${code}: "${line}"`);
  });
  assert.equal(deviceLine("camera", "off", "video_disabled"), "Camera off: you switched it off.");
  assert.equal(deviceLine("microphone", "off", "audio_disabled"), "Microphone off: you switched it off.");
  assert.equal(deviceLine("microphone", "off", "audio_permission_denied"), "Microphone off: you switched it off.");
});

test("copy (mjolnir-hqdn.5): no line and no button says live outside the live phase, and in it only with a live code", () => {
  everyLine(({ kind, phase, code, line, button }) => {
    const liveCode = code === "video_live" || code === "audio_live";
    assert.equal(saysLive(line), phase === "live" && liveCode, `${kind} ${phase} ${code}: "${line}"`);
    assert.equal(saysLive(button), phase === "live", `${kind} ${phase}: "${button}"`);
  });
  assert.equal(deviceLine("microphone", "live", "audio_live"), "Microphone live.");
  assert.equal(deviceLine("camera", "live", "video_live"), "Camera live (H.264).");
  assert.equal(deviceLine("screen", "live", "video_live"), "Sharing your screen (H.264).");
  // The phase and the code change one after the other: between the two, the careful words.
  assert.equal(deviceLine("microphone", "live", "audio_idle"), "Microphone starting…");
  assert.equal(deviceLine("camera", "failed", "video_live"), "Camera starting…");
});

test("copy (mjolnir-hqdn.5): the camera and the microphone always have a line; a failure reads as its own words in the failed phase", () => {
  everyLine(({ kind, phase, code, line, button }) => {
    assert.ok(button.length > 0);
    if (kind !== "screen") assert.ok(line.length > 0, `${kind} ${phase} ${code} has no line`);
    if (kind === "screen" && phase !== "off") assert.ok(line.length > 0, `screen ${phase} ${code} has no line`);
  });
  assert.equal(deviceLine("camera", "failed", "video_permission_denied"), "Camera permission was denied.");
  assert.equal(deviceLine("microphone", "failed", "audio_no_device"), "No microphone found.");
  assert.equal(deviceLine("camera", "failed", "video_unavailable", "startup_timeout"), "Your camera video is not being sent right now. It did not start within 10 seconds.");
  // mjolnir-hqdn.7: a share that failed is off again, and its line still says why.
  assert.equal(deviceLine("screen", "off", "video_api_missing"), "This browser cannot share a screen in this call.");
  assert.equal(deviceLine("screen", "off", "video_unavailable", "setup_failed"), "Your screen share is not being sent right now. It could not be set up in this browser.");
  assert.equal(deviceLine("screen", "off", "video_permission_denied"), "Screen sharing was not allowed, or the picker was closed.");
  assert.equal(deviceLine("screen", "off", "video_disabled"), "Screen sharing stopped.");
  assert.equal(deviceLine("screen", "off", "video_live"), "Screen sharing stopped.");
  assert.equal(deviceLine("screen", "off", "video_idle"), "", "never shared: nothing to say");
});

test("copy (mjolnir-hqdn.5): the words for an idle code make no claim that the device is off", () => {
  for (const code of ["video_idle", "audio_idle", "video_starting"] as const) assert.ok(!saysOff(text(code)), `${code}: "${text(code)}"`);
  assert.equal(text("video_idle"), "Camera not started.");
  assert.equal(text("audio_idle"), "Microphone not started.");
});

test("copy (mjolnir-hqdn.3): a microphone that is live while this browser sends no sound says so, on its line and on its button; nothing else changes", () => {
  const NOT_SENDING = "Microphone on, but this browser is not sending any sound. Switch it off and on again.";
  assert.equal(text("audio_not_sending"), NOT_SENDING);
  assert.equal(deviceLine("microphone", "live", "audio_live", undefined, "stalled"), NOT_SENDING);
  assert.equal(deviceButton("microphone", "live", "stalled"), "Microphone: on, not sending");
  assert.equal(saysLive(NOT_SENDING), false);
  let rows = 0;
  for (const kind of ["camera", "microphone", "screen"] as const)
    for (const phase of PHASES as readonly string[])
      for (const code of kind === "microphone" ? AUDIO_CODES : VIDEO_CODES)
        for (const reason of kind === "microphone" ? [undefined] : REASONS) {
          const plain = deviceLine(kind, phase as never, code as never, reason as never);
          const button = BUTTON_TEXT[kind][phase as never];
          for (const outgoing of [undefined, "unknown", "flowing", "stalled"] as const) {
            const theCase = kind === "microphone" && phase === "live" && code === "audio_live" && outgoing === "stalled";
            const at = `${kind} ${phase} ${code} ${outgoing}`;
            assert.equal(deviceLine(kind, phase as never, code as never, reason as never, outgoing), theCase ? NOT_SENDING : plain, at);
            // The button follows the phase alone, as the line of a live phase with another code does.
            const buttonCase = kind === "microphone" && phase === "live" && outgoing === "stalled";
            assert.equal(deviceButton(kind, phase as never, outgoing), buttonCase ? "Microphone: on, not sending" : button, at);
            rows += 1;
          }
        }
  assert.equal(rows, 4 * 6 * (10 * 7 + 7 + 10 * 7));
});
