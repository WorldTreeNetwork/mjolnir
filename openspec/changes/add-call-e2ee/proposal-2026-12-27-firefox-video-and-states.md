# Firefox sends video, and the page says what is happening

Date: 2026-12-27 (UTC). Beads `mjolnir-rurh.5.2` and `mjolnir-rurh.5.3`. Status: implemented in
`clients/call-crypto` source and tested as described in §5. **Not reviewed, not built into a release
artifact, not deployed.** Production still serves build `97c932fb005241886828`.

Background: [`logs/prod-call/2026-12-26.md`](../../../clients/call-crypto/logs/prod-call/2026-12-26.md),
the first calls on the production page. Evidence for this note:
[`logs/prod-call/2026-12-27-local-build.md`](../../../clients/call-crypto/logs/prod-call/2026-12-27-local-build.md).

## 1. What was wrong

1. Firefox 161.0.1 on macOS sent no video. Its `VideoEncoder.isConfigSupported` answers
   `supported: true` for every H.264 configuration, and then an encoder configured with
   `latencyMode: "realtime"` reports `EncodingError: The given encoding is not supported.` and puts out
   nothing. The pinned Hang library asks for realtime only
   (`js/publish/src/video/encoder.ts`, pin `4a6f522`), and its own probe gives up on the whole
   candidate list when a flush is rejected. The page then showed "Video is not available right now"
   after 10 seconds and the reason was only in the console.
2. A viewer whose peer sent no video saw a black box and "Playing.".
3. A guest saw the raw text `guest_ready`.
4. A subscription that failed to start, or a track that failed, was neither shown nor logged.
5. Firefox reported one blocked inline style at about +81 s.

## 2. Firefox video (`mjolnir-rurh.5.2`)

### 2.1 What was changed

The page replaces the global `VideoEncoder` with a subclass, once, before any encoder is made
(`page/encoder-gate.ts`; the logic, with no browser in it, is `call/encode-probe.ts`). Two members
differ from the browser's own:

- `isConfigSupported` for an H.264 realtime question is answered by really encoding: a throwaway
  encoder is configured, given up to 3 synthetic frames one frame interval apart, and the answer is
  yes only if a chunk comes out. Every other question goes to the browser unchanged.
- `configure` uses the latency mode under which that candidate really encoded.

The pinned library is not modified. `build-page.sh` refuses to build if it is, so the change had to
be outside it. Hang keeps its own candidate order, its own capability question, its quantizer probe
and its encode probe; they now get truthful answers.

### 2.2 Fallback order, and why

For each H.264 candidate, in Hang's own order (High `avc1.640028`, Main `avc1.4D401F`, Baseline
`avc1.42E01E`; hardware first, then software):

| Step | Tried | Accepted when |
|---|---|---|
| 1 | The browser's own `isConfigSupported` | It must say yes, or the candidate is refused (`native`) |
| 2 | H.264, `latencyMode: "realtime"` | A chunk comes out within 5 s. Unchanged behaviour for every browser where realtime works |
| 3 | The same candidate, `latencyMode: "quality"` | A chunk comes out without being asked for (before the flush at 500 ms) |
| 4 | The same, quality, output only after a flush | Only if Baseline under the same question is no better. Otherwise refused (`buffers`) so that Hang moves on to Baseline |
| 5 | Nothing gave a chunk | Refused (`no_output`) |

Why this order:

- **H.264 stays.** The codec policy (`call/codec-policy.ts`, `amendment-2026-12-06-h264-c3.md` §1) is
  a USER decision: H.264 for all call video, no fallback to VP8, VP9, AV1 or HEVC, because the native
  path decodes H.264. Changing the latency mode changes how the sender's encoder is tuned and nothing
  a receiver sees: same codec family, same Annex B output, same catalog, same encrypted frames.
  **VP8 worked in that Firefox in realtime (median 2 to 7 ms) and was deliberately not used.**
- **Realtime first**, so nothing changes where it works. In Brave the encoder is configured exactly
  as before.
- **Quality with prompt output before quality with buffered output.** Measured in Firefox 161 on this
  Mac, 30 frames a second: High and Main in quality mode hold 15 frames, a median of 465 ms from frame
  to chunk. Baseline holds 1 to 4 frames, a median of 34 ms at 640x480 and 1280x720 and 36 ms at
  1920x1080. Half a second of added delay is poor for a call, so a buffering profile is refused when
  Baseline does better, and is still used when nothing better exists.
