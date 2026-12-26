# Subscription fix review of 66441396

**SEND BACK.** The START gate stops the join walk in the tested cases. A longer START delay can now silence audio for about a minute, and a delayed or lost first frame after silence still lets the reader issue thousands of FETCHes.

Package paths below are relative to `clients/call-crypto/`. Pin paths are relative to moq `4a6f522`. The proposal is `proposal-2026-12-26-subscription-fix.md`. Spike paths are under `spikes/complete/subscription-fix-hop/`. Run denotes my local measurements, read denotes source or committed evidence, and inferred denotes conclusions from them.

## Findings

### High — A late START can exhaust the audio retry budget

**Run.** Using the C4 in-memory fixture (`c4-backfill.pinned.test.ts:195–275`), I held only the first audio START after decoding it. I sent 151 complete one-frame audio groups starting at key 1,000, spaced 20 ms apart on both the manual clock and the host. I released START once all 151 headers had reached `runGroup`, waited 800 ms and sent one more group. The new reader made zero FETCHes but reported seven `Refused:cap` failures, spent six retries, entered `unavailable_retryable` and stopped at key 41,000. With the two old files the mark reached 3,021,000 with zero retries and 1,000 FETCHes. The exact last mark can vary with scheduling.

**Read and inferred.** The gate lets groups accumulate before the first read. The bridge then spawns a task per buffered group while earlier reads are still decrypting. Taking group 129 can fail the track. Reopening against the same cache repeats the failure until the first charge ages out after 60 seconds (`owned-reader.ts:25–26,213–225,243–250`, `bridge.ts:1047–1054,1118–1139`, `reader-policy.ts:47–54,693–705`). The pin defaults to 20 ms audio join points (`js/publish/src/audio/encoder.ts:124–125,759–768`). J2 holds only one group per track, so it misses this case. This contradicts the claim in proposal line 48 that every deliverable group is still read.

**Required change.** Pace the drain of buffered groups within the existing live-reader cap. Ensure cancellation and genuinely stuck groups still release or fail in bounded fashion. Add a delayed-START test with more than 128 complete audio groups that requires continued delivery of fresh audio, no cap retries and zero prefix FETCHes. Correct the playback claim until this passes.

### High — The media walk can still reach thousands of requests

**Run.** M1 gave five cancelled FETCHes. In a temporary copy of its fixture I let the resumed group header through and delayed only its first frame by making the first `tryDecode` miss and deferring `decodeMaybe` (`js/net/src/lite/subscriber.ts:2965–2983`, `js/net/src/lite/group.ts:196–201`). With the same manual clock and five gaps, 100 ms of host delay gave 395 FETCHes and 500 ms gave 2,195. All stayed inside the previous window and the resumed frame delivered. Using L1's stream reset on the resumed group instead gave 2,217 FETCHes after 500 ms and 2,220 by recovery on the next good group (`c4-backfill.pinned.test.ts:56–65,214–218,585–618`). These counts measure the mock transport, not production rates.

**Read and inferred.** The bridge requests another group while authentication is pending. The pin can ask successive keys in each gap until the floor advances. One outstanding request per gap places no limit of 16 on the total. Five gaps of 19,999 interior keys leave 99,995 possible keys in this example (`bridge.ts:1048–1051,1060–1083`, `js/net/src/lite/subscriber.ts:2051–2064,2093–2104`). M1's 80 is a scheduling allowance for one fixture. Even five exceeds the separate r2 ceiling of two (`proposal-2026-12-26-c4-rekey-r2.md:515–523`).

**Required change.** Keep the decision in proposal line 112 to reject the unauthenticated shortcut. A forged high header could otherwise exclude still-admissible late groups below the mark. Bound fill work independently of how fast the first frame authenticates, preserving live in-window delivery. Add delayed and reset first-frame regressions with a controlled number of completed refusals before recovery. Count requests at the reader as well as the publisher. Revise the claims at proposal lines 40–44 and 57–68 to distinguish the measured case from a guaranteed ceiling. Leave r2's ceiling open until met or explicitly reconsidered.

### Medium — R1 cannot detect removal of the saved floor

**Run and read.** I disabled only the pre-read floor call in a temporary R1 harness. It recorded the ignored video floor of 5,880,000 and still passed with zero FETCHes and all five frames. With both files reverted R1 failed at the early mark assertion, before the FETCH assertion (`c4-backfill.pinned.test.ts:654–674`). START alone protects this fixture's prefix.

