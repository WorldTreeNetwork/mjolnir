# Firefox sends video, and the page says what is happening

Date: 2026-12-27 (UTC). Beads `mjolnir-rurh.5.2` and `mjolnir-rurh.5.3`. Status: implemented in
`clients/call-crypto` source and tested as described in §5 and §8. **Reviewed twice, sent back twice
([first review](reviews/2026-12-27-firefox-video-and-states-review.md),
[review of the repair](reviews/2026-12-27-firefox-video-and-states-repair-review.md)), and repaired
twice (§8, §9); the second repair is not reviewed. Not built into a release artifact, not
deployed.** Production still serves build `97c932fb005241886828`.

§2.1, §2.2, §2.4 and §3.2 describe the code as it is after the second repair and say where it
changed them. §5 is the record of the first round and §8 of the first repair; both are unchanged
except where marked. Where they and §9 differ, §9 is current. **The decisions for the owner are in
§9.6**, in plain words; §8.5 is superseded by it.

Background: [`logs/prod-call/2026-12-26.md`](../../../clients/call-crypto/logs/prod-call/2026-12-26.md),
the first calls on the production page. Evidence for this note:
[`logs/prod-call/2026-12-27-local-build.md`](../../../clients/call-crypto/logs/prod-call/2026-12-27-local-build.md)
(first round) and
[`logs/prod-call/2026-12-27-repair.md`](../../../clients/call-crypto/logs/prod-call/2026-12-27-repair.md)
(after the repair) and
[`logs/prod-call/2026-12-27-repair-2.md`](../../../clients/call-crypto/logs/prod-call/2026-12-27-repair-2.md)
(after the second repair).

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

- `isConfigSupported`, for a question that is exactly one of Hang's H.264 capability probes, is
  answered by really encoding where that can be done: a throwaway encoder is configured and given up
  to 3 synthetic frames one frame interval apart.
- `configure` uses the latency mode under which that candidate really encoded.

Corrected by the second repair. The first text said the answer is yes "only if a chunk comes out".
That is not what the code does, and it is not what it should do. There are three kinds of answer:

| What the test showed | What Hang is told | How the live encoder is configured |
|---|---|---|
| A chunk came out (**verified**) | Yes | In the mode the chunk came out under |
| The encoder ran and failed in every mode the browser allows, or the browser said no to both modes, or the browser gave no answer in time (**refused**) | No | Not at all: Hang moves to its next candidate |
| The test could not judge: the test picture or the encoder could not be made, the test ran out of time, or it was cancelled (**no claim**) | Whatever the browser itself said | Exactly as Hang asked, as without the gate |

So a "yes" from the gate is either a verified one or the browser's own, handed back because the page
has nothing better. Hang's own encode probe still runs after either. The console has a line for every
candidate that was not simply verified in realtime: "accepted in quality latency mode", "refused",
or "could not be tested; the browser's own answer is used". Each reports the gate's answer for one
candidate and none says what is being sent, because Hang can still pass the candidate over.

What the gate leaves alone (narrowed by the second repair): every question that does not have
exactly the members Hang's probe has, including an H.264 question with one member more. Those get
the browser's own promise, untouched, and no throwaway encoder. Hang's quantizer question is the one
derived question the gate answers, and only for a candidate that was verified in quality mode: it
is then asked of the browser in quality mode, because that is how the encoder will run.

The pinned library is not modified. `build-page.sh` refuses to build if it is, so the change had to
be outside it. Hang keeps its own candidate order, its own capability question, its quantizer probe
and its encode probe.

### 2.2 Fallback order, and why

For each H.264 candidate, in Hang's own order (High `avc1.640028`, Main `avc1.4D401F`, Baseline
`avc1.42E01E`; hardware first, then software):

| Step | Tried | Accepted when |
|---|---|---|
| 1 | The browser's own `isConfigSupported` for the realtime question | A yes goes to step 2. A no goes to step 3: quality is still tried (corrected by the second repair; the first text said the candidate was refused here). No answer within the time allowed: refused (`no_answer`), which is no evidence about the codec |
| 2 | H.264, `latencyMode: "realtime"` | A chunk comes out within 5 s. Unchanged behaviour for every browser where realtime works |
| 3 | The same candidate, `latencyMode: "quality"`, if the browser says it supports that | A chunk comes out without being asked for (before the flush at 500 ms) |
| 4 | The same, quality, output only after a flush | Only if the Baseline comparison did not succeed: Baseline under the same question was no better, or could not be measured. If Baseline did better, refused (`buffers`) so that Hang moves on to Baseline |
| 5 | The browser said no to both modes | Refused (`native`) |
| 6 | An encoder ran and gave nothing, in every mode the browser allows | Refused (`no_output`) |
| 7 | Realtime could not be judged and quality did not help | No claim: the browser's own answer stands (§2.1) |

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

Rewritten by the repair (review finding 2). **The first round's wider reading is withdrawn.** It
counted an encoder error, and a flush that completed with no chunk, as explicit evidence that the
browser cannot encode H.264. The spec's rule stands as written: missing output is never
"unsupported".

| What the test of every candidate showed | The sender is told |
|---|---|
| The browser itself answered `supported: false`, in both latency modes, for every candidate | `video_codec_unsupported`: "Your camera video cannot be sent from this browser: it refused every H.264 setting this page tried, and this call requires H.264." |
| For every candidate, each latency mode was either refused by the browser itself or its test encoder reported an error; and at least one of those was an encoder error | `video_encoder_error`: "Your camera video is not being sent: this browser's video encoder reported an error." |
| A flush completed with no chunk; a test timed out, was cancelled, or could not be run (no test picture could be made); the browser gave no answer in time; or a question was asked while two publishing attempts were alive | No diagnosis. The line follows the existing 10-second rule: `video_unavailable`, "Your camera video is not being sent right now. It did not start within 10 seconds." |