- Frames are given to the probe a frame interval apart because Firefox's quality-mode Baseline holds
  frames that arrive in a burst and releases them promptly when they arrive like a camera's.
- The 5 s deadline is long because the first hardware H.264 encoder in a new Brave process took up to
  about 3 s to give its first chunk.

### 2.3 Cost of quality mode

On this Mac, synthetic frames, `encode()` to chunk: Firefox Baseline quality 34 ms median (36 ms at
1080p); Brave Baseline realtime 10 ms. Firefox has no realtime H.264 figure because it gives no
output. No chunk came out of order. Quality mode may also spend bits differently from realtime; that
was not measured. How long the probes delay the start of Firefox's video was not measured on its
own; with a stubbed encoder that refuses everything, all six candidates were answered within 0.3 s.

### 2.4 When nothing can be encoded

The sender's camera line now ends at `video_codec_unsupported`: "Your video cannot be sent from this
browser: it could not encode H.264 video, which this call requires." The microphone stays live. The
console has one line per refused candidate with the reason.

The spec reserves `video_codec_unsupported` for explicit evidence and forbids inferring it from
missing output or a timer. As implemented, explicit means: the browser's own `supported: false`, or
an encoder that reported an error, or whose flush completed with no chunk, in both latency modes, for
every candidate of at least Hang's software pass. A probe that only timed out is not explicit: the
line then stays `video_unavailable` with "It did not start within 10 seconds." **For review:**
counting a completed flush with no chunk as explicit is this change's reading of "a typed exhaustion
error from the encoder".

### 2.5 Relation to the spec

`specs/call-e2ee/spec.md`, "Publisher video codec is H.264 for this release", says the publisher
"SHALL keep Hang's per-candidate capability, quantizer and realtime probes". Hang's probes are kept
and still run, but an encoder may now be configured in quality mode, and the capability answer comes
from an encode. A paragraph and a scenario marked PROPOSED 2026-12-27 were added there.

## 3. The page says what is happening (`mjolnir-rurh.5.3`)

| Before | Now |
|---|---|
| A black box and "Playing." when the peer sends no video | Per person, one of: "No video from this person: their camera is off, or their browser could not send it." / "Waiting for this person's video…" / "Video playing." / "This person's video is not arriving right now." The tile is dimmed and captioned unless video is playing. The reader's own line is now "Stream connected.", which claims nothing about video |
| `guest_ready` shown raw | "Ready. Join the call when you want to." |
| A failed relay reconnect had no text of its own | "No connection to the relay. Check your network, then press Reconnect." |
| Track failures invisible | A line per person and kind of track (§3.2) and one console line per report, for example `call: remote guest-Ab12 track_failed track=video reason=Refused:start next=resubscribe` |

### 3.1 No status code without text

`page/copy.ts` types its table as `Record<StatusCode, string>`, where `StatusCode` is the union of
every code the page can show, so a missing text is a compile error. `page/copy.test.ts` also reads
the sources: every member of those unions and every code-shaped literal in `app.ts` and
`call-session.ts` must have text that is words, not the code. Removing the `guest_ready` text fails 3
of its 4 tests and the type check.

### 3.2 Track trouble, and what it does not assume

`bridge.ts` and `owned-reader.ts` were **not edited**. Another change is rewriting their retry
timing, and the reports they already emit were enough. `page/ports.ts` passes each remote reader's
report on, and `page/peer-view.ts` (no DOM, no timers) decides what to show:

| Report | Shown |
|---|---|
| `track_failed`, next `resubscribe` | "Reconnecting this person's audio…" for 10 s |
| `track_failed` with any other next step, or `track_refused` with reason `retry_wait` | "…failed to start several times. Waiting before trying again." for up to 2 minutes |
| Either of those, once its time has passed with nothing arriving | "No audio from this person since a connection problem. If it does not come back, press Reconnect." |
| `track_refused` for any other reason, `track_exhausted` | "This person's audio stopped and is not being retried." |

The bridge has no report for a retry that worked, and a retry is not certain to happen:
`mjolnir-a8tt` shows a pending retry left stranded when the same stream is accepted again. So
**nothing is cleared because time passed, because a track was reopened, or because the same stream
was accepted again.** Trouble ends only on evidence:

