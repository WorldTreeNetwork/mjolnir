// SPDX-License-Identifier: AGPL-3.0-or-later
// Every user-visible string for the protected call page, in one table, so mjolnir-rurh.5 can review
// and replace the wording without touching behaviour. Codes are the adapter's contract; text is not.
// No string here ever interpolates a secret, token, invite or URL.
// The invalid-invite recovery strings live in page/boot.ts (entry chunk, no static import); review them too.

import type { RefreshError } from "../call/admission.ts";
import type { ImportError } from "../call/credential.ts";
import type { AudioCode, DevicePhase, OutgoingState, VideoCode, VideoReason } from "../call/media-state.ts";
import type { OwnerInviteError } from "../call/owner-invites.ts";
import type { RelayError } from "../call/relay-config.ts";
import type { MediaKind, SessionState } from "../call/session.ts";
import type { PeerVideoCode, TrackCode, TrackKind } from "./peer-view.ts";

/** States the page itself sets (app.ts), besides the codes the call modules return. */
export type PageCode = "invite_needed" | "bootstrap_scrub_failed" | "call_ended" | "left" | "owner_setup" | "owner_ready" | "guest_ready" | "refresh_ok" | "refresh_ok_owner" | "refresh_key_check_failed";
/** A remote person's stream, from the reader's facts. */
export type PeerCode = "ready" | "older_stream_only" | "unavailable_retryable" | "metadata_difference";
/**
 * A remote person whose new streams this page's reader has no room for (mjolnir-zyuz). What helps
 * is a new join, which only the person can decide on: it costs the host their copy of the call.
 */
export type LimitCode = "peer_limit_guest" | "peer_limit_host";
export type ReceiveCode = "audio_receive_ok" | "audio_receive_api_missing";
/**
 * Every code the page can put on screen. STATE_TEXT is typed by it, so a code with no text does not
 * compile (scripts/test.sh and scripts/typecheck-page.sh), and page/copy.test.ts checks the same
 * against the sources at run time. `guest_ready` once reached the screen as its raw name.
 */
/** Said of a microphone that is live in the catalog while this browser produces no audio for it. */
export type OutgoingCode = "audio_not_sending";
export type StatusCode = PageCode | SessionState | VideoCode | AudioCode | OutgoingCode | RefreshError | ImportError | OwnerInviteError | RelayError | PeerCode | LimitCode | ReceiveCode | PeerVideoCode | TrackCode;

export const SECURITY_NOTE =
  "End-to-end protected: the relay carries encrypted media it cannot read. " +
  "If you opened this call from a link, your browser has already saved that link — including the call key and admission token — " +
  "in its history before this page ran. This page clears the address bar but cannot erase browser history. " +
  "Anyone who can run code on this site, or who holds the link, can join as the invited person.";

