# Firefox sends video, and the page says what is happening

Date: 2026-12-27 (UTC). Beads `mjolnir-rurh.5.2` and `mjolnir-rurh.5.3`. Status: implemented in
`clients/call-crypto` source and tested as described in §5 and §8. **Reviewed five times, sent
back five times
([first review](reviews/2026-12-27-firefox-video-and-states-review.md),
[review of the repair](reviews/2026-12-27-firefox-video-and-states-repair-review.md),
[review of the second repair](reviews/2026-12-27-firefox-video-and-states-repair-2-review.md),
[review of the third repair](reviews/2026-12-27-firefox-video-and-states-repair-3-review.md),
[review of the fourth repair](reviews/2026-12-27-firefox-video-and-states-repair-4-review.md)), and
repaired five times (§8, §9, §10, §11, §12); the fifth repair is not reviewed. **The third repair's tree
(`c5bf74ed`) was built into artifact `ba38e312c76910872938` and deployed to production on 2026-12-27
by its owner
([record](../../../clients/call-crypto/logs/artifacts/ba38e312c76910872938.md)); the fourth and fifth
repairs are not in a release artifact and not deployed, so production has the fault §11 is about. Where §1
to §10 say that production serves build `97c932fb005241886828`, that was so when they were written.

§2.1, §2.2, §2.4 and §3.2 describe the code as it is after the second repair and say where it
changed them. §5 is the record of the first round, §8 of the first repair and §9 of the second;
they are unchanged except where marked. §11 is the fourth repair: it changes where two of §10.2's
four facts are counted and nothing else of §10. §12 is the fifth: it changes how a call waits behind
an earlier call's request (§11.2) so that the wait keeps nothing of a call that was left. Where the earlier sections and §10 differ, §10 is current: in particular
the words of a person's own camera, microphone and screen-share lines quoted in §1 to §9 are those
of their time, and §10.4 has the present ones. **The decisions for the owner are in §9.6**, in plain
words, rewritten in the third repair; §8.5 is superseded by it.

Background: [`logs/prod-call/2026-12-26.md`](../../../clients/call-crypto/logs/prod-call/2026-12-26.md),
the first calls on the production page. Evidence for this note:
[`logs/prod-call/2026-12-27-local-build.md`](../../../clients/call-crypto/logs/prod-call/2026-12-27-local-build.md)
(first round) and
[`logs/prod-call/2026-12-27-repair.md`](../../../clients/call-crypto/logs/prod-call/2026-12-27-repair.md)
(after the repair) and
[`logs/prod-call/2026-12-27-repair-2.md`](../../../clients/call-crypto/logs/prod-call/2026-12-27-repair-2.md)
(after the second repair) and
[`logs/prod-call/2026-12-27-repair-3.md`](../../../clients/call-crypto/logs/prod-call/2026-12-27-repair-3.md)
(after the third) and
[`logs/prod-call/2026-12-27-repair-4.md`](../../../clients/call-crypto/logs/prod-call/2026-12-27-repair-4.md)
(after the fourth).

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
  as before. *(Replaced, §13.1: arriving frames are not evidence of whose picture is painted. No
  picture counts for the incoming rendition until the tile has had no picture.)*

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
The full list with the failing test of each is `mutations.txt` in the evidence directory, and the
mutations themselves with the script that applies them are in `mutations/` beside it. (The list was
named `mutations.log` and was not in Git until the third repair: the repository ignores `*.log`.)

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

These replace §8.5. Rewritten in the third repair (§10): the review of the second repair counted
seven points where eight are separate decisions, and corrected several statements about times and
about recovery. Nothing here is on production. Each point says what the page does now, what it
costs, and what the other choice would be. Each can be decided without the others.

1. **Try the video encoder with made-up pictures, in every browser.** When your camera or screen
   share starts, the page runs the browser's H.264 encoder on up to three made-up grey pictures per
   test, to see whether anything comes out. One test is one setting, and several settings may be
   tested before one is used. It does this in every browser, because a browser can say "supported"
   and then send nothing; Firefox does. *Cost:* in Brave on this Mac the reviewer measured, from
   pressing Join to the first picture drawn, a median of 432 ms with the tests and 382 ms without
   (seven joins each in an already running browser, the call looped back locally): about 50 ms. The
   first join in a newly opened browser took about 3.25 s with the tests and without them, in the
   one pair measured; that is the browser starting its encoder for the first time, not the tests.
   Over a real relay, on another machine or in Chrome it was not measured. If a test cannot be run
   or runs out of time, the page goes by the browser's own answer, as it did before. *Other choice:*
   test only in Firefox, which needs a list of browser names that has to be kept up.

2. **Low delay first, then the "quality" setting; H.264 only.** The page first asks the encoder for
   its low-delay setting. If the browser refuses that or nothing comes out, it tries the same H.264
   profile in the encoder's "quality" setting. That second try is what makes Firefox send video at
   all. *Cost:* quality may add delay (Firefox measured about 34 ms from picture to data; Brave at
   low delay 10 ms) and may use data differently, which was not measured. No other kind of video is
   tried: that is your earlier decision, and it stands. VP8 would have worked in Firefox at low
   delay and was not used. If one setting cannot be tested, another that works may still be used.

3. **Pass over a richer H.264 profile that holds pictures back, only after Baseline did better.**
   In Firefox the High and Main profiles hold 15 pictures before sending the first, about half a
   second; Baseline holds one to four. So the page passes over High and Main in the quality
   setting, but only when it measured Baseline doing better in the same go. If that comparison does
   not succeed, it uses the richer profile. The comparison is a short sample of three pictures: it
   cannot promise the delay stays low in a long call. A profile that works in the low-delay setting
   is accepted even if its first data came out only when the test asked the encoder to finish.

4. **Count an error from the page's own test as an encoder error.**
   - "…it refused every H.264 setting this page tried" only when the browser itself said no to every
     profile and every hardware choice, in both settings.
   - "…this browser's video encoder reported an error" when every one of them was either refused or
     broke with an error, and at least one broke. *Please approve this in so many words:* it counts
     an error from the page's own test, where the decision of December 6 named only an error from
     the encoder that is really sending.
   - A test that runs and gives nothing proves neither of the two, and is called neither.
   - "…is not being sent right now. It did not start within 10 seconds." is said only of a camera or
     share that is ready, switched on and asked for, and for which nothing more exact is known. A
     browser that cannot send video at all, a refused permission, a device that could not be set up
     and an error from the encoder that is really sending each have their own line and do not wait
     10 seconds.
   - If camera and screen share are started so that their tests overlap, the page cannot tell which
     one a result belongs to, and gives neither of them a cause. In practice a screen share started
     while the camera is on gets only the 10-second line.

5. **Camera and microphone are both on when you press Join.** This is how the page has worked
   since before this change; the review asked that it be decided on its own. What the page now does
   around it (§10):
   - *Before you join* the Join screen says: "When you join, your camera and microphone turn on. You
     can switch either one off with its button as soon as you have pressed Join."
   - *In the call* each device's line and its button say what is really happening to it: on and not
     started, starting, live, switching off, off, or on and not sending. "Off" is said only when the
     device is switched off, is not being asked of the browser and is not held by the page.
   - *A device you switched off is never opened:* not when you join, not when a join is tried
     again, not by Reconnect, not by "Retry video", not when this device takes publishing back from
     another.
   - *If you switch a device off while the browser is still being asked for it,* the browser may
     answer afterwards. The page says "switching off…" until it does, stops the device the moment
     the browser hands it over, and sends nothing of it.
   - *What was already sent stays sent:* if you switch off a device that was live, what left this
     browser before the press can still finish playing at the other side.
   *Other choices:* start with both off until you switch them on, or ask on the Join screen. Either
   is a change of behaviour, not of wording, and was not made here.

