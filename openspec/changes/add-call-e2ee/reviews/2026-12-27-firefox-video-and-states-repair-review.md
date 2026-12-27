# SEND BACK

**May this ship to production in a new page build as it is for the owner's own testing? No.**

Reconnect sent both camera and microphone after I explicitly muted them. The buttons still reported both off. A second browser received both. This alone blocks a build for testing. The Firefox H.264 repair itself works.

Reviewed `5eaba6c4`, `7fc6c751`, `8dfc3176` and `c8703fa8` on `cefad055` against the first review of `526e934a` and `b1b2c9d7`, proposal §8, the repair log and the December 6 baseline. The later `7c63afd5` adds separate pacing code and tests. Its rebuilt page has byte-identical assets. Paths are under `clients/call-crypto` or pinned MoQ `4a6f522/js`. I checked how the page consumes reader state only.

## Original findings

| # | Status | What I found |
|---|---|---|
| 1 | Partly resolved | Growing input alone cannot start playback. After a real picture, a cleared black tile can still say playing. Scrolling away and back worked. |
| 2 | Resolved for diagnosis | Explicit native refusal is separated from encoder errors, missing output and test failure. The sender's words still need work. |
| 3 | Partly resolved | The exact 640-wide camera keeps quality after 1280-wide realtime, even with both attempts open. A live 320-wide copy loses it. Equal-size attempts can still interfere. |
| 4 | Resolved for the inert button | Retry dials again and shares pending work. It exposes a serious mute bug and a misleading failure state. |
| 5 | Partly resolved | Per-track delivery fixes catalog, audio and screen bookkeeping within one subscription session. Lost history and an outgoing rendition can still clear trouble. |
| 6 | Partly resolved | Join no longer waits for diagnosis. The budget limits extra work in one selection. Overlap can leave probes running and native waits remain unbounded. |
| 7 | Resolved | `page/peer-view.ts:123–185` restricts reasons and actions to fixed lists. Arbitrary single words, unknown typed codes and URLs become `other`. |
| 8 | Partly resolved | Normalization and the installed configure test are fixed. Interception is broader than Hang's questions and cached answers share mutable data. |

## Findings in priority order

### P0 · Reconnect overrides explicit mute (`mjolnir-hqdn.1`)

On the local build I refused Brave's first WebTransport constructor, switched both controls off, saw “Camera muted.” and “Microphone muted.” and clicked Reconnect twice in one turn. Both buttons kept `aria-pressed=false`. The lines changed to live. Firefox received 81 video frames, 8 painted samples and 26 loud audio windows. There was one successful transport construction. No real devices were used.

`page/app.ts:242–251,332–350` makes the controls available before publication. `call/session.ts:378–384,403–405,710–729` unconditionally starts both when the retry succeeds. One press takes that same path. A mute during the initial dial or publisher startup is also lost. Keep the desired states in the session, update them even without a publisher and read them after startup, including resume. Never acquire a disabled device. Test each mute separately and together through a failed dial, pending publisher, rapid retries and Leave. Check the receiver for silence and absent video.

### P1 · Playing survives a cleared picture

`page/ports.ts:354–366` samples a real post-draw timestamp. Pinned `video/src/renderer.ts:224–239` publishes the frame after draw. With no frame, `video/src/canvas2d.ts:11–24` fills black. A decoder error clears the picture (`watch/src/video/decoder.ts:410–418`) without setting the renderer error. `page/peer-view.ts:87–93` retains the last success and its test at `page/peer-view.test.ts:61–63` expects playing. After healthy playback I injected a decoder error and withheld subsequent pictures. Firefox showed playing on **11 consecutive all-black canvas samples** about 250 ms apart, then stalled.

On a missing current picture, stop saying playing immediately. Sample decoder and source failures too. Reserve the three-second grace for a picture still present. Test good playback followed by failure. The first visible sample after a reset is a baseline, so a healthy moving tile normally waits one sample. A single already-painted still can wait indefinitely, including after a return to view. An unchanged timestamp proves no further progress. Say “Picture shown” for a still if needed.

