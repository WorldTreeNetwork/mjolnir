# Startup and rendition, from the pinned engine

The live log `logs/live-h0h2-edge.log` stays as it is. It shows Session `step` and `period`, and no `join`. It does not show `startup`, and its only video rendition is `0.vp8` at 320×180. Those two gaps are not renamed results.

## Startup

`Session` notes `Cause::Startup` only from `Admit::Request` (`session.rs`). `IngestOrder::admit` returns `Request` only while the video line is `Keyless` and the frame is not a keyframe, and only when the request interval is due. The first keyframe takes `Admit::Forward` and moves the line to `Video`. A publisher whose first video frame is a keyframe never notes startup.

The live WHIP accept is that case. The first gate line is `step`, about 2.4 s later, not startup. Chromium's fake capture starts on a keyframe, so repeating that publish will not create a startup line. A real startup observation needs a source whose first video frames are non-keyframes (an open GOP, or a capture that begins mid-GOP) with the gate enabled. Noting startup from the gate helper, or from a test that calls `gate.note(Startup)`, is not that input.

## Step is not a rendition change

`Cause::Step` is the ingest clock (`IngestClock::normalize`). When sender reports replace arrival time and the jump is larger than the continued timestamp, a frame that does not open a group sets `deferred` and the session notes step. The following keyframe takes `stepped`. The live log's step lines, one about every second, match that held deferred step under the trial floor. They are not a second rendition.

## Rendition

H0's rendition check is a second video track whose group already exists before the probe subscribes, with no join-cause PLI. `publishSimulcast` on this route produced one catalog entry, `0.vp8` at 320×180, which is the quarter layer of 1280×720 (`scaleResolutionDownBy: 4`). The half and full layers were not in the catalog, so there was no second track to open after a group. The later `frames` reader on `0.vp8` is the same track. A rendition proof needs a catalog that names two video tracks, then a subscribe to the second only after that track has a group. Until the publisher actually offers that second track, another simulcast run of this fixture does not close the gap.
