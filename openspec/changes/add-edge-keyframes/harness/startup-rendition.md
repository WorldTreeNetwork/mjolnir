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

That is a no-go on this pin, not an open experiment. Each negotiated video m-line opens one bridge, and each bridge calls `unique_track` once (`.vp8`, `.avc3`, and the other codec names). `MediaData` has no width or height. The H.264 bridge feeds one `Import` on that single track, so an SPS resolution change stays on the same catalog name. Simulcast rids are not extra catalog renditions here. The smallest condition for a second rendition is a second negotiated video m-line whose group exists before subscribe. This pin does not create that from one source, and this lane does not add simulcast. A subscriber that attaches to the one existing track after its group is instrument evidence of a late reader. It is not the whole-browser WHIP proof, and it is not a rendition change.