6. **The words on the page.** Three kinds of statement, which claim different things.
   - *About your own devices: what this browser has set up.* "Camera live (H.264)." and "Microphone
     live." mean this browser has the device, is encoding it and has announced it to the call. They
     do not mean the other person sees or hears it (`mjolnir-hqdn.3`). Also: "Camera starting…",
     "Microphone starting…", "Camera off: you switched it off.", "Microphone off: you switched it
     off.", "Sharing your screen (H.264).", "Screen sharing was not allowed, or the picker was
     closed.", "This browser cannot share a screen in this call.", "Screen sharing stopped." A share
     that fails says why and its button returns to off. A refused share says nothing about the
     camera.
   - *About another person's picture: what is painted on your screen.* "Waiting for this person's
     video…", "A picture from this person is shown. No newer one has been seen yet." (a still
     picture), "Video playing." (only while new pictures are being painted on a tile you can see),
     "No new picture from this person for a few seconds.", "Video paused while this person's picture
     is not on screen.", "This person's video cannot be shown in this browser right now." That last
     one, after a decoder failure, stays until you reload the page (`mjolnir-hqdn.2`). *(Changed,
     §13.2: the page now tries again by itself, and says so; two sentences are new.)*
   - *About another person's connection: what is arriving here,* per kind (audio, video, screen
     share, and the list of what they send): "Reconnecting this person's video…", "Waiting for this
     person's video to start.", "Waiting to retry this person's video.", "This person's video had a
     connection problem and has not been seen to recover. It may only be muted or idle. If it
     should be playing, press Reconnect.", "This person's video stopped and is not being retried."
   - *When a problem counts as over.* For sound, for a tile that is not on your screen, and for a
     picture source that is not the one shown (their camera while their screen share is shown), a
     connection problem counts as over as soon as data of that kind arrives again: arrival alone,
     with no proof of playback. For the picture that is shown, the page also waits for two newly
     painted pictures. *Not promised:* when a person's camera and screen share change places, the
     page cannot yet tell which of the two a painted picture came from, so pictures of the camera
     together with data of the screen share can end the screen share's line without the screen
     having been painted (`mjolnir-hqdn.6`). *(Changed, §13.1: the page now counts no picture in
     that state, so the line cannot end that way. The cost is the other error: a share that did
     recover keeps its line until its tile is next without a picture or off the screen.)*

7. **What the Reconnect button does.** The boundary is: a connection to the relay **and** this
   device ready to publish. Until both have been reached once, Reconnect tries to join again:
   connect, get ready to publish, and start what is switched on. After that it replaces the
   connection and nothing else. That boundary can already be behind you while the browser is still
   asking for permission, or when the camera or the microphone failed: Reconnect then does not
   start them again. A camera that failed has "Retry video"; a microphone that failed is switched
   off and on. Reconnect keeps what you switched on and off, your label, the same call key and the
   invitations you already made, and it never switches anything on. Joining is never tried again on
   its own: you press Reconnect. Other people's audio and video are retried by the page on its own.

8. **The waiting times, each on its own clock.**

   | What | How long | Counted from |
   |---|---|---|
   | One test of an encoder setting | up to 5 s | that test starting |
   | All tests of one run | 8 s | the first question of the run. A new run, with a new 8 s, starts with another start of video and after more than 1 s with no question |
   | The browser's own answer to a question | until the run's 8 s end, and never less than 0.25 s, also when less than that is left of them | the question |
   | Finding a cause ("refused" or "error") | up to 15 s, then no cause | video starting |
   | Your line "It did not start within 10 seconds." | 10 s | your camera being ready, switched on and asked for. Independent of the three above |
   | "Waiting for this person's video to start." | after the reader gave up on two starts in a row | each start: once a first group of that track is known, 10 s. The reader's own clock |
   | "Reconnecting this person's …" before it becomes "has not been seen to recover" | 10 s | the first failure of that run |
   | The shown picture counts as recovered | two looks that each find a newly painted picture. The page looks every half second and also whenever the reader reports, so the two can be less than half a second apart | data of that track arriving after the failure |
   | "No new picture from this person for a few seconds." | 3 s | the last new picture, while a picture is still shown |
   | "Video playing." ending when the picture is gone or the decoder fails | at once | |

## 10. Third repair, 2026-12-27

The review of the second repair
([`reviews/2026-12-27-firefox-video-and-states-repair-2-review.md`](reviews/2026-12-27-firefox-video-and-states-repair-2-review.md))
confirmed that a switched-off device is never opened on any path it tried, and sent the change back
on one privacy finding: the page said "Microphone off." while the microphone was already acquired
and preparing to send, and after a failed first dial while both devices were still switched on.
Audio then arrived at the other side without another press. The Join screen did not say that both
devices start on. This repair is deliberately narrow: that finding (P0, `mjolnir-hqdn.5`), the
screen button that stayed pressed after two kinds of failure (P2, `mjolnir-hqdn.7`), §9.6, and the
mutation list that was cited and not in Git. What it leaves alone is in §10.7.

Decided for this repair: camera and microphone stay on at Join (§9.6 item 5 puts that to the
owner), and the page is made truthful at every moment.

Commits on `main`, in order: `ee133c58` (P0), `75466fe0` (the screen button), `8bbb0600` (the
repair-2 mutation list), `0ebf465d` (the browser drivers), and the commit that adds this section,
the spec text and the evidence.
Evidence:
[`logs/prod-call/2026-12-27-repair-3.md`](../../../clients/call-crypto/logs/prod-call/2026-12-27-repair-3.md).
Everything in §10.5 and §10.6 was run on `0ebf465d`, the tree on `main` after the last rebase. Its
page is build `9a5bbb3bfd54e50a8682`; the last commit that changes the page is `75466fe0`.

### 10.1 The invariant

As it is written in `call/media-state.ts`, above `DevicePhase`:

> The page says a device is "off" only while the person's choice is off, no request for it is
> outstanding and no track of it is held, and says "live" only while this device is announcing it
> to the call; at every other moment it says what is happening instead: on and waiting to be able
> to send, starting, switching off, or the failure.

The fault was one word for three states. The code `audio_idle` was shown as "Microphone off." and
was the code from the moment the microphone was switched on until its catalog entry appeared: with
nothing asked of the browser, while the browser was being asked, and while the page held the
microphone and was loading its capture worklet. `video_idle` ("Camera off.") had the same three
meanings.

### 10.2 One source, four facts, six phases

What the page says about a device is now a **phase**, worked out by one pure function,
`devicePhase` in `call/media-state.ts`, from four facts the session holds:

| Fact | Where it comes from |
|---|---|
| The choice: on or off | `CallSession` `wants`, the one record of what the person switched on, built in the second repair (§9.2). Nothing else decides whether a device is opened |
| Requests to the browser for the device that have not been answered | counted in `CallSession` `#hold`, the one place that asks the browser for a device |
| Tracks of the device the page holds and has not stopped | counted in the same place; a track is counted from the moment the browser hands it over until it is stopped, whoever stops it |
| The availability code | `VideoAvailability` and `AudioAvailability`, unchanged: live when this device's catalog announces the track, or how the attempt failed |

| Phase | When | Camera and microphone line | Button |
|---|---|---|---|
| off | the choice is off, nothing is asked for, nothing is held | "Camera off: you switched it off." / "Microphone off: you switched it off." | "Camera: off" / "Microphone: off" |
| waiting | the choice is on and nothing has been asked for yet: there is no publisher to carry it (before the connection is up, after a failed dial, after another device took over) | "Camera on, not started yet. It starts as soon as this device can send to the call." (and the same for "Microphone") | "Camera: on, not started" |
| starting | the choice is on; the browser is being asked, or the page holds the device and it is not announced yet | "Camera starting…" / "Microphone starting…" | "Camera: starting…" |
| live | the choice is on and this device's catalog announces it | "Camera live (H.264)." / "Microphone live." | "Camera: live" |
| stopping | the choice is off and a request is still outstanding or a track is still held | "Camera switching off…" / "Microphone switching off…" | "Camera: switching off…" |
| failed | the choice is on and the attempt failed | the failure's own line, as before ("Camera permission was denied.", …) | "Camera: on, not sending" |

The screen share has the same phases with its own words (§10.4). It is never "waiting" for long: a
share is asked for in the same step as the press.

Three things follow from deriving it this way, and each has a test:

