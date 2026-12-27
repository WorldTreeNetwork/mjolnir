# SEND BACK

**May this ship as a new production page build for the owner to test with a colleague? No.**

One blocker remains. Leave hides the controls correctly, but the same tab can join again while Firefox is still handling the first Join's device requests. The new lines and buttons say both devices are off. No media from those requests reached the other side in my tests.

Reviewed `ee133c58`, `75466fe0`, `8bbb0600`, `0ebf465d` and `4489d929` at detached `origin/main` (`4489d929`), including proposal §§9.6 and 10 and the third repair evidence. Paths below are relative to `clients/call-crypto`.

## Gate

| Item | Result | Evidence |
|---|---|---|
| 1. Off only when nothing is requested, held or being sent | **Fail** | All eight single-session driver runs passed. A second Join in the same document produced 50 consecutive samples with off controls and outstanding requests in each engine. Firefox also did it with no injected delay. |
| 2. Explicit mute survives Reconnect | **Pass** | No requests while muted after a failed dial. After a working call the counts stayed at one per device across Reconnect. No live tracks or new decodes, paints or audible windows during the 8 s muted checks. |
| 3. Truthful lines and buttons | **Fail** | Same blocker as item 1. The original delayed-worklet and failed-dial cases are fixed. I found no additional false claim of privacy. Live denotes a local enabled catalog entry. |
| 4. Sending, receiving and calls in progress | **Pass for regression** | Both two-way calls passed, including separate mute and camera cycles. Ended video cleanup and Leave worked. The joined-call recovery failure below also occurs on repair 2. |
| 5. Firefox re-enable comparison | **Pass for regression** | After a failed first Join, Firefox was heard again in 8/8 repair-3 trials and 7/8 repair-2 trials. The live indication remains limited to announcement. |

## P0 · Before owner testing · A second Join forgets pending device requests (mjolnir-hqdn.9)

1. Join as guest. Leave the camera and microphone permission requests unanswered. Switch each off. Both lines and buttons correctly say “switching off…”.
2. Press Leave, then use the same invite in the returned home view, without a navigation or reload. Press Join and immediately switch camera and microphone off during the dial. I clicked all three controls in one JavaScript turn to make this timing repeatable.
3. Both lines say “off: you switched it off.” Both buttons say “off”. The page has asked once per device in total and neither request has settled.

**Native wait.** In headless Firefox 161.0.1 I used fake sources, `media.navigator.permission.fake=true` and `media.navigator.permission.disabled=false`. I counted entry and settlement around the real `getUserMedia` call with no gate. One camera and one mic request remained pending for all 50 samples at 50 ms intervals after rejoining. Both were still pending at a further check 2.6 s later, even after a Playwright permission grant. No tracks were returned during that run. Headless Brave refused immediately under the equivalent no-auto-grant setup, so it did not exercise this wait.

**Controlled grants.** I also used the author's method of delaying requests at the media API boundary in both browsers, adding a pending screen request backed by synthetic video. The same steps gave 50 samples per engine with all three buttons off, the camera and microphone lines off, a blank screen line, and one outstanding request per device. Leave itself showed none of the six elements. On release, all three late tracks ended. The owner decoded zero audio and video frames. This is a false indication while the browser is being asked. I saw no unauthorized publication or new request from the second Join.

**Cause and smallest fix.** `call/session.ts:273–282,362–391` counts requests per session. `leave()` closes the lifetime and awaits its settling list, which does not include those requests (945–960). `page/app.ts:85–106,372–378,452–471` permits another Join and paints from a fresh session. The old one can dispose of a grant, but cannot update the new counters. Keep outstanding counts by device on the page context across sessions. Include them in the current phase and notify the current session when an old refusal or disposal finishes. Keep track ownership with the originating lifetime. Leave should still return promptly even if a prompt is ignored. Extend `browser/prod-call/device-state.mjs:69–83` past the first Leave and release the three grants separately, checking each control until its own answer.

## P1 · Before wider use · Both streams can stay absent after a working call reconnects (mjolnir-hqdn.10)

`mute-retry.mjs firefox brave joined both`, `OFF_SECONDS=8`. In the first new-build run Brave had already decoded 98 pictures and 206 audio frames. I muted both devices, reconnected and switched both on again. The sender showed both live and held one track of each kind. Brave stayed at `peer_video_off` with zero new video frames, audio decodes or audible windows for 30 s. This occurred **twice on repair 3 and once on repair 2** in three attempts. Brave sending to Firefox recovered. All muted intervals passed.

