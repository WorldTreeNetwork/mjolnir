# Subscription repair review of 6fc6572a and 887620c9

**ACCEPT WITH CHANGES.** The original backlog and short resumption failures are fixed. A consistently slow START can still leave a valid participant silent indefinitely. The loss ceiling remains open.

**Owner-only test deployment — YES** for a fresh build of the repaired sources in a monitored test. Stop the test on a sustained FETCH walk or repeated START failures. The artifact recorded in `logs/artifacts/f7f1e7c9cdaccb98af73.md:3–7,12–19` predates the repair.

Paths are relative to `clients/call-crypto/`, the pin's `js/` at `4a6f522`, or `openspec/changes/add-call-e2ee/`. “Proposal” means `proposal-2026-12-26-subscription-fix.md`. “C4” means `c4-backfill.pinned.test.ts`. **Read** identifies source or committed evidence. **Run** identifies local measurements. **Inferred** identifies conclusions from them.

## Findings

### Medium — The START deadline can repeatedly cancel a valid response

**Run.** I let the manifest through and delayed each decoded catalog and video START by 10.1 seconds on the manual clock, with fresh video on the wire each round (C4:120–133,316–326,1154–1192). By 40.1 seconds all eight answers had been released. Video had four failures, no mark and zero FETCHes. With the same delay and only the deadline changed to 12 seconds in a temporary copy, video reached 45,000,000 with zero failures. A 9.9 second delay also worked on the shipped code.

**Read and inferred.** The timer closes the current subscription, discarding its buffered groups and its chance to use that answer. Each replacement faces the same cutoff (`bridge.ts:1060–1075,1197–1227`, `owned-reader.ts:239–248,282–291`). One slow answer can cost a restart. Persistent delay can prevent all playback even when every answer arrives. This affects a waiting subscription, including recovery of a previously playing track. It cannot interrupt an already started reader. The page can still say “Playing” because readiness follows instance acceptance (`reader-policy.ts:286–295`, `page/ports.ts:228–251`, `page/app.ts:242–247`, `page/copy.ts:26`).

**Required change.** Keep the START gate. Give consecutive timed-out attempts progressively longer waits, reset on success and test repeated finite delay alongside permanent withholding. Document the remaining cutoff and expose a waiting or failed track before wider use. T1 currently releases all outstanding answers together.

### Medium — The loss bound assumes a timely timer and one all-refused gap

**Run.** M4 gave zero FETCHes at 29 seconds and 1,999 at both ends by 71 seconds. Changing the spacing from 2 to 4 ms gave 3,999. With the original 2 ms spacing and bridge timers suppressed, 500 ms of host time after the jump gave 2,858 sent and 2,857 served, including 2,381 below the mark. With timers enabled, losing the first group after 40 seconds of silence and staying silent again gave 2,875 requests in 500 ms, starting at 45,079,999 above mark 5,080,000. That gap has 39,999,999 interior keys (C4:110–119,316–326,852–897). These are mock transport counts.

**Read and inferred.** The known failure is real. Failed successors do not age the gap. Once grace expires, the reader can walk a key per response per gap (`net/src/track.ts:2354–2359,2875–2883,2913–2924,3737–3753`, `net/src/lite/subscriber.ts:2051–2065,2085–2105`). No next group means no bridge loop check during the silence. Proposal line 262 recognizes this timer dependency, but lines 97–103 give an unconditional maximum. Even the pin's once-per-key explanation needs qualification because it can ask again after a successful refill is evicted (`net/src/track.ts:3754–3765`). The earlier review's general work bound remains unresolved. The r2 loss ceiling is two (`proposal-2026-12-26-c4-rekey-r2.md:519–520`).

**Required change.** Scope the table to timely timers and the single all-refused gap. Add a throttled M4 case counting both ends. Before wider deployment, implement proposal option 3, an opt-in subscription without fills, and verify live reordered groups, cached starts, continuation and both relay hops. Keep the authenticated floor. Suppressing speculative requests requires no trust in a header. It does give up recovery by successful fills. Option 1 can falsely declare real adjacent groups missing. Option 2 changes staleness for legitimate late groups and leaves other walks possible (proposal:285–293). A JavaScript option alone cannot constrain the Rust relay's own requests.

### Low — The playback and quiet claims exceed what the reader guarantees

**Run and read.** S3 ended all 128 stuck reads after the 30.5 second jump. A mirror observer saw only 7,600,000 of the three complete groups waiting behind them, then fresh 7,620,000. The other two expired. S2 closed with zero tasks left. One stuck reader leaves 127 slots. At capacity the single loop waits for any release or close. The group tasks run independently and close in `finally` (`bridge.ts:1086–1099,1184–1187,1262–1268`, `owned-reader.ts:208–210,282–303,363–369`, C4:1045–1101). The pin arms expiry for held reads with a qualifying successor and skips stale buffered groups (`net/src/track.ts:2838–2845,2902–2924,2977–3001,3042–3049,4505–4517`).

**Inferred.** I found no circular wait for these stalled streams. The newest unfinished group can remain open alone. The bridge has no independent timeout if all releases stop. Thirty seconds assumes this publisher's age, a surviving successor and advancing clocks. S1 establishes complete delivery at the mirror for its backlog.