**Required change.** Assert that the replacement reader applies the saved mark minus its window before the first raw receive (`bridge.ts:1032–1036`). Exercise an older cached group below that floor and retain the equal-group continuation and duplicate checks. The test should fail when only the saved-floor call is removed.

### Low — The browser timing counter cannot establish exact START order

**Read.** The spike compares rounded times at entry to `runGroup` and resolution of `start()` (`hop.ts:19–20,131–153,231–235`). Entry can precede TRACK_INFO and group registration (`js/net/src/lite/subscriber.ts:2899–2903,2965–2969`). In `results/natural-brave-after.jsonl:6` video entered at 73 ms, before `start()` was even called at 74 ms. Ties count as false. The held runs also sleep 40 ms after each arrival threshold (`hop.ts:208–218`).

**Required change.** Describe 8/10 Brave and 0/10 Firefox as observed ordering of those callbacks. Qualify “Firefox never raced” and document the two 40 ms waits (`README.md:30–31`, proposal lines 72–86). The FETCH totals stand.

## Correctness and safety

**Read.** On lite-06 the pin accepts TRACK_INFO and registers the pending start synchronously. The new first receive awaits info and then start. The source returns pending before probing fills. Once START is processed, the pin bounds fills at the declared start (`owned-reader.ts:208–225`, `js/net/src/lite/subscriber.ts:1597–1610,1658–1660,2498–2510`, `js/net/src/track.ts:2402–2408,3892–3905,4201–4208`). That start may precede the first arriving group. The local range also withdraws obsolete fills without changing the wire subscription (`js/net/src/track.ts:3444–3456,4329–4346`). This explains Q1 and L1 once the authenticated mark has passed the gap.

**Read and inferred.** Only a successful open, a current C1 delivery and a mirror write advance the new floor, or a replacement inherits that authenticated mark. The group and index are bound to the open. Relay timestamps and TRACK_INFO do not set the window (`js/e2ee/src/group.ts:157–183`, `owned-reader.ts:299–322`, `bridge.ts:896,1034–1045,1057–1083`, `manifest.ts:227–235`). A relay can withhold or reorder groups. A key holder can send a valid high group and move C1's mark as before. Neither gains a way through this filter to admit a replay or exclude a group C1 would still accept at the same mark. The backlog failure above occurs before C1.

**Read and run.** Bigint subtraction cannot wrap. Initial nonpositive floors and smaller late updates do nothing. The lower bound is inclusive, including the mark itself for zero-window tracks. A greater accepted epoch clears old trackers and closes the old session. C1 still checks duplicate indices and dense-start evictions inside the window (`owned-reader.ts:163–164,192–196`, `js/net/src/internal.ts:67–80`, `reader-policy.ts:90–123,222–224,622–629`, `bridge.ts:795–804`). I held two video groups before the pin received them. After marking 6,000,000, the mirror delivered 5,880,000 and omitted 5,879,999, with no refusal event or FETCH. The boundary, invalid identity, eviction and forged-high tests also passed (`reader-policy.test.ts:509–515,564–581`, `c5-tamper.pinned.test.ts:198–216`).

## Liveness and events

**Read and inferred.** Waiting for START is reasonable for a conforming lite-06 relay. The Rust publisher buffers it before serving the first group and can legitimately wait for a servable group (`rs/moq-net/src/lite/publisher.rs:5569–5608,5650–5653`). If a relay sends groups but withholds START forever, accepted media waits indefinitely. The setup deadline does not bound the response loop. The initial manifest probe has its own 1,500 ms deadline and backoff (`js/net/src/lite/subscriber.ts:1364–1367,1462–1483`, `bridge.ts:697–704,720–745`, `reader-policy.ts:385–393`). An accepted instance can still say “Playing.” The page displays video frame counts and has no per-track START alarm (`reader-policy.ts:286–295`, `page/ports.ts:228–251,282–290`, `page/app.ts:242–256`, `page/copy.ts:26`).

**Run and read.** With media START held, I observed ready status, no audio mark and zero FETCHes. Cancelling then releasing START, retiring the publisher while waiting, and timing out a held manifest all left zero bridge tasks after close. Late release produced no new reports. Rejecting the first audio START decode caused one track failure and successful resubscription. I saw no unhandled rejection. The pin wakes on START or close and aborts on stream failure. The wrapper checks cancellation, otherwise the protected read reports the end. Task handlers observe rejections (`js/net/src/track.ts:4201–4208,4362–4382,4532–4536,4732–4742`, `js/net/src/lite/subscriber.ts:1512–1520`, `owned-reader.ts:213–229,256–265`, `bridge.ts:132–149,1190–1226`).