This differs from the failed-first-dial case where pictures arrive. The first failure logged retries for the catalog and video after the connection changed. A session-close timeout also appeared in the successful reverse direction, so it alone cannot explain the failure. `call/session.ts:537–552` replaces the connection and leaves the publisher running. First assert the viewer receives a fresh catalog after re-enable. If the existing subscription stays stale, renew that subscription on the current publication, preserving working media. I did not isolate the failed stage. No evidence this repair introduced it.

## P2 · Before wider use · Cover release order and page wiring (mjolnir-hqdn.8)

Four of my mutations survived the seven Node suites. A late grant can briefly overlap a newer held track. Clearing the whole count on either release loses the other hold. Reporting release before stopping a track also went undetected. Check the phase after disposing of an older grant while its replacement is still starting, and assert the stop has happened when off is reported. Add a browser assertion against each independently observed device and its rendered button. The two page mutations below would otherwise pass the entire Node check. These are test gaps. The production code under review stops before decrementing and subtracts one at a time.

## Browser evidence

I rebuilt and verified both pages locally with `scripts/build-page.sh` (17 assets each, MoQ `4a6f522`). Repair 2 at `36515d7d` is `2a7635befc8efc4b8728`. The suggested `7649413b154075b2e02a` is **repair 1**, as recorded in `logs/prod-call/2026-12-27-repair-2.md`. I compared repair 2 with `4489d929`, build `9a5bbb3bfd54e50a8682`. Playwright Core, headless Firefox 161.0.1 and Brave 159.0.8154.113, synthetic devices, localhost assets, relay admission and the production relay only. No deployment or production page access.

### Single-session checks

All four `device-state.mjs` cases passed in both directions. **1,716** in-call samples, no off-while-held/requested or unpressed-arrival violations, no line/button phase mismatches. In **242** post-Leave samples there were no device lines, buttons or live camera/mic tracks. I saw the Join notice as owner and guest.

| Case | Firefox owner | Brave owner |
|---|---|---|
| Worklet held 4.5 s | Starting while held, zero audio, arrived 581 ms after release | Same, 321 ms |
| First dial refused, Reconnect only | Both on and waiting, audio/video at 4.42/5.99 s from Join | Same, 4.08/7.45 s |
| Mic off during hold | No audio for 8 s, 30 pictures, then 17 audio frames after enabling | No audio, 28 pictures, then 19 audio frames |
| Both off before delayed grants | Switching off until answered, no pictures or audio for 8 s, then 88 audio frames and a picture | Same, then 182 frames and two pictures |

`drive.mjs` with each as owner, 25 s observation per call. All five samples on each side of each call showed playing and audible windows. Firefox sent `avc1.42E01E`, Brave `avc1.640028`. Both microphones went silent after drain, then sound returned in 211–1,032 ms. All four camera switches took the viewer to off and back to playing in 666–2,466 ms after re-enable. A few already-sent frames finishing after mute are allowed by §9.6.

### Additional browser paths and code checks

I used Playwright initialization scripts for device faults, plus temporary in-memory hooks on the local bundle for setup failure, encoder disposal counts, catalog inspection and the takeover signal. No product sources were edited.

- Both browsers reported separate camera/mic permission denials. Retry video and switching the mic off/on restored live catalogs and remote decoding. A trusted `ended` event from a video element supplying the camera closed its encoder, ended the track and changed the camera to failed. Audio advanced from 274 to 298 decodes in Firefox viewing Brave and 134 to 157 in Brave viewing Firefox. Retry video worked again.
- Both returned the share button to off with the right reason on injected picker refusal and a setup throw after capture. That track ended. The next press started a synthetic display, and all three live buttons matched enabled encoder catalog entries. In Firefox, ending the display source generated a trusted event, closed that encoder and returned the button to off. Camera and mic stayed live, with video/audio counts advancing from 210/455 to 292/563. In Brave two trials with camera on left the substituted display track live without an ended event. In one of these Brave announced audio but Firefox decoded none after denial and retry. I repeated with the camera off. Brave then delivered a trusted screen end, closed the encoder and showed “The capture was stopped.” with the button off. Video stabilized at 69 frames while audio advanced from 462 to 563. Removing the display API also left the Brave button off.
- I entered the existing supersession handler with mic off and camera on. The old tracks ended, the camera changed to waiting, screen and mic were off. “Publish from this device again” opened only the camera. Video resumed in both directions. Mic request counts stayed at two (initial refusal and explicit retry). Leave closed the last encoder and removed all controls. This simulates the notification, without a genuine competing publisher.
- `call/session.ts:398–400,710–719,754–815,856–919` checks choices on startup, fences replaced attempts, releases ended camera/display lifetimes and resets screen intent when no capture survives. A microphone end still reports failure and keeps its ended track until teardown, as §10.8 notes. I did not induce a hardware mic disconnect. The pure rule in `call/media-state.ts:242–249` is sound for the facts supplied to it. The P0 is missing facts across sessions.