- **A press is one step.** A press changes the choice, then the code, then what is held, one after
  the other. The session works the phase out once per press, per answer from the browser and per
  takeover, from the facts as they stand at its end (`#step`). So a share that fails is never
  reported as "on and failed" on the way to off, and a retry goes from the failure straight to
  starting.
- **The page holds no state of its own.** `page/app.ts` paints each line and each button from the
  phase and the code the session last reported, and from nothing else. Where the two do not agree
  for an instant (they are reported one after the other), `deviceLine` in `page/copy.ts` gives the
  more careful words: never "off" outside the off phase, never "live" outside the live phase.
- **Leave says nothing.** When Leave is pressed, or the call's time ends, the device lines and
  buttons are taken off the page at once and the session reports nothing more about a device.
  Before, the fences of Leave would have shown "starting" for the moment the session took to close.

### 10.3 Each required item

| Item | Change | Tests | Mutations caught | In a browser |
|---|---|---|---|---|
| **1a. The Join screen says both devices turn on** | `JOIN_NOTICE` in `page/copy.ts`, shown beside the Join button of the owner and of a guest (`page/app.ts`) | `page/copy.test.ts` "the Join screen says in plain words that both devices turn on" (the exact sentence) | 1 of 1 | `device-state.mjs` reads the notice off the owner's Join screen in every run: absent before, present after |
| **1b. Starting, never off, from the request until live or off** | §10.2 | `call/call.test.ts`, 4 tests over the whole table (both choices, 0 to 2 requests, 0 to 2 tracks, all 17 codes: 306 rows). `call/session.test.ts`, 14 tests `mjolnir-hqdn.5: …`, one per transition, each asserting the exact phases reported in order: request and grant up to live; off during the request (late grant); off and on again during the request; refusal; a refusal that arrives after off; every failure and the recovery from it; a device the browser cannot send; Retry video; failed first dial then Reconnect; the same with a device off; Reconnect in a call; another device takes over and this one publishes again; the screen share; Leave. `page/copy.test.ts`, 6 tests over every phase with every code and reason (882 rows): no line and no button says off outside the off phase, or live outside the live phase | 84 of 84 (`r3-device`, `r3-carried`; shared with items 1c and 2): 13 of the pure table, 27 of the session's counting and reporting, 13 of the steps, 9 of the screen choice, 20 of the words, 2 carried over from the second repair | §10.5 |
| **1c. A press during starting switches it off and nothing is sent** | The late grant of the second repair, now counted: the device reads "switching off…" until the browser answers, the track is stopped as it arrives, then it reads off | `call/session.test.ts` "switched off while the browser is still answering…", "a refusal that arrives after the device was switched off…", and the second repair's "switched off while the browser is still handing over the device" (unchanged, passing) | in the set above | `device-state.mjs` `off-during` and `late-grant`, both browsers: nothing of the device arrived in 8 s; switched on afterwards, it arrived |
| **2. The screen button after a failed start** (`mjolnir-hqdn.7`) | `call/session.ts` `#startVideo`: every exit of a share's attempt that holds nothing goes through one place (`over`), which ends the choice and reports the failure in one step: no screen-sharing API, refusal, nothing to share, a setup that failed, the capture ending. The line keeps the reason | `call/session.test.ts`, 4 tests `mjolnir-hqdn.7: …`: no API, pressed twice (each press is taken as a press to start, the browser is not asked); a failed setup, then a press that shares; every way a share can end, each followed by a press that asks again; the refusal of an earlier request does not end a share started after it | in the set above | Not in a browser: headless browsers here cannot grant a share, and removing `getDisplayMedia` was checked by the reviewer by hand. The refused case still passes in `sender-lines.mjs` |
| **3. §9.6** | Rewritten: eight decisions, devices-on-at-Join apart from the wording, the times and the recovery rules corrected as the review lists them. The spec stays PROPOSED and gains a requirement for the device state with five scenarios, a scoped scenario for the browser's refusal, and the corrections the review asked for | | | |
| **4. The mutation list** | `mutations.txt` beside the second repair's evidence (it was `mutations.log`, a name the repository ignores), with the mutations themselves and the script that applies them in `mutations/`. This repair's are in its own evidence directory | | | |

### 10.4 The exact words

Before joining, on the owner's and the guest's Join screen:

> When you join, your camera and microphone turn on. You can switch either one off with its button
> as soon as you have pressed Join.

In the call (`PHASE_TEXT`, `BUTTON_TEXT` and `STATE_TEXT` in `page/copy.ts`):

| Phase | Camera | Microphone | Screen share |
|---|---|---|---|
| off | "Camera off: you switched it off." · button "Camera: off" | "Microphone off: you switched it off." · "Microphone: off" | no line if never shared; "Screen sharing stopped."; or why it ended · "Screen share: off" |
| waiting | "Camera on, not started yet. It starts as soon as this device can send to the call." · "Camera: on, not started" | "Microphone on, not started yet. It starts as soon as this device can send to the call." · "Microphone: on, not started" | as starting |
| starting | "Camera starting…" · "Camera: starting…" | "Microphone starting…" · "Microphone: starting…" | "Screen share starting…" · "Screen share: starting…" |
| live | "Camera live (H.264)." · "Camera: live" | "Microphone live." · "Microphone: live" | "Sharing your screen (H.264)." · "Screen share: live" |
| stopping | "Camera switching off…" · "Camera: switching off…" | "Microphone switching off…" · "Microphone: switching off…" | "Screen share stopping…" · "Screen share: stopping…" |
| failed | the failure's line · "Camera: on, not sending" | the failure's line · "Microphone: on, not sending" | a failed share is off (item 2) |

Changed words: "Starting camera…" is now "Camera starting…"; "Microphone muted." is now "Microphone
off: you switched it off.", like the camera's since the second repair, because the device is not
held at all; the buttons, which read "Camera", "Microphone" and "Share screen" with only a hidden
pressed state, now say their state and look pressed or not (`page/style.css`). The idle codes'
own words ("Camera not started.", "Microphone not started.") are no longer shown by themselves and
no longer say "off".

"Live" keeps the meaning it had: this device has announced the track. It is not evidence that the
other person hears or sees it (`mjolnir-hqdn.3`, not in this repair).

### 10.5 In real browsers

Firefox 161.0.1 and Brave 159.0.8154.113, headless, synthetic camera and microphone, this Mac,
production relay with tokens from `mj relay token`. New driver `browser/prod-call/device-state.mjs`:
two people, the guest joins first; in the owner's page every 50 ms from the press on Join it records
the words of the camera and microphone lines, the words and pressed state of their buttons, how many
tracks of each kind are live in the page, and how many requests to the browser are outstanding; at
the guest it counts decoded audio frames and painted pictures. Four cases, each with each browser as
the owner:

| Case | What is done | What must hold |
|---|---|---|
| `worklet` | the microphone's capture worklet is held back for 4.5 s after the page has the microphone (the review's steps), then let through; nothing is pressed after Join | no sample reads off while the device is held or asked for; none reads off before its media arrives; the microphone reads starting, line and button, for the whole hold and never live; nothing is heard during the hold; audio and video arrive |
| `failed` | the first connection is refused; three seconds later Reconnect is pressed, and nothing else | while the join has failed both read on, never off; audio and video arrive after the one press |
| `off-during` | as `worklet`, and the microphone is switched off during the hold | no audio frame, no audible window in 8 s after the release; the track is stopped; then, switched on, audio arrives |
| `late-grant` | the browser's answers to both device requests are held; both devices are switched off; the answers are let through | each device reads switching off while its own request is outstanding; the late tracks are stopped at once; nothing arrives in 8 s; then, switched on, both arrive |

Every case ends with Leave: from that press on, no device line or button is on the page and no
track is held.

Build `9a5bbb3bfd54e50a8682` against the build of the second repair, `2a7635befc8efc4b8728`. "Off
while held" counts the 50 ms samples in which a device's line or button read off while the page
held a live track of it or was asking the browser for it.

