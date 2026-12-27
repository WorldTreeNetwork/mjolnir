# SEND BACK

**May the owner build and deploy this tree for testing? No.** The false “off” report in `mjolnir-hqdn.9` is fixed. The new wait queue can keep every later call reachable after Leave, including its credential callbacks, even when those calls never asked for any device. Clear those references before deploying. I saw no unwanted publication or transfer of a track between calls.

I reviewed `602440e6` against `c5bf74ed`, including proposal §11, and ran independent checks against local builds of both. This is a re-check of device state across calls. Paths below are relative to `clients/call-crypto` unless stated otherwise.

## P1 · Before owner testing · One unanswered request retains later calls after Leave · mjolnir-hqdn.11

**Where it happens.** `call/media-state.ts:265,280–285,298–300` stores promise resolvers in the document's `#answers` arrays until the last browser answer for that kind. At construction, `call/session.ts:316–327` subscribes for all three kinds. The reaction at line 319 captures the session. A queued start at lines 413–421 also waits on that promise. Leave closes the root and removes the watcher (999–1012), but neither path detaches from the answer queue. The assertion at `call/session.test.ts:2394–2396` counts watchers alone.

**Reproduction.** Hold one screen request, Leave, then use the home view to join and leave four more times. In those four calls I switched camera and microphone off in the Join turn, refused the dial at the WebTransport constructor, and never pressed Share. This isolates calls with no pending media or working transport of their own. In headless Brave I kept only weak references to each later camera button and requested garbage collection three times per observation. A failed Join before the pending share left zero surviving buttons on both builds.

| Detached buttons still reachable | While the old picker was pending | After refusing it |
|---|---:|---:|
| `c5bf74ed` | 0/4 | 0/4 |
| `602440e6` | 4/4 | 0/4 |

I also ran the real core under Node with `--expose-gc`, the session test's fake ports and a marker captured by each mock token callback. Twenty joined and closed sessions with both devices off left zero sessions and markers reachable in the control. With one outstanding screen request in `PAGE_DEVICES`, **20/20 sessions and 20/20 markers survived** five collection turns with zero watchers. After the refusal both counts fell to zero.

**Why this blocks.** The later calls have no browser operation requiring them to survive. The page itself is keeping a reference to each one. The core's token callback and factories close over the parameters containing the admission and call key (`page/call-session.ts:114–126,167–188,205–209`). This conflicts with the Leave requirement to discard obsolete application references in the change's `specs/call-e2ee/spec.md:108`. I found no evidence of credential disclosure. Browser weak references to imported handles survived even in the control, so that measurement cannot attribute key lifetime to this change. An initial run with successful transports also retained control buttons and was inconclusive. The refused-dial comparison and the isolated core probe distinguish the new retention.

**What would settle it.** Give waiting sessions a way to unsubscribe on Leave and abandoned attempts a way to finish on cancellation. Detach the constructor reaction too, including for a share never started. Keep counting the original browser request until its own answer and keep disposal with its original owner. Test that the page retains no closed waiters after repeated joins with the original request still pending. Then release it and verify only the current wanted attempt can ask. Repeat the failed-dial comparison.

## P2 · Test gap · Repeated off/on while waiting · mjolnir-hqdn.12

`call/session.test.ts:2378–2441` answers after switching off, and separately cycles the camera against a request that never settles. Neither answers after cycling back on. In a temporary copy I weakened `call/session.ts:418` to return only if `life.closed && (this.#root.closed || !this.#want[kind])`. All 305 tests in the seven suites still passed.

I left the first call with requests pending, joined again, started sharing and cycled the waiting device off/on three times before releasing the old requests. In separate camera, microphone and screen trials the mutation made **four** new requests for the cycled device. The reviewed tree made **one** each time. Add that sequence with a grant and a refusal, checking one request and only the newest attempt encoding. Ending off or leaving must yield zero requests. This is a missing regression test. The current lifetime check worked.

## Device verdict and waiting behavior

- **Off and live.** I found no further settled false “off” or false “live” in scope. The session reads the shared counts at creation and on changes, with queued starts included (`call/session.ts:316–334,373–397`). The page paints the initial phases and subsequent events (`page/app.ts:275–304,373–386`). Live means an enabled local encoder catalog entry. Withdrawal, replacement and mute clear it (`page/ports.ts:459–466`, `call/session.ts:862–869,910–923,953–993`). This does not establish peer reception. I did not observe the relay's catalog.
- **Choice and track ownership.** Initial and retried joins read current intent. A transport Reconnect starts no devices (`call/session.ts:451–453,563–566,586–605`). A fresh Join resets camera and mic to on as disclosed on the Join screen, with screen off. Mute does not persist across Leave. Switching off in the new call prevented new requests. The browser can still return a track requested before mute. The original lifetime stops it before reporting release (`call/session.ts:427–444`, `call/lifetime.ts:42–66`). The two repair-3 release-order gaps are covered at `call/session.test.ts:2515–2564`. Both corresponding mutations failed.
- **Waiting.** I found no other permanent device wait introduced by this queue once all earlier requests of that kind settle. Only real requests enter the shared count. Queued attempts cannot keep one another waiting. A never-answered request can leave the media part of Join pending indefinitely. Later calls cannot restart that device by clicking Retry, cycling it or reconnecting. Other devices, Reconnect and Leave remain usable. “Starting” and “switching off” or “stopping” accurately describe the pending work. They promise neither a visible prompt nor a completion time. If the browser offers no way to answer, a new document clears the wait. A delayed share may lose user activation and need another press after refusal. The per-device wait is acceptable for owner testing once the retention above is fixed.