### P1 · Another publisher can still change a working encoder

`call/encode-probe.ts:318,325–330,479–484,518–535,543–570` keeps modes across publishers and after end. In the model I ran 640×480 quality-only, then 1280×720 realtime for the same profile and preference, first serially and then with two open records. The exact 640 result stayed quality both times. Its 320×240 live copy changed from quality to realtime both times and stayed there after end. In a separate overlap a 15 fps refusal at the camera's exact size deleted its 30 fps quality mode. A later configure can now fail. The call itself used Firefox 320×240 quality quantizer under a 640×480 probe.

I repeated the equal-size case on localhost in Firefox with the installed gate, real encoders and canvas frames. I forced only the second record's 15 fps support answers to false. The 30 fps camera's 320×240 encoder gave 10 chunks in quality. A bitrate change reached native configure as realtime and still gave 10 chunks. Resizing that same encoder back to 640×480 then gave **zero chunks and EncodingError**. A fresh encoder failed too. With the second record's answers set true instead, all four batches gave 10 chunks in quality. This demonstrates the consequence of a conflicting result. It does not show Firefox naturally refusing that share.

Keep the mode with the successful probe's descendants. At this pin, try a WeakMap keyed by the original nested `avc` object, validating profile, preference and size ceiling. Hang creates it per candidate and shallow-copies it through quantizer and live changes (`publish/src/video/encoder.ts:460,517,822,957–983,1173`, `quantizer.ts:203`). Test those actual copies and two separate objects of equal size. Avoid global fallback for unrelated objects. Overlap suppresses negative diagnoses for the lifetime of both records, even when the camera finished selecting long ago. An accepted answer can settle either record as supported, which the session ignores.

### P1 · Track trouble can disappear without recovery

* `page/ports.ts:366–382` correctly polls and also samples after reports. `bridge.ts:705–765,1480–1485,1533–1548` supplies current per-name phase, failure and delivery on the same clock. But `tracks` can become empty and a new session for the **same epoch** gets fresh media with no failure (`bridge.ts:1001–1006,1146–1150,1625–1631`). `page/peer-view.ts:279–289,312–318,353` forgets trouble on that transition. I fed a failed track, same-epoch acceptance and a fresh starting row. The line vanished with no delivery. Keep unresolved failures by epoch and name across temporary absence. Clear on withdrawal, a genuinely new epoch or recovery.
* `video.source.out.track` is the selection. Pinned `watch/src/video/decoder.ts:353–390,420–435` can keep painting the outgoing camera while the selected screen catches up. After one screen delivery, two further camera paints cleared screen trouble in my model (`page/peer-view.ts:339–345`). Use the identity of the painted rendition, or keep recovery unconfirmed during an ambiguous switch. Reset the paint baseline at handoff. Offscreen or unselected tracks currently clear on their own delivery alone.

### P1 · Sender and retry messages can contradict a working call

* Denying synthetic screen capture in Brave showed “Camera permission was denied.” beside “Camera live (H.264).” `page/app.ts:199–201,252–256,288` uses the same unlabelled text for both slots. `page/copy.ts:59–68,115–121` also calls screen success and mute camera states, and a screen timeout can say “Your video is not being sent” during live camera video. Label each slot and scope every message to it. Say the attempted H.264 settings were refused. Use a generic setup error for `call/session.ts:648–656`, where even Capture construction can throw before an encoder exists.
* After a successful dial and rejected publisher start, watching continues. I rejected the retry dial in the session harness. Connection 1 remained installed with zero closes, but `call/session.ts:365–368` emitted `reconnect_failed` (“No connection to the relay”). Use the current-connection check from lines 411–414 and retain the publication failure. Test both the kept and dropped cases.
* `page/peer-view.ts:319–334,372–373` and `page/copy.ts:106` claim repeated start failures and a future retry even for an active third start or a budget wait caused by other errors (`reader-policy.ts:682–700`). Say “Waiting for … to start” while starting and “Waiting to retry …” for a scheduled wait.