| Case, owner | Before | After |
|---|---|---|
| `worklet`, Brave | "Microphone off." in 101 samples (5,050 ms) while held or asked for; audio at the guest 540 ms after the release with nothing pressed | 0 samples. "Microphone starting…" on line and button for the whole hold; "Microphone live." only after; audio 324 ms after the release |
| `worklet`, Firefox | 92 samples (4,600 ms); audio 320 ms after the release | 0 samples; audio 319 ms after the release |
| `failed`, Brave | "Camera off.", "Microphone off." while the join had failed and both were on; read off in 73 and 68 samples before the media arrived after one press on Reconnect | "Camera on, not started yet. …", "Microphone on, not started yet. …"; 0 samples read off; audio after 4.2 s, video after 7.4 s |
| `failed`, Firefox | the same; 68 and 65 samples | the same; 0 samples |
| `off-during`, both | not run before: the reviewer passed this path | 0 audio frames and 0 audible windows in 8 s after the release; the track stopped; switched on, audio arrived |
| `late-grant`, both | not run before: the reviewer passed this path | "switching off…" for each device while its request was outstanding; late tracks stopped at once; 0 audio frames, 0 pictures in 8 s; switched on, both arrived |
| The Join screen, every run | no notice | the notice of §10.4 |
| Leave, every run | not checked | no device line or button and no live track in any of 30 samples after the press |

All eight final runs pass every check. The drivers of the second repair were run again on the same
build: `first-join`, `sender-lines`, `gate-overlap`, `gate-compare`, `playback`, `trouble` (both
cases) and `no-video` pass in both browsers as they did; the two-way call (`drive.mjs`) passes in
both orders, "Video playing." on both sides in all 15 samples of 71 s, Firefox sending
`avc1.42E01E`, Brave `avc1.640028`, no trouble line.

**`mute-retry.mjs`, the explicit-mute driver of the second repair.** Its privacy checks pass in
every run made, on this build and the one before: with a device off, nothing of it reaches the other
side and the browser is not asked for it. Each of the seven runs of the second repair's matrix
has passed in full on the final build, but not every time: the driver's last step, "switched on again, it is heard",
fails now and then with Firefox as the sender. Run alternately five times each, the build before
this repair failed it once and the final build twice, in the same way: "Microphone live." on the
sender's page, video arriving, and no audio frame decoded at the other side in 30 s. That is
`mjolnir-hqdn.3`, which is not part of this repair; the record has the runs (§3 there) and the bead
has what is new about it.

The machine was not idle for any of this: other work on it kept the load average between 6 and 27.

### 10.6 Tests and mutations on the final tree

Everything below was run on `0ebf465d`, the commit on `main`, after the last rebase.

`scripts/test.sh` with `MOQ_ROOT`, `BUN`, `CALL_PAGE_DIR` (the build above) and `TEST_PORT`: `ALL
OK`. node 567 tests in 14 files, bun 705 in 24 files, page-parsers 171, r1-harness 47, probes 27,
runner-probes 19, page-build 16, runner-self 11, events 11, vectors 7, lowered-budget 5,
watch-pinned 5, lifecycle 4, page-policy 2, header-policy 2, strict tsc clean. Not run, inputs not
available here: `artifact-stage`, `artifact-acceptance`, `pinned-deps-mutants`.
`scripts/typecheck-page.sh`: OK (tsc 6.0.3). The counts include the other agent's reader tests that
landed meanwhile. The files this repair changed: `call/session.test.ts` 90 (was 72),
`call/call.test.ts` 97 (was 93), `page/copy.test.ts` 15 (was 9). It was run with nothing else of
this repair running; the machine was busy with other people's work, and it passed the first time.

Mutations, each applied alone to a fresh archive of `0ebf465d` and run against the seven node
suites of the second repair (293 tests unmutated):

| Set | Mutations | Caught |
|---|---:|---:|
| This repair: the pure table 13, the session's counting and reporting 27, the steps 13, the screen choice 9, the words 20 (`r3-device`, 82); two of the second repair's in the form the code now has (`r3-carried`) | 84 | 84 |
| The second repair's sets for the files this repair changed (`p0-session`, `lines-session`, `lines-copy`, `lines-media`), where the code they change still reads the same | 29 | 29 |
| The same sets, where it does not: the refusal and the end of a share (now `over`; caught as "screen: a refusal leaves the choice on" and "screen: an ended capture leaves the choice on"), and the two carried over above | 4 | not applicable |

None survived. The second repair's other sets (the gate, "playing", track trouble: 81 mutations)
change files this repair did not touch and were not run again. Three mutations of an earlier draft
survived and were answered before this run: the refusal of an earlier request ending a newer share
(a test was added: it is one of the reviewer's ten), and two that had become equivalent once a press
was made one step (the lines they removed were removed from the code). The list with the failing
tests of each is `mutations.txt` in the evidence directory; the mutations are in `mutations/` there,
and the script that applies them is with the second repair's.

**Not tested by a unit test:** `page/app.ts`, which paints the lines and buttons and removes them on
Leave, has no node suite (it needs a page). What it does is checked by `device-state.mjs` in both
browsers, and mutations of it are not in the sets above. Closing that gap is `mjolnir-hqdn.8`.

### 10.7 Not in this repair

Recorded on their beads with what the review found, and left open. The review marks each "before
wider use", not "before owner testing".

| Bead | What |
|---|---|
| `mjolnir-hqdn.6` | During a change between a person's camera and screen share, pictures of the one together with arriving data of the other can end the screen share's trouble line without the screen having been painted |
| `mjolnir-hqdn.3` | "Microphone live." says the device is announced, not that it is heard. The reviewer withheld a Firefox encoder's output for 33 s and the line stayed, in the production sources as in this change. Under heavy load playback gaps with signal present were measured |
| `mjolnir-hqdn.2` | A viewer's decoder failure for one person lasts until reload; Reconnect keeps the failed player |
| `mjolnir-hqdn.7` | What is left on it after item 2: the two quantizer waits (one unbounded, one not ended by cancellation), and the two driver gaps the review names (`first-join.mjs` infers a publisher start from device requests; `mute-retry.mjs` takes its baseline after Reconnect) |
| `mjolnir-hqdn.8` (new) | The reviewer's ten surviving mutations around browser wiring and uncommon device transitions. One of them ("let a stale refusal clear a newer share") is caught since item 2; nine are open |
| `mjolnir-rurh.5.2.1` | Unchanged: retry of a test when a tab is shown again, release on suspension, memory of a refusal |

Not touched, as instructed: `bridge.ts`, `owned-reader.ts`, `call/pacing.ts`. No release artifact, no
deploy: the page sources changed again, so the next controller deploy needs a newly built and
recorded artifact.

### 10.8 Found on the way

- **A capture that ends now releases its track and encoder.** Before, a camera or share whose
  capture ended kept its (ended) track and its encoder until the next press. With tracks counted,
  that would have read "switching off…" for a share that was already over. The attempt's lifetime
  is now closed when the capture ends.
- **A microphone whose capture ends keeps its ended track** until the microphone is switched off or
  on again. It reads "Audio is not available right now." with the button "Microphone: on, not
  sending", which is true; the track is not released early. Not changed here.
- **"Microphone live." and not heard** (`mjolnir-hqdn.3`). Seen again while checking this repair,
  on the build before it as well (§10.5): a Firefox sender whose microphone was switched off and on
  says live, and the other side decodes no audio frame at all. So it is not a gap in playback with
  the signal present, which is what the reviewer measured under load. It happened once in five runs
  on the old build and twice in five on the new one with the machine moderately busy, and not once
  in eight in the second repair with the machine idle. Recorded on the bead, not looked into.
- **Not proven in a browser:** the screen share's phases with a granted share (no headless browser
  here can grant one); the takeover by another device and publishing again; a refusal by a real
  permission prompt. All have unit tests and mutations.

## 11. Fourth repair, 2026-12-27

The review of the third repair
([`reviews/2026-12-27-firefox-video-and-states-repair-3-review.md`](reviews/2026-12-27-firefox-video-and-states-repair-3-review.md))
passed everything in §10 within one call and sent the change back on one finding (P0,
`mjolnir-hqdn.9`): Join; leave the browser's device requests unanswered; switch the devices off;
Leave; use the same invite from the returned home view; Join again and at once switch both off. The
new lines and buttons said "off" while the first call's requests were still unanswered, for all
three devices and in both browsers. Nothing was published and every late track was stopped. The
fault is the word: §10.1's own invariant says "off" only while no request is outstanding.

