# SEND BACK

**May this ship as it is in a new production page build for the owner to test with a colleague? No.**

**The sole blocker is the page saying “Microphone off.” while it has a live microphone and will start sending without another press.** Both browsers did this. The earlier explicit-mute leak is fixed. The remaining risk is that someone sees “off”, speaks privately and is heard as startup finishes.

Reviewed `a1f9b967`, `93c041fb`, `02cffef5`, `5b3bf87d`, `9e13267f`, `e99a25f4` and `36515d7d` on detached `origin/main` at `36515d7d`. Paths below are relative to `clients/call-crypto` or the pinned MoQ `4a6f522/js` tree. I read both December 27 reviews, the proposal, spec and repair evidence. No deployment or production page access.

## Disposition of the second review

| Previous finding | Status | Evidence |
|---|---|---|
| P0 Reconnect overrides explicit mute | Resolved | Both directions passed the failed-join test. No device requests, tracks, decoded media or sound while off. The new P0 below concerns a device still set to on. |
| P1 Playing survives a cleared picture | Resolved | `page/ports.ts:366–402` samples clear and error signals. `page/peer-view.ts:87–117` drops history and distinguishes a still. Both browsers showed the error after an injected decoder failure. |
| P1 Another publisher changes a working encoder | Resolved at this pin | `call/encode-probe.ts:550–556,590–599` uses the original nested AVC object. Independent browser overlap runs kept all four batches working. |
| P1 Track trouble disappears without recovery | Partly resolved | A sampled failure survives absent rows, same-epoch acceptance and a fresh row. One screen delivery plus camera paints no longer clears it. Several deliveries can still fool it. |
| P1 Sender and retry lines | Resolved for the reported cases | Device-specific refusal, capture setup failure, retained connection, third start and scheduled retry all have distinct messages. See the separate startup problem below. |
| P2 Bound and cancel extra work | Partly resolved | All open selections are tracked and stopped at last end. A missing native capability answer now returns false without a diagnosis. Quantizer waits still differ. |
| P2 Narrow wrapper and independent results | Resolved for the pinned shapes | `call/codec-policy.ts:43–67`, `call/encode-probe.ts:331–338,501–513,576–581`. Unknown ordinary members pass through, normalized answers are copied and the log calls it a candidate. |
| P2 Fence diagnosis across configuration changes | Resolved | The result carries the original attempt and cannot overwrite live video (`call/session.ts:740–762`). Both stale diagnoses and removing the live check failed tests. |
| P2 Assert the promised behavior directly | Partly resolved | Track rows, duplicate warning count, two paints, normalized values and live outputs are checked. A publisher start is still inferred from device requests. |
| P2 Owner decisions and PROPOSED text | Partly resolved | Mixed evidence and conditional Baseline preference are clearer. §9.6 contains seven numbered items. See below. |

## Findings in priority order

### P0 · Fix before owner testing · A live, starting device says off (mjolnir-hqdn.5)

On a failed first dial both browsers showed “Camera off.” and “Microphone off.” and invited me to press Reconnect. Both controls had `aria-pressed=true`. I pressed only Reconnect. Both devices opened once. In local loopback the Brave reader decoded 37 pictures and 231 audio frames, Firefox 54 and 146, by my first healthy sample.

I then delayed loading the microphone capture worklet. In both browsers at 1 s and 4.5 s the call said connected, the microphone track was live, the button was pressed, and the visible line still said “Microphone off.” Zero audio frames decoded during the hold. Releasing it, with no further input, gave 178 decoded audio frames in Brave and 179 in Firefox. I held the worklet script request in Firefox and its `addModule` promise in Brave. These are controlled delays on a local build with the transport replaced. The page uses the same startup path on Join. An already-granted permission need not prompt.

The session correctly starts with both choices on (`call/session.ts:268–269,299–315,425–428`). The owner and guest Join views give no warning or choice (`page/app.ts:153–201`). The buttons have fixed labels, no visible pressed styling (`page/style.css:8–12`) and only ARIA reflects the choices. Idle means “off” even while starting (`page/copy.ts:62–75`, `call/media-state.ts:188–193`, `call/session.ts:806–835`). Those words predate the repair. Reconnect can now turn that failed first dial into a publishing call.

**Smallest fix.** Tell both people before Join that it starts camera and microphone. Show the actual choices visibly, including on a failed dial, for example “Microphone on when you connect”. Say “Starting microphone…” while opening it, and reserve off or muted for an off choice. Do the same for camera. Keep using session intent. Test a failed dial with defaults, a delayed worklet, and switching off during that delay. No change of default is needed to fix this.

### P1 · Before wider use · Camera pictures can still clear screen trouble (mjolnir-hqdn.6)