### P2 · Bound and cancel the work actually started

Two silent overlapping selections followed by both ends left one encoder and two timers until model time 8,000 ms. A fresh selection replaces the only cancellation handle (`call/encode-probe.ts:348–354,543–570`). Track every outstanding selection, cancel orphaned work and prevent superseded completions writing modes. One second idle can also start a fresh budget. After the native wait expires, line 506 returns the original pending promise. Hang can still wait forever, as `call/encode-probe.test.ts:462–473` demonstrates. Quantizer support also bypasses the budget. Either bound the caller-visible wait with an inconclusive outcome or explicitly limit the promise to extra test work.

For owner testing alone I would defer visibility retry, suspension cleanup and cross-selection refusal caching in `mjolnir-rurh.5.2.1`. A suspended tab can retain resources or require manual retry. Avoid caching transient failures. Use a short, scoped cache only for explicit refusals if measurements warrant it.

### P2 · Narrow the wrapper and return independent results

`call/codec-policy.ts:43–54` accepts extra members. My unknown-member question ran a throwaway encoder and two identical calls shared the same returned config object (`call/encode-probe.ts:399–410,457–465,505–507`). A caller can alter the next answer. Allow only pinned shapes including Hang's undefined `hevc`, share measurement alone and return fresh native-normalized data. `page/encoder-gate.ts:37–41` should log a candidate decision, since Hang can still reject it before sending.

### P2 · Fence the diagnosis across a config change

The `life.closed` check at `call/session.ts:696` is redundant for current teardown paths. Mute, replacement, supersession and Leave advance availability first (579–585, 704–708, 775–782). Factory failure precedes classification. Keep the inexpensive guard or remove it without adding a test for an indistinguishable branch. There **is** a separate missing test. Lines 676–698 capture a mutable attempt number. With a deferred classifier, two config IDs, a live catalog and then the old refusal, I got `video_live → video_codec_unsupported`. Neither guard helps. Snapshot the classified attempt and ignore superseded or already successful results. This is a port-level reproduction. The real gate usually settles on its first acceptance.

### P2 · Test the promised behavior directly

`browser/prod-call/first-join.mjs:49–53,130–140` counts constructor attempts before they return. Track page dials, winning sessions and publisher starts separately. `trouble.mjs:143–153,285–327` groups duplicate warnings but counts matching groups. Assert the group's count is one, require the three expected tracks, require zero paints before release and fail if a disappearing row masquerades as clearance. `gate-compare.mjs:56–71,158–192` compares keys and selected fields and exits successfully even on unexpected differences. Compare full normalized values and assert expected live modes and output. Pin the two-sample threshold independently in a test.

## Reconnect and the two Brave transports

* Before the first success, retry shares the join promise through dial and publisher creation. A failed dial or rejected publisher clears it. A second immediate press shares the retry. Missing WebTransport repeats the capability message without dialing. After publisher creation, even while device permission is pending, a press can start a transport replacement. In my harness two such presses shared that replacement, with two total dials including the original and one publisher. This is the defined success boundary. A later publisher failure signal does not reset it. Reconnect then only changes transport. Supersession still requires explicit resume. Leave and expiry fence both paths. Retry after Leave returned false without dialing (`call/session.ts:348–423,533–556,579–607,775–786`).
* The same session retains the owner's key and invitation state. Only endCall discards the owner here (`page/app.ts:154–173,417–428`). I composed a **new invite after retry** and the guest played the protected media.
* The pinned library deliberately races a second WebTransport after 500 ms if the first is still opening. Immediate failure does not trigger it. Only the winner goes through MoQ setup and the loser closes (`page/call-session.ts:168–174`, `net/src/connection/connect.ts:24–32,482–509,530–541,772–802,865–879`). Disabling WebSocket does not disable this. Seven pinned tests matching `hedge|hedged` passed, including simultaneous opens. An extra handshake has a cost but is expected. The historical run lacks timings to prove its cause. Two constructions alone do not establish two page joins or two publishers.