This repair is that one item, and two tests from the review's P2 that guard the same logic. What it
leaves alone is in §11.6. Commits on `main`: `4cc7931d` (the fix, its tests, the two new driver
cases), `97b6e162` (a driver check), `67770861` (a step the fix had made redundant, §11.3), and the
commit that adds this section, the spec text and the evidence. Evidence:
[`logs/prod-call/2026-12-27-repair-4.md`](../../../clients/call-crypto/logs/prod-call/2026-12-27-repair-4.md).
Everything in §11.3 and §11.4 was run on `67770861`, the tree on `main` after the last rebase. Its
page is build `d9a0d6ee249130a3405c`.

### 11.1 Who owns the counts now

§10.2 has four facts. Two of them, the requests the browser has not answered and the tracks held
and not stopped, were counted by each `CallSession` for itself. A request does not end with the
session that made it (`getUserMedia` cannot be withdrawn), so a session started after Leave began
at zero while the browser was still being asked.

They are now counted by one object of the page: `DeviceCounts` in `call/media-state.ts`, of which
the document has one, `PAGE_DEVICES`. Every session of the document counts in it, reads it and is
told of every change in it, whichever session made the change.

| | Before | Now |
|---|---|---|
| The choice (on or off) | the session | the session, unchanged: a new call starts with camera and microphone on and no share |
| The availability code | the session | the session, unchanged |
| Requests not answered, tracks held | the session | **the page** |
| A track | the lifetime of the attempt that asked for it | unchanged: a late track is stopped by the session that asked, and no other session is given it |
| Leave | returns without waiting for the browser | unchanged |

The page's object holds the two counts per device, who is to be told, and nothing else: no choice,
no label, no invite, no key, no track. A session stops being told when it is left.

So a session's phases are right from its first moment. With a request of an earlier call
unanswered, a device that is on reads "starting", one that is off reads "switching off…", and each
changes when the browser answers that request and the earlier session has stopped the track, not
before. Each device goes by its own request.

### 11.2 The neighbours of the case

| Case | What happens | What the page says |
|---|---|---|
| Joined again, device switched off (the review's steps) | the new session asks for nothing; the earlier session stops the late track | "… switching off…" until that device's own answer, then "… off: you switched it off." |
| Joined again, device left on | the new session does **not** ask the browser a second time while the earlier request is unanswered. Its request waits for that answer and counts as a request meanwhile; then it asks once. The earlier track is stopped unused; the new session encodes its own | "… starting…" throughout, then live. It never reads "not started yet" or "off" in between |
| The same, and switched off (or Leave) while waiting | the request that waited is given up: the browser is not asked at all | "… switching off…" until the earlier answer, then off |
| Two earlier requests for one device (off and on again in the first call) | the new session waits for both answers | as above |
| A request the browser never answers | nothing here gives up on the browser, and nothing asks it again. Reconnect and Leave do not wait for it | "… starting…" for as long as the device is on, "… switching off…" for as long as it is off, in this call and every later one in the same tab; never "off", never live. A reload of the page ends it |
| Another invite or label in the same tab | only the counts carry over | the new call starts as any call does, except for a device that is still being asked for |
| A device nobody is asking for | asked for at once, in the same turn as the press, as before | unchanged |

Why wait instead of asking twice. Two requests for one device at once is what shows two permission
prompts in a browser that asks each time, and an answer to one of them need not answer the other.
With one request at a time there is one prompt at a time, and each is answered or still showing.
Within one call nothing changed: switching a device off and on again while its first request is
unanswered asks a second time, as in §10 (the review passed it, and one of the tests below depends
on it).

Not said by the words: that a "starting…" which lasts is waiting for a prompt. The page cannot see
a prompt. If the owner wants a line for it ("your browser is asking for permission"), that is a
wording decision and belongs with §9.6 item 6.

One limit, for the screen share only: a share pressed while an earlier call's share request is
still unanswered waits for that answer, and a browser may then refuse the request because the press
is no longer recent. The button returns to off with the reason and the next press asks (§10.3 item
2). Not exercised in a browser.

### 11.3 Tests, and the mutation that proves each

`call/call.test.ts` 100 (was 97), `call/session.test.ts` 99 (was 90). Two harnesses that are given
the same counts are two calls in one tab, one after the other.

| Case | Test | A mutation it catches |
|---|---|---|
| The counts themselves | "each request, answer and stop changes one count of one device, by one"; "everyone watching is told of every change…"; "'every request answered' settles with the last answer…" | 20 of `DeviceCounts`, among them "one stopped track clears every held track" |
| The review's steps | "left with three requests unanswered and joined again in the same tab: each device reads switching off until its own earlier request is answered, and only then off" | "a new session starts from 'on, nothing asked' whatever is outstanding"; "a session is not told of changes in the page's counts"; "release is counted and reported before the track is stopped" |
| Left on | "joined again with a device on while an earlier request for it is unanswered: it reads starting, waits for that answer, then asks once itself; the earlier track is stopped and never used" | "the browser is asked again while an earlier request is unanswered"; "a request that waits is not counted"; "a request that waited stays counted"; "with the earlier answers in, every later press still waits a turn" |
| Two earlier requests | "two earlier requests for one device: the new session waits for both answers" | "the first of two answers ends the wait" |
| Off, or Leave, while waiting | "switched off, or left, while waiting for an earlier request's answer: … the browser is never asked" | "switched off while waiting, the browser is asked all the same"; "a session that was left goes on watching" |
| Never answered | "an earlier request the browser never answers: on reads starting, off reads switching off, in every later session; never off, never live; Reconnect and Leave do not wait for it" | "the browser is asked again while an earlier request is unanswered" |
| Nothing else leaks | "a new session takes nothing from an earlier one but the page's counts: not its choices, failures, share or label" | "the camera waits for the microphone's earlier request" |
| The page's default | "sessions that are given no counts share the page's, as the page's sessions do" | "each session counts for itself", which is the fault the review found: only this test catches it, because every other test gives its sessions their counts |
| Overlapping grants (review P2, `mjolnir-hqdn.8`) | "a late track stopped beside its replacement leaves the replacement counted: still starting, not waiting" | the reviewer's "zero all holds on one stop" |
| Stop before release (review P2, `mjolnir-hqdn.8`) | "a track is stopped before its release is counted or reported: when a device reads off, its track has been stopped" | the reviewer's "decrement and report before stopping" |

Everything below was run on `67770861`, the commit on `main`, after the last rebase.

`scripts/test.sh` with `MOQ_ROOT`, `BUN`, `CALL_PAGE_DIR` (the build above) and `TEST_PORT`: `ALL
OK`, at the first try, with no browser and no mutation run of this repair going. node 579 tests in
14 files (was 567), bun 717 in 24 files (was 705), page-parsers 171, r1-harness 47, probes 27,
runner-probes 19, page-build 16, runner-self 11, events 11, vectors 7, lowered-budget 5,
watch-pinned 5, lifecycle 4, page-policy 2, header-policy 2, strict tsc clean. Not run, inputs not
available here: `artifact-stage`, `artifact-acceptance`, `pinned-deps-mutants`.
`scripts/typecheck-page.sh`: OK (tsc 6.0.3).

Mutations, each applied alone to a fresh archive of `67770861` and run against the seven node
suites (305 tests unmutated; was 293):

| Set | Mutations | Caught |
|---|---:|---:|
| This repair (`r4-device`): the counts 20, a session reading and watching the page's counts 12, waiting for an earlier answer 11, order 3 | 46 | 46 |
| The third repair's 84 (`r3-device`, `r3-carried`), where the code they change still reads the same | 68 | 68 |
| The third repair's 84, where it does not: in the form the code now has (`r4-carried`) | 13 | 13 |
| The third repair's 84, the remaining three: two have a counterpart by another name in `r4-device` ("a stopped track tells nobody", "the counts shown are the camera's for every device"), which is caught; the third is about a step that no longer exists, below | 3 | not applicable |

None survived. One of the third repair's did, on the tree of `4cc7931d`: "a failure of a share is
reported in two steps". It removes the step that `over` (the end of a camera or share attempt)
opened for itself. Since the fix, the browser's refusal is reported inside a step of `#hold`, and
the other three callers were in a step already, so that step did nothing. `67770861` removes it.
Its counterpart today is "a refusal is reported in two steps" in `r4-device`, which is caught.

The runner is a copy of the second repair's with one change: a mutation that makes tests wait for
ever (a session waiting for an answer that never comes) is ended after 150 s as a whole process
group and counted as caught. None reached that limit in the recorded run. The list with the failing
tests of each is `mutations.txt` in the evidence directory.

**Not tested by a unit test, as before:** `page/app.ts` and `page/call-session.ts` have no node
suite. That `page/call-session.ts` gives the session no counts of its own, so that the page's are
used, is checked by the two `rejoin` browser cases and by nothing else.

### 11.4 In real browsers

Firefox 161.0.1 and Brave 159.0.8154.113, headless, synthetic media, the production relay, the
page built locally and served from this Mac. "Before" is the third repair's build
`9a5bbb3bfd54e50a8682`. The machine was busy with other people's work throughout (load 4 to 30
during the final runs).