The words are those of the second repair: each line names its device, and the screen share has its
own (`SCREEN_TEXT` in `page/copy.ts`: "Your screen share cannot be sent…", and so on). "It refused
every H.264 setting this page tried" replaces "it could not encode H.264 video": the page knows what
the browser answered, not what it can do.

The microphone stays live in every case. The console has one line per refused candidate with what
was measured, and "could not be tested" lines where the gate made no claim.

The diagnosis is made apart from joining: the join does not wait for it. A diagnosis is applied only
to the attempt it was asked for, and never over video that is already live (second repair: the first
repair read the attempt number late, so an old refusal could replace "Camera live").

### 2.5 Relation to the spec

`specs/call-e2ee/spec.md`, "Publisher video codec is H.264 for this release", says the publisher
"SHALL keep Hang's per-candidate capability, quantizer and realtime probes". Hang's probes are kept
and still run, but an encoder may now be configured in quality mode, and the capability answer comes
from an encode. A paragraph and a scenario marked PROPOSED 2026-12-27 were added there. The repair
rewrote the paragraph's last part to match §2.4 and added one scenario; both remain PROPOSED.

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

Rewritten by the repair (review findings 1, 5 and 7). `bridge.ts` and `owned-reader.ts` are still
**not edited**; the page now reads the bridge's own state for each track (`DecryptBridge.tracks`,
`manifestRetryAt`) every half second and after every report, instead of keeping a second account
built from reports. `page/peer-view.ts` (no DOM, no timers) decides what to show:

| The bridge says about a track | Shown for that kind of track |
|---|---|
| `ended` | "…stopped and is not being retried." |
| `retrying` (a wait until a set time, whatever caused it) | "Waiting to retry this person's video." |
| `starting`, after two subscriptions in a row timed out starting | "Waiting for this person's video to start." |
| No subscription open, and a refusal was reported for it | The retry line for `retry_wait`; otherwise the stopped line |
| `opening` or `starting` after a failure | "Reconnecting this person's video…" |
| Subscribed (`idle` or `reading`) after a failure, no evidence yet | "Reconnecting…" for 10 s, counted from the first failure of the run; after that "This person's video had a connection problem and has not been seen to recover. It may only be muted or idle. If it should be playing, press Reconnect." |
| No failure in this stream | Nothing |

**Nothing is cleared because time passed, because a track was reopened, or because the same stream
was accepted again** (`mjolnir-a8tt`: a retry is not certain to happen). Trouble ends only on
evidence about that same track:

- the bridge delivered a frame of that track after its failure (`deliveredAt > failure.at`, both on
  the bridge's clock). A camera never clears a screen share, video never clears audio, and the
  catalog clears itself only by a catalog frame delivered after its own failure;
- for the rendition shown on a visible tile, also two samples with a newly painted picture after
  that delivery was seen. While the player has not chosen a rendition yet, this holds for every
  picture track;
- the person's manifest no longer lists the track (it is then `parked` with no refusal, or absent
  from an applied manifest);
- a new stream (a different epoch), which has no failures.

Added by the second repair, because the first repair let trouble vanish in two ways:

- **A reconnection of the same stream.** The bridge then has new rows with no failure and no
  delivery. The page keeps what it knew about each track until one of the four events above happens
  for that track; while the rows are missing it says "Reconnecting…". Only an `accepted` report with
  a different epoch counts as a new stream.
- **A switch of rendition.** The player goes on painting the outgoing rendition until the incoming
  one catches up, and does not say which it is painting. So from the sample in which the selection
  changes, a painted picture counts for the incoming rendition only when the bridge has also
  delivered a newer frame of that rendition since the last counted one. Two such samples are needed,
  as before.

A muted microphone, a still screen share and an idle catalog deliver nothing, so their recovery
cannot be observed. They are not called silent or broken: after 10 s the line says the track has not
been seen to recover and may only be muted or idle. The moment they deliver one frame, the line goes.

"Video playing." means pictures are being painted and one is on the tile: the media time of the last
painted picture (`renderer.out.timestamp`) changed between two samples, both taken with the video
offered, the tile visible (`renderer.out.visible`), no error and the same rendition, and the last
change is at most 3 s old. An offscreen tile or a hidden tab reads "Video paused while this person's
picture is not on screen.", not stalled. Withdrawal, replacement, an error and loss of visibility
each drop what was seen before.

Changed by the second repair: the 3 s is a grace for a picture that is still there, and for nothing
else. In the sample in which the picture is gone the line is "Waiting for this person's video…"; in
the sample in which the renderer, the decoder or its source reports an error it is "This person's
video cannot be shown in this browser right now."; a rise in the decoder's failure count drops what
was seen before. The page takes a sample at once when any of these happens instead of waiting for
the next half second. A picture that is on the tile with no newer one seen yet reads "A picture from
this person is shown. No newer one has been seen yet." The decoder's `frameCount` is still shown in the small list as "frames received" and decides
nothing.

Text built for the console uses fixed words and checked values only. A report's reason is logged
only when it is one of the typed codes of `Failure` or `ReadRefused`, or a known reason word; any
other text, one word or many, is logged as `other`.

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
- The track-trouble lines for audio, screen share and the catalog in a browser. The video line was
  run in Brave and Firefox (§8.3); the others have unit tests only.
- The "not seen to recover" wording on a really muted microphone after a real failure.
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

## 8. Repair after review, 2026-12-27