export const STATE_TEXT: Record<StatusCode, string> = {
  invite_needed: "No call key. Start a new call, or paste an invite.",
  bootstrap_scrub_failed: "This page could not clear the invite from the address bar, so it will not join.",
  invite_invalid: "That invite is not valid. Ask for a new one.",
  invite_unsupported: "That invite is for a different call version. Ask for a new one.",
  invite_import_failed: "This browser could not use that call key.",
  relay_config_invalid: "This call page has no usable relay configured.",
  connecting: "Connecting…",
  connected: "In the call.",
  // Said only when this page holds no connection: a failed first dial, or the one it had was lost.
  reconnect_failed: "No connection to the relay. Check your network, then press Reconnect.",
  reconnecting: "Reconnecting…",
  superseded_by_another_instance: "You joined this call from another device or tab, so this one stopped publishing. You can still watch.",
  resuming: "Publishing from this device again…",
  ready: "Stream connected.",
  older_stream_only: "Only an older stream from this person is available.",
  unavailable_retryable: "Waiting for this person's stream.",
  metadata_difference: "This person's stream settings changed; some tracks may not play.",
  // Words of proposal-2026-12-27-reconnect-r3.md §4.11 (reader limit). Said while it lasts:
  // playback already under way continues, and the line is taken back when the reader has room again.
  peer_limit_guest: "No room to follow more of this person right now. What is already playing continues, and this clears when there is room. Open a fresh invite to start again.",
  peer_limit_host: "No room to follow more of this person right now. What is already playing continues, and this clears when there is room. Leaving ends your copy of this call.",
  reconnect_kept: "Could not reconnect. The current connection is still active.",
  transport_api_missing: "This browser cannot open the call connection (WebTransport is missing).",
  // The connection is there and this device is not publishing: watching goes on.
  publish_failed: "Your media could not be published to the call. You can still watch. Press Reconnect to try again.",
  call_ended: "The call has ended.",
  left: "You left the call. Reloading or reopening needs the invite again.",
  owner_setup: "Call key created. Paste your own admission to join.",
  owner_ready: "Ready. Invite guests now or from inside the call.",
  guest_ready: "Ready. Join the call when you want to.",
  // Video (amendment §1), as the CAMERA's line says it. The screen share has its own words for the
  // same codes (SCREEN_TEXT): the page shows both lines side by side, so each names its own device.
  // A device's line is not read from here by its code alone: `deviceLine` chooses by what is really
  // happening to the device (DevicePhase). "Idle" is no claim that a device is off, and its words
  // do not say so: a device can be idle while the browser is being asked for it (mjolnir-hqdn.5).
  video_idle: "Camera not started.",
  video_starting: "Camera starting…",
  video_live: "Camera live (H.264).",
  video_disabled: "Camera off: you switched it off.",
  video_api_missing: "Your camera cannot be sent: this browser cannot encode video here.",
  video_permission_denied: "Camera permission was denied.",
  video_no_device: "No camera found.",
  video_codec_unsupported: "Your camera video cannot be sent from this browser: it refused every H.264 setting this page tried, and this call requires H.264.",
  video_encoder_error: "Your camera video is not being sent: this browser's video encoder reported an error.",
  video_unavailable: "Your camera video is not being sent right now.",
  // Audio.
  audio_idle: "Microphone not started.",
  audio_live: "Microphone live.",
  audio_disabled: "Microphone off: you switched it off.",
  // The microphone is on and announced, and this browser has produced no audio for it for five
  // seconds (mjolnir-hqdn.3). PROPOSED wording.
  audio_not_sending: "Microphone on, but this browser is not sending any sound. Switch it off and on again.",
  audio_api_missing: "This browser cannot encode audio here.",
  audio_permission_denied: "Microphone permission was denied.",
  audio_no_device: "No microphone found.",
  audio_unavailable: "Audio is not available right now.",
  // Owner paste.
  mint_paste_invalid: "That is not `mj relay token … --json` output.",
  mint_paste_kind: "That token is for an open room. Protected calls need a protected token.",
  mint_paste_root: "That token's room is not valid.",
  mint_paste_label: "That token is for a different participant label.",
  mint_paste_label_used: "That participant label already has an invite in this call. Mint a token for a new label.",
  invite_unavailable: "This call's key is no longer available. Start a new call to invite guests.",
  mint_paste_root_mismatch: "That token is for a different call.",
  mint_paste_expired: "That token has expired. Mint a new one.",
  refresh_wrong_call: "That token is for a different call.",
  refresh_wrong_label: "That token is for a different participant.",
  refresh_wrong_key: "That invite uses a different call key. Leave and rejoin with it.",
  refresh_expired: "That token has expired.",
  refresh_ok: "Admission refreshed for the next reconnect. The call end time is unchanged.",
  refresh_ok_owner: "Admission refreshed. Your call now ends at the new token's expiry.",
  refresh_key_check_failed: "This browser could not check that invite's call key. Nothing was changed.",
  audio_receive_ok: "",
  audio_receive_api_missing: "This browser cannot play call audio here; video still works.",
  // A remote person's video, from their catalog and the pictures painted on their tile here.
  peer_video_off: "No video from this person: their camera is off, or their browser could not send it.",
  // No picture is on the tile.
  peer_video_waiting: "Waiting for this person's video…",
  // A picture is on the tile and no newer one has been seen since the tile was last reset.
  peer_video_still: "A picture from this person is shown. No newer one has been seen yet.",
  // Said only while new pictures are being painted on the tile and one is on it.
  peer_video_playing: "Video playing.",
  // A picture is still on the tile; the last newer one is more than a few seconds old.
  peer_video_stalled: "No new picture from this person for a few seconds.",
  // The tile is scrolled out of view or the tab is in the background: this browser plays nothing for it.
  peer_video_paused: "Video paused while this person's picture is not on screen.",
  // The renderer, the decoder or the source it reads reports a failure.
  peer_video_error: "This person's video cannot be shown in this browser right now.",
  // The decoder failed and this page is about to build that person's video again (mjolnir-hqdn.2).
  peer_video_retrying: "This person's video stopped in this browser. Trying again…",
  // It failed again after the tries. Reconnect builds it once more; the sound is not affected.
  peer_video_gave_up: "This person's video cannot be shown in this browser right now. Press Reconnect to try again.",
  // A remote person's tracks, from the reader's state for each. %s is the kind of track (KIND_TEXT).
  peer_track_reconnecting: "Reconnecting this person's %s…",
  // A subscription is open and has not started; earlier ones timed out. Nothing is scheduled.
  peer_track_starting: "Waiting for this person's %s to start.",
  // The reader holds off until a set time, whatever the cause, and then tries again.
  peer_track_waiting: "Waiting to retry this person's %s.",
  // The track is subscribed again, and nothing of it has arrived since the failure. A muted or
  // idle track looks the same, so the page does not say it is broken.
  peer_track_unconfirmed: "This person's %s had a connection problem and has not been seen to recover. It may only be muted or idle. If it should be playing, press Reconnect.",
  peer_track_failed: "This person's %s stopped and is not being retried.",
};