**The finding** (`device-state.mjs`, new cases `rejoin-off` and `rejoin-on`; the guest's page is the
one watched, sampled every 50 ms; the browser's answers to the camera, microphone and screen-share
requests are held back, each on its own):

| Rejoining browser | Build | Review's steps: samples of the second call reading off while its request was unanswered (camera / microphone / screen share) | Left on: requests made while nothing was answered, and the most at once per device |
|---|---|---|---|
| Firefox | before | 61 / 78 / 97 | 2 per device, 2 at once |
| Brave | before | 63 / 78 / 94 | 2 per device, 2 at once |
| Firefox | final | 0 / 0 / 0 | 1 per device, 1 at once |
| Brave | final | 0 / 0 / 0 | 1 per device, 1 at once |

Final, the review's steps (22 checks, all pass in both): 60 and 61 samples of the second call
before any answer, every one with all three requests unanswered and all three devices reading
switching off; each device read switching off until its own answer and off from it; the page made
one request per device in all; the three late tracks ended; the owner decoded 0 audio and 0 video
frames of the guest; Leave showed the home view 51 ms and 36 ms after the press without an answer.
Then both were switched on and arrived. Final, left on (17 checks, all pass in both): starting in
every sample while a request was unanswered; after each answer the first call's track ended unused
and the second call asked once; one live track per device at the end; camera and microphone
arrived at the owner.

Before, on the old build with the device left on, the page did not say off: it said "on, not
started yet" while the browser was being asked, and asked the browser twice at once.

**The rest, on the final build, every run at its first try:**

- The eight runs of the third repair (four cases, each browser as owner): all pass every check;
  1,699 samples, none reading off while a device was asked for or held.
- `mute-retry.mjs`, seven runs: all pass in full, every privacy check among them.
- `drive.mjs`, both orders: "Video playing." on both sides in 15 of 15 samples over 71 s, no
  trouble line, Firefox `avc1.42E01E`, Brave `avc1.640028`.

The same set was run before that on the build of `4cc7931d` alone (`27b18a2e6a0faa31e9c5`). There
three runs needed a second try, none because the page said something untrue: `mute-retry.mjs` with
Firefox as owner and both off after a failed dial failed "heard when switched on again"
(`mjolnir-hqdn.3`, as on the two builds before this one; every privacy check passed); a relay token
could not be minted; and the driver's own "only Reconnect was pressed" check had a 50 ms margin
that a busy machine overran (removed in `97b6e162`). The record has the details.

**Not proven in a browser:** a real permission prompt (so whether two requests show two prompts was
not seen; the page no longer makes two at once across a Leave); the reviewer's native wait in
Firefox with no gate; the screen-share limit of §11.2.

### 11.5 What a request that is never answered shows

In words, because the review asked: while the choice is on, "Camera starting…" with the button
"Camera: starting…" (the same for the microphone; "Screen share starting…"). While the choice is
off, "Camera switching off…" with "Camera: switching off…" ("Screen share stopping…"). This is so
in the call that asked and in every call joined afterwards in the same tab, until the browser
answers or the page is reloaded. It never reads "off", because the page is still being asked for
the device and would be handed a track if the request were granted; that track would be stopped at
once and nothing of it sent. With the choice on, the later call's own request waits behind the
unanswered one, so the device does not start in that tab until the first request is answered. A
single call behaves the same way with a prompt nobody answers (§10), which the review passed.

### 11.6 Not in this repair

| Bead | What |
|---|---|
| `mjolnir-hqdn.10` (review P1, before wider use) | With Firefox sending, after a working call is reconnected with both devices off and both are switched on again, the viewer can stay without either stream. The reviewer saw it twice in three tries on the third repair and once in three on the second. Not started |
| `mjolnir-hqdn.8` | Two of the review's four surviving mutations are answered here (§11.3, last two rows). The other two are in `page/app.ts`, which no node suite covers ("always record off in the device callback", "use the camera's button text for every device"); `device-state.mjs` reads every button and would see both, but that is a browser run, not a unit test. Open, with the earlier nine |
| `mjolnir-hqdn.6`, `mjolnir-hqdn.3`, `mjolnir-hqdn.2`, `mjolnir-hqdn.7` (its remainder), `mjolnir-rurh.5.2.1` | As in §10.7. Unchanged |

Not touched, as instructed: `bridge.ts`, `owned-reader.ts`, `call/pacing.ts`. `page/app.ts` did not
need to change: it already painted from what the session reports, from the session's first moment.

## 12. Fifth repair, 2026-12-27

The review of the fourth repair
([`reviews/2026-12-27-firefox-video-and-states-repair-4-review.md`](reviews/2026-12-27-firefox-video-and-states-repair-4-review.md))
found the false "off" of §11 fixed and closed `mjolnir-hqdn.9`. It sent the tree back on one finding
and asked for one test:

- **P1, `mjolnir-hqdn.11`.** §11.2's wait kept every later call reachable after Leave. The page's
  counts held a promise per waiting device until the browser answered the earlier request, and each
  session hung a reaction on it as it began, for all three devices, wanted or not. So one unanswered
  share request kept every call that was joined and left afterwards: the session, its callbacks,
  and through its token callback the admission and the call key. Nothing was disclosed and nothing
  was published; the page held what the specification says Leave discards.
- **P2, `mjolnir-hqdn.12`.** No test answered the earlier request after the waiting device had been
  switched off and on again. A change that let a start that was given up ask anyway passed all 305
  tests and asked the browser four times.

Commits on `main`: `0f90b04f` (the fix and its tests) and the commit that adds this section, the
specification text, the driver and the evidence. Evidence:
[`logs/prod-call/2026-12-27-repair-5.md`](../../../clients/call-crypto/logs/prod-call/2026-12-27-repair-5.md).
The page of `0f90b04f` is build `9b5b9c52e62cdd99ac4b`. Most browser runs were made on build
`24796a91b513b66dc16a`: the same fix before two rebases that brought the other lane's changes to
the reader; `call/` and `page/` are the same in both.

### 12.1 What the page's counts hold of a call, and for how long

| What | Held from | Taken away |
|---|---|---|
| The call's watcher (it is told when a count changes) | the call's first moment | by Leave, as in §11 |
| The wait of one start that is queued behind an earlier call's request | the press, or the Join, that starts the device | when the earlier requests for that device are all answered; **or at once** when that start is given up: the device is switched off, a newer start replaces it, or the call is left |
| Anything for a device the call never asks for | never | |

Whether the earlier requests have been answered since the call began is no longer something the
call is told. The counts keep one number per device that grows each time the last outstanding
request is answered (`DeviceCounts.cleared`). A call notes that number as it begins, if a request
was outstanding then, and compares when it is about to ask. That needs no callback, so a call that
wants no device has nothing registered on its account.