- media of that kind counted after the failure: audio bytes received, or video pictures decoded,
  growing between two samples both taken at least 2 s after it (earlier media may have been in the
  player's buffer);
- the person's manifest no longer lists the track, or the track is the manifest itself and one has
  just been applied;
- the person's catalog offers no video (video trouble only);
- a stream with a different epoch is accepted.

Known limits. A screen-share track and the catalog track have no counter on this page, so their
trouble stays shown until the manifest or a new stream says otherwise. A muted microphone sends no
audio, so audio trouble stays shown while the person is muted. The wording says only that nothing has
arrived since the problem, which is true in both cases. Text built for the console uses fixed words
and checked values only; a transport error message is never copied into it.

### 3.3 Content Security Policy

Unchanged: `style-src 'self'`, no inline style or script. The new display uses elements, text and
`data-` attributes, styled from `style.css`.

The inline style Firefox reported at +81 s is made by Playwright's Firefox screenshot, not by the
page: an idle page reports none, each screenshot adds exactly one in Firefox and none in Brave, and
the built page has no code that creates a style. `drive.mjs` now counts reports before and after each
screenshot. Nothing in the page needed fixing.

## 4. Files

| File | Change |
|---|---|
| `call/encode-probe.ts`, `.test.ts` | New. The real-encode probe and the gate; 17 tests with a model encoder |
| `page/encoder-gate.ts` | New. Installs the gate over the browser's `VideoEncoder` |
| `page/peer-view.ts`, `.test.ts` | New. Per-person video state and track trouble; 12 tests |
| `page/copy.ts`, `page/copy.test.ts` | Typed table, new texts; 4 new tests |
| `page/ports.ts`, `page/ports.test.ts` | Additive: reader reports passed on; the catalog's video offer and the audio byte count in the half-second sample; 2 new tests (21) |
| `page/call-session.ts`, `page/app.ts`, `page/style.css` | Wiring and display |
| `call/codec-policy.ts` | Comment only: the latency-mode paragraph |
| `browser/prod-call/` | `drive.mjs` and `observe.mjs` record the new states and the CSP count around screenshots; new `no-video.mjs` and `encode-latency.mjs` |
| `scripts/test.sh`, `scripts/test-manifest.json` | The new files and counts |

## 5. What was proven, and where

`scripts/test.sh` with `MOQ_ROOT`, `BUN` and `CALL_PAGE_DIR` set: `ALL OK`. node 329 tests in 10
files, bun 463 in 19 files, page-build 16, page-parsers 171, watch-pinned 5, probes 27,
lowered-budget 5, vectors 7, runner-self 11, events 11, r1-harness 47, lifecycle 4, runner-probes 19,
page-policy 2, header-policy 2, tsc clean. Not run, inputs not available here: `artifact-stage`,
`artifact-acceptance`, `pinned-deps-mutants`.

In real browsers on one Mac (macOS 27.0.1, arm64), headless, synthetic camera and microphone, a local
build of the page (`d083838f8ada269806dc`) and the production relay:

| Proven | Firefox 161.0.1 | Brave 159.0.8154.113 |
|---|---|---|
| Sends H.264 video that the other browser decodes, as owner and as guest | yes, `avc1.42E01E` in quality mode, about 27 to 30 pictures a second at the receiver | yes, `avc1.640028` in realtime, configured as before the change |
| Decodes the other browser's video | yes | yes |
| Guest's first line is words | yes | yes |
| Told within about 0.7 s that the peer's camera went off, and never "Video playing" meanwhile | yes | yes |
| No CSP report except the one the Firefox screenshot makes | yes | yes, none |
| "Cannot be sent from this browser" when no H.264 encoder works (stubbed encoder) | yes, two ways of failing | yes, one way |
| A silent encoder stays `video_unavailable`, never "cannot be sent" | yes | not run |

## 6. Not tested

- A real camera or microphone; a second machine; Windows, Linux, iOS, Android; Safari; Chrome itself.
- Any other Firefox version. The fix does not depend on the version: it asks the encoder.
- Screen share in a browser.
- **The track-trouble lines in a browser.** No track failed in any call. They have unit tests only.
- The native reader decoding Firefox's Baseline stream. Brave decoded it; the native path was not run.
- Long calls, more than two people, a poor network, bitrate behaviour of quality mode.

## 7. Not done, on purpose

- No release artifact was built and nothing was deployed. **The page sources changed, so artifact
  `97c932fb005241886828` no longer matches the tree.** The next controller deploy needs a newly built
  and recorded artifact.
- VP8 was not added (§2.2).
- The pinned library was not patched.
- `bridge.ts` and `owned-reader.ts` were not touched, and `mjolnir-a8tt` was not fixed here.
- Neither bead was closed: the fix is not reviewed and not on production.