export const KIND_TEXT: Record<TrackKind, string> = { audio: "audio", video: "video", screen: "screen share", stream: "stream" };

/**
 * The screen share's line, code by code. `video_idle` is silent: nothing was ever shared.
 * `video_permission_denied` covers a refusal and a closed picker alike: the browser reports both
 * the same way.
 */
export const SCREEN_TEXT: Record<VideoCode, string> = {
  video_idle: "",
  video_starting: "Screen share starting…",
  video_live: "Sharing your screen (H.264).",
  video_disabled: "Screen sharing stopped.",
  video_api_missing: "This browser cannot share a screen in this call.",
  video_permission_denied: "Screen sharing was not allowed, or the picker was closed.",
  video_no_device: "Nothing to share was found.",
  video_codec_unsupported: "Your screen share cannot be sent from this browser: it refused every H.264 setting this page tried, and this call requires H.264.",
  video_encoder_error: "Your screen share is not being sent: this browser's video encoder reported an error.",
  video_unavailable: "Your screen share is not being sent right now.",
};

export const REASON_TEXT: Record<NonNullable<VideoReason>, string> = {
  startup_timeout: "It did not start within 10 seconds.",
  unknown: "The reason is unknown.",
  non_avc1_catalog: "The encoder produced a codec other than H.264.",
  capture_ended: "The capture was stopped.",
  catalog_withdrawn: "It stopped being published.",
  setup_failed: "It could not be set up in this browser.",
};

/** One sender line: the camera's or the screen share's own words for a code, then the reason. */
export const videoLine = (slot: "camera" | "screen", code: VideoCode, reason?: VideoReason): string => {
  const words = slot === "camera" ? STATE_TEXT[code] : SCREEN_TEXT[code];
  return `${words}${words && reason ? ` ${REASON_TEXT[reason] ?? ""}` : ""}`;
};

export const text = (code: StatusCode): string => STATE_TEXT[code] ?? code;

/**
 * Said on the Join screen, to the owner and to a guest, before anything is switched on. Both
 * devices start on at Join (owner decision pending, design note §9.6 item 5); the person is told so here.
 */
export const JOIN_NOTICE = "When you join, your camera and microphone turn on. You can switch either one off with its button as soon as you have pressed Join.";

/**
 * A device's line for the phases that have words of their own. `off` for the camera and the
 * microphone is said in STATE_TEXT (`video_disabled`, `audio_disabled`); `live` and `failed` are
 * said by the code. THE INVARIANT is in call/media-state.ts (`DevicePhase`): "off" is said only in
 * phase `off`, "live" only in phase `live`.
 */