### What the DOM checks can miss

`page/app.ts:265–285,301–304,324–331` caches a phase and a code. A code callback writes the DOM using the previous phase, then the phase callback corrects it synchronously. For example, on a live-to-disabled change `deviceLine` can briefly supply “starting” while the button uses the earlier live phase (`page/copy.ts:209–226`). I found no yield for a browser paint between these writes. There is no evidence of a settled line diverging from the reported phase in the unchanged code. The second Join faithfully paints an incomplete session state. The Node suites cannot detect a wrong callback or a button mapped to another device. Check the actual text, phase and pressed state of all three controls after each transition, including replacement in the same tab.

### Alternating Firefox sender trials

I ran the repair-3 `mute-retry.mjs firefox brave failed both` eight times per build, repair 2 then repair 3 in each pair, on the same Mac in fresh browser processes. One call at a time, 8 s off, then up to 30 s for media. No suite, mutations or deliberate stress alongside. CPU idle over the 1.5 s before each launch was 65–80% across ten logical CPUs. Ordinary desktop and background processes remained. This was a quiet shared machine, not an exclusive host.

| Build | Heard and painted | Audio frames decoded after enabling, in run order |
|---|---|---|
| Repair 2 | 7/8 | 129, 94, **0**, 125, 126, 103, 150, 128 |
| Repair 3 | 8/8 | 129, 127, 128, 131, 127, 125, 103, 107 |

Every muted run had zero requests, live tracks, video frames, paints, audio decodes and audible windows. Repair 2 trial 3 had 838 video frames, zero audio frames and zero audible windows at 30 s after re-enable. Firefox still said “Microphone live.” All eight repair-3 trials had 7–21 audible windows by the passing sample. Brave as sender also passed the failed-Join test on repair 3.

**No observed worsening.** Eight pairs cannot establish equal rates or a cure. The reporting limitation in `mjolnir-hqdn.3` is unchanged. `page/ports.ts:455–466` and `call/session.ts:921–939` take live from an enabled local encoder catalog. This accurately describes announcement, gives no evidence that the peer is hearing anything and provides no warning of silence. I did not inspect relay-side catalog contents. The author's loaded results and my separate joined-call failures are outside this comparison.

## Suite and mutations

`TEST_PORT=19837 bash clients/call-crypto/scripts/test.sh` returned **ALL OK** with the current build, separate from my browser and mutation runs. Node 26.3.0 **567/567** in 14 files, Bun 1.3.14 **705/705** in 24 files. Page parsers 171, R1 harness 47, probes 27, runner probes 19, page build 16, runner self and events 11 each, vectors 7, lowered budget and pinned watch 5 each, lifecycle 4, page and header policy 2 each. Pinned watch with Bun 1.4.4 logged `GainNode is not defined` despite passing. Strict tsc and `scripts/typecheck-page.sh` passed with TypeScript 6.0.3. Artifact staging, artifact acceptance and pinned dependency mutations lacked the optional inputs for that run.

On a fresh archive of `4489d929`, the seven suites in `logs/prod-call/2026-12-27-repair-2/mutations/mutate.py` passed **293/293** unmodified. I ran every fourth entry starting at the first in `r3-device.json` (21/21 caught), then the remaining 61 and both in `r3-carried.json` (63/63 caught). **84/84** author edits caught, **6/10** additional edits caught. Each edit was applied alone and restored.

| My additional edits | Result |
|---|---|
| Count exactly one request as busy, use exclusive-or for requests and holds, ignore busy on disabled video | 3/3 caught in the phase table |
| Saturate outstanding requests at one, skip decrement for a stale refusal, omit screen held increment | 3/3 caught in session |
| Zero all holds on one stop, decrement and report before stopping | 2 survived in session |
| Always record off in the device callback, use camera button text for all kinds | 2 survived in the page |

## Limits

I counted decoded frames and signal windows with synthetic media on one Mac. No physical devices, interactive OS permission grant, real display picker grant, competing authenticated device, long call, impaired network, mobile, Safari or Chrome proper. The comparison is between local source builds. I did not fetch the deployed bundle. Two preliminary attempts failed to mint admission and were rerun. I discarded an instrumentation attempt that interfered with setup and reran with the counter isolated. No relay credentials or invite fragments are included.