**Run and read.** In W1 a group 30 ms behind the mark reached the mirror after 9,990 ms of quiet and was filtered at 10,010 ms. Suppressing timers at 10,010 ms let it through because the pending receive hands out the group before the loop tightens the range (`bridge.ts:1053–1059,1091–1098,1111–1115`, C4:1105–1150). After 40 seconds quiet with timers suppressed, I delivered resumed audio 45,100,000 before 45,080,000. Both reached the mirror with zero FETCHes. Ordinary unmute with advancing keys stays above the old mark. The intentional loss affects unread older content still within C1's window, including a listener catching up after a pause. Audibility was not tested.

**Required change.** Qualify “every group plays” and the ten-second exclusion in proposal lines 92,115–121. Distinguish the floor taking effect from a hard arrival deadline. Record S3's expired backlog and add the delayed-timer W1 case.

### Low — Six replacements can be in use without a blocked retry

**Run and read.** With START never released after the manifest and fresh groups each interval, video had eight `Refused:start` failures in eight 10 second steps, eight resubscribe decisions, no mark and zero FETCHes. Close settled. T1 checks no failure at 9.8 seconds, failures by 10.2, untimed empty audio and recovery, but its single 60 second jump skips the sequence (C4:1167–1191). The budget **fills** at six. Exactly spaced starts alone do not block the seventh because charges at the left endpoint expire. Charges apply at replacement start, on the same name across failure causes (`reader-policy.ts:47–54,64,684–704,734–749`). In a policy run using `reader-policy.test.ts:12–48`, failures at 1 and 2 seconds then 12, 22, 32, 42 and 52 seconds produced six grants then `unavailable_retryable` until 61 seconds.

**Required change.** Correct “never fill” in proposal line 80 and test mixed failures. An interval of at least ten seconds between charges prevents these timeouts alone from blocking the next start.

## Earlier review and verification

**Run.** I held only audio START for 151 groups starting at 1,000 with 20 ms steps on the manual clock and 20 ms host waits. After all headers arrived, I released START, waited 800 ms and sent fresh audio. All 152 reached the mirror, ending at 3,021,000 with zero failures and zero FETCHes at either end (C4:989–1032). The unpaced S1 control had seven cap failures and stopped at 5,000,000 of 7,980,000 (C4:1034–1042). P10b exercised release and close (`owned-reader.pinned.test.ts:289–313`). After the 40 second quiet period, 100 and 500 ms first-frame delays and a reset followed by recovery after 500 ms each gave zero sent and served during the hold and in total. Recovery delivered. M2 and my M3 variant also passed with bridge timers suppressed (C4:691–716,759–798,817–834).

### Authentication, mutations and browser evidence

**Read.** No unauthenticated key sets the bridge floor. The clock can raise it without a new frame, only to an authenticated mark. The open uses group and index, the current handle checks replay and ordering, and successful delivery updates the clock and ordinary floor. The saved floor is inclusive and monotonic per reader (`e2ee/src/group.ts:157–183`, `owned-reader.ts:218–222,332–355`, `bridge.ts:1050–1052,1111–1115,1130–1155`, `manifest.ts:227–235`). The C1 duplicate, eviction and ordering code is unchanged (`reader-policy.ts:89–124,222–225`).

**Run.** All six independent line deletions detected the intended regression. Removing `bridge.ts:1091` failed S1, S2 and S3. Removing line 1059 failed M4 at 42,276 FETCHes and still walking. Removing line 1097 failed throttled M2 at 2,545 total while ordinary M2 passed. Removing line 1052 failed R1 because receive preceded the expected 5,880,000 floor. Skipping that assertion separately exposed the cached-group failure too, despite zero FETCHes and five correct frames (C4:949–973). Removing line 1070 failed T1. Removing line 1150 failed W1. These tests protect the mechanisms, with the timing limits above.

**Read.** The earlier browser reporting issue is resolved. Proposal lines 207–209 and `spikes/complete/subscription-fix-hop/README.md:30–31` qualify Brave 8/10 and Firefox 0/10 as rounded callback order and document both 40 ms waits. The six-second repair runs did not exercise these deadlines or saturation (proposal:214–226).

### Package run and limits

**Run.** The Bun cache lacked `uuid@14.0.3`. I copied the specified main checkout's dependencies and verified all 1,379 files against the lock. With Node 26.3.0 and Bun 1.3.14, `scripts/test.sh:77–138` returned `ALL OK`. Pinned-deps and manifest passed (34 files, 18 steps). In order, runner-self passed 11, events 11, r1-harness 47, lifecycle 4, runner-probes 19, node 294, page-policy 2, header-policy 2, bun 428, probes 27, lowered-budget 5, page-build 1 with 15 skipped, and vectors 7. Strict TypeScript 6.0.3 passed. B05 and the pin-only P4 (C4:1304–1326) passed first try.

**Unverified.** No built page was present. The runner lacked configured inputs for page-parsers, watch-pinned, artifact-stage, artifact-acceptance and pinned-deps-mutants. I did not rebuild or accept an artifact, run browsers or a relay, test real network loss or browser throttling, or measure audible playback. The bridge tests use text frames and an in-memory transport (C4:260–301).