A start that does have to wait registers one wait (`DeviceCounts.whenAnswered`), as part of the
lifetime of its own attempt, and that lifetime withdraws it. This is the same ownership every
other late result in the session already has (one lifetime per attempt; the header of
`call/session.ts`). The earlier request is untouched: it stays counted until its own answer, and its track
is stopped by the call that asked.

What still keeps a call after Leave, and has to: its own request to the browser, if one is pending.
`getUserMedia` cannot be withdrawn, and its promise holds the call that made it until it settles.
That is one call per pending request, the one that made it, and no later one.

### 12.2 Tests, and the mutation that proves each

`call/call.test.ts` 100 to 101, `call/session.test.ts` 99 to 113; 320 tests in the seven node
suites (305 before).

| What | Test | A mutation it catches |
|---|---|---|
| A call that was left is held by nothing in the counts while the earlier request is unanswered: one that wanted no device, one with three starts waiting, one whose join failed. When the answers come, no port, event or token callback of any of them is called | `mjolnir-hqdn.11: a session that was left is held by nothing in the page's counts …` | "a session registers with the page for every device as it begins, wanted or not" (the reviewed tree's fault); "a wait stays with the page when its start is given up or the call is left" |
| The review's probe: twenty calls joined and left with both devices off while a share request is unanswered; only weak references kept, to each session and to an object its token callback holds; after collection none is left | `mjolnir-hqdn.11: the review's probe: twenty sessions …` | the same two. On `602440e6` this test fails with "20 sessions, 20 token closures", the review's 20 of 20 |
| A start that is given up withdraws its wait in that moment: switched off, replaced by a newer start (Retry video), a share stopped | `mjolnir-hqdn.11: a start that is given up withdraws its wait in that moment …` | "a wait goes on until the browser answers, whatever happened to its start" |
| Switched off in the very turn in which the earlier request is answered: nothing is asked for | `mjolnir-hqdn.11: switched off in the very turn …` | "a start whose wait ended asks whether or not it was given up" |
| Off and on three times while waiting, then the earlier request granted, or refused: one request, one encoder, over that request's track. Camera, microphone and screen share | six tests `mjolnir-hqdn.12: <device> switched off and on three times …` | "review of repair 4, P2: a start that was given up asks anyway when the answer comes, if the device is on again" (the review's own; it now fails all six) |
| The same, ending off, or left: the browser is never asked | three tests `mjolnir-hqdn.12: <device> switched off and on while it waits, and off at the end, or the call left …` | "a start that was given up asks at once, if the device is on again" |
| The counts' own part: a wait is called once with the last answer; a withdrawn wait is not held and not called; the number grows once per round | `call/call.test.ts`: `mjolnir-hqdn.9: a wait is called with the last answer …`, `mjolnir-hqdn.11: a wait that was withdrawn is not held …` | ten mutations of `DeviceCounts` |
| Each device waits behind its own earlier request only | `mjolnir-hqdn.9: a start waits behind an earlier request for its own device, and behind no other device's` | "the camera waits for the microphone's earlier request" (it survived the new code until this test was added) |

The collection test runs under Node, where it asks V8 to collect. Under Bun it is skipped with a
reason: Bun's collector kept some of the control group, so it could show nothing there. The list
of expected counts says so: 113 tests of `call/session.test.ts` under Node, 112 under Bun.

Mutations, each applied alone to an archive of the fix, the seven node suites run against each:
24 of 24 written for this repair are caught, and 13 of 13 that restate, against the present code,
the fourth repair's mutations whose text this repair rewrote. Of the fourth repair's 46, 33 apply
as written and are caught; with its 13 carried third-repair mutations, and the third repair's 68
that still apply as written, that is 151 caught, none survived, no run cut short
([`mutations.txt`](../../../clients/call-crypto/logs/prod-call/2026-12-27-repair-5/mutations.txt)).
Two mutations of the first draft survived and showed code that did nothing (a wait that tidied up
after being called); that code was removed instead of being tested.

### 12.3 In a browser

`browser/prod-call/leave-retention.mjs` is the review's reproduction, in Brave (the collector is
asked through the DevTools protocol, which Playwright offers for Chromium browsers only): a call
that connects, Share pressed and the browser's answer held, Leave; then four calls from the same
invite, each with camera and microphone switched off in the turn of Join, the connection refused
and Share never pressed, each left. The driver keeps weak references to each of those calls'
camera buttons, which the page reaches only through the call's session, and asks for collection
three times.

| Page | Buttons of left calls still reachable while the share request is unanswered | After the request is refused |
|---|---|---|
| Production, `c5bf74ed` (before the fourth repair) | 0 of 4 | 0 of 4 |
| `602440e6` (the fourth repair, as reviewed) | **4 of 4** | 0 of 4 |
| The fix, first build, two runs | 0 of 4, 0 of 4 | 0 of 4, 0 of 4 |
| The fix, first build, twelve later calls | 0 of 12 | 0 of 12 |
| The fix, final build (`0f90b04f`), two runs | 0 of 4, 0 of 4 | 0 of 4, 0 of 4 |

The control in every run, a failed call left with nothing outstanding, was collected. No left call
asked the browser for anything when the answer came. The other browser checks of §11.4 were run
again on the first build, twenty-one runs, all passing at the first try; the four rejoin runs
also on the final build. The record has them.

### 12.4 Unchanged, and not in this repair

What the page says is as in §11: the lines, the phases, one request per device at a time, a
request that is never answered (§11.5). `page/app.ts` and `page/call-session.ts` are unchanged.
`mjolnir-hqdn.10` has its own record
([`logs/prod-call/2026-12-27-hqdn-10.md`](../../../clients/call-crypto/logs/prod-call/2026-12-27-hqdn-10.md)):
the cause is in the viewer's reader, outside this change.

## 13. After the fifth repair: the queued findings, 2026-12-27

One subsection per finding, in the order they were taken. None of this is reviewed or deployed.

### 13.1 Which rendition a painted picture belongs to (`mjolnir-hqdn.6`)

The review of the second repair (P1) showed that §3.2's rule for a switch of rendition accepts a
coincidence. After a person's screen share has failed and the viewer's player changes from their
camera to it, the camera goes on being painted until the share has a decoded picture that has
caught up. The rule counted a painted picture for the share whenever a newer frame of the share
had arrived in the same sample. Frames that arrive are what reaches the decoder, not what it could
decode: two camera pictures beside two arriving share frames ended the share's trouble line with
no share picture painted.

The pinned player does not say which rendition it is painting (the field is private; the painted
frame carries no track). So the page now says only what it can know:

- From a change of the player's choice made while a picture is on the tile, **no picture counts**
  for the chosen track, however many of its frames arrive.
- That ends when the tile has no picture, or is off the screen: nothing of the outgoing rendition
  is painted then. The pictures painted up to the sample that finds the tile empty do not count
  either; those after it do, two of them as before.
- Until then the line reads as for any track not seen to recover: "Reconnecting this person's
  screen share…", and after 10 s "… had a connection problem and has not been seen to recover. It
  may only be muted or idle. If it should be playing, press Reconnect."

**For the owner (PROPOSED behaviour).** This exchanges one error for the other. Before, the line
could go while the share was not being shown. Now it can stay while the share is being shown,
until the tile is next without a picture or off the screen (a hidden tab counts), the person stops
sharing, or a new stream begins. The state needs a share that failed and a switch to it while the
camera was on the tile; in that state the page prefers to say "not seen to recover" over saying
nothing. A third way exists and was not built: compare the size of the painted picture with the
sizes the two renditions declare. It is evidence only when they differ.

`page/peer-view.ts` `PeerTracks.sample`; the per-tile memory no longer keeps a delivery time.
Tests, in `page/peer-view.test.ts`, the test the review named (`tracks (repair review, P1):
pictures of the outgoing rendition do not clear the one the player switched to`), rewritten: forty
samples in which the share delivers a newer frame beside a new picture and nothing is cleared;
the tile empties, the pictures up to that sample do not count, the next two do; a tile off the
screen ends the state also for a track that had delivered nothing yet; switched there and back.
Ten mutations of the rule, each alone, all caught, among them the rule the review rejected
(`logs/prod-call/2026-12-27-queue/mutations/h6.json`). Not produced over the wire: the state needs
a failed share and a switch at the right moment, and the review did not produce it there either.