## Browser evidence and startup cost

I built with `scripts/build-page.sh`, served build `7649413b154075b2e02a` on localhost and made exactly two short two-person relay calls. Playwright Core, headless Firefox 161.0.1 and Brave 159.0.8154.113 on this Mac, synthetic camera and microphone. Temporary driver changes only. No deployment or production page access.

1. Firefox sent `avc1.42E01E` in quality mode. Brave saw that catalog codec, changing canvas pixels and playing. I ran `trouble.mjs brave firefox start` with extra sampling after its assertions. The page bytes were unchanged. Video alone was starting. Waiting, one `Refused:start` warning and reconnecting at 10.574 s from guest Join, then 12 s held with zero paints. At release the track read again with trouble still shown. At 418 ms it said playing with one paint and trouble. At 752 ms it cleared with two. All 15 checks passed.
2. Brave owner to Firefox guest exercised the mute, invite, denied share and decoder-error cases above. The error was injected after normal reception. I did not repeat the author's no-output-from-start browser run.

In call one I reduced Brave's viewport to 200 px high with the canvas starting at y=333. The line changed to paused, paints held at 7 and input held at 70. After scrolling back I saw playing, 13 paints and 156 inputs. Paused correctly describes local playback. The pinned observer has a 20% prefetch margin and checks tab visibility (`watch/src/video/renderer.ts:79,122–155`, `page/video-player.ts:51–58`). A nearby offscreen tile can still play. The bridge can keep receiving remotely while the player pauses. Avoid promising zero network traffic.

Separately I reran `gate-compare.mjs brave firefox` locally. Brave had 0 differences in 28 measured answers, 11 extra encoders, 2,984 ms total, 2,733 ms on the first hardware High. Firefox had 8 differences, all High/Main refusals, 26 extra encoders and 4,405 ms. Baseline quality produced 10 chunks where native realtime errored with zero. Brave retained realtime.

The 28 questions are a matrix. An ordinary Brave selection stops at the first candidate Hang accepts, often **one** extra encoder (`publish/src/video/encoder.ts:950–986`). Connected precedes capture, audio starts in parallel and classification is detached (`call/session.ts:375–384,685–701`). The extra encode delays the catalog and first remote picture. The cold start might otherwise be paid by Hang itself. This comparison cannot measure added join-to-picture time. Acceptable for owner testing on this evidence. Measure cold and warm first pictures against an ungated control before optimizing. Reuse identical work within a selection, preserve Hang's order and Annex B checks, and avoid a browser-name bypass.

No physical devices, successful display capture, real background suspension, native-reader decode, poor network, long call or second machine tested. The native acceptance requirement remains open.

## Mutations on the merged reader tree

I changed scratch copies one edit at a time. The five Node suites for encode-probe, session, encoder-gate, ports and peer-view passed 140/140 unchanged. I repeated ten of these mutations from a fresh archive of `7c63afd5`, including the installed configure change and all three survivors. The results matched.

| Mutation | Result |
|---|---|
| Installed `super.configure(config)` | Caught, 1 failure in `page/encoder-gate.test.ts:106` |
| Return the input as normalized config, omit size from key, always reconnect | 2 failures each |
| Count encoder errors as unsupported, bypass Baseline preference, stop marking existing attempts shared, force visibility, count a clear as paint, clear after one paint in the comparison | 1 failure each |
| Empty flush becomes error, allow arbitrary reason | 3 failures each |
| Remove last-attempt cancellation | Hung at `call/encode-probe.test.ts:611`. Bounded rerun timed out there at 1.2 s |
| Remove session life check, remove early shared check, change exported paint threshold to 1 | All 140 passed for each. The first has the availability fence, the second still checks shared at line 589, and the third changes both implementation and test expectations. Assert literal one and two in the recovery test |