The review
([`reviews/2026-12-27-firefox-video-and-states-review.md`](reviews/2026-12-27-firefox-video-and-states-review.md))
sent the change back with eight findings. Commits on `main`: `5eaba6c4` (gate: 2, 3, 6, 8), `7fc6c751`
(view: 1, 5, 7), `8dfc3176` (Reconnect: 4), `c8703fa8` (browser checks). Evidence:
[`logs/prod-call/2026-12-27-repair.md`](../../../clients/call-crypto/logs/prod-call/2026-12-27-repair.md).

### 8.1 Each finding and its change

"Mutation" is a one-line change to the fixed code, applied alone; each one listed makes the named
test file fail.

| # | Finding | Change | Test, and a mutation it catches |
|---|---|---|---|
| 1 | "Video playing." rested on a counter of frames accepted for decoding | `page/peer-view.ts` `PeerVideo.update` judges by the painted picture's media time, with visibility, render error and rendition (§3.2). `page/ports.ts` samples them from both players | `page/peer-view.test.ts`: growing input with no paint, a hidden tile, a new offer with old counters. Mutations: a picture already there counts as new; a hidden tile keeps its history; a rendition change keeps its history; a cleared picture counts as a paint. `page/ports.test.ts`: painted taken from the input counter; tile always visible; render error not reported |
| 2 | "Unsupported" diagnosed from an inconclusive probe | §2.4. `call/encode-probe.ts`: a verdict of `unsupported` needs the browser's own refusal; encoder errors give `encoder_error`; everything else `inconclusive`. `call/session.ts` maps them and no longer waits for the diagnosis to finish joining | `call/encode-probe.test.ts`, `call/session.test.ts`. Mutations: encoder evidence diagnoses unsupported; an empty flush counts as an error; a failure to make the test picture counts as an encoder error; a missing native answer is taken as false; the join waits for the diagnosis; the `encoder_error` verdict is dropped |
| 3 | Probe mode and verdict shared across configurations and attempts | The measured mode is keyed by codec string, hardware preference, width and height. A smaller size inherits only when every measured size covering it agrees, never upward. `EncoderGate.begin()` opens a publishing attempt; `page/ports.ts` opens one per camera or screen track and ends it with the track. A verdict counts only questions asked during its own attempt, about one size; attempts that overlapped give `inconclusive` | `call/encode-probe.test.ts`, `page/ports.test.ts`. Mutations: mode keyed without size; inherit without agreement; inherit upward; verdict over more than one size; attempts never marked shared; answers asked before the attempt counted; one record for the whole page; record not ended; verdict ignores the track |
| 4 | Reconnect did nothing after a failed first join (`mjolnir-hqdn`) | `call/session.ts` `retry()`: joins when no join has succeeded yet, reconnects otherwise. The button calls it. Nothing else was added: no automatic retry, no supervisor | `call/session.test.ts` (2 tests). Mutations: the button only reconnects; the button always joins |
| 5 | Trouble that never cleared for healthy screen-share and catalog tracks and a muted microphone | §3.2: state read per track from the bridge; recovery is a delivery of that same track; honest wording where recovery cannot be seen. `peer_track_silent` is gone, `peer_track_unconfirmed` replaces it | `page/peer-view.test.ts`. Mutations: any delivery clears; delivery at or before the failure counts; paints before the delivery count; one paint is enough; the tile's rendition cleared by delivery alone; trouble dropped after a time; never unconfirmed; a new failure restarts the reconnecting time; refusal survives a seen subscription; manifest wait not shown |
| 6 | Probe deadlines could stack; no cancellation; duplicates | One budget of 8 s for a whole selection, 5 s for one probe, a bound on the browser's own answer, and 15 s on a verdict. One probe per configuration within a selection. Ending the last attempt, or beginning a new one alone, cancels probes still running | `call/encode-probe.test.ts`. Mutations: no selection budget; no per-selection cache; `end()` does not stop probes; `begin()` does not stop stray probes; the probe ignores cancellation; the deadline timer is not first; the native answer awaited without bound |
| 7 | The console filter let single-word transport messages through | Closed lists (§3.2) | `page/peer-view.test.ts`: single words, URLs, typed-looking codes that are not codes. Mutations: any short word passes as a reason; any typed-looking code passes; any word passes as an action. The lists are checked against the sources they copy |
| 8 | The overridden `isConfigSupported` did not return the browser's normalised configuration; the installed `configure` had no test | The answer is the browser's own object with only `supported` decided by the gate; questions the gate does not judge are passed through untouched. `page/encoder-gate.test.ts` installs the gate into a scope with a stand-in encoder class | `page/encoder-gate.test.ts`, `call/encode-probe.test.ts`. Mutations: `super.configure(config)` (the review's survivor, now caught); the answer drops the normalised configuration; other questions wrapped in a new promise; the gate skips the real encode; `effective` never rewrites |

One mutation is known to survive: removing the session's check that an attempt is still open before a
late diagnosis is applied. The availability fence beside it already ignores a stale attempt, so the
two checks are equivalent there. (The second repair removed that check and fixed the fault the
reviewer found next to it; §9.1.)

### 8.2 Chromium through the gate, exactly

`browser/prod-call/gate-compare.mjs` asks the browser and the gate the same 28 questions and compares
answers and returned configurations. Brave 159: **no difference** in any answer or configuration; the
live encoder is configured `realtime` exactly as without the gate. What differs is cost only: one
throwaway encoder per configuration Hang asks about, 11 in that run, 2.9 s in all, of which 2.7 s was
the first hardware encoder starting cold. Firefox 161: 8 differences, all High and Main going from supported to
refused, which is the change's purpose; Baseline is configured in quality mode.

### 8.3 In real browsers

Firefox 161.0.1 and Brave 159.0.8154.113, headless, synthetic media, local build
`7649413b154075b2e02a` (the repair rebased onto `6b610036`), production relay, tokens from
`mj relay token`. Each check was also run before the rebase, with the same result.

- **Withheld `SUBSCRIBE_START`** (`browser/prod-call/trouble.mjs start`), both browsers as viewer.
  The viewer's browser holds back the relay's reply on the video SUBSCRIBE stream only. For the
  10-second start wait the line says "Waiting for this person's video…" and no trouble. Then one
  console line `track_failed track=video reason=Refused:start next=resubscribe` and "Reconnecting
  this person's video…". The replacement is held 12 s more: the line stays, nothing is called
  playing, nothing is painted. On release the line clears after 0.3 to 0.6 s, at the second or third
  painted sample and not before; the driver also sees the canvas pixels change.
- **Decoder that hands no picture on** (`trouble.mjs nodecode`), both browsers as viewer: the old
  counter grows by about 440 (Brave) and 290 (Firefox) frames in 15 s, nothing is painted, and the
  page says "Waiting for this person's video…" throughout, never "Video playing.".
- **Failed first join** (`browser/prod-call/first-join.mjs`), both browsers: the first WebTransport
  session is refused; the page says "No connection to the relay. Check your network, then press
  Reconnect." and dials nothing on its own for 4 s; one press connects in 2 to 3.5 s with the camera
  live.
- **Sender's line** (`no-video.mjs`), five cases in each browser: only the browser's own refusal
  reads `video_codec_unsupported`; encoder errors read `video_encoder_error`; an empty flush, an
  untestable gate and a silent encoder read `video_unavailable` after 10 s.
- **Two-way call**, both orders: as in §5, now with "Video playing." resting on painted pictures on
  both sides for the whole observation, and no trouble line.

### 8.4 Not done in the repair

The first three are the rest of finding 6 and are filed as `mjolnir-rurh.5.2.1`.

- No retry of a probe when the tab becomes visible again, and no release of probes on suspension.
  A probe that times out in a hidden tab gives no diagnosis, which is the safe side.
- No memory of a refusal across selections: each selection tests again.
- A screen share started while the camera is still being selected shares the attempt, and so never
  gets a diagnosis of its own. Its line then follows the 10-second rule.
- The supervisor of `proposal-2026-12-27-reconnect-r2.md` was not built; `mjolnir-hqdn` is the button
  only.
- Not tested: see §6.

### 8.5 For the owner to approve

Superseded by §9.6, which says the same and more in plain words. Kept as the first repair wrote it.

1. Testing an encoder for real before trusting the browser's "supported".
2. Sending in quality latency mode when realtime gives no output, tried realtime first, for every
   browser.
3. Passing over High and Main where they only encode by holding frames, in favour of Baseline.
4. Encoder errors in both modes read "encoder error", not "unsupported". The spec allows
   "a typed exhaustion error from the encoder" to establish unsupported; this change does not treat an
   `EncodingError` from a test as that.
5. New and changed words on the page: "Video paused while this person's picture is not on screen.",
   "This person's video cannot be drawn in this browser right now.", the "not seen to recover, may only be muted or idle" line in place of "no audio
   since a connection problem", and the two sender lines of §2.4.
6. Reconnect acting as "join again" before the first successful connection.
7. The numbers: 8 s for a selection, 15 s for a verdict, 10 s of "reconnecting", two painted samples
   to confirm recovery, 3 s without a new picture for "stalled".

## 9. Second repair, 2026-12-27

The review of the repair
([`reviews/2026-12-27-firefox-video-and-states-repair-review.md`](reviews/2026-12-27-firefox-video-and-states-repair-review.md))
sent the change back again: one privacy regression in the Reconnect change (P0), four P1 findings
and five P2 items. It confirmed that Firefox sends H.264 and Brave paints it, the withheld-START
sequence, the offscreen pause, the owner's key surviving a retry, Brave's zero differences through
the gate, and that Brave's second WebTransport is the pinned library's own 500 ms connection race.

Commits on `main`, in order: `a1f9b967` (P0: switched-off devices), `93c041fb` (P1: "Video
playing." over a picture that is gone), `02cffef5` (P1: an encoder's mode; P2: bounding, cancelling,
the wrapper), `5b3bf87d` (P1: track trouble), `9e13267f` (P1: the lines; P2: the diagnosis and its
attempt), `e99a25f4` (P2: the browser drivers), and the commit that adds this section, the spec text
and the evidence. Evidence:
[`logs/prod-call/2026-12-27-repair-2.md`](../../../clients/call-crypto/logs/prod-call/2026-12-27-repair-2.md).
Everything in §9.3 and §9.4 was run on `e99a25f4`, which is the tree on `main` after the last
rebase: build `2a7635befc8efc4b8728`.

### 9.1 Each finding, its change and its evidence

"Before" and "after" in the browser column are the same driver on the build without the fix and on
the build with it. Every mutation is one small change to the fixed code, applied alone on the final
tree (§9.4); each one named makes a test fail.

| Finding | Change | Tests | Mutations caught | In a browser |
|---|---|---|---|---|
| **P0. Reconnect overrode an explicit mute** (`mjolnir-hqdn.1`) | `call/session.ts`: one record of what the person switched on (`wants`), read where a device would be opened, on every path (§9.2). A join starts only what is on. A device granted late, after it was switched off, is stopped. `page/app.ts`: the buttons show that record | `call/session.test.ts`, the 12 tests named `mjolnir-hqdn.1: …`, one per path: failed join then Reconnect twice; off while the dial is pending; off while the publisher is starting; off while the browser hands the device over; off and on again before the join completes; publishing again after another device took over; reconnect in a call; Leave; Retry video; screen share | 15 of 15 (`p0-session`) | **Before** (build `7649413b…`, Brave owner, Firefox guest, `mute-retry.mjs`): both switched off after a failed first join, then Reconnect: in 12 s the guest got 192 video frames, painted 31 pictures, decoded 590 audio frames, 69 audible windows; the owner's page said "Camera live", "Microphone live" beside two buttons showing off. Off while the first dial was pending: 118 video frames and 399 audio frames in 8 s. **After**: 7 runs, both browsers as owner, both off / camera only / microphone only, after a failed join / during a pending dial / in the call: 0 frames, 0 pictures, 0 decoded audio, 0 audible windows, loudness 0, the device never asked for; then switched on, pictures painted and sound heard |
| **P1. "Video playing." over a black tile** | `page/peer-view.ts` `PeerVideo.update`: a picture that is gone, or an error, ends "playing" in that sample; a rise in decoder failures drops what was painted before. `page/ports.ts`: decoder and source errors are in the sample, and these events are sampled when they happen | `page/peer-view.test.ts` (2: "a picture that is gone ends playing in that sample…", "a failure the decoder or its source holds is said at once…"), `page/ports.test.ts` (1) | 7 of 7 (`playing-view`), 8 of 8 (`playing-ports`) | **Before** (`playback.mjs`, Firefox viewer, decoder error injected after normal reception): 57 samples in 6 s all black, 27 of them said "Video playing.", the last 2.7 s after the picture went. **After**, Firefox and Brave as viewer: no black sample says playing; the line is "This person's video cannot be shown in this browser right now." |
| **P1. Another publisher could change a working encoder's mode** | `call/encode-probe.ts`: the mode is kept per probe, found by the probe's own `avc` object, which every configuration Hang derives carries (the header of the file, and the spec text). No table keyed by size, nothing another question can overwrite or remove | `call/encode-probe.test.ts` (3 tests "gate (repair review, P1)…", 1 "verdict (repair review, P1)…"), `page/encoder-gate.test.ts` (1: "a working encoder's mode survives another publisher's refusal at the same size") | 37 of 37 (`gate-probe`, `gate-probe2`; shared with the two gate rows below), 2 of 2 (`gate-page`) | **Before** (`gate-overlap.mjs`, the reviewer's steps: camera verified in quality mode, then a second publisher's question of the same size refused), Firefox: of four batches of ten frames the last three were configured realtime, and the last two gave no chunk and `EncodingError`. **After**: Firefox ten chunks in every batch, all quality, identical to the control run; Brave ten in every batch, all realtime |
| **P1. Track trouble could vanish without recovery** | `page/peer-view.ts` `PeerTracks`: what is known about a track is kept across a reconnection of the same stream, and dropped only for a new epoch, a manifest without the track, or evidence (§3.2). During a rendition switch a picture counts for the incoming rendition only with a newer delivery of it | `page/peer-view.test.ts` (3: "a failure with no recovery is kept across a reconnection of the same stream", "pictures of the outgoing rendition do not clear the one the player switched to", "a track that fails again and again does not start over as reconnecting each time") | 19 of 19 (`tracks`), among them the paint threshold changed to one | The reviewer found both in a model, and so did the tests. In browsers `trouble.mjs start` (a held `SUBSCRIBE_START`) still passes all 21 checks in both. **A same-epoch reconnection and a rendition switch were not produced in a browser** (§9.5) |
| **P1. Lines that were not true** | A screen share has its own words (`SCREEN_TEXT`); "Camera off: you switched it off." instead of "Camera muted."; a retried join that cannot dial while the earlier connection carries the call says publishing failed, not "No connection"; "Waiting for … to start." while a start is open and "Waiting to retry …" for a scheduled wait, neither claiming repeated failures; a device that could not be set up says so and does not blame the encoder | `page/copy.test.ts` (5 tests "copy (repair review): …", one per corrected line), `call/session.test.ts` ("a retried join that cannot dial does not say there is no connection while the earlier one carries the call") | 10 of 10 (`lines-copy`), 7 of 7 (`lines-session`), 4 of 4 (`lines-view`), 1 of 1 (`lines-media`) | **Before** (`sender-lines.mjs`, Brave, screen share refused by the browser): the screen line read "Camera permission was denied." beside "Camera live (H.264)."; camera off read "Camera muted." **After**, both browsers: "Screen sharing was not allowed, or the picker was closed.", the camera line untouched, "Camera off: you switched it off." The retry line and the two waiting lines have unit tests only |
| P2. Bound and cancel the work that was started | Every selection that still has work is tracked and stopped when the last publisher ends; a stopped selection records nothing. The wait for the browser's own answer, and for the quantizer answer, ends with the budget (or 250 ms after it): the caller gets "not supported" with no evidence instead of a promise that may never settle | `call/encode-probe.test.ts` (5 tests "gate (repair review, P2)…") | in the 37 above | A model only. Deferred as the reviewer proposed, on `mjolnir-rurh.5.2.1`: retry when a tab becomes visible, cleanup on suspension, remembering refusals |
| P2. Narrow the wrapper, return independent results | `call/codec-policy.ts` `isHangProbe`: exactly Hang's members, `hevc` undefined, `avc` exactly `{format:"annexb"}`. Each caller gets its own copy of the normalised configuration. The console line says "candidate accepted", not "sending" | `call/encode-probe.test.ts` ("identical questions share the measurement, and each answer is a copy of its own"), `page/encoder-gate.test.ts` | 4 of 4 (`gate-policy`) | `gate-compare.mjs`, both browsers: the questions that are not Hang's get the browser's answer value for value and build no encoder |
| P2. The diagnosis across a configuration change | `call/session.ts`: the attempt is noted when the diagnosis is asked for and the answer is applied to that attempt only, never over live video. The redundant lifetime check is removed | `call/session.test.ts` ("a diagnosis is the attempt's it was asked in, and is never set over video that is being sent"): the reviewer's sequence, for both verdicts | in `lines-session` | A port-level case, as the reviewer says; not a browser one |
| P2. The reviewer's three surviving mutations | 1. The session's lifetime check: the code is gone. 2. The early "shared" check: the code is gone, one check remains and its mutation is caught. 3. The paint threshold: the test now asserts one and two literally, and "the exported threshold is one" is caught | as above | | |
| P2. Stronger browser drivers | `first-join.mjs` counts page dials, racing sessions, refused and established sessions, publisher starts and device requests apart. `trouble.mjs` requires the three expected tracks, no paint while held, a row never lost after release, clearance only while the track is read, each console line once. `gate-compare.mjs` compares whole normalised values, requires ten chunks under the accepted mode from a configuration derived as Hang derives it, and exits non-zero on an unexpected difference | | | All pass in both browsers (§9.3) |
| P2. Owner decisions and spec text | §9.6; §2.1, §2.2 corrected; the PROPOSED paragraph of `specs/call-e2ee/spec.md` rewritten, its two scenarios scoped to an attributable attempt, the no-error case split out, three scenarios added | | | |

### 9.2 The Reconnect change, looked at again

The P0 was a retry reading what to start from a fixed list instead of from the person's choices. So
every path that starts or restarts something was read for the same fault: first join, retried join,
reconnect in a call, "Retry video", publishing again after another device took over, a late device
grant, and Leave.

| State | What a retry did before | Now |
|---|---|---|
| Microphone switched off | A retried join opened and published it | One record of what is switched on (`CallSession.wants`), read at the moment a device would be opened, on every path. A device that is granted late, after it was switched off, is stopped and never encoded |
| Camera switched off | The same; and "Retry video" switched a camera on that was off | The same record. "Retry video" restarts a camera that is on and does nothing for one that is off; the button is disabled then |
| Screen share | Never restarted by a retry (correct), but its button went on saying "on" after a refused or ended share, and after another device took over | The choice falls back to off when a share is refused, ends or is superseded. No path but a press on the button starts a share: the browser requires the press |
| The three buttons | Each kept its own copy of on/off, which could disagree with the session | They show the session's record and hold no state of their own |
| Microphone switched on before a publisher existed | The line said "Microphone muted." | It says what is true of the state it is in |
| Label, call key, invitations already made, readers | Kept | Kept. The reviewer made a new invitation after a retry and the guest played protected media; the unit tests check the key object is the same |
| Admission token | Read again for each dial | Unchanged |
| Selected devices | The page has no device selection: it asks the browser for "a camera" and "a microphone" | Unchanged. If a selector is added, its choice must live in the same record |
| A retried join that cannot dial, while the earlier connection still carries the call | Said "No connection to the relay." although watching went on | Says "Your media could not be published to the call. You can still watch. Press Reconnect to try again." |

Found on the way and not part of the review:

- A viewer whose decoder fails for one person's video keeps "This person's video cannot be shown in
  this browser right now." until the page is reloaded. The pinned library remembers a decode failure
  for a source and does not retry it; neither the sender switching the camera off and on nor the
  viewer pressing Reconnect clears it, because the page's player reads a local copy of the broadcast
  that outlives a connection. Filed as `mjolnir-hqdn.2`. The line is true for as long as it shows.
- With the camera on, a screen share that fails gets no cause of its own, only the 10-second line:
  its questions were asked while the camera's attempt was alive, and the gate cannot tell whose they
  were. Sound, and a limit on diagnosis. Noted on `mjolnir-rurh.5.2.1`.
- The 8-second budget is per run of questions. A pause of more than 1 second between two questions
  starts a new one. Within one start of video Hang asks without such a pause, so it is one budget
  there; the header of `call/encode-probe.ts` and the spec text now say this instead of "one
  selection".

### 9.3 In real browsers, on the final build

Firefox 161.0.1 and Brave 159.0.8154.113, headless, synthetic camera and microphone, this Mac,
local build `2a7635befc8efc4b8728` of `e99a25f4`, production relay with tokens from
`mj relay token`, the machine otherwise idle. Every driver exits non-zero when a check fails.

| Driver | What it requires | Result |
|---|---|---|
| `mute-retry.mjs` (new) | With a device switched off, at the other side: no frame for its decoder, no picture painted, no decoded audio, no audible window, loudness 0, for 8 to 12 s; the device never asked of the browser; the button and the line both say off. Then, switched on: pictures painted and "Video playing.", sound heard | 7 runs pass: Brave owner (failed join / pending dial / in the call, both off; failed join, camera off) and Firefox owner (failed join and pending dial, both off; failed join, microphone off) |
| `playback.mjs` (new) | After an injected decoder failure the tile is black and no sample says "Video playing."; it is not said again without newly painted pictures | Pass, Firefox and Brave as viewer |
| `gate-overlap.mjs` (new, no relay) | The reviewer's steps. A camera encoder's four batches of ten frames give ten chunks each under one latency mode, with and without a second publisher's refused question | Pass. Firefox all quality, Brave all realtime |
| `sender-lines.mjs` (new, one person) | A refused screen share speaks of the screen, the camera line is untouched, a camera switched off says so | Pass, both |
| `first-join.mjs` | A refused first session, no dial on its own for 4 s, one page dial per press, at most one racing session per dial, one established session left open, one publisher start, each device asked for once and not by the failed join | Pass, both: 2 dials, 1 refused, 1 established |
| `trouble.mjs start` | The three expected tracks; nothing painted while `SUBSCRIBE_START` is held; the row never lost; cleared only while the track is read and after two painted samples; one console line, once | Pass, all 21 checks, both as viewer |
| `trouble.mjs nodecode` | A decoder that hands on no picture: frames grow, nothing painted, never "playing" | Pass, both as viewer |
| `gate-compare.mjs` (no relay) | Whole normalised values equal the browser's own except where the gate refused; no encoder for other questions; ten chunks under the accepted mode | Pass. Brave 0 differences in 28 questions; Firefox 8, all High and Main refused, Baseline in quality mode |
| `no-video.mjs`, five cases | Only the browser's own refusal reads `video_codec_unsupported`; errors read `video_encoder_error`; an empty flush, an untestable gate and a silent encoder read `video_unavailable` after 10 s | As required, both |
| `drive.mjs`, the two-way call | Firefox owner with Brave guest, then Brave owner with Firefox guest | Both: "Video playing." on both sides in all 15 samples of 76 s, Firefox sending `avc1.42E01E`, Brave `avc1.640028`, no trouble line; mute and camera-off told to the other side; one Content-Security-Policy report in Firefox, made by its screenshot (§3.3) |

The "before" runs of the first four rows are in §9.1. The same set had passed on the build before
the last rebase (`2188b4f5284fede9fcf6`).

### 9.4 Tests and mutations on the final tree

The review of the first repair found that its mutation sets had been run before the last rebase.
This time everything below was run on `e99a25f4`, the commit on `main`, after the last rebase.

`scripts/test.sh` with `MOQ_ROOT`, `BUN` and `CALL_PAGE_DIR` (the build above): `ALL OK`. node 539
tests in 14 files, bun 649 in 23 files, page-parsers 171, r1-harness 47, probes 27, runner-probes
19, page-build 16, runner-self 11, events 11, vectors 7, lowered-budget 5, watch-pinned 5, lifecycle
4, page-policy 2, header-policy 2, strict tsc clean. Not run, inputs not available here:
`artifact-stage`, `artifact-acceptance`, `pinned-deps-mutants`. `scripts/typecheck-page.sh`: OK
(tsc 6.0.3). The counts include the other agents' reader and pacing tests that landed meanwhile.
The files this repair changed: `call/session.test.ts` 72, `call/encode-probe.test.ts` 36,
`page/ports.test.ts` 25, `page/peer-view.test.ts` 24, `page/copy.test.ts` 9,
`page/encoder-gate.test.ts` 6.

Mutations, each applied alone to a fresh archive of `e99a25f4` and run against the seven node
suites of the changed files (265 tests unmutated):

| Set | Mutations | Caught |
|---|---:|---:|
| This repair: switched-off devices 15, "playing" 7 + 8, the gate 34 + 3 + 4 + 2, track trouble 19, the lines 7 + 10 + 4 + 1 | 114 | 114 |
| The first repair's sets, where the code they change still exists | 42 | 42 |
| The first repair's sets, where it does not (the size-keyed mode table, the "shared" mark, the old budget code, the old paint rule) | 24 | not applicable |

None survived. Two of the 42 are caught by a test that hangs and is stopped by the runner's time
limit ("the probe ignores cancellation", "the join waits for the diagnosis"), as in the review.
The full list with the failing test of each is `mutations.log` in the evidence directory.

### 9.5 Not done, and not proven

Not done:

- Retrying a test when a hidden tab becomes visible, releasing tests when a tab is suspended, and
  remembering a refusal from one run of questions to the next. The reviewer proposed deferring these
  for owner testing; they stay on `mjolnir-rurh.5.2.1`.
- A cause for a screen share that fails while the camera is on (§9.2). Same bead.
- A retry of a viewer's failed decoder (`mjolnir-hqdn.2`).
- The supervisor of `proposal-2026-12-27-reconnect-r2.md`. Reconnect is still the button only.
- No release artifact, no deploy. The page sources changed again, so the next controller deploy needs
  a newly built and recorded artifact.

Not proven:

- **In a browser:** track trouble kept across a reconnection of the same stream, and during a
  rendition switch; the "publishing failed, you can still watch" line of a retried join; the two
  waiting lines for a track ("to start", "to retry"); the "not seen to recover" line on a really
  muted microphone; trouble lines for audio, screen share and the catalog. All have unit tests and
  mutations; none was produced in a real call.
- **A successful screen share.** Headless browsers here cannot grant one. Only the refused case ran.
- **How much the encoder test adds between Join and the first picture at the other side.** Not
  measured against a page without the gate.
- **Firefox's microphone under load.** While the mutation runs were using every core of this Mac,
  a Firefox sender's microphone, switched on, was not heard in Brave for 30 s in four runs out of
  four, though Firefox's page said "Microphone live." With the machine idle the same check passed
  eight times out of eight, the final build included. Video arrived every time. The cause was not
  looked for: it may be the browser's synthetic microphone starving, or a real audio start that
  fails silently on a busy machine. Two of the failed records are kept in the evidence. Filed as
  `mjolnir-hqdn.3`.
- A real camera or microphone, a second machine, Safari, Chrome itself, any phone, Windows or Linux,
  a poor network, a long call, more than two people.
- The native reader decoding Firefox's quality-mode Baseline stream. Brave decodes it; the spec's
  acceptance needs the native reader.
- That the mode stays attached to its probe after the Hang pin moves: it rests on Hang deriving each
  configuration as a shallow copy. `page/encoder-gate.test.ts` and `gate-overlap.mjs` check it
  against the present pin.

### 9.6 For the owner to decide, in plain words

These replace §8.5. Nothing here is on production. Each point says what the page does now, what it
costs, and what the other choice would be.

1. **Try the video encoder before trusting the browser.** When your camera or screen share starts,
   the page first runs the browser's H.264 encoder on up to three made-up grey pictures to see
   whether anything comes out. It does this in every browser, because a browser can say "supported"
   and then send nothing; Firefox does. *Cost:* video can take longer to start. In Brave it is
   usually one extra encoder start, up to about 3 seconds the first time in a newly opened browser.
   How much this adds between pressing Join and the other person seeing you was not measured. If the
   try cannot be run or runs out of time, the page goes by the browser's own answer, as it did before.
   *Other choice:* do it only in Firefox, which needs a list of browser names that has to be kept up.

2. **Low delay first, then the "quality" setting; H.264 only.** The page first asks the encoder for
   its low-delay setting. If the browser refuses that or nothing comes out, it tries the same H.264
   profile in the encoder's "quality" setting. That second try is what makes Firefox send video at
   all. *Cost:* quality may add delay (Firefox measured about 34 ms from picture to data; Brave at
   low delay 10 ms) and may use data differently, which was not measured. No other kind of video is
   tried: that is your earlier decision, and it stands. VP8 would have worked in Firefox at low
   delay and was not used. If one setting cannot be tested, another that works may still be used.

3. **Prefer the simplest H.264 profile when a richer one holds pictures back.** In Firefox the High
   and Main profiles hold 15 pictures before sending the first, about half a second; Baseline holds
   one to four. So the page passes over High and Main, but only when it measured Baseline doing
   better in the same go. If that comparison does not succeed, it uses the richer profile. A
   three-picture test cannot promise the delay stays low in a long call.

4. **What you are told when your video cannot be sent.**
   - "…it refused every H.264 setting this page tried" only when the browser itself said no to every
     profile and every hardware choice, in both settings.
   - "…this browser's video encoder reported an error" when every one of them was either refused or
     broke with an error, and at least one broke. *Please approve this in so many words:* it counts
     an error from the page's own try, where the decision of December 6 named only an error from the
     encoder that is really sending.
   - "…is not being sent right now. It did not start within 10 seconds." for everything else.
     Silence by itself is never called "unsupported" or "an error".
   - If camera and screen share are started so that their tries overlap, the page cannot tell which
     one a result belongs to, and gives neither of them a cause. In practice a screen share started
     while the camera is on gets only the 10-second line.

5. **The words on the page, and switched-off devices.**
   - *A camera or microphone you switched off is never opened:* not when you join, not when a join
     is tried again, not by Reconnect, not by "Retry video", not when this device takes publishing
     back from another. Nothing of it reaches the other person. Both are **on** when you press Join;
     there is no choosing before that. You can switch either off from the moment the call controls
     appear, also while it is still connecting. *Other choice:* start with both off, or ask first.
   - Your own lines name the device: "Camera live (H.264)." / "Camera off: you switched it off." /
     "Sharing your screen (H.264)." / "Screen sharing was not allowed, or the picker was closed." /
     "Screen sharing stopped." A refused screen share no longer says anything about the camera.
   - About another person's picture: "Waiting for this person's video…", "A picture from this person
     is shown. No newer one has been seen yet.", "Video playing.", "No new picture from this person
     for a few seconds.", "Video paused while this person's picture is not on screen.", "This
     person's video cannot be shown in this browser right now."
   - About another person's connection, per kind (audio, video, screen share): "Reconnecting this
     person's video…", "Waiting for this person's video to start.", "Waiting to retry this person's
     video.", "This person's video had a connection problem and has not been seen to recover. It may
     only be muted or idle. If it should be playing, press Reconnect.", "This person's video stopped
     and is not being retried."
   - *One thing to know:* when a person's picture is not on your screen, the page cannot see
     pictures being painted. For such a tile, and for sound, a connection problem counts as over as
     soon as data of that kind arrives again. For a picture you can see, the page also waits until
     it has seen two new pictures painted.
   - If your browser fails to decode one person's video, that line stays until you reload the page
     (`mjolnir-hqdn.2`). *Other choice:* fix that before anyone else tests.

6. **What the Reconnect button does.** Until the call has worked once (no connection, or connected
   but your media could not be published), it tries to join again. After that it replaces the
   connection and nothing else. It keeps what you switched on and off, your label, the same call key
   and the invitations you already made. It does not restart a camera or microphone that is already
   set up, and it never switches anything on. A camera that failed has its own button, "Retry
   video", which does nothing while the camera is switched off. Nothing retries on its own.

7. **The waiting times, each on its own clock.**

   | What | How long | Counted from |
   |---|---|---|
   | One try of an encoder setting | up to 5 s | the try starting |
   | All tries for one start of video | 8 s | the first question; a pause of over 1 s starts a new 8 s |
   | The browser's own answer once those 8 s are used up | 0.25 s | the question |
   | Finding a cause ("refused" or "error") | up to 15 s, then no cause | video starting |
   | Your line "It did not start within 10 seconds." | 10 s | your camera being ready, switched on and asked for; it does not wait for the times above |
   | "Waiting for this person's video to start." | after the reader gave up on two starts in a row | each start: once a first group of that track is known, 10 s |
   | "Reconnecting this person's …" before it becomes "has not been seen to recover" | 10 s | the first failure of that run |
   | A picture you can see counts as recovered | two samples with a new picture, half a second apart | data of that track arriving after the failure |
   | "No new picture from this person for a few seconds." | 3 s | the last new picture, while a picture is still shown |
   | "Video playing." ending when the picture is gone or the decoder fails | at once | |