export const PHASE_TEXT: Record<MediaKind, Record<"waiting" | "starting" | "stopping", string>> = {
  camera: {
    waiting: "Camera on, not started yet. It starts as soon as this device can send to the call.",
    starting: "Camera starting…",
    stopping: "Camera switching off…",
  },
  microphone: {
    waiting: "Microphone on, not started yet. It starts as soon as this device can send to the call.",
    starting: "Microphone starting…",
    stopping: "Microphone switching off…",
  },
  screen: {
    waiting: "Screen share starting…",
    starting: "Screen share starting…",
    stopping: "Screen share stopping…",
  },
};

/** What each button says, so that its state can be seen and not only heard by a screen reader. */
export const BUTTON_TEXT: Record<MediaKind, Record<DevicePhase, string>> = {
  camera: { off: "Camera: off", waiting: "Camera: on, not started", starting: "Camera: starting…", live: "Camera: live", stopping: "Camera: switching off…", failed: "Camera: on, not sending" },
  microphone: { off: "Microphone: off", waiting: "Microphone: on, not started", starting: "Microphone: starting…", live: "Microphone: live", stopping: "Microphone: switching off…", failed: "Microphone: on, not sending" },
  screen: { off: "Screen share: off", waiting: "Screen share: starting…", starting: "Screen share: starting…", live: "Screen share: live", stopping: "Screen share: stopping…", failed: "Screen share: on, not sending" },
};

const LIVE_CODES: readonly string[] = ["video_live", "audio_live"];
const QUIET_CODES: readonly string[] = ["video_idle", "video_starting", "video_disabled", "audio_idle", "audio_disabled"];

/**
 * The one line the page shows for a device. The phase decides; the code only adds how a failure
 * failed, which codec is live, and why a screen share is over. A phase and a code that do not agree
 * (they change one after the other in the same turn) give the more careful words, never "off" for
 * a device that is not off and never "live" for one that is not live.
 */
export const deviceLine = (kind: MediaKind, phase: DevicePhase, code: VideoCode | AudioCode, reason?: VideoReason, outgoing?: OutgoingState): string => {
  const byCode = kind === "microphone" ? text(code) : videoLine(kind, code as VideoCode, reason);
  switch (phase) {
    case "waiting":
    case "starting":
    case "stopping":
      return PHASE_TEXT[kind][phase];
    case "live":
      if (!LIVE_CODES.includes(code)) return PHASE_TEXT[kind].starting;
      return notSending(kind, phase, outgoing) ? STATE_TEXT.audio_not_sending : byCode;
    case "failed":
      return LIVE_CODES.includes(code) || QUIET_CODES.includes(code) ? PHASE_TEXT[kind].starting : byCode;
    case "off":
      if (kind === "camera") return STATE_TEXT.video_disabled;
      if (kind === "microphone") return STATE_TEXT.audio_disabled;
      // A share that is over says why it is over; one that never started says nothing.
      return code === "video_starting" || code === "video_live" ? SCREEN_TEXT.video_disabled : byCode;
  }
};
/**
 * A microphone that is live in the call's catalog while this browser produces no audio for it
 * (mjolnir-hqdn.3): the one case where "live" would be said of something nobody can hear.
 */
const notSending = (kind: MediaKind, phase: DevicePhase, outgoing?: OutgoingState) => kind === "microphone" && phase === "live" && outgoing === "stalled";
/** What a device's button says: its phase, except that a microphone that is not sending says so. */
export const deviceButton = (kind: MediaKind, phase: DevicePhase, outgoing?: OutgoingState): string => BUTTON_TEXT[kind][notSending(kind, phase, outgoing) ? "failed" : phase];
/** The text for one track of a remote person that is in trouble. */
export const trackText = (t: { kind: TrackKind; code: TrackCode }): string => text(t.code).replace("%s", KIND_TEXT[t.kind]);

export const MINT_HELP = (room: string, label: string) => `mj relay token ${room} ${label} --json`;