### 13.2 A viewer's decoder failure for one person (`mjolnir-hqdn.2`)

The pinned video decoder keeps a failure for its source: the same broadcast instance, track and
settings are not tried by it again. The page's player reads a mirror of the person's stream that
outlives a connection, so neither the sender switching the camera off and on nor the viewer's
Reconnect changed that source, and the line "This person's video cannot be shown in this browser
right now." stayed until the page was reloaded. The review of the second repair asked for a retry
that rebuilds just that person's failed video path and leaves audio and the call intact.

**What is rebuilt.** Three objects: the rendition choice, the decoder and the canvas renderer
(`page/video-player.ts` `VideoPath`). They are made on a broadcast and a clock they do not own,
so they can be closed and made anew while the person's broadcast subscription, the shared clock
and every audio object stay.

- With the audio receive path (the usual case) the player is the pinned `Watch.Player`, wrapped
  as `CallPlayer`. At the first retry the pinned player's own video path is taken off the canvas
  and its visibility set to "never": its renderer then never reports visible, so its decoder is
  not enabled and downloads nothing, and its failure stays with it, unused. A `VideoPath` is put
  on the same canvas, on the pinned player's own `broadcast` and `sync`. Later retries close that
  path and make another. Only public parts of the pin are used.
- Without it (`VideoOnlyPlayer`, the page's own composition) the path is closed and made again.
- Not mirrored for a path made this way: the pinned player's hold on a finished broadcast's tail
  for video. A call's stream is live; the audio hold is unchanged.

**When.** `page/peer-view.ts` `VideoRetry`, decided on the half-second samples only (a tab that
takes no samples tries nothing):

| | |
|---|---|
| Tries in a round | three: 1 s, then 5 s, then 15 s after the sample that saw the failure |
| After the third | nothing more by itself |
| A press of Reconnect | a new round, and a failure held now is tried at once as its first try |
| Forgotten | 30 s with no failure held: a later failure has all three again |
| Not tried | a source with no rendition this browser can play. It says so itself when the catalog changes, and another decoder would be told the same |

The press is hooked in the page adapter (`page/call-session.ts` `retry()`), not in the session:
`call/session.ts` is unchanged. Reconnect still reconnects the transport, as it did.

**What is said (PROPOSED wording).**

| State | Line |
|---|---|
| A failure is held and a try is ahead | "This person's video stopped in this browser. Trying again…" |
| The tries are used up | "This person's video cannot be shown in this browser right now. Press Reconnect to try again." |
| A failure the page does not try | "This person's video cannot be shown in this browser right now." (unchanged) |

A path that was just built has a renderer that reports "not visible" until its observer has
looked. So that a rebuilt video is not called "paused while … not on screen" for being new, the
tile is taken to be where the path before it last saw it, until the new renderer reports or two
seconds pass (`page/ports.ts`). Found in the first browser run, which said exactly that for one
sample.

**For the owner.** Three numbers and two sentences: the number of tries (3), the waits (1, 5,
15 s), the time after which they are forgotten (30 s), and the two lines above.

**Tests.** `page/peer-view.test.ts` (the policy, and which line a failure gets),
`page/ports.test.ts` (seven tests: the waits and the giving up, the press, the forgetting, what
is not tried, that the closed path is no longer watched and the new one is, a rebuild that throws,
the tile of a new path), and `page/video-player.pinned.test.ts`, which runs on the real pinned
`@moq/watch`: a decoder error is held by the pin and no further decoder is made (the control);
`retryVideo()` makes one on the same broadcast and the same clock as the audio; the pinned video
path is not enabled afterwards under any visibility policy; no audio object is made, closed or
made again. Mutations: 32 of the policy and its wiring, 10 of the player, all caught.
In a browser: `browser/prod-call/decoder-retry.mjs`; the record has the runs.

### 13.3 "Microphone live." while this browser produces no sound (`mjolnir-hqdn.3`)

The microphone's line was read from the catalog, which the pinned encoder publishes before its
first frame of sound and does not take back when the frames stop. So it said "live" of a
microphone from which nothing was sent.

**What the page can know.** A sender has no evidence that anybody hears it: the relay acknowledges
nothing the page can read. It can know one stage before that, that its own encoder goes on
producing frames. The microphone is published as a plain track, which the pinned encoder does not
gate for silence, so frames come about fifty times a second whatever is said. A count that stands
still is a fault in this browser.

**What it does.** `call/media-state.ts` `Outgoing`, fed by `page/ports.ts` once a second with the
encoder's own running count (`out.stats`), for as long as that microphone's attempt lives:

| | |
|---|---|
| `flowing` | the count went up since the last look |
| `stalled` | five seconds with no new frame |
| `unknown` | no count to read, a count that went down, or no microphone |

One gap between two looks counts for two seconds at most, so a machine that slept or a tab whose
timers were held back has to be seen quiet again. Nothing is restarted: the choice, the catalog and
the track are untouched, and only the words change.

**What is said (PROPOSED wording).** In phase `live` with `stalled`, and nowhere else: line
"Microphone on, but this browser is not sending any sound. Switch it off and on again.", button
"Microphone: on, not sending". With `flowing` or `unknown` the line stays "Microphone live."

**For the owner.** One number (five seconds) and one sentence.

**Not covered.** Why Firefox's microphone was sometimes silent on a busy machine is not known: it
did not recur in six loaded runs, and the driver now records the count that would tell. A receiver
that decodes sound and cannot play it is not detected. Both stay on the bead.

### 13.4 Neither sound nor picture after the sender's Reconnect (`mjolnir-hqdn.10`)

When a sender reconnects, the relay resets what a viewer reads from the old connection with stream
code 54, `Unroutable`. The viewer's reader took that as a failure of each track, opened the track
again on the broadcast that had just ended, spent the track's six replacements in a few
milliseconds and then waited out the minute. When the catalog was that track, the viewer did not
learn that the devices were on.

`Unroutable` speaks of the broadcast, never of one track, so `DecryptBridge` now ends the instance on
it, as it does when the session closes. No track is charged. Repeated ends are paced by the policy as
before (at once, 3 s, doubling, 60 s). Nothing else in the reader changed: marks, accepted epochs and
the order of authentication are untouched.

**Not covered** (`mjolnir-hqdn.14`). Once in sixteen runs the relay announced the new instance and sent
no reset at all, and the viewer waited on the old one for as long as it was watched. Whether a
withdrawal followed by a new announcement should end the held instance is a question for the
reader's policy.

### 13.5 A camera that comes back with another profile (`mjolnir-hqdn.13`)

The pinned publisher gives media with another codec a new track name (`video/1`). The catalog that
names it can reach the player before the manifest that lists it reaches the reader; the mirror then
answers "not found", and the pinned player neither reports that nor asks again. The sender read
"Camera live", the viewer "waiting for video", until the page was loaded again.

The page now notes when the player chooses a rendition whose track the reader does not have, and
builds that person's video path again once the track is there (`page/ports.ts`, with `retryVideo()`
of §13.2). No timer decides it, and it is not counted as a decoder failure.

A mirror that held such a request until the track came would be the better place, and would cover
sound as well. The pin can do that, but only for its own transport code: it is not in its public
interface. **Sound is not covered**: a microphone that comes back with another sample rate or
channel count should meet the same fault. That was read in the source and not tested.

Record of both: `clients/call-crypto/logs/prod-call/2026-12-27-hqdn-10.md`.

### 13.6 A reader with no room for a new stream (`mjolnir-zyuz`)

The page reads `DecryptBridge.capacity.sustained` for each person in every sample and, while it holds,
adds the line of proposal-2026-12-27-reconnect-r3.md §4.11, one for a guest and one for the host. It is said
beside whatever else is said of that person, is never remembered, and changes nothing but words.
The words are that proposal's; the owner has not been asked about them again.
