# Startup and rendition, from the pinned engine

The live log `logs/live-h0h2-edge.log` stays as it is. It shows Session `step` and `period`, and no `join`. It does not show `startup`, and its only video rendition is `0.vp8` at 320×180. Those two gaps are not renamed results.

## Startup

`Session` notes `Cause::Startup` only from `Admit::Request` (`session.rs`). `IngestOrder::admit` returns `Request` only while the video line is `Keyless` and the frame is not a keyframe, and only when the request interval is due. The first keyframe takes `Admit::Forward` and moves the line to `Video`. A publisher whose first video frame is a keyframe never notes startup.

The live WHIP accept is that case. The first gate line is `step`, about 2.4 s later, not startup. Chromium's fake capture starts on a keyframe, so repeating that publish will not create a startup line.

The pin test `a_delta_before_the_first_keyframe_requests_startup_then_the_keyframe_cancels_it` builds a `str0m::media::MediaData` whose `is_keyframe()` is false, passes it to `Session::handle_event`, and checks the gate. The cause list contains `startup` and `held` is 1. `open_line` replaces the agent after negotiate, so `pli_accepted` finds no writer and the send is held rather than an RTCP packet on the wire. The next sample is a keyframe `MediaData`. That path is `on_keyframe`: the cause list is empty, `held` stays 1, and the trial period is armed again. A later delta does not note startup. The test does not call `Gate::note`. It is instrument evidence on the session path, not a browser capture, and it is not part of the upstream export `8365537e`.

## Step is not a rendition change

`Cause::Step` is the ingest clock (`IngestClock::normalize`). When sender reports replace arrival time and the jump is larger than the continued timestamp, a frame that does not open a group sets `deferred` and the session notes step. The following keyframe takes `stepped`. The live log's step lines, one about every second, match that held deferred step under the trial floor. They are not a second rendition.

## Rendition

H0's rendition check is a second video track whose group already exists before the probe subscribes, with no join-cause PLI. `publishSimulcast` on this route produced one catalog entry, `0.vp8` at 320×180, which is the quarter layer of 1280×720 (`scaleResolutionDownBy: 4`). The half and full layers were not in the catalog, so there was no second track to open after a group. The later `frames` reader on `0.vp8` is the same track.

Pin `4a6f522483168ace392718d68b58a402533c897d`. This lane did not run a browser rendition change, and the live catalog was one VP8 track. Do not read that run as a passed rendition proof.

The WebRTC bridge opens one moq track per negotiated m-line (`native/vendor/moq-webrtc/src/codec/h264.rs`, `unique_track(".avc3")`). `str0m::media::MediaData` has no width or height, so the session cannot switch renditions from RTP metadata alone. What happens next is inside `moq-mux` `0.10.11` at that same pin.

`hang::catalog::VideoConfig::same_identity` (`rs/hang/src/catalog/video/mod.rs`) treats `codec`, `description`, `container`, display aspect, and `interlaced` as identity. `coded_width` and `coded_height` are not identity. `moq_mux::codec::video::Catalog::publish` updates a rendition in place when identity matches, and finishes the track and mints a new name when it does not. `container::Producer::reconfigure` is that mint (`rs/moq-mux/src/container/producer.rs`).

H.264 avc3 reads the SPS from the keyframe (`codec/h264/import.rs` `configure_from_sps`). The comment there says a resolution change updates the config and does not need a new init segment, unlike avc1. The catalog name still changes when the new SPS changes `description` (the avcC bytes) or the display aspect, because those fields fail `same_identity`. Spike S4 recorded that as rendition churn: `0.avc3/1`, `0.vp9/2`, and so on (`harness/finding.md`). VP8 kept one track in that spike. A width/height-only catalog edit that leaves description, aspect, codec, container, and interlaced unchanged is metadata on the same track, not a second rendition.

The bridge keeps the `Demand` it cloned from the first producer (`h264.rs` `opening`). After `Import` replaces its producer, the session gate is still watching the first track. A later catalog name is not automatically a second gated line.

Simulcast rids are not extra catalog renditions on the VP8 route already run. This lane does not add simulcast. The smallest H.264 condition for a second catalog track is a keyframe whose SPS changes decoder identity. That was not executed here. A subscriber on the one existing VP8 track after its group is a late reader, not S4's H.264 catalog churn and not a browser rendition pass.
