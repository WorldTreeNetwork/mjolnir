// SPDX-License-Identifier: AGPL-3.0-or-later
// Every user-visible string for the protected call page, in one table, so mjolnir-rurh.5 can review
// and replace the wording without touching behaviour. Codes are the adapter's contract; text is not.
// No string here ever interpolates a secret, token, invite or URL.
// The invalid-invite recovery strings live in page/boot.ts (entry chunk, no static import); review them too.

export const SECURITY_NOTE =
  "End-to-end protected: the relay carries encrypted media it cannot read. " +
  "If you opened this call from a link, your browser has already saved that link — including the call key and admission token — " +
  "in its history before this page ran. This page clears the address bar but cannot erase browser history. " +
  "Anyone who can run code on this site, or who holds the link, can join as the invited person.";

export const STATE_TEXT: Record<string, string> = {
  invite_needed: "No call key. Start a new call, or paste an invite.",
  bootstrap_scrub_failed: "This page could not clear the invite from the address bar, so it will not join.",
  invite_invalid: "That invite is not valid. Ask for a new one.",
  invite_unsupported: "That invite is for a different call version. Ask for a new one.",
  invite_import_failed: "This browser could not use that call key.",
  relay_config_invalid: "This call page has no usable relay configured.",
  connecting: "Connecting…",
  connected: "In the call.",
  reconnect_failed: "Lost the connection to the relay.",
  reconnecting: "Reconnecting…",
  superseded_by_another_instance: "You joined this call from another device or tab, so this one stopped publishing. You can still watch.",
  resuming: "Publishing from this device again…",
  ready: "Playing.",
  older_stream_only: "Only an older stream from this person is available.",
  unavailable_retryable: "Waiting for this person's stream.",
  metadata_difference: "This person's stream settings changed; some tracks may not play.",
  reconnect_kept: "Could not reconnect. The current connection is still active.",
  transport_api_missing: "This browser cannot open the call connection (WebTransport is missing).",
  publish_failed: "Your media could not be published to the call.",
  call_ended: "The call has ended.",
  left: "You left the call. Reloading or reopening needs the invite again.",
  owner_setup: "Call key created. Paste your own admission to join.",
  owner_ready: "Ready. Invite guests now or from inside the call.",
  // Video (amendment §1).
  video_idle: "Camera off.",
  video_starting: "Starting camera…",
  video_live: "Camera live (H.264).",
  video_disabled: "Camera muted.",
  video_api_missing: "This browser cannot encode video here.",
  video_permission_denied: "Camera permission was denied.",
  video_no_device: "No camera found.",
  video_codec_unsupported: "Your video cannot be sent from this browser: it could not encode H.264 video, which this call requires.",
  video_encoder_error: "The video encoder failed.",
  video_unavailable: "Video is not available right now.",
  // Audio.
  audio_idle: "Microphone off.",
  audio_live: "Microphone live.",
  audio_disabled: "Microphone muted.",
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
};

export const REASON_TEXT: Record<string, string> = {
  startup_timeout: "It did not start within 10 seconds.",
  unknown: "The reason is unknown.",
  non_avc1_catalog: "The encoder produced a codec other than H.264.",
  capture_ended: "The capture was stopped.",
  catalog_withdrawn: "The video stopped being published.",
};

export const text = (code: string) => STATE_TEXT[code] ?? code;

export const MINT_HELP = (room: string, label: string) => `mj relay token ${room} ${label} --json`;