## Independent checks

I built and verified 17 assets per build with `bash scripts/build-page.sh` and MoQ `4a6f522`. The base was `ba38e312c76910872938` and the candidate `d9a0d6ee249130a3405c`. I served the builds locally and used Playwright Core, synthetic media, relay admission and the production relay only. No deployment or restart.

**Native Firefox wait.** In headless Firefox 161.0.1 I used fake sources with `media.navigator.permission.fake=true` and `media.navigator.permission.disabled=false`. I counted entry and settlement around native getUserMedia with no delay gate. After Leave and the second Join with both switched off, one request per device remained unanswered for 60 samples at 50 ms intervals. On the base, zero samples showed both lines and buttons switching off and both read off at the end. On the candidate all 60 showed switching off. On a third Join left on, followed by Reconnect, the candidate showed starting with one request per kind in total. The base had two per kind. Leave still worked.

**Controlled answers on the candidate.** I ran `device-state.mjs` with each engine as guest and the other as owner. All 78 checks passed. Across 1,095 in-call samples I counted zero line/button phase mismatches and the driver found zero off-while-pending-or-held violations for the exercised devices.

| Guest | Case | Samples across both calls | Time to home after first Leave | Result |
|---|---|---:|---:|---|
| Firefox | rejoin-off | 354 | 38 ms | 22/22 |
| Brave 159.0.8154.113 | rejoin-off | 393 | 40 ms | 22/22 |
| Firefox | rejoin-on | 158 | 48 ms | 17/17 |
| Brave | rejoin-on | 190 | 41 ms | 17/17 |

With devices switched off, each changed only on its own answer. All three late tracks ended, with zero audio frames, audible windows, video frames or pictures at the owner during the eight-second quiet check. Both devices arrived after explicit enable. Left on, each was requested twice over two calls, at most once concurrently. The first tracks ended and the replacements arrived.

**Retry and normal calls.** `mute-retry.mjs` with both off for eight seconds passed for Firefox sending after a failed dial and Brave sending during a pending dial and after a working call reconnected. No new requests, live tracks or peer media during the muted checks. Both returned after enable. One `drive.mjs firefox brave` call with a 15-second observation exercised both directions. Both mutes went silent, sound returned in 211 and 1,033 ms, both cameras went from playing to off and back, and both pages reached left.

**Core and mutation checks.** A seeded fake-port run exercised 350 sessions, 597 reconnects, delayed grants, denials, capture ends, catalog changes, Retry video and toggles. I checked 26,292 device states against outstanding requests, unstopped tracks and active catalog callbacks. All 1,208 granted tracks stopped exactly once. Of 1,580 requests, 372 were refused.

On an archive of the candidate, the two call suites passed 199/199 unmodified. Nine isolated changes each failed assertions, with no cancellations. The tenth survived as described in P2. I rechecked that survivor and the control against all seven suites after restoring the top-level source fixtures missing from my first archive.

| Change | Failing tests |
|---|---:|
| Use fresh counts when the page supplies none | 1 |
| Wake with one earlier request still outstanding | 2 |
| Clear every hold on one stop | 2 |
| Report release before stopping | 2 |
| Let cancelled waits acquire | 1 |
| Skip waiting entirely | 5 |
| Initialize screen off despite an earlier request | 1 |
| Drop a stale refusal without accounting for it | 5 |
| Ignore queued starts in phase calculation | 2 |

**Suite and limits.** `TEST_PORT=19854 scripts/test.sh` returned ALL OK, including Node 579/579, Bun 717/717, page build 16/16, page parsers 171/171 and strict TypeScript. Separate `scripts/typecheck-page.sh` passed. The pinned watch step passed 5/5 while logging `GainNode is not defined`. I started the suite with about 74% CPU idle and kept my browser drivers and mutations separate. Other work briefly saturated the machine during the run. Optional artifact staging, artifact acceptance and pinned dependency mutants lacked inputs.

I did not repeat the full earlier review, the author's mutation collection, the other four single-session driver modes, Firefox sender recovery trials after an established call, or the reverse owner order for the normal call. No physical hardware, interactive permission grant, real picker grant, competing publisher or production page was tested. The screen grants used canvas video. The results cover observed samples and controlled interleavings, not every possible browser schedule.