## P2 · Owner decisions and proposed text

The seven headings are useful. I would put these choices to the owner in plain language before accepting `specs/call-e2ee/spec.md:179–214`.

1. Test H.264 with up to three artificial pictures for camera and screen sharing. Starting video may take longer. A test that cannot run can leave the browser's answer in force.
2. Try low delay first on every browser. Try quality mode when the first setting is refused or fails to give a picture. This can add delay and change data use. Only H.264 is allowed. If one setting is inconclusive, a working alternative may still be used.
3. Prefer Baseline over a higher profile that releases pictures only when forced, **only if the comparison succeeds**. A short test cannot guarantee steady delay.
4. Say unsupported only when the browser explicitly refuses every attempted profile and hardware preference in both modes. If each mode is refused or errors and at least one errors, report an encoder error. Silence by itself establishes neither. Overlapping attempts can leave the cause unknown.
5. Approve the actual per-device wording, including waiting, stalled, paused, drawing failure, repeated trouble, unconfirmed recovery and both sender errors. Explain that offscreen recovery can use delivery alone. Include the muted-device behavior in the decision.
6. Reconnect retries joining until publishing starts, then replaces the connection. Keep mute choices and the same key. The button does not itself restart an already established publisher.
7. Separate the clocks. A single test gets up to 5 s, a group of tests 8 s and a diagnosis 15 s. The sender's independent 10 s begins with ready capture, enablement and demand. The reader's first start wait begins once a group is known. Its 10 s recovery wording is separate. Confirm visible recovery with two changed samples after delivery. Three seconds without progress means stalled.

The missing-output rule is preserved (`call/encode-probe.ts:413–443,485–507,574–592`, `call/codec-policy.ts:69–84`). Coverage relies on Hang always trying the software pass on exhaustion and trying hardware first where applicable. All observed questions must qualify. My mixed native-false realtime and quality-error case gave `encoder_error`. Empty flush can skip a candidate without diagnosing the browser. December 6 §1 names Hang's public error signal. Explicitly approve counting test errors too.

Revise the proposed paragraph before approval. Distinguish verified acceptance from handing an inconclusive question back to Hang, include mixed evidence, qualify the Baseline comparison, and keep the isolation and cancellation requirements open until met. Explain whether the 8 s applies to extra probes or the whole answer. Scope the two scenarios to an attributable attempt and split the no-error case out of the all-errors scenario. Correct proposal §§2.1–2.2 where they promise a chunk for every yes and skip quality after native realtime refusal. Browser decode supplements the native check.

## Suite and scope

I ran `bash clients/call-crypto/scripts/test.sh` with verified dependencies, the frozen MoQ workspace, Bun 1.4.4 for watch-pinned and a fresh matching build for each tree.

| Tree | Node 26.3.0 | Bun 1.3.14 |
|---|---:|---:|
| Initial origin/main `cefad055` | 363/363 | 528/528 |
| Updated origin/main `7c63afd5` in a scratch archive | 462/462 | 579/579 |

The additional 99 Node and 51 Bun tests are for pacing. Both builds had 17 assets. The source digest changed because the build hashes all call modules. The separate `scripts/typecheck-page.sh` passed with TypeScript 6.0.3 on `cefad055`.

Both runs returned **ALL OK**. Page parsers 171, R1 harness 47, probes 27, runner probes 19, page build 16, runner self and events 11 each, vectors 7, lowered budget and pinned watch 5 each, lifecycle 4 and both policy suites 2 each passed. Pinned watch logged `GainNode is not defined` despite passing. Strict tsc passed. Artifact staging, artifact acceptance and pinned dependency mutations did not run because the optional artifact and cache inputs were not supplied.