The decoder continues displaying the old camera until the pending screen has a decoded timestamp that catches up (`watch/src/video/decoder.ts:372–391,420–435`). Packets arriving at the reader do not prove that. In both browsers I drove the built page's event callbacks with a failed screen, then a same-epoch return. After selecting screen, holding its delivery time at 11 while camera pictures advanced kept the line. Advancing the screen's delivery to 12 and 13 alongside two more outgoing paints cleared it. No screen paint was supplied. This models a delayed or blocked new decoder. I did not force a real over-the-wire rendition handoff.

`page/peer-view.ts:360–365,408–419` correlates two counters. `page/peer-view.test.ts:511–532` assumes the same coincidence proves handoff. Keep recovery unconfirmed while paint identity is ambiguous. Use the active painted track if exposed, or wait for the old picture to clear and establish a fresh baseline. Add a test where the new track delivers repeatedly but cannot yet paint. The same-epoch and waiting-line tests plus the browser callback checks are sufficient for those separate fixes.

### P1 · Before wider use · A live microphone line gives no warning of a silent call (mjolnir-hqdn.3)

The sender reports an enabled catalog entry (`call/session.ts:829–847`, `page/ports.ts:460–463`). The pin publishes that before the first audio frame (`publish/src/audio/encoder.ts:632–656`). A person can reasonably take “Microphone live.” to mean speech is getting through. It is evidence the mic is enabled, with no evidence of audible delivery. It gives no false assurance of privacy.

I instrumented Firefox's input to AudioEncoder and its output, Brave's decoded PCM, the receiving worklet and the signal before speaker output. Three short Firefox-to-Brave relay calls under load all produced audible windows. With 16 busy workers I saw an initial 2.9 s sample with 119 non-silent encoder inputs and 114 non-silent decoded frames but zero audible windows. Sound followed. With 26 workers, 1,444 non-silent frames decoded by 30.2 s. With four concurrent loops of the seven Node suites, at 30.8 s Firefox had 1,460 non-silent inputs and 1,462 chunks, Brave had 1,217 non-silent decoded frames, 46 worklet underruns and a stalled worklet at that sample. Some sound still played. These were real playback gaps with signal present on both sides. The synthetic microphone did not starve in those observations.

**The author's full 30 s silence did not recur.** The two saved failures omit the post-enable decoder counts and signal levels (`browser/prod-call/mute-retry.mjs:153–170`). They cannot distinguish a silent source, transport loss or failed playback. I cannot attribute those four runs to one of them. Separately, in local Firefox loopback I withheld encoder output after a healthy start for 33 s. Both the production sources and repair kept “Microphone live.”, both stayed at 21 decoded frames, and both had over 1,600 non-silent encoder inputs. This proves the reporting gap predates the change. It does not prove that the same load failure occurs in production. I found no evidence this repair worsened it.

Say “Microphone on” for the local choice. Track outgoing frame progress separately and show a receiver warning when decoded audio cannot play. Keep per-stage counts, worklet stalls and levels in the driver through re-enable, without recording audio. Silence alone is normal in conversation. This issue alone would allow owner testing.

### P2 · Before wider use · Some failed screen starts leave the switch on (mjolnir-hqdn.7)

A rejected picker reset the switch. A real `ended` event from a synthetic display track also reset it in both browsers. Removing `getDisplayMedia` or throwing during rendition construction left the choice true in both. The setup path had already stopped the track. The next press merely switches off. `call/session.ts:677,681–697,709–715,789–795` resets on rejection and end but omits both early failures. Reset screen intent in those two exits for the current attempt. Test each with an immediate second press. No disabled camera or microphone opened.

### P2 · Before wider use · A decoder failure can outlast Reconnect (mjolnir-hqdn.2)

In Brave loopback I failed the video decoder after 37 pictures, then allowed output again. Both the production-source build and repair stayed at 37 while audio advanced. The old page's ready state meant “Playing.” The repair showed the video error in both engines and kept it after the injection ended. The pin remembers the failed source until its identity changes (`watch/src/video/decoder.ts:279–289,322–327,442–456`). A different source may recover without a reload. Reconnecting transport alone preserves this player. The author's longer off/on and Reconnect checks agree. No new loss of reception demonstrated. The new error is truthful. Offer a retry rebuilding just that person's failed video path, leaving audio and the call intact. This issue alone would allow owner testing.

### P2 · Optional · Bound or explicitly exclude both quantizer waits

`call/encode-probe.ts:503–530` passes an unchanged realtime quantizer question straight through. The remapped quality question has a timer independent of cancellation. I returned a never-settling native answer after a successful probe, used a 150 ms selection budget and 5 ms grace, and ended the last attempt. Realtime still waited at 352 ms and quality returned false at 150 ms, with zero selections reported. Hang races these waits against teardown (`publish/src/video/encoder.ts:1173–1179`). No call damage observed. Use the selection cancellation mechanism for both exact quantizer questions or scope the promise explicitly to added work. Retain the documented suspension and visibility follow-ups.