**Read.** Filtering removes some diagnostic events and can avoid opening empty mirror groups. Already handed-out groups still reach C1, and manifest handling is unchanged (`bridge.ts:840–847,1071–1084`). Page reports refresh facts on any event, but only metadata differences latch. Fewer callbacks do not change the policy facts (`page/ports.ts:246–251`, `call/session.ts:493,559–567`). The browser stores events, omits refusals from logs and reconnect summaries, and may list fewer event kinds. Retirement uses a fresh offset and matches the epoch. No pass condition requires a refusal (`browser/main.ts:163–174`, `browser/drive.mjs:173–201,206–233`, `browser/events.mjs:1–4`).

**Read and run.** The ordering tests inject held or replaced groups after the underlying raw receive, so their refusal assertions still execute. Manifest checks still apply (`c5-order.pinned.test.ts:91–125,316–318,366–370,414–416,447,484–486,531,562–563`). Tamper tests check absence or filter diagnostics, mirror probes log refusals, and other assertions concern timestamps or duplicates (`c5-tamper.pinned.test.ts:216,241`, `c5/mirror-late-bridge.probe.test.ts:157–168,210–211`, `c2-errors.pinned.test.ts:118`, `bridge.pinned.test.ts:211`, `c4-backfill.pinned.test.ts:674`). Policy tests inspect return values directly. The spike records up to 20 refusals for diagnostics (`hop.ts:229–245`, `summarize.py:33–38`). All applicable package tests passed.

## Measurements and limits

**Run.** I ran the seven C4 product cases individually under Bun in a temporary copy with only `owned-reader.ts` and `bridge.ts` restored from `83ee570b`. The shipped column comes from the full package run. Counts are publisher `runFetch` calls. An active walk failed the ten-second settling watchdog, so those counts are lower bounds (`c4-backfill.pinned.test.ts:74–81,124–132`).

| Case and C4 lines | Shipped | Both files reverted |
| --- | --- | --- |
| J2 late join, 316–332 | 0 | It was still walking at 37,453. |
| G1 START first, 391–410 | 0 | It passed with 0. |
| G1 START late, 391–410 | 0 | It was still walking at 40,589. |
| R1 resubscription, 634–677 | 0 and all five frames | The mark advanced to index 1 while held. |
| Q1 quiet catalog, 482–512 | 0 | It failed with 999. |
| L1 sustained feed with loss, 527–557 | 0 | It was still walking at 28,364. |
| M1 immediate audio resumption, 585–619 | 5 | It was still walking at 37,920. |

**Run.** The local cache lacked `uuid@14.0.3`. I copied `clients/call-crypto/node_modules` from the read-only source `/Users/dukejones/work/IdentiKey/mjolnir` and verified all 1,379 files against the lock. With Node 26.3.0 and Bun 1.3.14, `scripts/test.sh` returned `ALL OK` (`scripts/test.sh:77–138`). In order, pinned-deps and manifest passed, then runner-self 11, events 11, r1-harness 47, lifecycle 4, runner-probes 19, node 294, page-policy 2, header-policy 2, bun 413 including all 34 C4 tests and B05 on its first run, probes 27, lowered-budget 5, page-build 1 with 15 skipped, and vectors 7. The runner lacked inputs for page-parsers, watch-pinned, artifact-stage, artifact-acceptance and pinned-deps-mutants. Strict tsc 6.0.3 passed.

**Read and run.** The product diff is focused at 43 insertions and three deletions in two files. The subscription stays unchanged (`bridge.ts:59,1025`). The 20 spike files total 167,290 bytes. I found no private keys, tokens or personal machine paths in the results. The repeated-byte fixture secret and standard macOS Brave path are appropriate for this local spike (`hop.ts:32`, `drive.mjs:32–35,74–88,124–127`). Running `summarize.py` with the results directory reproduced the committed summary byte for byte. All 62 rows parsed. The ten natural Brave joins went from 19,665 FETCHes to zero. Both browsers also recorded zero after the fix with START held (`results/summary.md:8–37,53–70,86–103`).

**Unverified.** I did not rerun a browser or relay, inject real network faults, measure real media playback or rebuild and accept the page artifact. The committed quiet relay runs did not reproduce the original quiet burst. Aggregate logs cannot establish upstream START order or attribute individual relay misses (`proposal-2026-12-26-subscription-fix.md:87–92,108,113`, `spikes/complete/c4-sm-prep.md:54–76`).
