# Firefox sends video, and the page says what is happening

Date: 2026-12-27 (UTC). Beads `mjolnir-rurh.5.2` and `mjolnir-rurh.5.3`. Status: implemented in
`clients/call-crypto` source and tested as described in §5 and §8. **Reviewed once
([`reviews/2026-12-27-firefox-video-and-states-review.md`](reviews/2026-12-27-firefox-video-and-states-review.md):
send back) and repaired (§8); the repair is not reviewed. Not built into a release artifact, not
deployed.** Production still serves build `97c932fb005241886828`.

§2.4, §3.2 and §6 were rewritten by the repair and say so. §5 is the record of the first round and
is unchanged; where it and §8 differ, §8 is current.

Background: [`logs/prod-call/2026-12-26.md`](../../../clients/call-crypto/logs/prod-call/2026-12-26.md),
the first calls on the production page. Evidence for this note:
[`logs/prod-call/2026-12-27-local-build.md`](../../../clients/call-crypto/logs/prod-call/2026-12-27-local-build.md)
(first round) and
[`logs/prod-call/2026-12-27-repair.md`](../../../clients/call-crypto/logs/prod-call/2026-12-27-repair.md)
(after the repair).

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

Rewritten by the repair (review finding 2). **The first round's wider reading is withdrawn.** It
counted an encoder error, and a flush that completed with no chunk, as explicit evidence that the
browser cannot encode H.264. The spec's rule stands as written: missing output is never
"unsupported".

| What the test of every candidate showed | The sender is told |
|---|---|
| The browser itself answered `supported: false`, in both latency modes | `video_codec_unsupported`: "Your video cannot be sent from this browser: it could not encode H.264 video, which this call requires." |
| Every candidate was refused on evidence, and for at least one the evidence was its encoder reporting an error in both modes, not the browser's own answer | `video_encoder_error`: "Your video is not being sent: this browser's video encoder reported an error." |
| A flush completed with no chunk; a test timed out, was cancelled, or could not be run (no test picture could be made); or two publishing attempts overlapped | No diagnosis. The line follows the existing 10-second rule: `video_unavailable`, "Your video is not being sent right now. It did not start within 10 seconds." |

The microphone stays live in every case. The console has one line per refused candidate with what
was measured, and "could not be tested" lines where the gate made no claim.

The diagnosis is made apart from joining: the join does not wait for it, and a diagnosis for an
attempt that has ended is dropped.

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
| `retrying`, or two subscriptions in a row timed out starting | "…failed to start several times. Waiting before trying again." |
| No subscription open, and a refusal was reported for it | The same waiting line for `retry_wait`; otherwise the stopped line |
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
- the person's manifest no longer lists the track (it is then `parked` with no refusal);
- a new stream, which has no failures.

A muted microphone, a still screen share and an idle catalog deliver nothing, so their recovery
cannot be observed. They are not called silent or broken: after 10 s the line says the track has not
been seen to recover and may only be muted or idle. The moment they deliver one frame, the line goes.

"Video playing." means pictures were painted: the media time of the last painted picture
(`renderer.out.timestamp`) changed between two samples, both taken with the video offered, the tile
visible (`renderer.out.visible`), no render error (`renderer.out.error`) and the same rendition. An
offscreen tile or a hidden tab reads "Video paused while this person's picture is not on screen.", not
stalled. Withdrawal, replacement, a render error and loss of visibility each drop what was seen
before. The decoder's `frameCount` is still shown in the small list as "frames received" and decides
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
two checks are equivalent there.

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