### P2 · Before wider use · Cover the browser wiring and retain reproducible evidence

`browser/prod-call/first-join.mjs:65–74` counts one request and one live track per device as one publisher. Two starts with one failing before acquisition would pass. `mute-retry.mjs:97–134` takes its joined-path request baseline after Reconnect, missing a brief reacquisition during the dial. Count publisher entry directly in a test build, baseline requests at the switch and assert both visible labels and actual constraints. The cited `mutations.log` is absent from Git (repository `.gitignore:34`). Keep a sanitized mutation list or generator with the evidence.

## Mutations

I ran the seven listed Node suites on a fresh archive of `36515d7d`, restoring each edit. Baseline **265/265**. I located the author's mutation inputs locally. **29/29 sampled edits caught** including all 15 device edits, both installed-wrapper changes, three track checks, two playback checks and seven session diagnosis/retry changes. The installed configure bypass failed two tests. Changing the exported threshold to one failed one. The old redundant life guard and early shared guard no longer exist. The attempt snapshot and final overlap check remain. I did not rerun all 114.

**15 additional edits, 5 caught and 10 survived** against those same suites.

| Result | Edits |
|---|---|
| Caught | Tie mic to camera, guard Retry video with mic, always start mic on established reconnect, start camera on share end, omit stopping a late camera grant |
| Survived in session | Return mutable intent, restore mic only when retrying a failed publisher with an existing connection, let a stale refusal clear a newer share |
| Survived in adapter or UI | Invert mic argument, request audio with video, unmute on Reconnect, paint the wrong button, leave Retry enabled, route Camera to mic, start camera on refresh |

The survivors are gaps in those tests. The unmodified adapter asks for each device separately (`page/call-session.ts:187–198`). The unmodified page routes each control correctly and refresh changes admission only (`page/app.ts:345–354,375–410`).

## Browser checks and compatibility

I rebuilt locally with `scripts/build-page.sh`, verified build `2a7635befc8efc4b8728` (17 assets) and served it on localhost. I also rebuilt the recorded production sources at `887620c9`. That local build was `4a5e0ad8c57826b4049f` with the production source digest `ccf108aa4791…` and same MoQ pin. It is a source comparison only. I did not fetch the deployed artifact `97c932fb005241886828`.

Playwright Core, fake devices, headless Brave 159.0.8154.113 and Firefox 161.0.1 on this Mac. Five short two-person calls used relay admission and the production relay. One earlier mint attempt failed before joining. All other experiments used local fixtures. The report contains no credentials or recorded media.

| Muted sender → viewer | After first failed dial, both off, Reconnect twice | After enabling both |
|---|---|---|
| Brave → Firefox | 9 s, 0 requests, live tracks, video frames, paints, audio decodes or audible windows | 23 video frames, 3 painted samples, 20 audible windows |
| Firefox → Brave | 7 s, all the same zeros | 30 video frames, 3 painted samples, 15 audible windows |

I extended `mute-retry.mjs` in scratch. Brave followed the original sequence exactly. In the Firefox run I also toggled both back on and off before retry. The load runs repeated Firefox off directly. After a working call I muted both, checked that Retry video was disabled, exercised display refusal and a synthetic display, refreshed owner admission and reconnected. Device counts stayed at one each, live counts at zero. After drain both viewers had flat decoder counts and zero audible windows over a further 3 s. A programmatic stop plus artificial event was inconclusive in Firefox. I verified a browser-generated end separately in both engines by ending the input of a video element supplying the display track.

In separate local loopback joins I switched off just one device during the first dial. Camera off yielded zero camera requests and zero pictures, with 184 audio decodes in Brave and 154 in Firefox. Mic off yielded zero mic requests and zero audio decodes, with 19 and 77 pictures respectively. I also held both already-requested grants, switched both off and released them. Both browsers stopped both tracks with zero decoded frames. This tests disposal of late grants. The browser had already been asked while both choices were on (`call/session.ts:680–689,813–818`, `call/lifetime.ts:42–47`).

With temporary in-memory browser hooks I held the first dial, rejected publisher start, rejected the next dial, then held and released the second publisher start. Both devices stayed off with zero requests throughout. Both engines showed `publish_failed` with the first connection kept. Injecting reader samples into the real page callbacks showed “Waiting for this person's screen share to start.” and “Waiting to retry this person's screen share.”, then preserved trouble through absent rows and same-epoch acceptance. These checks cover the page and session under controlled faults. They do not establish the real relay event sequence.

**Brave startup.** I routed the page's encrypted publication into its own remote reader in memory and timed the Join click through the first successful VideoFrame draw on its visible canvas. I ran the same build with and without installing the gate, alternating order across two fresh Brave processes. The first joins took 3,249 ms gated and 3,248 ms bypassed. Seven warm joins each gave medians of **432 ms gated and 382 ms bypassed**, about **50 ms extra**. The warm ranges were 431–450 ms and 381–399 ms respectively. Gated runs made four video encoders versus three. This isolates local startup including encode, reader, decode and paint. It excludes relay transit and a second machine. One cold pair cannot establish a cold-start penalty.

I reran `gate-overlap.mjs` in both engines. With and without the conflicting refusal, all four ten-frame batches produced ten chunks each, Brave realtime and Firefox quality. Hang's current shallow copies preserve the AVC object (`publish/src/video/encoder.ts:957–983,1173`). No Brave send or receive regression observed. Extra work, alternate latency and profile choice and a timeout overriding a slow native answer apply to Chromium too. No Chrome proper, physical devices, native screen picker grant, native reader, poor link, suspended tab, second machine or long call. Resume after supersession and guest refresh were checked by source and tests only.

## P2 · Before wider use · Owner decisions and spec

§9.6 ends at **7**. It combines device consent with wording. Split them so the owner can decide these eight things independently.

1. Approve trying artificial frames on every browser. Say “up to three per test”. Several settings may be tested. The first cold encoder start is not all extra cost.
2. Approve low delay first and quality when needed for H.264. This is clear. Include the extra delay and uncertain data use.
3. Approve passing over a buffering High or Main profile only after a better Baseline comparison. Say the comparison is a short sample. Realtime is accepted even if its first chunk needed a flush.
4. Approve counting test encoder errors explicitly, separately from the browser refusing every setting. Empty output proves neither. Limit the promised 10 s message to a ready, enabled, requested track with no more specific outcome. Missing APIs, permission, setup and live encoder errors have their own lines.
5. Decide whether both devices should start on Join. Require an advance warning, visible choices and accurate starting states. A request already in progress may complete after mute. The page must stop that grant immediately and never publish it. Previously sent media can finish playing.
6. Approve the actual local and remote messages, including microphone, still picture, failed share, catalog, unconfirmed recovery and decoder error. Say which claims describe local setup, receipt or actual playback. Offscreen and unselected tracks can recover on delivery alone. Do not promise the selected screen was painted based on simultaneous camera activity.
7. Define the Reconnect boundary as connection plus publisher ready. It can already have been crossed while permission is pending or individual media failed. It preserves choices, key and invitations. “Nothing retries on its own” needs to refer to joining, since tracks retry automatically.
8. Approve the separate clocks. The 5 s is per encode test. The 8 s covers an active run, with a fresh run on another attempt or over 1 s idle. The 250 ms minimum native wait also applies near the end of the budget. The 15 s diagnosis and 10 s sender and reader clocks are independent. Samples also run on reports, so two paints need not be half a second apart.

Keep `specs/call-e2ee/spec.md:179–234` **PROPOSED**. The H.264-only rule, separate explicit refusals and mixed errors, per-probe mode and native-reader requirement are sound. Reconcile the unconditional verified/no-claim wording with the Baseline exception and the no-answer case. A missing answer has no native normalized config to copy. Realtime error plus inconclusive quality can skip the candidate without a diagnosis (`call/encode-probe.ts:458–484,576–581`). Scope the unsupported scenario to a single attributable attempt, one size and frame rate, both modes, and all required candidates. Spell out the quantizer exception or fix it. Keep the native-reader check open. Add an explicit device-intent scenario covering failed Join, retry, late grant and truthful visible state.

## Suite

`bash clients/call-crypto/scripts/test.sh` returned **ALL OK** on a fresh archive of the reviewed sources with the matching local page, verified pinned dependencies, frozen MoQ workspace and a separate port. Node 26.3.0 **539/539** in 14 files and Bun 1.3.14 **649/649** in 23 files. Page parsers 171, R1 harness 47, probes 27, runner probes 19, page build 16, runner self and events 11 each, vectors 7, lowered budget and pinned watch 5 each, lifecycle 4 and both policy suites 2 each passed. Pinned watch used Bun 1.4.4 and logged `GainNode is not defined` despite passing. Strict tsc and separate `scripts/typecheck-page.sh` passed with TypeScript 6.0.3. Artifact staging, artifact acceptance and pinned dependency mutations lacked the optional inputs.

My first run overlapped the deliberate CPU stress. Its Bun step failed the L1 control, P5 and P6 timing checks, then logged 11 nested-test errors and stopped short of the expected count. I reran the entire script, with the stress removed before its Bun step. All three checks and the remaining tests passed unchanged.
