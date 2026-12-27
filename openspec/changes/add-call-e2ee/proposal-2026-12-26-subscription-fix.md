# Subscription fix: no backward FETCH walk from the call page's reader

Date: 2026-12-26. Bead `mjolnir-rurh.9.2`. Status: implemented in `clients/call-crypto`, repaired after review, re-reviewed (ACCEPT WITH CHANGES), and changed again as that review asked: §9. Where §9 corrects a sentence of §2 to §8, the sentence is corrected in place and says so.

| Step | Commit | What |
|---|---|---|
| First version | `66441396` | §2.1 and §2.2 |
| Review, SEND BACK | `f975da28` | [`reviews/2026-12-26-subscription-fix-review.md`](reviews/2026-12-26-subscription-fix-review.md) |
| Repair | `6fc6572a` | §2.3, §2.4, §2.5, the tests of §5.1 and this text |
| Review of the repair, ACCEPT WITH CHANGES | `f11d33da` | [`reviews/2026-12-26-subscription-fix-repair-review.md`](reviews/2026-12-26-subscription-fix-repair-review.md) |
| The changes that review asks for | the commits named in §9.8 | §9: START wait that backs off, loss rule, rules checked on manifest groups, `DecryptBridge.tracks`, corrected claims |
| A separate fault, bead `mjolnir-a8tt` | the commit named in §10.3 | §10: a retry owed when the instance ends |

Measured background: [`c4-s0-backfill-finding.md`](spikes/complete/c4-s0-backfill-finding.md) and [`c4-sm-prep.md`](spikes/complete/c4-sm-prep.md).

Words used below:

- **The pin** is the moq library at `4a6f522483168ace392718d68b58a402533c897d`. `track.ts`, `cache.ts` and `lite/subscriber.ts` are its files under `js/net/src/`. `clients/call-crypto/node_modules/@moq/net/src/` holds the same bytes.
- **`cc/`** is `clients/call-crypto/`. The tests are in `cc/c4-backfill.pinned.test.ts` unless another file is named.
- **The mark** of a track is the newest group and frame index that passed authentication and the C1 order check (`cc/reader-policy.ts`, `GroupTracker`).
- **The window** is the C1 reorder window (`windowFor`, `cc/manifest.ts`): 0 for the catalog, 120 ms of group keys for media. C1 refuses a frame of a group below `mark − window` as `too_old`.
- **A gap** is a run of group keys between two groups the reader received. Media keys are capture times in microseconds, so two audio groups 20 ms apart have 19 999 keys between them and no group at any of them.

## 1. The fault

The page subscribes to every protected track with the oldest start and a 60 s delay budget (`SUB`, `cc/bridge.ts:59`). On moq-lite-06 the pin's reader fills a gap with one FETCH per key. Every one of those FETCHes is refused, and the relay forwards each one to the publisher.

### 1.1 When the pin asks

Read from the pin. Every later claim rests on these four rules.

1. **It asks on a receive that finds nothing buffered** (`track.ts:4536`), and when `start()` is called. A receive that hands out a buffered group asks nothing.
2. **It asks for a gap that the subscription reads, that the live feed no longer owes, and that is not stale.**
   - *Reads:* inside the subscription's ranges and its local `withRange` filter (`#wants`, `track.ts:3493`), and on lite-06 not below the start that `SUBSCRIBE_START` names (`#fillFloor`, `track.ts:2402`). Before START is processed there is no such start.
   - *Owed:* the live feed owes a gap for a grace after the gap opened (`#landing`, `track.ts:1511` to `1535`). The grace is the smaller of the subscription's delay budget and the track's max age (`#grace`, `track.ts:2354`). Here that is min(60 s, 30 s) = **30 s**.
   - *Stale:* a gap is stale once the next group above it arrived a full budget ago, again 30 s (`#staleAt`, `track.ts:2913`; called from `#askMiss`, `track.ts:3740`). A group that failed does not count as the next group (`#after`, `track.ts:2880`).
3. **Normally a gap stops being owed and becomes stale at the same instant,** 30 s after the group above it arrived, so it is never asked. It is asked only when those two times come apart:
   - there is no START, so there is no floor (situation A below);
   - the group above the gap was dropped from the pin's cache, which happens after 30 s without a read or write (`cache.ts:18`), and a new group then arrives and is the next group above the old gap (B);
   - the group above the gap failed in transit, so the next group is a later one or none (C).
4. **Once asked, a gap is walked.** The pin sends one FETCH, and after each refusal the next key, for as long as the reader still reads the gap (`#serveFill`, `lite/subscriber.ts:2086` to `2105`). One request is out per gap. Nothing in the pin limits how many keys of a gap it tries.

### 1.2 The three situations

| | Situation | Measured before `66441396` |
|---|---|---|
| A | **Join.** The first group is handled before `SUBSCRIBE_START`. They travel on separate QUIC streams, so the order is not fixed. | Catalog 5000 FETCHes (to key 0). Video and audio over 7000 each, cut off by the test. Over the relay: see §5.4. |
| B | **Quiet track.** A track says nothing for more than 30 s and then speaks. | Catalog 999 FETCHes for a gap of 999 keys. |
| C | **Lost group.** One group fails in transit while the feed goes on. | Catalog 3998 FETCHes. Video over 4500, cut off by the test. |

A happens on a new subscription of any kind: a join, a new key generation, and a resubscription after a failure.

## 2. The change

Five changes in the reader, all in our bridge (`cc/owned-reader.ts`, `cc/bridge.ts`). The pin is not patched. The subscription sent to the relay is unchanged (oldest start, 60 s). Nothing new is sent on the wire.

**2.1 START gate** (`OwnedTrack.recvGroup`). The first receive on a subscription waits for `raw.info()` and then `raw.start()`. `start()` is the pin's public promise that resolves once `SUBSCRIBE_START` has been processed, or the track has closed (`track.ts:4201`). No read happens before that, so the pin never computes fills without the floor.

- `info()` must come first. `start()` resolves at once on a subscription that is not registered yet. The pin resolves `info()` and registers the subscription in the same synchronous step (`lite/subscriber.ts:1597` to `1610`), so after `info()` the next `start()` is the real one.
- A track with no wire subscription (a local one) resolves both at once.
- If the track closes while waiting, the read that follows reports how it ended, as before.

**2.2 Authenticated read floor** (`OwnedTrack.floor`, called from `DecryptBridge`). After each frame that passed authentication and the C1 order check, the bridge sets the lowest group the subscription reads to `frame.group − window`. On a resubscription that keeps its mark, the same floor is set from the mark before the first read. `floor` calls the pin's `withRange` (`track.ts:4342`), which is a local read filter: nothing is sent, and the pin withdraws fills for keys that are no longer read. The floor is never lowered.

- C1 already refuses every frame of a group below `mark − window` as `too_old`. The floor stops the transport from reading exactly those groups.
- The floor is applied to the catalog and media tracks. The manifest track showed no FETCH in any scenario and is left alone, apart from the gate.

**2.3 Room under the reader cap** (`OwnedTrack.room`; the loop of `DecryptBridge.#runTrack`). *Review finding 1.* The bridge reads each group in its own task, and `OwnedTrack` refuses a receive while 128 group readers are live (`GROUP_READERS_PER_TRACK`, `Refused:cap`). The gate of 2.1 lets groups collect in the pin while START is late. In the first version the bridge then took them all at once, hit the cap and failed the track. Now the loop waits for `room()` before every receive. `room()` resolves at once below the cap, and otherwise when a live group reader is released or the track closes. Groups not yet taken stay in the pin, in key order.

- The cap is unchanged, and `OwnedTrack.recvGroup` still refuses a receive at the cap (test P10 in `cc/owned-reader.pinned.test.ts`). The bridge no longer makes that receive.
- Readers that never finish. A reader is released when its group ends, when the pin gives the group up, or when the track or session closes. The pin gives a handed-out group up as `Old` 30 s after a newer group arrived (rule 2, stale). So 128 readers that never progress hold the track for at most that long, and then it goes on with no failure charged (test S3). *Corrected, §9.5:* "at most that long" holds for a publisher that declares a 30 s max age, when a newer group arrived and the clocks advance; the bridge has no timeout of its own if nothing releases a reader. And whole groups that waited behind the stuck ones are not all played: in S3 the newest of three was, and the two older ones had gone stale. Before, the 129th group failed the track at once; the replacement met the same groups and the retry budget ran out. There is no timer of ours on this wait.

**2.4 Quiet rule** (`DecryptBridge.#quietFloor`, `BRIDGE_LIMITS.quietFloorMs` = 10 s). *Review finding 2.* When no frame of a track has been delivered for 10 s, the floor rises from `mark − window` to the mark itself. It is applied in two places: by a timer when it falls due, and when a group is taken, before the next receive. Rule 1 says the pin asks only on that next receive, so the second place holds even if the timer is late, as on a throttled page. *Corrected, §9.5:* the pin also asks when its own timer fires 30 s after a gap opened, with no receive of ours in between, so the second place does not cover a track that stays silent. §9.3 adds a third place, a manifest group being taken.

- Only the mark and the bridge's own monotonic clock decide it. No key of a received group does. The alternative of §6 that moves the floor on an unauthenticated key stays rejected.
- Why 10 s. By rule 3 a gap below the mark can be asked only 30 s or more after the group above it arrived. A gap inside the window can still be read then only if the mark has moved less than 120 ms of keys in those 30 s, which means the track has been quiet. 10 s is below 30 s with room to spare, and long enough that a group arriving that late is of no use to a player.
- The catalog's window is 0, so its floor is already the mark and the rule changes nothing there.

**2.5 START deadline** (`OwnedTrack.arrived`, `OwnedTrack.started`, `BRIDGE_LIMITS.startWaitMs` = 10 s). *Review, liveness section.* *Changed, §9.1:* the 10 s are now the first wait only; each subscription of a name that timed out in a row waits twice as long, up to 60 s. With the gate of 2.1, a relay that sends groups and never sends START holds a track silent with no report. Now, once the pin knows a group of the track, START has 10 s. After that the subscription fails with `Refused:start`, and the existing path takes over: `track_failed` is reported, C1 charges the failure and grants a replacement or a clocked retry.

- "Knows a group" is the pin's public `largest()` (`track.ts:4263`). It resolves when START names a newest group or the feed delivers one, and it reads nothing.
- A track with no group yet is not timed. The relay sends START with the first group it can serve (`rs/moq-net/src/lite/publisher.rs:5569` to `5608`), so a track that has produced nothing, such as the audio of someone who joined muted, has no START for as long as that lasts. Timing the wait from the subscription would fail such tracks every 10 s.
- 10 s is `LIMITS.windowMs / LIMITS.resubscribesPerTrack` (60 s / 6). *Corrected, §9.5.* This said that failures that far apart "never fill" C1's budget of 6 replacements per 60 s. They do fill it: six charges 10 s apart are six inside 60 s. What holds is narrower. With at least 10 s between charges, the oldest charge has left the window when the seventh replacement is asked, so these timeouts alone never block a replacement. They are charged to the same budget as every other failure of the name, and mixed with others they do block one: the track is then `unavailable_retryable` until C1's clock admits it (test T5).
- Only media and catalog subscriptions are timed (`#runTrack`). See known gap 4 in §8.

Size of the repair (`git diff --numstat`): 74 lines added and 2 removed in `bridge.ts`, 34 added and 1 removed in `owned-reader.ts`. The first version was 43 added and 3 removed over the two files.

## 3. What is bounded, and by what

Each row names the limit in the implementation that gives the bound. "Asked" means a FETCH the reader sends.

| Case | FETCHes | The limit behind it | Test |
|---|---|---|---|
| A. Join, new generation, resubscription, with START late | 0 | No read before START (2.1). After START the pin floors fills at the start it names (rule 2). | J2, G1, R1 |
| A with more than 128 groups collected before START | 0. In S1 every group of the backlog reached the mirror; that is a result of S1, not a guarantee for every backlog (§9.5) | As above, and the bridge takes groups only while fewer than 128 readers are live (2.3). | S1 |
| B. Catalog quiet, then one change | 0 | Catalog window 0: the floor is the mark, and the old gap is below it (2.2). | Q1 |
| C. A group lost while the feed goes on | 0 | The gap can be asked 30 s after the loss (rule 3). The mark is then 30 s of keys higher, and the gap is below `mark − window` (2.2). | L1 |
| B on media: quiet 40 s, then resumed | 0 | The floor is at the mark 10 s into the quiet (2.4). The gaps inside the window are below it before the resuming group arrives. | M1 |
| The same with the resuming group's first frame late or lost | 0, however late | As M1. The bound does not depend on when a frame is authenticated, because the floor moved before the group arrived. | M2, M3 |
| A group lost in transit above the mark, then no delivered frame for 30 s or more, **as it was before §9.2** | The keys between the mark and the lost group, when the bridge's timers are on time and that gap is the only one asked and every answer is a refusal. Not a maximum otherwise (§9.5) | None of ours. See below. | M4 as it was |
| The same **with the loss rule of §9.2** | 0, when one of the rule's three checks runs within 20 s of the rule falling due | The subscription is replaced 10 s after the lost group was taken. | M4, M5, M6, M7 |
| **Known gap.** The same on a page where no timer fires and no group of the track or of the manifest arrives for those 20 s | The keys of the gap above the mark and of the gaps inside the window below it | None of ours (§9.6). | M4 control, known gap |

**The known gap, as it stood before §9.2.** *Scoped as the review of the repair asks; §9.5.* The numbers below are for bridge timers that fire on time and for one gap in which every FETCH is refused. With the bridge's timers held back the same loss also walked the gaps below the mark (2858 sent in 500 ms of host time in the reviewer's run, 2381 of them below the mark), and the size of the gap above the mark is whatever the silence before the lost group made it (39 999 999 keys after 40 s of quiet). The header of the lost group is above the mark. Nothing authenticated says where the feed stands above the mark, so the floor cannot pass the gap between the mark and that header without trusting the header's key. A failed group is not a "next group" (rule 2), so that gap never becomes stale by itself. The pin asks it once the live feed's 30 s are over, and walks it (rule 4) until a later group is delivered and moves the floor, or the keys run out. The pin asks each key once while every answer is a refusal, so that walk cannot exceed the gap. A key whose fill was answered with a group, and whose group was then dropped from the cache before this reader took it, is asked a second time (`#askMiss`, `track.ts:3754` to `3765`); no run here had a served FETCH.

- How large: the group spacing in key units, less one. 19 999 for audio groups 20 ms apart. About 2 000 000 for video groups 2 s apart. For the catalog, the milliseconds since its last change.
- How fast: one request out at a time, so one FETCH per round trip to the publisher.
- Measured in M4 with a gap of 1999 keys: 0 FETCHes 29 s after the loss, and all 1999 by 71 s, every key strictly between the mark and the lost group. The quiet rule removed the rest: with the rule off the same loss also walks the five gaps below the mark (M4 control), about 100 000 keys at this spacing. A scratch run of that loss on `66441396`, with audio groups 20 ms apart, had sent 35 226 FETCHes when its 10 s watchdog stopped it.
- This case existed before `66441396` too. No change of ours made it.
- It is over [`proposal-2026-12-26-c4-rekey-r2.md`](proposal-2026-12-26-c4-rekey-r2.md) §8.1's `LOSS_CEILING` of 2 FETCHes per lost group. That ceiling stays open. `QUIET_CEILING` (2 per media resumption) is met in M1, M2 and M3 with 0.

Closing it needs a change in the pin. That is a separate decision and is not made here; see §7.

**What the analysis does not cover.** Rule 3 lists the ways found by reading the pin and by the tests. The pin also asks for runs a relay declares dropped (`#unknownRuns`, `track.ts:3683`). No test here makes a relay declare one.

## 4. What the user loses

The first version said "no media". That was wrong: review finding 1 showed a late START could silence audio for about a minute. The list below is what is true after the repair, each with its test.

- **A backlog behind a late START: in S1 it played in full.** 151 audio groups collected while START was held: all 151 and the next fresh one reached the local mirror, with no failure and no refusal (S1). *Corrected, §9.5:* this is what S1 measured, with groups 20 ms apart taken as fast as they could be read. A group that waits in the pin until a newer one has been there for 30 s is skipped as stale, not played (S3). Before the repair: seven `Refused:cap` failures, six replacements spent, and audio stopped at its first group (S1 control).
- **Groups cached before the join are still offered.** The start is still the oldest.
- **A group that arrives after its successors, inside the 120 ms window, is still delivered while the track flows** (W1, first half; pin-only P8). An interrupted group is still resumed at its next frame after a resubscription (R1).
- **Given up by the quiet rule:** a group below the mark that reaches the reader after the rule was applied. It is not read, so C1 never sees it and no `too_old` is reported for it (W1, second half). Before, it was read and delivered if it was inside the window. *Corrected, §9.5:* this said "arrives more than 10 s after the newest delivered frame". The 10 s are when the rule falls due, not a deadline on arrival. The rule takes effect at the next check (§9.3). A group that arrives after the 10 s and before that check is handed over by the receive that was already waiting, and plays (W1 with timers throttled). What is given up is content below the mark that is still inside C1's window, for example for a listener catching up after a pause. Whether that is audible was not tested.
- **A wait for START.** The first frame of a subscription is not shown until START has been processed. START is the publisher's first answer on the subscribe stream, so this is the order the pin itself assumes. In the relay runs of §5.4 the wait was 4 ms at the median and 16 ms at most, on loopback.
- **A track with groups and no START** now fails after 10 s and is replaced (T1). Before `66441396` it gave media and a walk. In the first version it gave nothing and no report. It still gives no media until some subscription gets its START. Reading without START after the deadline was not chosen: see §6.
- **Readers that never finish** hold a track for up to 30 s instead of failing it at once (S3, and 2.3, with the conditions stated there). The whole groups behind them are not all played (S3).
- **Fewer `too_old` reports.** A group below the floor is no longer handed to the bridge, so the bridge no longer reports `frame_refused: too_old` for it.
- **The page shows none of this.** The page's per-person state is built from the accepted instance only (`cc/page/ports.ts:228` to `234`). A failed or waiting track does not change it, for this failure or any other. Known gap 3 in §8. *§9.4:* the bridge now has the state to show (`DecryptBridge.tracks`); showing it is separate work in the page.

Seen in the relay runs of §5.4: when the newest cached group reaches the reader first, C1 marks it and refuses the older cached group as `too_old`. That is the same before and after. With the gate, both groups have sometimes arrived by the time reading starts, and the pin then hands them over in order, so the older one is delivered. In the 10 natural Brave joins the oldest cached group was delivered on catalog, video and audio in 2, 1 and 0 joins before, and in 1, 4 and 2 after. With START held it was 0, 1 and 0 of 3 before, and 3, 3 and 3 of 3 after.

## 5. What was checked

### 5.1 In process

`cc/c4-backfill.pinned.test.ts`: the product bridges over a real moq-lite-06 session on the pin's in-memory transport, with the pin's manual clock. 48 tests (34 before the repair).

- A FETCH is counted where the publisher serves it (`Publisher.runFetch`). In the M and S tests it is also counted where the reader sends it (`Fetch.prototype.encode`).
- The bridge's clock and timers are the same manual clock, so a clock jump ages the bridge with the pin. Before the repair the bridge had no rule that depended on its clock.
- A *product* test runs the bridges as shipped and asserts a hard bound. A *control* is the same scenario with one change switched off, and must show the fault.
- "+" means the walk was still running when the test stopped it.

| Test | Scenario | Control, and what is off | Product | Bound |
|---|---|---|---|---|
| J2 | Join, START late on all four subscriptions | catalog 5000, video 7022+, audio 7019+ (gate and floor) | 0 | 0 |
| G1 | New generation, START late | catalog 5000, video 5014+, audio 5011+ (gate and floor) | 0 | 0 |
| R1 | Resubscription after an authentication failure, START late, a newer group and an older one cached | video 1051+ (gate and floor) | 0; the equal group resumes; the saved floor is set before the first receive; the older cached group is not read | 0 |
| Q1 | Catalog quiet 39 s, then one change | 999 (gate and floor) | 0 | 0 |
| L1 | One group lost in transit on catalog and on video, 44 s feed | catalog 3998, video 4354+ (gate and floor) | 0 | 0 |
| S1 | START after 151 whole audio groups | 7 `Refused:cap`, actions `resubscribe` then `unavailable_retryable`, audio stops at its first group (room) | 152 of 152 frames at the mirror, 0 failures, 0 FETCH | 0 FETCH, 0 failures |
| S2 | 128 groups that never deliver a frame, 3 whole groups behind them; then close | none | 0 failures, audio mark unchanged; close settles all 132 tasks then open | 0 failures |
| S3 | The same, then 30.5 s | none | all 128 readers released, newest whole group and a fresh one delivered, 0 failures, 0 FETCH | 0 failures |
| M1 | Audio every 20 ms, 40 s quiet, one group | 5, all withdrawn (quiet rule); 1647+ (gate and floor) | 0 | 0 |
| M2 | M1 with the first frame of the resuming group 500 ms late | 260 by the time 200 had been refused (quiet rule) | 0 while held and after | 0 |
| M2, timers throttled | M2 with no bridge timer ever firing | as M2 | 0 | 0 |
| M3 | M1 with the resuming group lost, the next one 500 ms later | 220 by the time 200 had been refused (quiet rule) | 0 before recovery and after | 0 |
| M4 | Six audio groups, then one 2 ms on that is lost, then 71 s of silence | 52 below the mark when the test closed it, walk still running (quiet rule) | 1999, all between the mark and the lost group; 0 at 29 s | 1999, the keys of that gap |
| W1 | A late group inside the window while audio flows; another after 10 s of quiet | none | the first is delivered, the second is not read | — |
| T1 | Groups arrive, START does not | none | no failure at 9.8 s; `Refused:start`, action `resubscribe`, on catalog and video by 10.2 s; nothing read; audio (no group) not failed 60 s later; the replacements, still without START, fail once more in those 60 s; when START is let through the next ones play; 0 FETCH | — |

The numbers are those of the run of §5.5. Counts marked "+" and the controls of M2 and M3 differ from run to run (M2 control gave 205 to 260 in the runs made here, M3 control 220 to 260). The controls of M2 and M3 hold the frame, or the recovery, until 200 refusals have completed. Their counts therefore say how long the hold was, not how many the pin would send: there is no ceiling of its own (rule 4). The first version asserted "at most 80" for M1 and called that a bound; it was an allowance for one fixture. That test is now the M1 control with the quiet rule off, and M1 asserts 0.

`cc/owned-reader.pinned.test.ts` P10b checks `room()` alone: open below the cap, pending at it, opened by a released group and by close, and the group that waited is still received.

### 5.2 Each change has a test that fails without it

Each line was removed alone from `bridge.ts`, the tests run, and the line put back.

| Removed | Tests that fail |
|---|---|
| `await track.room()` (2.3) | S1, S2, S3 |
| The quiet rule's timer, `quiet()` (2.4) | M4 |
| The quiet rule when a group is taken, `this.#quietFloor(m, track)` in the loop (2.4) | M2 with timers throttled |
| The saved floor of a resubscription, `if (mark) track.floor(mark.group - h.window)` (2.2; review finding 3) | R1, on each of its two new assertions separately |
| The START deadline's failure (2.5) | T1 |
| `m.delivered = this.#now()` (2.4) | W1 |

With both product files as they were before `66441396`, J2, G1 with START late, R1, Q1, L1 and M1 fail, as the first version reported.

### 5.3 The reviewer's reproductions

Rerun on this Mac (Bun 1.3.14). "Before" is `66441396`. The reviewer's own numbers, from another run, are in the last column; counts of host tasks differ between runs.

| Reproduction | Before | After | Reviewer, before |
|---|---|---|---|
| Audio START held until 151 whole groups arrived, then one more group | 7 `Refused:cap`, actions `resubscribe` then `unavailable_retryable`, audio mark stays at its first group, 0 FETCH | 0 failures, mark at the newest group, 152 of 152 frames mirrored, 0 FETCH | 7 `Refused:cap`, 6 replacements, stopped at key 41 000 |
| M1 with the first frame delayed 100 ms | 130 while held, 135 in all | 0 | 395 |
| M1 with the first frame delayed 500 ms | 1580 | 0 | 2195 |
| M1 with the resuming group reset, next good group after 500 ms | 1175 before recovery, 1180 in all | 0 | 2217, then 2220 |
| R1 with only the saved floor removed | passes (the reviewer's run) | fails | passes |
| Media START held and never released | no mark, no report (the reviewer's run) | `track_failed`, `Refused:start`, 10 s after a group is known, and again every 10 s; the replacement plays once its START comes (T1) | no mark, status ready |

### 5.4 Through the relay

The harness of `c4-sm-prep.md`, loopback, moq-lite-06, WebSocket off. These runs use the product `EncryptBridge` and `DecryptBridge`. Each join has a new relay process, so each is cold. The publisher writes one group per second on catalog (ms keys 300, 1300, ...), video and audio (the same instants in µs). The reader joins after two groups and is observed for 6 s. FETCHes are counted at the reader, in the relay log at both hops, and at the publisher.

**First version** (`66441396` against the code before it). Harness rebuilt after `cargo fetch --locked`.

| Browser | START order | Build | Joins | Joins with any FETCH | FETCHes sent by the reader | Relay received | Relay opened upstream | Publisher received | Joins where a first-group callback ran before the `start()` callback |
|---|---|---|---|---|---|---|---|---|---|
| Brave 158 | natural | before | 10 | 7 | 19665 | 19665 | 19665 | 19665 | not observable in this build |
| Brave 158 | natural | after | 10 | 0 | 0 | 0 | 0 | 0 | 8 |
| Firefox 161 | natural | before | 10 | 0 | 0 | 0 | 0 | 0 | not observable in this build |
| Firefox 161 | natural | after | 10 | 0 | 0 | 0 | 0 | 0 | 0 |
| Brave 158 | START held | before | 3 | 3 | 14955 | 14955 | 14955 | 14955 | 3, by construction |
| Brave 158 | START held | after | 3 | 0 | 0 | 0 | 0 | 0 | 3 |
| Firefox 161 | START held | before | 3 | 3 | 13146 | 13146 | 13146 | 13146 | 3, by construction |
| Firefox 161 | START held | after | 3 | 0 | 0 | 0 | 0 | 0 | 3 |

- These are counts over the joins that were run, not rates. The four builds and browsers were run in turn, join by join.
- **Brave, before, per join:** 0, 0, 0, 1299, 1299, 2551, 2825, 3294, 3366, 5031. A catalog walk was complete at 300 or 1299 FETCHes. A media walk was still running when the 6 s ended, so the media share is what was sent in 6 s. In two longer runs a media walk ran for 30 s and sent about 12000.
- **The last column is an observed order of two callbacks, not the order in which the pin processed the two messages.** The harness records, in whole milliseconds, when the reader's `runGroup` was entered for the first group of a subscription and when the promise of `start()` resolved, and counts the join when the first time is smaller. `runGroup` can be entered before the subscription's TRACK_INFO is processed and before the group is registered (`lite/subscriber.ts:2899` to `2903`), and equal times count as "no". In `results/natural-brave-after.jsonl` line 6, video's `runGroup` was entered at 73 ms and `start()` was first called at 74 ms. So 8 of 10 in Brave and 0 of 10 in Firefox say how often that callback order was seen. They are not a rate of the race. The FETCH totals do not depend on this column.
- **In Firefox no natural join sent a FETCH, in 10 joins of the unchanged build and 10 of the fixed one, and that callback order was not seen in the 10 where it could be observed.** That is 20 joins on one loopback machine. It does not show that Firefox cannot lose the race.
- **The held runs** are there so that the fix is exercised in Firefox at all. Every `SUBSCRIBE_START` is kept back at the reader after it is decoded. The hold is released in two steps: when a group of the first subscription (the manifest) has arrived, and again when a group of each of the four has arrived. **Each step waits 40 ms more after that arrival before it releases** (`hop.ts:208` to `218`), so the release is that arrival plus a fixed 40 ms, twice in a join.
- **The gate's wait:** on the 80 subscriptions of the 20 natural after-joins, from the call of `start()` to its answer: median 4 ms, largest 16 ms.
- **B was not reproduced through this relay.** With a 38 s silence (two plans, 6 runs on the unchanged build, 4 on the fixed one) no FETCH followed the resumption in any run. These runs therefore say nothing about B. The evidence for B and C is the in-process tests.
- No join failed, and no page reported an error.

**The repair** (this commit against the same harness). 16 more joins, alternating Brave and Firefox, with the page bundled from the repaired `bridge.ts` and `owned-reader.ts`. The harness binary is an existing one that was not rebuilt (sha256 `f89697dd…eda6`, the hash recorded in `c4-sm-prep.md`, built offline as described there).

| Browser | START order | Joins | Joins with any FETCH | FETCHes sent by the reader | Relay received | Relay opened upstream | Publisher received | Joins where a first-group callback ran before the `start()` callback |
|---|---|---|---|---|---|---|---|---|
| Brave 158 | natural | 5 | 0 | 0 | 0 | 0 | 0 | 4 |
| Firefox 161 | natural | 5 | 0 | 0 | 0 | 0 | 0 | 0 |
| Brave 158 | START held | 3 | 0 | 0 | 0 | 0 | 0 | 3 |
| Firefox 161 | START held | 3 | 0 | 0 | 0 | 0 | 0 | 3 |

- In all 16 the mark of every track was at the last group written, and the bridge reported no `track_failed`. No page reported an error.
- The gate's wait on the 40 subscriptions of the 10 natural joins: median 4 ms, largest 11 ms.
- The 5 natural Firefox joins reported 13 `frame_refused: too_old`, for the oldest cached group arriving after the newest (§4, last paragraph). The other 11 joins reported none.
- **What these 16 joins do not show.** The join is observed for 6 s. The quiet rule and the START deadline act after 10 s, and no join had a backlog near 128 groups. So these runs exercise none of §2.3 to §2.5. They show that a join through the relay still sends no FETCH and plays with the repair in place.

Fixture and raw results: [`spikes/complete/subscription-fix-hop/`](spikes/complete/subscription-fix-hop/).

### 5.5 The package's test runner

`cc/scripts/test.sh` on this Mac (Bun 1.3.14), started 2026-12-26T17:36:42Z on the sources of this commit: `ALL OK`. `cc/scripts/test-manifest.json` changed in two counts: `owned-reader.pinned.test.ts` 13 to 14, `c4-backfill.pinned.test.ts` 34 to 48. `node_modules` was copied from another checkout because `pinned-deps.sh` could not install here (one package missing from the local Bun cache), and `pinned-deps.sh verify` passed: 1379 files against the lock.

| Step | Result |
|---|---|
| pinned-deps | passed |
| manifest | passed: 34 test files in the tree, all listed, 18 steps |
| runner-self | 11 of 11 |
| events | 11 of 11 |
| r1-harness | 47 of 47 |
| lifecycle | 4 of 4 |
| runner-probes | 19 of 19 |
| node | 294 of 294, 7 files |
| page-policy | 2 of 2 |
| header-policy | 2 of 2 |
| bun | 428 of 428, 16 files (the 48 and the 14 are in here) |
| probes | 27 of 27 |
| lowered-budget | 5 of 5 |
| page-build (no-build) | 1 of 1, 15 skipped: they need a built page |
| vectors | 7 of 7 |
| page-parsers | NOT RUN, needs `MOQ_ROOT` |
| watch-pinned | NOT RUN, needs `MOQ_ROOT` and `BUN` (1.4.4) |
| artifact-stage | NOT RUN, needs `ARTIFACT_DIR` and `REPO` |
| artifact-acceptance | NOT RUN, needs `MOQ_GIT`, `BUN_ZIP` and `PRODUCER_CACHE` |
| pinned-deps-mutants | NOT RUN, needs `BUN_CACHE` |

### 5.6 Not checked

- A lost group, a delayed first frame, a backlog behind a late START and a missing START through the relay. Each needs a fault injected between relay and reader. The evidence for them is in process.
- Real media and a real player on the mirror: the tests write text frames.
- Safari. A real network path with loss or delay.
- A page whose timers are throttled, in a browser. M2 with timers throttled models it in process, for a resumption only. In M4's case a late timer would let the gaps below the mark be asked too, until the timer fires.
- The five runner steps marked NOT RUN in §5.5.
- The page artifact: not rebuilt or accepted (§8, 6).

## 6. Rejected

| Alternative | Why not |
|---|---|
| Live-edge start (`{start: {relative: 0}}`) | 0 at join, measured. But the floor is the first group that happens to arrive, which nothing has authenticated; on a resubscription a newer group handled first hides the group that should resume; and B and C stay (999 and 1999 measured). |
| Budget 0 | Removes all three, and drops every group that arrives after its successor (test P7). |
| Floor from the key of a group as it is received, before authentication | 0 everywhere, measured, and it would also close the known gap of §3. An unauthenticated key would decide what is read: one forged high group would hide all real media below it. The review agrees. |
| Raise the floor to the mark when a group far above the mark is handed over (open question 1 of the first version) | The same objection: a received key decides. The quiet rule gets the same 0 in M1 to M3 from the clock and the mark alone. |
| Make the next receive wait until the first frame of the group just taken is authenticated | The pin would not be asked while a first frame is pending. But one stalled group stream would then hold back every newer group of the track, and a bound on that wait brings the walk back when it expires. |
| At the cap, wait a fixed time and then fail with `Refused:cap` | A replacement meets the same groups, so the failure only spends the budget. Waiting for the pin to give the groups up recovers without a charge (S3). |
| Raise the cap of 128 | It bounds live readers per track. A larger number only moves the backlog size that fails. |
| Time the wait for START from the subscription | Fails every track that has no group yet, every 10 s (2.5). |
| Read without START once the deadline passes | Gives media from a relay that never sends START, and brings back situation A for that subscription: the prefix walk until the first frame is authenticated, and then a walk of the 120 ms window below the first group for 30 s. Not chosen here; it is a decision about which failure to prefer, and it can be made later without changing the rest. |
| Publisher declares its gaps (`appendGroup` in `EncryptBridge`) | A publisher change, so old publishers keep the fault. It removes C and only postpones B (test P3). |
| Named time start, or subscribe at 0 and widen by `SUBSCRIBE_UPDATE` | More wire traffic and new timing, unmeasured. |
| Patch the pin, or the vendored relay | Not needed for what is bounded in §3. Needed for the known gap; a separate decision (§7). |

## 7. Outside this change

**The relay's own START dependency.** The relay has it on its upstream side: `rs/moq-net/src/model/track/miss.rs:999` treats an unknown start as 0. A reader-side change cannot reach it. No walk of the relay's own was seen: the relay never opened more upstream FETCHes than it received. In 61 of the 62 runs of the first version the two counts were equal; in one it received 13311 and opened 13310. In the 16 runs of the repair both were 0.

**A change in the pin for the known gap of §3.** Described so that it can be decided; not made, and not needed for anything else in this document. Any one of these would close it:

1. In `#serveFill` (`lite/subscriber.ts:2086` to `2105`), stop a fill after a small number of consecutive `not found` answers and name the rest of its run as not found. On a track whose keys are times, a refusal for one key says the keys beside it do not exist either. This bounds every walk in this document at that number per gap, including A, B and C in a reader that has none of our changes.
2. In `#staleAt` (`track.ts:2913`), let the arrival of a failed group age the gap below it, as the arrival of a whole one does. Then a gap under a lost last group becomes stale after the budget like any other, and is never asked (rule 3).
3. A subscription option that turns fills off. The product never gets a group from a fill: every FETCH in every run here was refused.

The same decision would cover the relay's side, which carries the same library in Rust.

## 8. Known gaps and open questions

1. **A group lost in transit above the mark, then silence** (§3, test M4). ~~Bounded by the gap's keys, not by a count. Needs the pin.~~ *§9.2:* 0 FETCH when the loss rule is checked in time. Still open on a page where nothing checks it for 20 s (§9.6), and that part needs the pin (§9.7).
2. **The r2 ceilings.** `QUIET_CEILING` is met by M1 to M3. `LOSS_CEILING` is met by L1 and not by M4. `PREFIX_CEILING` and `STEADY_CEILING` are met by J2, G1, R1 and J1. Nothing here moves a ceiling.
3. **The page does not show a failed or waiting track.** `ReaderFacts` (`cc/call/session.ts:87`) has no per-track fact, and `facts()` (`cc/page/ports.ts:228`) reads only `policy.status`, which describes the accepted instance. So a track that failed for a missing START, for authentication or for an exhausted key leaves the page at "Playing." The failure is in the bridge's reports (`track_failed`) and in `policy.inspect().tracks`. Proposed: add a per-track fact to `ReaderFacts` from a pair of bridge reports (a track waiting, a track playing again), and a line of page copy. That changes the page's state contract and its tests, so it is not part of this repair.
4. **The manifest of an accepted instance is not timed for START.** A manifest subscription replaced after a failure (`#restart`, `cc/bridge.ts`) waits for START with no deadline. The first manifest read of a probe has its own 1500 ms deadline.
5. **Timers.** The quiet rule and the START deadline use the bridge's timers. A page that throttles timers applies the quiet rule late, except at a resumption (2.4). The START deadline is then late by the same amount. *§9.3:* the quiet and loss rules are now also checked on every manifest group. The START deadline still has only its timer.
6. **The page artifact.** This edits page source again. The accepted artifact (source digest `6fcc0d65…d018`) does not match. Neither does artifact `f7f1e7c9cdaccb98af73`, recorded in commit `ab00702a` while this repair was being written (`cc/logs/artifacts/f7f1e7c9cdaccb98af73.md`): its source digest is `674f24e3…a3733`, the first version, so it has the faults of review findings 1 and 2 and the silent wait of §2.5. The digest is now `ccf108aa479160de987ac2916d24f4da55a3f8e74f9cfad31f9a100dc2a644e7` (`python3 clients/call-crypto/scripts/check-page.py --sources .`). Nothing was rebuilt or accepted.
7. **P4 is not steady.** The pin-only test P4 (no product code in it) asserts that no FETCH is served after a track ends in mid-walk. On this Mac it served one in 2 of 4 runs of the file as it was before this repair, and 0 in the other two and in every run after. It was not changed. A failure of P4 in a later run is this, not the repair.

## 9. After the review of the repair (2026-12-26)

The review of `6fc6572a` ([`reviews/2026-12-26-subscription-fix-repair-review.md`](reviews/2026-12-26-subscription-fix-repair-review.md)) is ACCEPT WITH CHANGES, with four findings. This section is the changes it asks for. Each part names the finding it answers. Everything is in `cc/bridge.ts` and `cc/owned-reader.ts`; the pin is still not patched and nothing new is sent on the wire except the subscribe and unsubscribe of a replaced subscription.

Review findings, by the review's own headings:

| | Finding | Answer here |
|---|---|---|
| F1 | Medium. The START deadline can repeatedly cancel a valid response | §9.1, §9.4 |
| F2 | Medium. The loss bound assumes a timely timer and one all-refused gap | §9.2, §9.3, §9.5, §9.7 |
| F3 | Low. The playback and quiet claims exceed what the reader guarantees | §9.3, §9.5 |
| F4 | Low. Six replacements can be in use without a blocked retry | §9.5 |

### 9.1 The wait for START backs off (F1)

`startWaitFor(n)` in `cc/bridge.ts`: the wait is 10 s × 2ⁿ, at most `BRIDGE_LIMITS.startWaitMaxMs` = 60 s, where n is the number of subscriptions of that name, in a row, that timed out waiting for START. So the waits are 10, 20, 40, 60, 60, ... s. n goes back to 0 when a subscription hands over a group, which it does only once its START was processed. n is kept per name for the session (`Media.startTimeouts`).

- **A steady delay.** The reviewer's case, every START 10.1 s late: the first subscription of a track times out at 10 s, its successor waits 20 s, gets its START 10.1 s after it subscribed, and plays. One failure per track, where the fixed wait gave four by 40.1 s (test T2). In general a steady delay of D is met by the first subscription whose wait is at least D.
- **A START that never comes.** Subscriptions fail after 10, 20, 40, 60 and 60 s in turn, and each is replaced at once (test T3, 190 s). A dead subscription is still replaced, at most 60 s after it was opened.
- **After a success the wait starts over.** A later subscription that gets no START fails after 10 s again (test T4).
- **What is still cut off.** A START that is always later than 60 s is never read. A START later than the wait its subscription has costs that subscription: its buffered groups and the late answer are discarded, as the review describes. The deadline acts only on a subscription that has not started; it cannot interrupt one that is reading.
- **The price.** A subscription that is really dead is noticed later the more often its name has timed out: after 20, 40 or 60 s instead of 10.
- **Not changed.** The deadline has only its timer (§8, 5). A manifest subscription replaced after a failure is still not timed (§8, 4).
- *Corrected, §11.6.* The wait starts when the subscription first knows a group of the track (`OwnedTrack.arrived()`), not when it is opened. A track with no group and no START is never timed and looks like a muted track for as long as that lasts. n goes back to 0 when a group is handed over, not at the instant START is processed: a START that is processed and followed by no handed-over group leaves n as it was. The 1.5 s probe of a candidate instance is separate and comes first, so a relay that delays every START by 10.1 s, the manifest's included, never gets as far as this wait.

### 9.2 The loss rule: no walk above the mark (F2)

The known gap of §3: a group above the mark fails in transit and nothing is delivered after it. The floor cannot pass the gap between the mark and that group, because only the group's unauthenticated key says where it is. The pin asks that gap 30 s after it opened and walks it key by key.

The bound is made without the floor. `BRIDGE_LIMITS.lossWaitMs` = 10 s.

1. **Record** (`DecryptBridge.#lostGroup`). When a group's read ends with a stream error and the group is above the mark, the bridge keeps the highest such key and the time the earliest such group was taken (`Media.lost`). The record is dropped when the mark reaches the key.
2. **Act** (`DecryptBridge.#rules`). If the mark is still below that key 10 s after the group was taken (*corrected, §11.2 and §11.3: when the wait starts and what puts it off*), the bridge replaces the subscription: it closes it and opens the name again on the same C1 handle, the way a re-listing reopens a parked track. No failure is reported, C1's budget is not charged, and a `track_refreshed` report names the track and the lost key.

Why this bounds the walk: a closed subscription reads nothing, so the pin withdraws every fill it asked for it, and its successor is a new reader with no failed group.

- **Measured.** M4 as it was sent 1999 FETCHes for a gap of 1999 keys and 3999 for 3999. Now 0 at both sizes, at 29 s and at 71 s, counted where the reader sends them and where the publisher serves them. With 40 s of quiet before the lost group (a gap of 39 999 999 keys): 0 (M5).
- **The lost key decides nothing that is read.** It is compared with the mark, to drop the record. A received key still never moves the floor. By reading, not by test: a relay that keeps sending failing groups above the mark can make the bridge subscribe again once per 10 s per track; it cannot hide a group.
- **What the successor is sent.** The publisher's cached groups again, from the oldest. In M4 that included the lost group, which arrived whole the second time and was read. It was **not delivered**: the bridge ended that group's mirror group when it failed, and an ended mirror group is not opened again (`frame_refused`, result `mirror_group`). So the rule does not recover the lost group. For the pin the group is now a whole arrival, and the gap below it goes stale in the ordinary way.
- **If the group is lost every time it is sent:** one replacement per 10 s for as long as that lasts, each with 0 FETCH: 7 replacements in 71 s in the test. The rate is bounded by construction: a successor has to take a group and wait 10 s again.
- **A group that stalls and then fails.** A group that has not failed counts as an arrival, so the gap below it goes stale with it and is not asked (40 s stalled: 0 FETCH). When it fails after more than 10 s, the rule is already due, and it is applied in the step that reports the failure (M6: 0 FETCH sent in the run of §9.8).
- **Not recorded:** a group the pin gave up under its budget (`old`), and a group the cache let go of before it was read (`TooFarBehind`, the error the 128 stuck readers of S3 end with). Both happen only to a group that a newer one superseded 30 s before, and the gap below is stale with that newer group. S3 still passes with no replacement.
- **A loss the feed passes is left alone.** In L1 and M3 the next group is delivered, the mark passes the lost key, and nothing is replaced.
- **What the user loses.** Nothing that played before: the rule acts on a track that has delivered nothing for 10 s. *Corrected, §11.3: as written here the rule did not look at deliveries below the lost group, and the review saw a replacement 1 s after a frame was delivered. It now waits 10 s after the last delivered frame, up to 20 s after the loss. A replacement also cancels every group of the name still being read; a whole one is sent again to the successor if the publisher still has it (M12).* A group that arrives while the replacement is being opened is delivered by the successor, one subscribe later; that delay was not measured over a network. The successor's floor is at the mark, so the mark's own group is read again and refused (`frame_refused`), which adds reports and no media.

### 9.3 The rules are checked on manifest groups too (F2, F3)

The quiet rule and the loss rule are one check (`DecryptBridge.#rules`), run at three moments:

1. by the subscription's timer, when a rule falls due;
2. when a group of the track is taken, before the next receive;
3. **new:** when a manifest group is taken (`#readManifest`), for every track of the session.

The product's publisher writes a manifest group every second (`EncryptBridge`, `refreshMs` default 1000; `cc/page/ports.ts` does not set it). So a page whose timers are held back still checks both rules about once a second while the publisher is there. The review's observation "no next group means no bridge loop check during the silence" was true of moments 1 and 2.

- The rules fall due 10 s after the last delivered frame, or after the lost group was taken. The pin asks 30 s after the gap opened. A check that runs within 20 s of a rule falling due is in time. *Corrected, §11.2: this assumed the pin's clock for the gap and the bridge's clock for the loss started together. They do not for a group that waits behind START; and a loss rule that was put off by a delivery, or fell due at its 20 s limit, has 10 s, not 20.*
- **Measured.** With no bridge timer ever firing: one manifest group 10 s after the loss, then 71 s: 0 FETCH at both ends (M4, timers throttled). A new audio group 15 s after the loss, its first frame held: the rule is applied when that group is taken, 0 FETCH (M7). A manifest group after 10 s of quiet: a late group below the mark is not read (W1, timers throttled, manifest first).
- These tests model throttling as "the bridge's timers never fire and the pin's do", which is the reviewer's model and harsher than a browser that delays every timer alike. No browser was throttled.

### 9.4 What a page needs to show a track that is not playing (F1; §8, 3)

`DecryptBridge.tracks`: a read-only list, one `TrackState` per media or catalog track of the current session, a fresh frozen copy per read. Documented at the type in `cc/bridge.ts`.

| Field | Meaning |
|---|---|
| `phase` | `idle` (subscribed, no group of the track yet: not a fault), `starting` (a group is known, START is not processed, nothing is read), `reading`, `retrying` (C1 set a time for the next subscription), `opening` (none open at this instant), `parked`, `ended` |
| `deliveredAt` | the bridge clock at the newest delivered frame, or undefined |
| `startTimeouts`, `startWaitMs`, `startDue` | the backoff of §9.1: how often in a row, the wait now, and when the current wait ends |
| `failure` | the last `track_failed` of the name: error, C1's action, time |
| `retryAt` | when C1 admits the name again, in `retrying` |

Also `OwnedTrack.known` (a group of the track has been seen, nothing read for it) and the report `track_refreshed`. Nothing is displayed by this change: `cc/page/` is not touched by it. (Another change, `b1b2c9d7`, has since made the page show failed and waiting tracks from the bridge's reports; §9.6, 5.) A page reads `tracks` on a bridge report and on a timer, since a wait that ends well reports nothing.

### 9.5 Claims corrected (F2, F3, F4)

Each is corrected where it stood, marked *Corrected, §9.5*, and in the code comment that repeated it.

| Was | Is |
|---|---|
| §2.5, and the comment on `startWaitMs`: failures 10 s apart "never fill" C1's budget | They fill it (six in 60 s). Alone they never block a replacement, because the oldest charge has left the window when the seventh is asked. Mixed with other failures of the name they do block: T5 has two START timeouts and five authentication failures inside 60 s, six replacements granted, then `unavailable_retryable` until the first charge is 60 s old, then the track plays again |
| §3 and §4: with a backlog behind a late START "every group plays" | S1's backlog reached the mirror whole. That is S1's result. In S3, of three whole groups that waited behind 128 stuck readers for 30.5 s, only the newest reached the mirror; the two older ones were skipped as stale. S3 now asserts this |
| §2.3: stuck readers hold a track "for at most" 30 s | With a 30 s max age, a newer group having arrived, and clocks that advance. The bridge has no timeout of its own |
| §4 and the comment on the quiet rule: a group below the mark that "arrives more than 10 s after" the newest delivered frame is given up | The rule takes effect at a check, not at an arrival deadline. With no timer firing and no group taken in between, a group 30 ms below the mark that arrived 10.01 s into the quiet was handed over and played (W1, timers throttled) |
| §2.4: applying the rule when a group is taken "holds even if the timer is late" | Only for a track on which a group arrives. In a silence the pin asks from its own timer. §9.3 adds the manifest check |
| §3: the known gap costs "at most the number of keys between the mark and the lost group" | True for timely bridge timers and one gap whose every answer is a refusal. Not a maximum otherwise; the row is rewritten |
| §3: "the pin asks each key once" | Once while every answer is a refusal. A key whose fill was served and then evicted before the reader took it is asked a second time |

### 9.6 What stays open

1. **No check for 20 s.** A page on which no timer fires, and to which no group of the track and no manifest group comes, for 20 s after a rule fell due, applies neither rule. The pin then walks the gap above the mark and the gaps inside the window below it, limited by nothing but their keys (M4 control, known gap: 2861 FETCHes served in the run of §9.8 before the test closed it, 476 above the mark and 2385 below; 3012 and 3062 in two earlier runs. The test stops the walk, so the number says how far it got, not where it ends). A paused publisher with a throttled reader would be such a page; that combination was not produced in a browser.
2. **A walk the bridge cannot see.** The loss rule acts on a group whose read fails in the bridge. The pin also asks for runs a relay declares dropped (§3, last paragraph). No test makes a relay do that.
3. **The relay's own requests** (§7). Unchanged.
4. **`LOSS_CEILING`** of r2 (2 FETCHes per lost group) is met by L1, M4, M5, M6 and M7 with 0, and not in the case of item 1. *Added, §11.2: nor was it met for a group lost behind a START 30 s late or more (2,648 FETCHes). It now is, with 1 sent and 0 served (T6).*
5. **The page.** Commit `b1b2c9d7` (another change, landed while this one was written) shows failed and waiting tracks from the bridge's reports. It does not read `DecryptBridge.tracks`, and `track_refreshed` is not among the reports it notes.
6. **The page artifact.** These are page sources again; the build on production (`97c932fb005241886828`) is the repair without this section. Nothing was rebuilt, accepted or deployed here.

### 9.7 Option 3 of §7, a subscription without fills: decided, not done here (F2)

The review asks for option 3 before wider deployment. It is the right end state, and it is not in this change.

**Why it is right.** With fills off the reader sends no FETCH at all, whatever the timers do and whatever arrives. That closes item 1 and item 2 of §9.6, which no rule in our own code can: every rule here needs a moment to run in. It gives up recovery by a successful fill, which the product has never had (every FETCH in every run was refused; a group lost above the mark is not even asked, only the keys below it). *Corrected, §11.4: that was true of the runs made for this document and is not true in general. The reviewer's 55 s run through the relay asked the reset key itself, the relay completed one request from its cache, and the reset audio frame reached the mirror with no replacement. Fills on and fills off have to be compared, per key, before option 3 is built.* It would also make the START gate, the quiet rule and the loss rule unnecessary as protection against fills; the floors would stay as read filters.

**Why not here.**

- The JavaScript pin has no way to carry a patch. `cc/scripts/pinned-deps.sh` takes the six packages from the pinned commit with `git archive` and accepts them only if all 1379 files match `pinned-deps.lock` by hash. The page artifact is built from the same frozen tree (`producer-pins.json`, `tree_sha256`). A first patch needs a patch step and a new lock in both paths, and their tests (`pinned-deps.test.sh`, `artifact.test.sh`). *Corrected, §11.4, from the review: the two paths differ. The test path is as described. The page path archives the workspace separately, checks the Bun lock and receipts the installed dependencies (`cc/scripts/produce-artifact.sh`); `tree_sha256` covers `node_modules`, and the byte checks of the workspace's own JS are in `cc/scripts/build-page.sh` and `cc/scripts/typecheck-page.sh`. A source-only patch has to be applied and verified reproducibly there and needs a refreshed test lock. It need not change the dependency tree hash or the Bun lock.*
- Every result obtained on the pin has to be produced again on the patched tree: the pinned test files, the vectors, the page artifact and its acceptance. `proposal-2026-12-26-c4-rekey-r3.md` §5.9 option B lists the same cost for another patch.
- The patch is then carried at every pin move or sent upstream. Only Duke or his named submitter opens an upstream PR (`native/vendor/moq-webrtc/VENDOR.md`).
- The Rust side has a carry already (`native/mjolnir_relay/carry/`, `moq-carry.sh`), but a relay change is a relay build and deploy, and the review wants both hops verified with FETCH counted at each.

That is several reviewed steps and a new artifact. The local rule closes the measured case now. Follow-up bead: `mjolnir-rurh.9.2.6`, which holds the outline below.

**Patch outline** (pin paths under `js/net/src/`, line numbers at `4a6f522`):

1. `track.ts:346`, `Subscription`: a field `fills?: boolean`, default true. Carried through `subscriptionDefaults` (`track.ts:400` to `428`), `Subscriber.update` (`track.ts:5015`) and `fork` (`track.ts:4321`). Local only: nothing in SUBSCRIBE or SUBSCRIBE_UPDATE changes.
2. `Subscriber.#askFills` (`track.ts:3526`): return undefined when the reader's subscription has `fills: false`. It is the one place a group reader's misses become requests (called at `track.ts:3734`, `3839`, `4537`, `4806`, `4907`).
3. `Subscriber.#askHead` (`track.ts:3781`): return false for such a reader, so a group without its head is skipped instead of fetched.
4. `Subscriber.#askFetch` (`track.ts:3715`) is the explicit fetch API and stays.
5. Tests in the pin's own suite: a lost group with silence, a late START, and a quiet resumption each send no FETCH with `fills: false`; and with it a group that arrives after its successor is still delivered from the live feed, a join still gets the cached groups, and a resubscription still continues an interrupted group.
6. In `cc/`: `SUB` gets `fills: false`. C4 is rerun with the gate, the quiet rule and the loss rule each switched off in turn, to see which of them is still needed.
7. The relay: the same option in `rs/moq-net/src/model/track/miss.rs` (`Misses::judge`), as a third file in `relay/carry/`, only if a walk of the relay's own is ever seen (§7: none was).
8. Verify what the review lists: live reordered groups, cached starts, continuation, and both relay hops with the harness of §5.4.

### 9.8 What was checked

All of this on the Mac of §5 (macOS, `aarch64-apple-darwin`, Bun 1.3.14, Node 26.3.0), 2026-12-26 and 27. `node_modules` was copied from the main checkout and passed `cc/scripts/pinned-deps.sh verify` (1379 files against the lock).

**Tests added or changed** (`cc/c4-backfill.pinned.test.ts` 48 → 61, `cc/owned-reader.pinned.test.ts` 14 → 15):

| Test | What it shows | Result in the recorded run |
|---|---|---|
| T2 | every START 10.1 s late | one `Refused:start` each on the catalog and video, then both play; 0 FETCH |
| T3 | START never comes, 190 s | video fails after 10, 20, 40, 60, 60 s, each time `resubscribe`; released, it plays and the wait is 10 s again; 0 FETCH |
| T4 | the wait starts over after a START | a later subscription with no START fails after 10 s, not 20 |
| T5 | START timeouts share C1's budget | 2 START timeouts and 5 authentication failures in 60 s: six replacements, then `unavailable_retryable`; plays again at C1's time |
| M4 product, gaps of 1999 and 3999 keys | lost newest group, then 71 s of silence | 0 FETCH sent and served at 29 s and at 71 s; one `track_refreshed`; nothing charged |
| M4 product, lost every time | the group fails on every subscription | 0 FETCH; 7 replacements in 71 s; the group was sent 8 times |
| M5 | 40 s of quiet, then the resuming group lost | 0 FETCH; 39 999 999 keys in the gap |
| M4 product, timers throttled | no bridge timer fires; one manifest group | 0 FETCH at both ends |
| M7 | timers throttled; the next audio group 15 s later, first frame held | 0 FETCH |
| M6 | a group stalls 40 s, then fails | 0 FETCH sent and served |
| M4 control, known gap | timers throttled, no group of any track | the walk of §9.6, item 1 |
| M4 control, bridge clock still | no rule can fall due | a walk (46 FETCHes before the test closed it) |
| L1 product, M3 product | a loss the feed passes | now also assert no `track_refreshed` |
| S3 | 128 stuck readers | now also asserts that of three whole groups behind them only the newest reached the mirror, and that nothing was replaced |
| W1, timers throttled | a late group 10.01 s into the quiet | it is delivered: the rule is not a deadline |
| W1, timers throttled, manifest first | the same after one manifest group | it is not read |
| P10c | `OwnedTrack.known` | false until a group was seen; a track that ends with none stays unknown |

**Each change removed alone** from `cc/bridge.ts`, the C4 file run, the file put back:

| Removed | Tests that then fail |
|---|---|
| The backoff (a fixed 10 s wait) | T2, T3 |
| The reset of the wait on a processed START | T2, T3, T4, T5 |
| The loss record | both M4 products, M4 lost every time, M5, M4 throttled, M7, M6 |
| Applying the loss rule when the failure is reported | M6 |
| The check on a manifest group | M4 throttled, W1 throttled with a manifest group |
| The exclusion of `TooFarBehind` | S3 |
| Dropping the record when the mark passes it | L1 product, M3 product |
| The check when a group of the track is taken | M2 throttled, M7 |
| Re-arming the rules timer | both M4 products, M4 lost every time, M5, W1 product |

T5 and "W1, timers throttled" state behaviour that was already there; no change makes them fail.

**The package's runner** (`cc/scripts/test.sh`), after these changes and those of §10, rebased on `origin/main` `7bf55ffa`: `ALL OK`. bun 483 of 483 in 19 files (of them `c4-backfill` 61, `owned-reader` 15, `session-close` 15), node 329 of 329 in 10 files, probes 27, lowered-budget 5, vectors 7, strict TypeScript rc 0, page-build 1 run and 15 skipped for want of an artifact. Not run for want of inputs: page-parsers, watch-pinned, artifact-stage, artifact-acceptance, pinned-deps-mutants. The same code before the rebase, on `bd050324`: `ALL OK`, bun 448 (428 before this work) and node 294; the difference is the tests `b1b2c9d7` and `526e934a` added. The commits were then moved onto `2948d1db`, which adds one review document, and the runner was not run again.

**Through the relay.** The harness of §5.4 ran on this Mac without Docker: 5 natural and 3 held joins in each of Brave (Chromium 159) and Firefox 161, on the page bundled from the final `bridge.ts` and `owned-reader.ts`. All 16: 0 FETCH at the reader, at the relay on both hops and at the publisher; no page error. One Firefox launch timed out before a join and that join was run again. Record: `spikes/complete/subscription-fix-hop/README.md`, "Run after the review of the repair", and `results/review2-*.jsonl`.

**Not checked.**

- No browser was throttled, and no fault was injected through the relay. The relay joins last 6 s and exercise none of the 10 s rules; they show an ordinary join is unchanged.
- The delay a replacement adds over a real network (§9.2, last point).
- Option 3 (§9.7) is not built.
- No page artifact was built, accepted or deployed, and nothing was run against production.
- Steps of the runner that need the frozen moq workspace or an artifact did not run here (listed in its last line).

Commits on `main`: `48d3f6b9` (code and tests of §9.1 to §9.5), and the commit that adds this text and the relay record.

## 10. A retry owed when the instance ends (2026-12-27, bead `mjolnir-a8tt`)

Separate from §9. This answers finding 1 (P0) of [`reviews/2026-12-27-reconnect-proposal-review.md`](reviews/2026-12-27-reconnect-proposal-review.md), which the reviewer reproduced on the pinned bridge. The change is in `cc/bridge.ts` only. `cc/reader-policy.ts` (C1) is not touched.

### 10.1 The fault

A name whose subscription failed seven times inside 60 s has used C1's six replacements. C1 then holds the name back until its oldest charge is 60 s old and grants one clocked retry, which only `retryTrack` takes up. C1 keeps that grant when the instance ends, as it keeps the name's mark and budget. The bridge kept "this name is waiting" in the session, which the next instance starts without.

- **A media or catalog name.** In the instance accepted next for the same epoch, `track()` answered `retry_wait`. The bridge set a timer; when it fired, `retryTrack` issued a handle and charged it, and `#restart` dropped the handle because the session had no entry for the name. From then on C1 held a live handle that nothing read, and every snapshot was refused as `live`. The track never played again in that epoch.
- **The manifest.** `#accept` asked `track()`, got `retry_wait` and ended the instance. Every later acceptance of the epoch did the same, whatever the clock said.

### 10.2 The change

1. **A listed name C1 holds back** is recorded as waiting (`Session.owed`) and its retry is taken up through `retryTrack`: at once if its time has passed, needing no timer, else at its time. When the retry issues a handle, the name gets its session state on that handle. The mirror track, the mark and the consuming generation belong to the epoch and were never dropped, so the mirror subscription a watcher already holds goes on.
2. **A waiting name that is no longer listed** stops waiting and its timer is cancelled. Nothing is charged. C1 still holds the retry, and a later listing meets it again.
3. **The manifest.** An instance accepted while the manifest's retry is owed is kept. If the time has passed, the retry is taken at once and the probe's own subscription is read on. If not, the instance reads no manifest until then: C1 has issued no handle to judge a frame with, so the probe's subscription is closed, and at the time the retry opens the manifest again.
4. **One retry timer per name.** Before, each snapshot that listed a waiting, re-listed name set another.
5. **Read-only state.** `DecryptBridge.tracks` lists a waiting name as `retrying` with its `retryAt`. `DecryptBridge.manifestRetryAt` is the manifest's wait. A retry that is taken up at once is not reported as `track_refused`; one that waits is, once, with reason `retry_wait`.

What the review asked to be preserved: the budget (the retry is the one charge, made by C1 when it starts, and nothing is charged while a name waits or is delisted), the mark, the mirror, and the consuming generation (one throughout, by the test).

### 10.3 What was checked

`cc/session-close.pinned.test.ts`, 9 → 15, on the fixture of the reviewer's run (`cc/pinned-support.ts` `world`, video at 1000, a manifest every 50 ms) with a reader clock that moves only when the test moves it (`manualClock`), so the seven failures are charged at one instant. Before the failures video delivers one group to a mirror subscription that is then held to the end.

| Test | Case | Asserted |
|---|---|---|
| S4, before | video owed; the epoch accepted again 5 s later | shown `retrying` with C1's time; one `track_refused`; no subscription and no charge until that time; then one subscription |
| S4, after | accepted again 61 s later | subscribed at once with no clock movement; no `track_refused` |
| S5, before | the manifest owed; accepted again 5 s later | the instance is not ended; `manifestRetryAt` is C1's time; no manifest frame applied until then; then one new manifest subscription |
| S5, after | accepted again 61 s later | the probe's subscription is read on; no further one |
| S6 | video waiting, then taken off the manifest | it stops waiting; no subscription at its time; listed again, one subscription |
| S7 | video waiting in its own instance, delisted and listed again | one retry timer however many snapshots list it. *Rewritten, §11.5* |

In all of them: C1's count for the name is 6 before and 1 after the retry (the six old charges are out of the window by then); the mark after re-acceptance is the mark the ended instance left; the next frame on the held mirror subscription is the fresh one; one consuming generation; one `instance_ended` (*corrected, §11.6: S7 stays in one session and has none, and as written it did not assert the generation count; it does now*). In S4 and S5 the group delivered before the failures is offered to the new subscription and both its frames are refused. In S6 and S7 the publisher's track was made again and may not offer it.

All six fail on the bridge as it was. Each part removed alone, S3 to S7 run, the file put back:

| Removed | Tests that then fail |
|---|---|
| Session state for the owed name (the handle is dropped, as before) | S4 both, S6 |
| The manifest's retry on acceptance (the instance is ended, as before) | S5 both |
| Waiting when the manifest's retry is not due | S5 before |
| Taking a due retry at once (a timer instead) | S4 after, S6 |
| Ending the wait of a delisted name | S6 |
| Cancelling the timer of a delisted name | S6 |
| Skipping C1 for a name that already waits | S4 before |
| One timer per name | S7 |
| Waiting names in `tracks` | S4 before, S6 |

As first written S7 failed in 3 of about 12 runs, on the assertion that the old group is offered again: after the publisher's track is made again it sometimes is not. S6 made the same assertion. In both it now applies only if the group was offered. After that, S4 to S7 passed 12 runs in a row.

**Not checked, and not changed.**

- A waiting instance (S5, before) has no subscription for up to 60 s and so cannot notice that its transport died until the retry opens the manifest. Nothing in this change ends it sooner.
- A retry of a name that is parked in its own instance is still taken at its time and held for the next listing, as before (S7 goes through this). *Changed, §11.5: taking it charged C1 while the name was off the manifest. It is no longer taken while the name is parked.*
- The other findings of that review (2 to 12) are about the page and the session layer and are not touched. Finding 10 notes that a cached manifest can accept an epoch before a fresh snapshot lists anything; that is as it was.
- No browser, relay or production run was made for this section.

Commit on `main`: `0e24a286`.


## 11. After the review of the follow-ups (2026-12-27)

The review of `48d3f6b9`, `0e24a286` and `6a304c8f` ([`reviews/2026-12-27-subscription-followups-review.md`](reviews/2026-12-27-subscription-followups-review.md)) is ACCEPT WITH CHANGES. This section is the changes it asks for. Everything is in `cc/bridge.ts`, `cc/owned-reader.ts` and their tests. C1 (`cc/reader-policy.ts`) and the pin are not touched, and nothing new is sent on the wire.

| | Finding | Answer | Commit on `main` |
|---|---|---|---|
| P1 | A group lost behind a slow START can still trigger thousands of FETCHes with timers running | §11.2. Reduced to one request in our own code. The full remedy is still option 3 | `c7c5c325` |
| P1 | An error finishing the probe's first manifest group can strand the accepted session | §11.1. Fixed | `2bfffb91` |
| P2 | Turning off all fills can give up a real recovery | §11.4. Statement corrected; the comparison is left to the bead | this text |
| P2 | A retry can still cost a charge while delisted in its original session | §11.5. Fixed | `ec874cb9` |
| P2 | The loss rule can interrupt recent progress and shorten the wait for a second loss | §11.3. The first is fixed, the second is stated | `c7c5c325` |
| P2 | The pin-only P4 assertion is timing-sensitive | §11.6. Test changed | `6b610036` |

### 11.1 An error on the probe's first manifest group (P1; bead `mjolnir-3yr3`)

**The fault.** A candidate instance is accepted on the first authenticated frame of its manifest. The rest of that first group was then read outside the handler that later groups have. A stream error between that frame and the end of the group rejected a task that nothing waited for. The instance stayed accepted with no manifest reader and no retry set, so it applied no snapshot again, and its epoch was excluded from probing. This was there before §9 and §10 and affected an ordinary acceptance as much as a re-acceptance.

**The change.** `#accept` hands the first group to `#readManifest`, which drains it inside the same guarded loop as every later group. A transport error ends the instance, which is then probed and accepted again. An authentication failure goes to `#trackFailed`. The guards for a stale handle and for the bridge's own cancel are the loop's.

**Tests** (`cc/session-close.pinned.test.ts`), both failing on the bridge as it was:

- **S8.** An ordinary acceptance, the first manifest group reset between its frame and its end. The instance ends, the epoch is accepted again, snapshots and media go on.
- **S9.** The reviewer's case: the epoch re-accepted with the manifest's retry due and the cached first frame a duplicate. The instance ends, and after C1's pacing of a second quick end (3 s) the third acceptance reads on. The manifest's charge stays 1.

With the first group read outside the handler again, S8 and S9 fail.

This matters for the reconnect work, which accepts the same epoch again on a new connection. It was not run over a real transport replacement.

### 11.2 A group lost behind a slow START (P1)

**Reproduced.** Test T6 is the reviewer's run: the manifest's START goes through, every later START is 35 s late, the clock moves in 67 steps of 1001 ms with an applied manifest refresh in each, and at step 32 video group 5,020,000 is reset after its header. On the bridge of `ec874cb9`: **2,648 FETCHes** sent and served at 67 s, none at step 64 and 2,537 by step 65, descending from 5,019,999. The review counted 2,741 and 3,036.

**The cause.** The pin dates the gap below a group from the arrival of that group's header. A group that arrives while its subscription waits for START is not handed over until START is processed, so the bridge learned of the loss 33 s after the pin had dated the gap. The loss rule's 10 s then started 3 s past the 30 s after which the pin asks. The pin asked on the receive that handed the lost group over.

**The change.**

1. `OwnedTrack` follows the newest group key the pinned subscriber knows until START is processed, and keeps it (`backlog`). The key is not authenticated. It dates an event and decides nothing that is read.
2. The bridge records when a subscription first knew a group (`Media.knownAt`). A lost group at or below `backlog` waited behind START and is dated from then (`lost.since`); any other lost group is dated from when it was taken.
3. A limit, `BRIDGE_LIMITS.lossMaxMs` = 20 s: the subscription is replaced that long after `since`. For a group that waited behind START longer than that, the limit is already past when its failure is reported, and the replacement is made in that step.

**After.** T6: **1 FETCH sent by the reader, 0 served at the publisher**, at 67 s and unchanged at 140 s. One `track_refreshed`. The track is `reading` at the end.

**What is not fixed, and cannot be here.** The one request. The pin asks on the receive that hands the lost group over, and the bridge learns that the group failed only after that receive. The replacement withdraws the request before the publisher starts on it in this harness; over a network it may be served or refused first. So the bound for this case is "what the pin asks between that receive and the close", one request in every run made, and not zero. A timer started after the handover cannot do better, as the review says. Option 3 (§9.7) removes it.

**Dating is conservative.** `knownAt` is when the subscription first knew any group, which can be earlier than the arrival of the group that was lost. A loss behind a START of more than 20 s is therefore always replaced at once, even if the lost group arrived just before START.

**A guard that was tried and removed.** "Do not replace while a group above the lost one is being read" protected a whole group handed over in the same burst. In M7 it walked **1,999 keys**: a group that has not failed makes the gap below it stale only once it has itself been at the reader for 30 s, and the pin asks the gap 30 s after the lost group arrived, which comes first. The guard is not in the code. M7 and M12 fail if it is put back.

### 11.3 The loss rule and a track that still plays (P2; bead `mjolnir-4zv3`)

The review held a group below the lost one in transit, released it 9.1 s after the loss, and saw the subscription replaced 1 s after that frame was delivered. §9.2 said the rule acts on a track that has delivered nothing for 10 s. It did not: it looked only at deliveries at or above the lost group.

**The rule now** (`DecryptBridge.#rules`). The record keeps the highest lost key, the time the earliest lost group was taken (`at`) and the earliest `since` of §11.2. A frame delivered at or above the highest key drops it. Otherwise the subscription is replaced at the earlier of:

- 10 s after `at`, or after the last delivered frame of the name, whichever is later;
- 20 s after `since`.

So a delivery below the loss puts the replacement off, and a track that plays is not interrupted within 10 s of a frame, until 20 s after the loss. The 20 s are not put off by anything, because the pin asks the gap below a lost group 30 s after that group arrived whatever was delivered below it.

**Stated, not changed.**

- **A second loss does not restart the wait.** The review lost two groups 9 s apart and saw one replacement 1.2 s after the second. That is the rule: the gap below the first is the first the pin would ask. Restarting the wait at each loss would let that gap pass 30 s. The replacement names the higher key (M10).
- **A replacement cancels every group of the name still being read**, a whole one above the loss included. The successor is offered the publisher's cached groups again. A cancelled group plays if the publisher still has it: in M12 it was sent a second time and delivered. That depends on a live publisher that still caches it and on the successor getting its START; it was not measured over a network. The lost group itself stays refused on the mirror even when it arrives whole the second time (§9.2).
- **The allowance for a late check** is 20 s when nothing was delivered since the loss and 10 s when the wait was put off or fell due at the limit.

**Tests** (`cc/c4-backfill.pinned.test.ts`):

| Test | Case | Result |
|---|---|---|
| M8 | a group below the loss delivered 9.1 s after it | no replacement at 10.2 s or at 18.8 s; one by 19.4 s (due at 19.1 s); 0 FETCH for 71 s |
| M9 | two groups below the loss delivered at 9.5 s and 18 s, a second loss at 9 s | no replacement at 19.8 s; one by 20.2 s, naming the higher key; 0 FETCH |
| M10 | two losses 9 s apart, the higher one second, nothing delivered | no replacement at 9.8 s; one by 10.2 s, naming the higher key; 0 FETCH |
| M11 | two losses, the lower one's failure reported 3 s after the higher; then a group between them delivered | the higher loss stays on record; no replacement 9.8 s after the delivery, one by 10.2 s after it; 0 FETCH |
| M12 | a whole group above the loss still arriving when the subscription is replaced | cancelled, sent again to the successor, delivered; 0 FETCH |
| T7 | T6 with a whole group above the lost one behind the same START | it is delivered and the mark passes the loss; 0 FETCH; no replacement in the runs made |

The review's two changes that survived ("keep only the latest take time", "keep only the latest failed key") now fail M10 and M11.

### 11.4 A fill that recovered a group (P2; bead `mjolnir-rurh.9.2.6`)

§9.7 and the bead said no run had shown a fill succeed. The review shows one. With every media START held 55 s through the relay, and only two audio keys sent, the reader asked for the reset key itself and for the key below it; the relay received two requests, completed one from its cache and failed one; the publisher received none; audio delivered the reset frame, and no replacement followed. The statement is corrected in §9.7 and in the bead.

What this changes for option 3:

- Turning every fill off gives up that recovery. Before it is built, fills on and fills off have to be compared on that run with the outcome of each key recorded, not the relay's totals.
- A narrower patch is to be weighed against it: keep a bounded retry for a key the reader has seen a header of, and turn off only the search through keys it has never seen. The walks of this document are all of the second kind.
- §11.2 bears on it too. In T6 the one request the loss rule now withdraws is asked at the same moment as the reviewer's recovering request was. In three runs it named 5,019,999, the key below the lost one: the first step of a search through keys the reader never saw, not a request for the lost group. In the reviewer's run through the relay the reader asked the reset key first. Why the two differ was not established, and the comparison has to explain it.

**The comparison was not made here.** The fault injection of the reviewer's run (a delay after START is decoded and a reset after a chosen header, in the page) was in temporary copies that are not in the repository, and fills cannot be switched off without the pin patch this change was told not to build. It is the first item of the bead.

### 11.5 A retry charged while the name is off the manifest (P2; bead `mjolnir-7xer`)

**The fault.** §10 cancelled the retry of a name that is delisted while it waits in a re-accepted instance. A name that waits in the instance where it failed was different: delisting parked it and left its timer live. At its time `retryTrack` charged C1 and issued a handle that was kept for the next listing. A charge was spent with nothing opened, or the next open was accounted too early.

**The change.** Parking cancels the name's retry timer. A re-listed name whose handle is gone asks C1 then: a retry that is due is taken at once, with its one charge and one open; one that is not due is recorded as waiting and gets one timer.

**Visible to a consumer of reports.** A re-listed name that has to wait now reports `track_reopened` and then one `track_refused` with reason `retry_wait`, and its `tracks` entry is `retrying` with `retryAt`. Before, it stayed `parked` and reported `track_refused` on every snapshot that listed it. The shape of `DecryptBridge.tracks` and `TrackState` is unchanged.

**Tests** (`cc/session-close.pinned.test.ts`), both failing before:

- **S7**, rewritten. Video waits in its own instance and is off the manifest across the retry time: 7 opens, C1's count still 6, `parked`. Listed again after the time: the 8th open at once, count 1, no new `track_refused`. It now asserts one consuming generation and no `instance_ended`.
- **S10.** Listed again before the time: `retrying` with C1's time, one more `track_refused`, no open until the time, then one.

Removed alone: parking that leaves the timer live fails S7 and S10; a re-listed due retry through a timer fails S7; a re-listed waiting name that stays parked fails S10.

**One part of §10 is no longer tested.** "One retry timer per name" (`#scheduleRetry` returns if the name already has one) was what S7 caught. After this change no path sets a second timer, so removing that line fails nothing. It is kept as a guard.

### 11.6 Claims corrected, and P4 (P2; beads `mjolnir-4zv3`, `mjolnir-eci9`)

Corrected where they stood, each marked with this section's number:

| Was | Is |
|---|---|
| §9.1: the wait is described as the subscription's | It starts when the subscription first knows a group. A track with no group is never timed. n is reset when a group is handed over, not when START is processed. A relay that delays every START, the manifest's included, fails the 1.5 s probe first |
| §9.2: the rule acts on a track that delivered nothing for 10 s | It did not look below the loss. It does now, up to 20 s (§11.3) |
| §9.3: a check within 20 s of a rule falling due is in time | Only when the pin's gap and the bridge's loss are dated from the same moment, and nothing put the wait off (§11.2, §11.3) |
| §9.6, 4: the loss ceiling is missed only with no check for 20 s | Also for a loss behind a START of 30 s or more, until §11.2 |
| §9.7: the product has never had a recovery by a fill | The review saw one (§11.4) |
| §9.7: both pin paths check the same frozen tree | They differ; a source-only patch need not change the dependency tree hash or the Bun lock |
| §10.3: one `instance_ended` in every row | S7 has none |

**P4.** The pin-only test P4 failed one run in six in the review, counting one FETCH served after a track was finished and withdrawn, against an exact 0. P4 sampled the publisher's count while a walk was active. The walk is one request at a time, so one request can be between the two ends when the track ends, and the reader can send one more before the end reaches it. P4 now counts at both ends, waits until neither has counted a request for 200 ms, and then asserts that nothing is sent or served for one second. The requests on their way are bounded (at most 2 sent after the end, served no more than were sent) and reported. In 15 runs, 3 had a request that was sent before the end and served after it, which is the failure the review saw, and 1 had one sent after the end. With one of the four tracks left open P4 fails with over 1,000 requests.

### 11.7 What was checked

On the Mac of §5 (macOS, `aarch64-apple-darwin`, Bun 1.3.14, Node 26.3.0), 2026-12-26 and 27 local time, `node_modules` as in §9.8.

**Counts.** `cc/c4-backfill.pinned.test.ts` 61 → 69 (T6, T6 control, T7, M8 to M12; P4 rewritten). `cc/session-close.pinned.test.ts` 15 → 18 (S8, S9, S10; S7 rewritten). `cc/owned-reader.pinned.test.ts` 15, unchanged.

**FETCH counts for the P1 case** (T6, sent by the reader and served by the publisher):

| | at 67 s | at 140 s |
|---|---|---|
| The review, two runs | 2,741 and 3,036 | not run |
| Bridge of `ec874cb9`, here | 2,648 sent, 2,648 served | not run |
| Bridge of `c7c5c325` | 1 sent, 0 served | 1 sent, 0 served |
| The same with the group delivered (control) | 0 | not run |

**Each change removed alone**, the loss tests of the C4 file run (`M3` to `M12`, `L1`, `T6`), the files put back:

| Removed or changed | Tests that then fail |
|---|---|
| Dating a loss behind START from when the subscription first knew a group | T6 |
| `knownAt` never recorded | T6 |
| `OwnedTrack.backlog` never set | T6 |
| The newest key not followed after the first group | T6 |
| The 20 s limit | M9, T6 |
| The limit at 30 s instead of 20 s | M9 |
| The limit restarting with each new loss | M9 |
| A delivery below the loss putting the wait off | M8, M9, M11 |
| The earliest take time (only the latest kept) | M10 |
| The highest lost key (only the latest kept) | M11 |
| The removed guard put back (§11.2) | M7, M12 |

The nine changes of §9.8 were run again on this bridge and fail as listed there, with the new loss tests failing too where the loss record or its application is removed. The changes of §10.3 and of §11.1 and §11.5, run over S3 to S10: all fail a test except "one retry timer per name" (§11.5).

**Repeats.** After all changes, ten fresh runs of each timing-sensitive file, one file per run: `c4-backfill` 69 of 69 in all ten, `session-close` 18 of 18 in all ten, `owned-reader` 15 of 15 in all ten, `bridge` 10 of 10 in all ten. No failure in 40 runs. Before that, P4 alone 15 runs, all passing (§11.6).

**The package's runner** (`cc/scripts/test.sh`) on `6b610036`: `ALL OK`. bun 494 of 494 in 19 files, node 329 of 329 in 10 files, runner-self 11, events 11, R1 harness 47, lifecycle 4, runner probes 19, page policy 2, header policy 2, probes 27, lowered-budget 5, vectors 7, strict TypeScript rc 0, page-build 1 run and 15 skipped for want of an artifact. Not run for want of inputs: page-parsers, watch-pinned, artifact-stage, artifact-acceptance, pinned-deps-mutants.

Run again on `078aa156`, after the page repair (`5eaba6c4` to `ceae3085`, another change) had landed on `main` underneath it: `ALL OK`, bun 528 of 528 in 20 files, node 363 of 363 in 11 files, the other steps as above. The difference in counts is that change's tests.

**Not checked.**

- Nothing in this section was run in a browser or through the relay. The relay harness of §5.4 was not run again; the joins of §9.8 predate these changes.
- The P1 case was reproduced and measured on the pin's in-memory transport only. The review did not reproduce the thousands of requests through the Rust relay either.
- Fills on against fills off (§11.4).
- The first-group reset (§11.1) and the owed-retry cases (§11.5) across a real transport replacement.
- The delay a replacement adds over a network, and whether a cancelled whole group is still cached by a real publisher when the successor starts (§11.3).
- No browser was throttled, hidden or put to sleep.
- No page artifact was built, accepted or deployed, and nothing was run against production.

Surfaces another change may read: `DecryptBridge.tracks` and `TrackState` are unchanged. New: `OwnedTrack.backlog`, `BRIDGE_LIMITS.lossMaxMs`. Changed: the reports of a re-listed name that waits (§11.5).

## 12. An epoch the reader never reached holds no consuming generation (2026-12-27, bead `mjolnir-rurh.9.2.8`)

Separate from §9 to §11. This answers finding F3 of [`reviews/2026-12-27-reconnect-r3-review.md`](reviews/2026-12-27-reconnect-r3-review.md) and the capacity gate of [`proposal-2026-12-27-reconnect-r3.md`](proposal-2026-12-27-reconnect-r3.md) §3 (test B5). The defect was reported as `mjolnir-hfnd`. It is in today's reader and needs no reconnect code to reach. The change is in `cc/bridge.ts` only; C1 (`cc/reader-policy.ts`) is not touched. Commit on `main`: `06cde8d1`.

### 12.1 The fault

The decrypting bridge keeps one consuming generation per probed epoch for the policy's life, at most `BRIDGE_LIMITS.probeGenerations` = 256, and refuses a new epoch when all are held. The reason for keeping them is sound: an epoch that is bound a second time gets fresh key and counter accounting, so a generation that did work must never be dropped and made again.

The bridge bound the generation before it asked the connector for a remote. An epoch whose connector returned nothing had done no work with any key and held a slot all the same.

**Reproduced on `main`** with the reviewer's probe (`reviews/2026-12-27-reconnect-r3-probe-reader-capacity.ts`, P2a), real `DecryptBridge` and policy, manual clock:

```
misses: probe_ended ×256; generations held: 256; connector calls: 256
healthy publisher: now → probe_refused, +61 s → probe_refused, +1 h 1 min → probe_refused; connector calls still 256
after 255 misses instead (P2b): accepted
```

A relay that announces paths it never serves reaches this today. With reconnect every reconnection of a publisher is a new epoch, so an ordinary bad evening would.

### 12.2 The change

In `DecryptBridge.#startProbe`:

1. **Room is checked before the connector is asked, and nothing is bound there** (`#room`). An epoch that has a generation, or is accepted, always has room. Otherwise the cache must have a free slot after everything below the accepted mark is released. No room: `probe_refused` with reason `generation_limit`, and C1 hears `probeEnded`, as before, with no transport.
2. **The generation is bound when the connector has returned a remote to a probe that is still wanted**, in the step that hands the remote to the reader. This is the one place a binding is made.
3. Nothing else moved. C1 is called at the same moments with the same arguments. Nothing is ever evicted.

After the fix the same probe: 256 misses hold 0 generations, and the healthy publisher is accepted at the first offer.

### 12.3 What is guaranteed, and its limits

**An epoch is counted only once it is reached.** Reached means: the connector returned a remote for it while its probe was still wanted. These bind nothing and hold nothing:

- the connector returns no remote (the page's connector with no current connection);
- the connector throws or rejects;
- the connector is aborted at the probe's deadline and then resolves or rejects;
- the connector ignores the abort and returns a remote later: the remote is closed, the policy is not told, nothing is reported;
- the connector never settles;
- the bridge is closed while the call is outstanding.

**A reached epoch keeps its one generation**, however often it is probed, until it is below the accepted mark. A cache full of reached epochs still refuses a new epoch, before the connector is called, with its own report. Nothing is reset by a miss, a refusal, or the passage of time.

**Limits, stated.**

- **A remote that is returned and says nothing is a reached epoch.** The reader has subscribed to it with that epoch's generation, and the bridge does not try to prove that no key was used. 256 such epochs with no acceptance above them still fill the cache. That is a refusal by design. The reconnect review accepts this limit (F3).
- **Nothing above the mark is ever reclaimed.** The bead allowed reclaiming a binding whose reader was cancelled before any open. That is not built: with the binding made in the step that opens the manifest, there is no bound generation without an open.
- **A full cache is still final for that policy.** Recovery is a new reader on a new join, which the page has to offer explicitly. This change adds no way out and no page text. *Corrected 2026-12-26 after the review (`mjolnir-zyuz`): "final" is too strong. A full cache refuses new epochs until one of the held epochs is accepted, which releases everything below it; and a refusal can come one step before such an acceptance. One refusal is therefore not exhaustion. The report now says how long the refusals have lasted (§13.4).*
- **A connector call that never settles still blocks every later probe** (§12.5). It no longer costs a generation. *Since reconnect S2, until `offline()` (§13.5).*

### 12.4 Tests

`cc/probe-capacity.pinned.test.ts`, new, 7 tests. Real bridge, policy and `@moq/e2ee`; in-process origins; manual reader clock. Every `credential.consume` and every connector call is counted. A miss is made in six ways: no remote, a throw, aborted and resolving, aborted and rejecting, a remote after the deadline, nothing after the deadline.

| Test | Case | Asserted |
|---|---|---|
| K1 | 257 misses, the six ways in turn, no acceptance | no binding and no held generation after each miss; 257 connector calls; a healthy publisher accepted at the first offer; no `probe_refused` |
| K2 | an accepted epoch; an epoch above it that was reached and spent; then 257 misses | the spent epoch is bound once in all, also after it is offered again and fails again; its 60 s bar is C1's and three more misses do not move it; while barred it is not probed; the accepted epoch has one `accepted`, no `instance_ended`, and stays the mark; then a greater healthy epoch is accepted and the cache is empty |
| K3 | 256 epochs that were reached and spent | a new healthy epoch refused now, 61 s later and an hour later, each with `probe_refused` / `generation_limit`, the connector not called; nothing evicted; the first and last spent epoch still probed, each under its one generation |
| K4 | a remote after the deadline; nothing after the deadline | the remote closed once; C1's state identical before and after the late result; no report; nothing bound; the next healthy epoch accepted |
| K5 | a returned remote that says nothing, probed three times | bound once; one held generation (the limit of §12.3) |
| K6 | a connector call that never settles | nothing bound for its epoch; a healthy epoch is not tried while the call is outstanding, and is accepted when it settles |
| K7 | `close()` while a connector call is outstanding | C1's state identical from the step `close()` returned in; a remote that still comes is closed once; nothing bound |

A spent epoch in these tests is genuinely spent: a real generation of the reader's credential seals a manifest frame, and the connector returns it with one ciphertext byte flipped, so the open with that epoch's keys fails authentication. A frame sealed for another epoch does not do: the owned reader refuses it as `association` before any key is used.

**W1 changed** (`cc/c2-review.pinned.test.ts`). It announced three epochs at paths nothing is published on and expected three generations. The connector returns no remote for those, so that expectation asserted the defect. W1 now expects none there, and for its proof that acceptance releases what is below the mark it seeds three lower epochs that are reached (a broadcast announced at each path, with no manifest). V8 of the same file is unchanged and still passes: its 255 fillers are returned, empty remotes, which are reached epochs.

**On the bridge as it was:** K1, K2, K4 and K6 fail (run on it before the fix), and so do K7 and the new W1 with the binding put back before the connector call. K3, K5 and V8 pass there, as they should: they state what must not change.

**Each change made alone**, each test run by itself, the file put back:

| Changed | Tests that then fail |
|---|---|
| Bound before the connector is asked (as before) | K1, K2, K4, K6, K7, W1 |
| A remote that comes after the probe was given up is not closed | K1, K2, K4, K7 |
| No check that the probe is still wanted when the connector answers | K7 |
| No check for room before the connector is asked | K3 |
| A full cache drops its oldest entry | K3, V8 |
| A binding is not kept (made again at the next probe) | K2, K3, K5, W1, V8 |
| The limit reported as an ordinary ended probe | K3, V8 |

One line has no test: the refusal after the connector answered (`#generation` returning nothing with a remote in hand). Room is checked before the call and only the one live probe can bind, so it cannot be reached; it is kept so that the bridge fails closed if that ever stops being true.

### 12.5 For `offline()` (reconnect r3, commit S2)

`offline()` is not built here. What S2 can rely on, and where it goes:

1. **A probe given up before its connector answered holds nothing.** Before, it held a generation. Now the only thing such a probe owns is its record (`#probe`: the policy's subscription, a timer, an abort controller). `offline()` can end it exactly as `close()` and the deadline do: mark it done, abort, clear the timer, close its reader if it has one. Those steps are written twice today (`finish` inside `#startProbe`, and inline in `close()`); S2 will want them as one function.
2. **A probe given up after the remote was returned keeps its generation.** That is deliberate and `offline()` must not undo it: it must not clear the cache, and nothing may be reset on reconnect. Such entries go when a greater epoch is accepted.
3. **The outstanding connector call is one field, `#connecting`, written only in `#connect`.** Its completion is already fenced: the handler clears the field only if it still holds that same call, and a remote that arrives after the abort is closed and never reaches the probe (K4 and K7 run those lines). So detaching a stalled call is `this.#connecting = undefined` in `offline()`; the old call settling later then changes nothing. *Wrong, corrected 2026-12-26 (review P1, `mjolnir-wd8o`): the handler cleared the field under that condition and then called `#kick()` unconditionally, so an old call settling during the outage would have probed on a connection that was gone. Detaching alone is not enough; the completion is fenced as a whole (§13.5).*
4. **Its queued invocation is not fenced.** `#connect` invokes the connector from a microtask without looking at the signal, so a probe given up in the same step still has its connector called once, with an aborted signal. The check belongs on that line, with S2's test B1. *As built (§13.5) the line checks that the call still holds the slot, not the signal: a deadline that fires in the step that started the probe must still call the connector (`c2-review` W3).*
5. **K6 is the test S2 changes.** It states today's behaviour: a healthy epoch is not tried while an old call is outstanding. After `offline()` it is probed while the old promise is still pending. K6's other assertions stay: nothing is bound for the stuck epoch, before or after.
6. **A probe cut by a loss is still charged by C1 as a timeout** (r3 §4.7). This change does not alter what C1 charges.

### 12.6 What was checked

On the Mac of §5 (macOS, `aarch64-apple-darwin`, Bun 1.3.14, Node 26.3.0), 2026-12-26 and 27 local time.

- **The reviewer's probe**, copied into `cc/` and run unchanged. Before: P2a fails as in §12.1, P2b and P2c pass. After: all three pass; P2a's 256 misses hold 0 generations and the healthy publisher is accepted at the first offer with the 257th connector call.
- **Counts.** `cc/probe-capacity.pinned.test.ts` 7, new. `cc/c2-review.pinned.test.ts` 20, unchanged in number (W1 rewritten).
- **Repeats**, after the change, ten fresh runs of each file, one file per run: `probe-capacity` 7 of 7, `c2-review` 20 of 20, `session-close` 18 of 18, `owned-reader` 15 of 15, `bridge` 10 of 10, `c4-backfill` 69 of 69, in all ten. No failure in 60 runs.
- **The package's runner** (`cc/scripts/test.sh`) on `06cde8d1`: `ALL OK`. bun 586 of 586 in 23 files, node 462 of 462 in 14 files, runner-self 11, events 11, R1 harness 47, lifecycle 4, runner probes 19, page policy 2, header policy 2, probes 27, lowered-budget 5, vectors 7, strict TypeScript rc 0, page-build 1 run and 15 skipped for want of an artifact. Not run for want of inputs: page-parsers, watch-pinned, artifact-stage, artifact-acceptance, pinned-deps-mutants. The counts are higher than in §11.7 because the reconnect pacing module (`7c63afd5`, another change) landed in between.

**Not checked.**

- Nothing was run in a browser, through the relay or against production, and no artifact was built.
- The page does nothing new with `probe_refused` / `generation_limit` (bead `mjolnir-zyuz`).
- Whether the pinned library uses any key for a subscription that receives no frame was not examined; a returned, silent remote is counted as reached without that proof (§12.3).
- `offline()` and everything in §12.5 that is S2's.
- The precondition table of `proposal-2026-12-27-reconnect-r3.md` §3 still lists this item as open; that document was not edited here.

## 13. The capacity review's follow-ups, and `offline()` (2026-12-26, beads `mjolnir-wk4s`, `mjolnir-3a38`, `mjolnir-lp2s`, `mjolnir-zyuz`, `mjolnir-wd8o`)

The review of §12 (`reviews/2026-12-27-reader-capacity-fix-review.md`, on `06cde8d1`: accept with changes) left four items in the bridge and one for reconnect step S2. All five are in `cc/bridge.ts`. §13.1 to §13.4 change what a reader does today. §13.5 adds an operation that nothing calls yet.

### 13.1 A connector that answers after the deadline (`mjolnir-wk4s`, `347a3970`)

The probe's deadline is a timer. A connector that returned its remote after 1.5 s but before the timer was dispatched got its epoch bound and counted. Now the bridge reads the clock when the connector returns: at or past the deadline the remote is closed, C1 is ticked so that it applies the timeout, and the probe ends as `probe_timeout` with nothing bound. Test K8, four cases: at 1500 ms, at 1600 ms, the deadline already applied by a tick, and the control at 1499 ms, which is bound.

### 13.2 Three changes the gate did not catch (`mjolnir-3a38`, `d1e3ef2d`)

The reviewer changed the bridge three ways and the gate stayed green. Each now fails a test:

- acceptance clears every pending entry, not only those below the mark: **K9** (a spent epoch above the accepted one keeps its generation through the acceptance);
- the entry is dropped while the manifest open is pending and restored after: **K5, K9, K10** (the binding is there in the step the manifest track is opened; K5 holds the track open and silent and reads the count then);
- no backoff when the connector returns no remote, or throws: **K11**, one case each (the epoch is not probed again before 3 s).

K1 now reads three mirrored frames and K5 ends in `probe_timeout`, so that neither passes on a reader that binds late.

### 13.3 `close()` called from inside an acceptance (`mjolnir-lp2s`, `5a4f2d54`)

The handoff from probe to session aborted the connector's signal before the session was installed. A connector whose abort listener called `close()` found no session to end, and the acceptance then went on to install one on a closed bridge: one epoch stayed retained. The same happened with `close()` called from the `accepted` report.

The order is now: the bridge's own state and C1's first, other code last. Giving a probe up is one function in two halves, used by every exit: `#detach` (done, timer cleared, slot free; runs nobody else's code) and `#release` (close the reader, abort the signal). `finish` in the probe and `close()` both go through `#giveUp`, which is the two in order; they were written twice before. At the handoff the probe is detached, the session installed and reported, and only then is the signal aborted; `#accept` stops after its report if the session was ended from inside it. Test K12, two cases (from the abort listener, from the report): nothing retained, no policy call after `close()` returned.

### 13.4 A refusal that is not exhaustion (`mjolnir-zyuz`, the bridge's side, `8515e843`)

§12.3 called a full cache final. It is not: accepting any held epoch releases everything below it, and a refusal can come one step before such an acceptance. So the report now carries the run it belongs to:

- `probe_refused` with `reason: "generation_limit"` gains `since` (the reader's clock at the first refusal of the run), `refusals` (how many in the run) and `sustained` (the run has lasted `BRIDGE_LIMITS.exhaustedAfterMs`, 60 s, the length of C1's bar and window);
- a new report `capacity_restored { since, refusals }` when an acceptance leaves the cache below its limit, which ends the run;
- a getter `capacity`: `{ limit, held, refusedSince, refusals, sustained }`, the same facts on demand.

The next probe after an acceptance is started only after the accepted epoch has left the cache, so the room it made is there for it; K13 holds that order. Tests: K3 (a run of refusals read at once, 61 s later and an hour later, with its counts and `sustained`; then a held epoch is accepted, the run is reported as ended and the new epoch is accepted) and K13 (with the cache one short of full, a healthy epoch takes the last place and is accepted; a greater one offered meanwhile is probed after that acceptance and accepted; nothing is refused).

**Not built:** anything on the page. A page should treat `sustained: true`, or `capacity.sustained`, as exhaustion and one refusal as nothing to show. `mjolnir-zyuz` stays open for that.

### 13.5 `offline()` (reconnect r3, commit S2; `mjolnir-wd8o`)

`DecryptBridge.offline(): void`. The connection this reader read from is gone; the reader is kept for the next. The contract, the readings taken where r3 left a choice, the costs and the test list are in `proposal-2026-12-27-reconnect-r3.md`, "S2 implementation notes". In short:

- **Synchronous.** When it returns: C1 has heard `probeEnded`, `endInstance` and `reconcile([])`, once each and in that order; the bridge holds no probe, no session, no outstanding connector call and no timer; readers are closed, the connector's signal is aborted, and `probe_ended` and `instance_ended` have been reported, each at most once.
- **Idempotent.** A second call before the next `reconcile` does nothing at all.
- **Offline until `reconcile`.** `#kick()` does nothing while offline, so nothing is probed and the 250 ms timer is not set, whoever asks. `reconcile` is the only call that resumes.
- **Nothing is reset.** Epoch state, mirrors, marks, bars, backoffs, budgets, retries owed, the generations of reached epochs and the refusal run all stay.
- **The stuck connector call** (the review's P1). `#connecting` is held by identity. `offline()` empties it. The call's queued invocation asks whether it still holds the slot, and is skipped if not. Its completion asks the same before it frees the slot or kicks. That one test replaces both the old conditional clear and the unconditional kick the review found.

K6 changed as §12.5 said it would: with no loss, an outstanding call still blocks other epochs; after `offline()` and a `reconcile` a healthy epoch is accepted while the old promise is pending; nothing is ever bound for the stuck epoch.

Callers that never call `offline()` see no change: `c2-review`, `session-close`, `bridge`, `c2-errors`, `c5-order`, `c5-tamper`, `lite06`, `owned-reader` and `c4-backfill` pass as they were, and in `probe-capacity` only K6 was edited.

### 13.6 Changes to the bridge that the tests reject

One change at a time, each named test in its own process. "Equivalent" means the changed bridge behaves the same.

| Item | Change | Fails |
|---|---|---|
| wk4s | no deadline check when the connector returns | K8 at 1500, at 1600, ticked |
| wk4s | `>` for `>=` | K8 at 1500, ticked |
| wk4s | the late remote is not closed | K8, all three |
| wk4s | the check 1 ms early | K8 control |
| wk4s | no tick before the timeout is reported | **none: equivalent** (the kick that follows ticks) |
| 3a38 | acceptance clears every pending entry | K9 |
| 3a38 | the entry is dropped while the manifest open is pending | K5, K9, K10 |
| 3a38 | no backoff when the connector returns no remote | K11 (none) |
| 3a38 | no backoff when the connector throws | K11 (throws) |
| lp2s | the signal is aborted before the session is installed | K12 (abort listener) |
| lp2s | no check after the `accepted` report | K12 (report) |
| lp2s | `close()` does not give the probe up | K7, `session-close` |
| lp2s | a probe given up keeps its reader open | K5 |
| zyuz | the next probe starts before the accepted epoch leaves the cache | K13 |
| zyuz | a run never ends; always sustained; never sustained; a new run per refusal; the end not reported; the getter never sustained | K3, each |
| S2 | no idempotence guard | B1 accepted |
| S2 | the kick runs while offline | B1 accepted, from the acceptance |
| S2 | the pending kick timer is not cleared | B1 accepted, live probe, detached |
| S2 | the outstanding call is not detached | B1 two candidates, detached, inside; K6 |
| S2 | the queued invocation is not fenced | B1 two candidates |
| S2 | the completion is not fenced; a detached completion still kicks; still frees the slot | B1 detached, each |
| S2 | C1 is not told the probe ended | B1 live probe, two candidates, inside; B3 |
| S2 | C1 is not told the instance ended | B1 accepted and three more; B5 across offline; B2; B3; B4 |
| S2 | the candidates are not emptied | B1 accepted, live probe, inside |
| S2 | the probe is not detached; keeps its timer | B1 live probe, detached, inside and more |
| S2 | the session slot is kept | B1 accepted and two more; B5 across offline; B2; B3; B4 |
| S2 | the probe's reader and call are not released | B1 live probe, inside; B3 |
| S2 | the session is not torn down | B1 accepted, inside; B5 across offline |
| S2 | `probe_ended` not reported; `instance_ended` not reported | B1, several; B2; B4 |
| S2 | `reconcile` does not end offline | every S2 test, and K6 |
| S2 | offline is ended before C1 accepts the set | B1 accepted (the refused `reconcile`) |
| S2 | `offline()` forgets the generations | B1 live probe; B5 across offline |
| S2 | `offline()` releases the epoch state | B1 accepted, from the acceptance; B5 across offline; B2; B3; B4 |
| S2 | the cut probe is charged as an authentication failure | B1 live probe, two candidates, inside |
| S2 | `offline()` ends the refusal run | B5 across offline |
| S2 | the probe is released before C1 and the bridge are changed | B1 inside |
| S2 | the reports come before C1 and the bridge are changed | B1 inside |
| S2 | a detached call's late remote is not closed | B1 detached |
| S2 | a refusal run ends on any acceptance | B5 across offline |
| S2 | `offline()` kicks when it is done | six of the B1 tests |

The 29 S2 changes were run against the 26 tests the file had then and K6. Two tests were added afterwards (a deadline already past; two losses within 10 s); no change to the bridge was made for them and none of the 29 was rerun against them.

### 13.7 What was checked

On the Mac of §5 (macOS, `aarch64-apple-darwin`, Bun 1.3.14, Node 26.3.0), 2026-12-26 local time. Commits on `main`: `347a3970` (§13.1), `d1e3ef2d` (§13.2), `5a4f2d54` (§13.3), `8515e843` (§13.4); `82f10a61` (the probe fixtures move to `cc/support/probe-support.ts`, no test changed) and `3db7af57` (§13.5).

- **Each fix against the bridge before it.** K8: three of four fail on the bridge before `347a3970`, the control passes. K12: both fail on the bridge before `5a4f2d54`. The tests of §13.2 were written to fail under the reviewer's three changes, not against an earlier commit.
- **§13.6**, as stated there: every change fails a named test except the one marked equivalent; the bridge was restored byte for byte after each run.
- **Counts.** `cc/probe-capacity.pinned.test.ts` 18 (was 7). `cc/offline.pinned.test.ts` 28, new. The other reader suites unchanged in number and content: `c2-review` 20, `session-close` 18, `bridge` 10, `owned-reader` 15, `c4-backfill` 69, `lite06` 4, `c2-errors` 8, `c5-order` 16, `c5-tamper` 5.
- **Repeats** on the bridge of `3db7af57`, ten fresh runs of each file, one file per run: `offline` 10 of 10 (at 26 tests, and again 10 of 10 at 28), `probe-capacity` 10 of 10, `c2-review` 10 of 10, `session-close` 10 of 10, `owned-reader` 10 of 10, `bridge` 10 of 10, `c4-backfill` 10 of 10, `lite06` 10 of 10. No failure in 90 runs. Another agent's test run was using the machine during part of this.
- **The package's runner** (`cc/scripts/test.sh`). On the tree of `8515e843` before its rebase: `ALL OK`, bun 597 of 597 in 23 files, node 462 of 462 in 14 files. On `3db7af57` with only these two documents changed on top: `ALL OK`, bun 677 of 677 in 24 files, node 539 of 539 in 14 files, runner-self 11, events 11, R1 harness 47, lifecycle 4, runner probes 19, page policy 2, header policy 2, probes 27, lowered-budget 5, vectors 7, strict TypeScript rc 0, page-build 1 run and 15 skipped for want of an artifact. Not run for want of inputs: page-parsers, watch-pinned, artifact-stage, artifact-acceptance, pinned-deps-mutants. The counts rose between the two runs mostly through other agents' changes to the page and session suites.

**Not checked.**

- Nothing was run in a browser, through the relay or against production, and no artifact was built. `cc/bridge.ts` is a page source, so `sources_sha256` moved with each of these commits.
- Nothing calls `offline()`. The loss step, the feed's fence and the page are S3, S6 and S8.
- B4's clause "delayed in-window media is delivered" is not shown across `offline()`, and r2's other B4 repetitions are not built (the S2 notes say why).
- A late authentication-failure report for a probe that `offline()` cut is fenced in the bridge by the check every probe exit already had; no test drives one across `offline()`.
- The two tests added after the run of §13.6 were not run against its 29 changes.
- The page shows nothing for `probe_refused.sustained`, `capacity_restored` or `capacity` (`mjolnir-zyuz`, open).

## 14. The review of S2 (2026-12-27; beads `mjolnir-gerk`, `mjolnir-oqx9`, `mjolnir-lbq6`, `mjolnir-zyuz`, `mjolnir-nrtl`, `mjolnir-ujhd`, `mjolnir-tpwg`)

Review: `reviews/2026-12-27-reconnect-s2-offline-review.md` (accept with changes, no P0, every finding "before S6"). `cc/` is `clients/call-crypto/`. `offline()`'s contract (§13.5, and the S2 notes of `proposal-2026-12-27-reconnect-r3.md`) is unchanged by anything here. The S2 notes carry an amendment of the same date.

### 14.1 One order on every exit (`mjolnir-gerk`, `mjolnir-oqx9`; `757bcc98`)

§13.5 gave `offline()` an order: the bridge's state and C1's first, then readers closed and the signal aborted, then reports. The review showed that the bridge's other exits did not have it, and that a callback could therefore find, or leave, half a transition. The fix is not a set of patches at the reviewer's reproductions. It is the same order on every exit, written once at the head of `DecryptBridge` ("Calling out"):

1. **commit.** The C1 call, then the bridge's own state: the slot (`#probe`, `#session`, `#connecting`) is given up or handed over, the session is marked ended and its timers are cleared. No foreign code runs in this step. Two helpers do nothing else and call nobody: `#detach(probe)` and `#detachSession(session)` (which replaces `#teardown`: the reader is now closed by the caller, after it).
2. **release.** The reader is closed and the connector's signal aborted (`#release`, `reader.close()`).
3. **report.** After 1 and 2.
4. **continue.** Work that follows a report is done only if the session the report was for is still live: `#say(session, e)` reports and answers that question. The next probe (`#kick`) is asked for last.

Where the review's cases were, and what each is now:

| Exit | Before | Now |
|---|---|---|
| A greater epoch is accepted (`#accept`) | the previous reader was closed before the new session was installed; a previous remote that called `offline()` or `close()` from its `close` found nothing to end, and the acceptance went on to read (`mjolnir-gerk`) | the previous session is ended inside, the lower epochs are taken out, the new session is installed and the refusal run cleared; then the previous reader is closed and the lower epochs released; then the session is looked at again. A call from the previous remote ends the new instance |
| A probe fails or ends (`#startProbe`, catch) | the probe's reader was closed first; a remote that took the reader offline from there made C1 hear `probeEnded` before `rejectCandidate`: a 3 s backoff in place of a 60 s bar | C1 hears the outcome; `finish` detaches, closes a remote that was never opened, releases, reports, kicks |
| A remote arrives at the deadline | closed before C1's tick; a call from its `close` ended the probe as an end, and a tick followed after `offline()` had returned | tick, then `finish` with the remote |
| The instance ends by the bridge's finding (`#endSession`) | reported before the slot was cleared; `offline()` from the `instance_ended` report ended it again: two `endInstance`, two reports | `endInstance`, `#detachSession`, slot, reader closed, reports, kick |
| `offline()` with a probe and a session | the probe was released before the session's timers were cleared; an abort listener saw them pending | both detached, then both released |
| After `manifest_applied` | the snapshot's names were admitted for an instance the callback had ended: two C1 `track` calls, two `track_refused`, an empty mirror announced | not applied; `#applySnapshot` also looks after every step in it that can call out |
| After `track_failed` | the retry timer (60 001 ms) was set, or the replacement asked of C1, for an instance the callback had ended | the failure, the subscription's removal and the retry's timer are recorded before the track is closed and before the report; the replacement is asked for after the report, on a live instance only |
| The manifest's owed retry at acceptance | its timer was set after the report | timer, then the probe's subscription closed, then the report if the instance is live |
| A report callback throws | the exception left `#accept` and skipped the abort of the connector's signal | `#emit` discards what a callback throws; the abort is also in a `finally` |

**Reports that are not made.** A report about a session that another call ended in the meantime is not made: the end was reported by whoever ended it. Three consequences a page can see, all stated in the S2 notes: an `instance_ended` can come for an epoch whose `accepted` was never reported (the previous remote took the reader offline during the handoff); `capacity_restored` is absent when the `accepted` callback ended the instance; a probe's outcome and an instance's end are still each reported exactly once. `offline()`'s own two reports are made as before.

**What was kept as the review found it.** The invocation fence is the slot's identity, not the signal (the reviewer confirmed W3 needs that). The order `accepted` then `capacity_restored` is kept; the run is cleared before either.

### 14.2 Every place the bridge calls out

"Final" means: C1 has heard the outcome of the transition, and the bridge's slots, flags and timers are the ones it will have when the transition is over. Line references are to `cc/bridge.ts` at `757bcc98`.

| # | Call-out | Where | State when it is called | After it returns |
|---|---|---|---|---|
| 1 | report: `probe_timeout`, `probe_ended`, `probe_failed`, `probe_refused` | `finish` in `#startProbe` | final: C1 told, probe detached, its timer cleared, reader closed, signal aborted | `#kick` only (does nothing if offline or closed) |
| 2 | report: `accepted` | `#accept` | final: new session installed, previous one ended and its reader closed, lower epochs released, refusal run cleared | `#say`: nothing more if the session ended |
| 3 | report: `capacity_restored` | `#accept` | as 2; not made if 2's callback ended the session | `#say` |
| 4 | report: `track_refused` (manifest, `retry_wait`) | `#accept` | final for the wait: retry time and timer set, the probe's subscription closed; made only on a live session | returns |
| 5 | reports: `track_refused` then `instance_ended` | `#endSession` (manifest refused a handle, manifest ended, session closed under a track) | final: `endInstance`, session detached, slot empty, reader closed | `#kick` |
| 6 | report: `manifest_applied` | `#manifestFrame` | the gate holds the snapshot; no name admitted yet | `#say`; `#applySnapshot` looks again at its head and at each name |
| 7 | reports: `frame_refused`, `manifest_refused` (manifest) | `#manifestFrame` | nothing changed by the refusal | returns; the read loop looks before the next frame |
| 8 | report: `track_parked` | `#park` | final for the name: parked, retry timer cancelled, subscription detached and closed; made only on a live session | `#applySnapshot` looks |
| 9 | report: metadata difference | `#updateMeta`, `#runTrack`, `info()` | metadata stored | each caller looks before its next step |
| 10 | report: `track_refused` (name: C1's refusal, `exhausted`, `reopen_rate`, `retry_wait`) | `#applySnapshot`, `#reopen`, `#runTrack`, `#trackFailed` | C1's answer is recorded; nothing is pending for the name except a retry timer already set | returns to a loop that looks |
| 11 | report: `track_reopened` | `#reopen` | final for the re-open: its time counted, the name listed, an owed retry time recorded | `#say` before the subscription or the retry is started |
| 12 | report: `track_refreshed` | `#rules` | old subscription detached and closed, loss record cleared | `#say` before the replacement is started |
| 13 | report: `frame_refused` (media) | `#readGroup` | no mark moved | the loop looks before the next frame |
| 14 | report: `track_exhausted` | `#readGroup` | final: name marked exhausted, mirror group ended, subscription detached and closed; made only on a live session | returns |
| 15 | report: `group_ended` | `#readGroup` | mirror group ended | `#say` before the loss is recorded |
| 16 | report: `track_failed` | `#trackFailed` | final for the failure: C1's `trackFailure` taken, failure recorded, subscription detached, the clocked retry's time and timer set, the failed track closed | `#say`; the replacement C1 allowed is asked for only then |
| 17 | reports: `probe_ended`, `instance_ended` | `offline()` | final: C1's three calls, no probe, no session, no outstanding call, no timer, readers closed, signal aborted, offline | returns (the reviewed contract) |
| 18 | the connector, `connect(epoch, signal)` | `#connect`, in a microtask | at rest: the probe holds the slot (or was given up, with the signal already aborted); not called at all if `offline()` detached the call first | its promise's continuation asks whether the probe is done and whether the call still holds the slot |
| 19 | abort listeners of the connector's signal | `#release` (from `finish`, `offline()`, `close()`); the handoff in `#startProbe` | `#release`: final, after commit. Handoff: after `#accept` returned, in a `finally`: the session is installed, or already ended by a callback | `finish` reports and kicks; the handoff kicks |
| 20 | a remote's `close()`: one never opened | `finish` (late remote; second refusal line); `#connect` (a remote that arrives after the abort); the given-up paths of `#startProbe` | final: the probe is detached and C1 told before `finish` closes it; the other two run at a microtask with nothing in progress | `finish` goes on to release, report, kick; the others return |
| 21 | a reader's `close()` (the remote, and every subscription it made) | the probe's: `#release`. The previous instance's: `#accept`. The session's: `#endSession`, `offline()`, `close()` | final in each: the owner was detached and its slot emptied or handed over first | `#accept` looks at the new session; the others report |
| 22 | a subscription's `close()` | `#park`, `#rules` (replacement), `#readGroup` (exhausted), `#trackFailed`, `#accept` (the probe's manifest subscription, with its first group) | the name's `track` is detached first; in `#trackFailed` and `#accept` the retry timer is set first | each looks at the session before it reports or goes on |
| 23 | a subscription's `floor()` (the remote's range) | `#runTrack`, `#rules`, `#readGroup` | at rest between two frames or two groups | `#rules` looks; the loops look before their next step |
| 24 | `reader.open` (the remote's `track().subscribe`), and every read: `recvGroup`, `read`, `info`, `arrived`, `room` | at an `await` | at rest: nothing of a transition is in progress across an `await` | every continuation asks whether its probe is done, its session ended, its handle current and its subscription the name's present one |
| 25 | a group's `close()` | `finally` of the read loops; the given-up paths | at rest | returns |
| 26 | the local origin: `route`, `createTrack`, `createGroup`, `writeFrame`, `finish`, `abort`, `announce`; and `out.close`, `withdraw` | `#applySnapshot`, `#mirror`, `#mirrorGroup`, `#write`, `#endMirrorGroup`; `#releaseEpoch` | writes: mid-step, by design (a frame is marked in the step that writes it). `announce`: after a look at the session. `#releaseEpoch`: after the epoch's state has left the bridge's table | not guarded further: see below |
| 27 | `credential.consume(epoch)` | `#generation`, with a remote for the epoch in hand | the probe holds the slot; the generation is recorded when it returns | the probe looks after its manifest open, and closes its reader if it was given up |
| 28 | `timers.set`, `timers.clear`, `now()` | everywhere | any | not guarded: see below |

**Two classes the rule does not cover, on purpose.** Rows 26 and 28. The local origin is the pinned library's object on an origin the caller must never attach to a session; its consumers are woken asynchronously by the pin, and a frame's write has to stay in the step that marks it (C5). The timers and the clock are injected infrastructure and are called in the middle of commits. A `timers.set` or a `now()` that called back into the bridge would be outside what this reader supports; nothing in the package does. Row 27 is the caller's credential (the pinned `Credential`): a call back from it finds a live probe that has not recorded its generation yet; the probe then opens and immediately closes a reader. Not tested.

### 14.3 One wake, and capacity inside the acceptance (`mjolnir-lbq6`, `mjolnir-zyuz`; `757bcc98`)

- **`mjolnir-lbq6`.** `#kick` armed its 250 ms wake after it started a probe. A probe refused in the step that starts it (no room) asks for the next probe from inside that step, which armed a wake; the outer `#kick` then armed a second and lost the handle of the first, and `offline()` cleared one. The wake is now armed before the probe is started, never after, so the wake that stands when `#kick` returns is the last one armed, or none. Not a de-duplication flag: there is one place a wake is set.
- **`mjolnir-zyuz`, the bridge's side.** The run of refusals was cleared after `accepted` had been reported, so the `capacity` getter read `sustained: true` inside that callback although room had been made. It is cleared in the commit step. An acceptance that frees no room (the same mark again, a full cache above it) keeps the run, as before. The bead stays open for the page.

### 14.4 C1: `reconcile` at a full table (`mjolnir-nrtl`; `0e622aea`)

In `cc/reader-policy.ts`, not the bridge. `reconcile` marked only the unlisted records unavailable and then admitted the set's epochs. `#admit` into a full table (256) forgets the withdrawn records whose wait has run out, and after `reconcile([])` every record is withdrawn. So the first new epoch of the next connection's set evicted a record the same set listed a moment later, which then came back as new, without the count of its timeouts: 3 s for its second miss where C1's rule is 6 s. One line: every existing record's availability is set from the incoming set before any admission (`c.available = kept.has(e)`). Nothing else in C1 is changed; bars and generations are separate tables and were not affected. C1's own suites (`cc/reader-policy.test.ts`, `cc/reader-policy.random.test.ts`) pass unchanged, 109 of 109 under bun.

### 14.5 The reproductions, the retention checks and the amendment (`mjolnir-ujhd`, `mjolnir-tpwg`; `8ecdf24d`, `34990034`)

No change to the bridge. Five tests in `cc/offline.pinned.test.ts`, each written against one of the five changes that passed all 28 tests in the review:

- **A group delayed across the loss** (B4, on the pinned Lite pair, publisher `maxAge` 30 s). The S2 notes said this could not be shown here; that was wrong and is corrected there. The two groups already delivered are refused when the second session offers them again, as `mirror_group` and not `duplicate`: their mirror groups were finished, and the mirror takes a group number once.
- **A late authentication failure for a cut probe** (B3).
- **C1's bar and the manifest gate across `offline()`**, in one test; **the re-open history**, in another, with the hand-driven publisher of `cc/c2-review.pinned.test.ts` W2 copied into the file.

The specification amendment (a detached connector promise can retain a closed reader; a page adapter must settle an aborted call promptly; where S4 and S6 must satisfy it) is in the S2 notes, "Amended after the review of S2".

### 14.6 Changes that the tests reject

One change at a time to `cc/bridge.ts` or `cc/reader-policy.ts`, then `cc/offline.pinned.test.ts` (37), `cc/callouts.pinned.test.ts` (12) and `cc/probe-capacity.pinned.test.ts` (18) run whole, in three processes; for a change to C1 also `cc/reader-policy.test.ts`. The sources were restored byte for byte after each. A baseline of three rounds with no change, under the same load, had no failure. Each file was stopped at its first failing test (`bun test --bail`), so "fails" names the first failing test of each file, in file order, and not every test that fails; a change that hangs a test fails it at that test's own timeout.

The 29 changes of §13.6, rewritten for the code as it is now and run against the final test files (the fifteenth is two changes now that the teardown is two steps):

| Change | Fails |
|---|---|
| no idempotence guard | B1 accepted; G1 |
| the kick runs while offline | B1 accepted; G1 |
| the pending kick timer is not cleared | B1 accepted; G1 |
| the outstanding call is not detached | B1 two candidates; K6 |
| the queued invocation is not fenced | B1 two candidates |
| the completion is not fenced; a detached completion still kicks; still frees the slot | B1 detached, each |
| C1 is not told the probe ended | B1 live probe; O4 |
| C1 is not told the instance ended | B1 accepted; G1 |
| the candidates are not emptied | B1 accepted; G1 |
| the probe is not detached | B1 live probe; O4 |
| the session slot is kept | B1 accepted; G1 |
| the probe's reader and call are not released | B1 live probe; O4 |
| the session's reader is not closed | B1 `close()` from the abort listener inside `offline()`; O8 |
| the session is not ended inside the bridge (flag, timers) | B1 accepted; G1 |
| `probe_ended` not reported | B1 live probe |
| `instance_ended` not reported | B1 accepted; G1 |
| `reconcile` does not end offline | B1 accepted; G1; K6 |
| offline is ended before C1 accepts the set | B1 accepted |
| `offline()` forgets the generations | B1 live probe; B5 at a full cache |
| `offline()` releases the epoch state | B1 accepted; G1 |
| the cut probe is charged as an authentication failure | B1 live probe |
| `offline()` ends the refusal run | B5 across offline; B5 at a full cache |
| the probe is released before C1 and the bridge are changed | B1 `close()` from the abort listener inside `offline()`; O4 |
| the reports come before C1 and the bridge are changed | B1 `close()` from the abort listener inside `offline()` |
| a detached call's late remote is not closed | B1 detached; K1 |
| a detached probe keeps its timer | B1 accepted; G1 |
| a refusal run ends on any acceptance | B5 across offline |
| `offline()` kicks when it is done | B1 accepted; G1 |

The changes this review adds:

| Bead | Change | Fails |
|---|---|---|
| gerk | the previous reader is closed before the new session is installed | G1 |
| gerk | no look at the session after the previous reader was closed | G1 |
| gerk | the previous session is not ended inside before its reader is closed | G1 |
| oqx9 | a failed probe's reader is closed before C1 hears the outcome | O1 |
| oqx9 | `finish` releases before it detaches | O1 |
| oqx9 | `finish` reports before it releases | O1 |
| oqx9 | a late remote is closed before C1's tick | O2; K8 |
| oqx9 | `#endSession` closes the reader before C1 and the slot | O7 |
| oqx9 | `#endSession` reports before C1 and the slot | O3 |
| oqx9 | `#endSession` reports before the reader is closed | O7 |
| oqx9 | `offline()` closes the session's reader before the session is ended inside | O8 |
| oqx9 | `offline()` releases the probe before the session is ended inside | B1 `close()` from the abort listener inside `offline()`; O4 |
| oqx9 | no look at the session after `manifest_applied`: the `#say` alone | **none: one of three guards** |
| oqx9 | the same, and none at the head of `#applySnapshot` | **none: two of three guards** |
| oqx9 | the same, and none before a name is admitted (all three) | O5 |
| oqx9 | a failed track's retry is scheduled after its report | **none: `#scheduleRetry` looks itself** |
| oqx9 | the same, and `#scheduleRetry` does not look | B2 video, seventh failure from the report |
| oqx9 | `#scheduleRetry` does not look (every caller still does) | **none: the second of two guards** |
| oqx9 | a failed track is replaced without a look at the session | O9 |
| oqx9 | the manifest's owed retry is scheduled after its report, unguarded | B2 manifest, from the `track_refused` of the next acceptance |
| oqx9 | a report's exception is not isolated | O6 |
| oqx9 | the abort is not in a `finally` (reports isolated) | **none: nothing can throw there while reports are isolated** |
| oqx9 | neither isolated nor in a `finally` | O6 |
| oqx9 | the signal is aborted before the session is installed | B1 from the abort listener; K12 |
| oqx9 | the probe is not detached before the handoff | B1 accepted; G1; K3 |
| oqx9 | nothing looks at the session after `accepted` | B1 from the acceptance; B5 at a full cache; K12 |
| oqx9 | a mirror is announced without a look at the session | **none: not reached** |
| oqx9 | any late failure is passed to C1 for a probe given up | B1 live probe |
| lbq6 | the wake is armed after the probe is started | B5 at a full cache |
| zyuz | the run is cleared after `accepted`; after both reports | B5 at a full cache; K3, each |
| zyuz | `capacity_restored` is reported for a session the `accepted` callback ended | B5 at a full cache |
| nrtl | `reconcile` marks only the unlisted (the line before the fix) | B1, the table full |
| tpwg | an empty reconciliation clears C1's bars | B1 keeps the bar and the gate; O1; K9 |
| tpwg | `offline()` replaces the accepted epoch's manifest gate | B1 keeps the bar and the gate |
| tpwg | `offline()` clears the re-open history | B1 keeps the re-open history |
| ujhd | a late authentication failure reaches C1 for a probe given up | B3 late failure |
| ujhd | a resubscription resumes at the mark, not the mark less the window | B4 delayed group |

68 changes; 62 fail a named test. The six that fail none:

- Five are one guard of two or three on the same path (`session.ended` is looked at after the report, at the head of the helper the report leads to, and at each step in it; a retry's timer looks before it is set and its caller looks before it asks). Removing one changes nothing; the change that removes all of them on the path is in the table and fails. They are kept as written: each guard is at a place a call-out returns to.
- **One is not reached**: the look before `route.announce()`. The session can have ended there only if the last name of an epoch's first snapshot was refused by C1 and that report's callback took the reader offline; a name is refused at its first listing only at C1's limit of 128 names an instance, which one manifest (32 entries) cannot reach before the first announce. I found no other input. The guard is kept as the last line before a call-out.

**The tests against the sources before the fixes** (`886907ed`): `callouts` 11 of 12 fail (O8 passes: `offline()` already cleared the session's timers before it closed the reader; the test is there for the change in the table above). `offline`: the table-full case and the three B2 cases from inside a report fail; the five tests of §14.5 pass, as they are meant to (they pin behaviour that was right, each against its own change in the table). K3 fails on its new clause.

### 14.7 What was checked

On the Mac of §5 (macOS, `aarch64-apple-darwin`, Bun 1.3.14, Node 26.3.0), 2026-12-27. Commits on `main`: `757bcc98` (§14.1 to §14.3: one change to the bridge's order, four beads), `0e622aea` (§14.4), `8ecdf24d` and `34990034` (§14.5). The bridge findings are one commit because they are one change: the reviewer's cases are the same missing order at different exits, and a commit per case would have had no state in which the rule held.

- **Against the sources before the fixes** (`886907ed`, both files swapped in, then restored): as §14.6 says. `cc/callouts.pinned.test.ts` 11 of 12 fail; `cc/offline.pinned.test.ts` 4 of 37 fail (the table-full case and the three B2 cases); K3 fails.
- **§14.6**: 68 changes, every one run against the final test files (`cc/offline` 37, `cc/callouts` 12, `cc/probe-capacity` 18). 62 fail a named test; the six that fail none are named there with the reason. The run was made twice for 37 of them: four tests were added and one assertion narrowed after the first run showed five orders that no test looked at from inside the callback (O7, O8, O9, a clause in O1, and the three-guard change for O5).
- **Two faults in the new tests themselves**, found by repeating them and fixed before the counts below: G1 read every report since the greater epoch was listed, and the previous instance's publisher can refresh its manifest in that time (1 failure in 5 runs); O4 required four timers pending where three are certain (1 in 12). Neither was a fault of the bridge.
- **Counts.** `cc/callouts.pinned.test.ts` 12, new. `cc/offline.pinned.test.ts` 37 (was 28). `cc/probe-capacity.pinned.test.ts` 18 (K3 gained a clause). Unchanged in number and content: `c2-review` 20, `session-close` 18, `bridge` 10, `owned-reader` 15, `c4-backfill` 69, `lite06` 4, `c2-errors` 8, `c5-order` 16, `c5-tamper` 5; C1's `reader-policy.test.ts` and `reader-policy.random.test.ts`, 109 under bun.
- **Repeats** on the final sources, ten fresh runs of each file, one file per run, nothing else running: `offline` 10 of 10, `callouts` 10 of 10, `probe-capacity` 10 of 10, `c2-review` 10 of 10, `session-close` 10 of 10, `owned-reader` 10 of 10, `bridge` 10 of 10, `c4-backfill` 10 of 10, `lite06` 10 of 10. No failure in 90 runs.
- **The package's runner** (`cc/scripts/test.sh`), on the four commits rebased onto `main` as it was then (`c2f9d1ac`), with only this document and the S2 notes changed on top, nothing else running: `ALL OK`. bun 738 of 738 in 25 files, node 579 of 579 in 14 files, runner-self 11, events 11, R1 harness 47, lifecycle 4, runner probes 19, page policy 2, header policy 2, probes 27, lowered-budget 5, vectors 7, page-build 1 with 15 skipped (no artifact), tsc 0. Not run for want of their inputs on this machine: page-parsers, watch-pinned, artifact-stage, artifact-acceptance, pinned-deps-mutants.

**Not checked, and not changed.**

- Nothing was run in a browser, through the relay or against production, and no artifact was built. `cc/bridge.ts` and `cc/reader-policy.ts` are page sources, so `sources_sha256` moved.
- Nothing calls `offline()` yet. The requirement on page adapters (S2 notes, "A detached call can retain the reader") is stated and not tested here: there is no adapter to test it on before S4. The reviewer's three collection runs were not repeated.
- Rows 26 to 28 of §14.2 (the local origin, the credential, the timers and the clock) are not covered by the rule and have no test of a call back from them.
- The guard before `route.announce()` is not reached by any test (§14.6).
- The second capacity check in `#startProbe` (after the connector returned) is unreachable (the comment at the site says why); it was reordered with the rest and has no test.
- A manifest subscription that fails authentication is not closed by `#trackFailed` (the manifest has no `media` entry): it stays open, unread, beside its replacement until the instance ends. This was so before S2, is bounded by C1's six replacements a minute, and is not changed here (`mjolnir-oqi4`).
- The page shows nothing for `probe_refused.sustained`, `capacity_restored` or `capacity` (`mjolnir-zyuz`, open for the page).

## 15. The review of the call-out order (2026-12-27; beads `mjolnir-rurh.9.2.9` to `.14`, `mjolnir-oqi4`)

Review: `reviews/2026-12-27-reader-callout-order-review.md` (accept with changes; the three P2 before reconnect S6). One commit, `cef9ecb8`, in `cc/bridge.ts` and `cc/owned-reader.ts`: the hunks of the seven beads interleave in the same functions. The rule of §14.1 is unchanged. What this section adds is what the rule did not say: what happens when the code released in step 2 throws, when the caller's own iterator calls back, and when the pin calls the remote by itself.

### 15.1 A close takes all its steps (`mjolnir-rurh.9.2.9`)

The reviewer's case: the previous instance's remote closes for real and then throws from `close()`. The exception left `#accept` after the new session was installed and before anything read it; the outer catch saw a detached probe and returned. The new instance was accepted by C1 and never played.

No close the reader makes can throw now, and none skips a later step:

- `cc/owned-reader.ts`: every close of a foreign object goes through one helper that discards what it throws (`quiet`): the broadcast, a raw subscription, the protected subscription, a group, an open in flight, and the three refusal paths of `recvGroup`. `ProtectedReader.close()`, `OwnedTrack.close()` and `OwnedGroup.close()` are stated to throw nothing.
- `cc/bridge.ts`: a remote that was never opened is closed through `shut` (in `finish`, for a late remote after the abort, and for a remote that arrives for a probe that is gone); a mirror's `close` and a route's `withdraw` in `#releaseEpoch` are isolated one by one, so a throwing mirror does not keep the epoch's other mirrors or its route.

The reviewer's alternative, "end the handoff explicitly", is not taken: with total closes the handoff simply continues, which is what a page wants from a remote whose teardown misbehaves. Tests X1 to X5 of `cc/callouts.pinned.test.ts` (a throwing previous remote: the new instance plays and the connector's signal is aborted; a failed probe: reported and aborted; a remote at the deadline; a late remote after the abort: the slot is free; a route that throws from `withdraw`), and P13 of `cc/owned-reader.pinned.test.ts`.

### 15.2 A `reconcile` that is overtaken (`mjolnir-rurh.9.2.10`)

`reconcile(active)` reads the caller's iterable inside C1's bounded pass. An iterator that called `offline()` and then yielded a path had the outer call publish availability and start a probe after the loss; with `close()` in its place, availability after close.

The bridge counts turns. `reconcile`, `offline()` and `close()` each take a new one (an `offline()` that finds the reader already offline too). The set is read through a wrapper that looks at the turn after every path and after the last; if another call has taken a turn, the pass is abandoned by an exception C1 does not catch, which is C1's own all-or-nothing path: nothing of the set is applied. The overtaken call returns `incomplete`, does not bring the reader online and asks for no probe. The nested call's effect stands: after a nested `offline()` the reader is offline, after a nested `reconcile(B)` the reader has B.

A set that is not iterable is passed to C1 unwrapped, so C1's refusals keep their words (R4). C1's pass stays bounded; the wrapper adds one comparison a path.

Tests R1 (three cases: the reader online and the iterator takes it offline before a path; offline already; offline in the iterator's last step), R2 (`close()`), R3 (a nested `reconcile`), R4 (C1's refusals unchanged), R5 (the check after each path, added when the mutation run showed R1 to R3 did not need it).

### 15.3 The pin's own calls (`mjolnir-rurh.9.2.11`)

Two cases, answered differently.

**A closed reader forwards nothing.** The pin's `Broadcast.Consumer.subscribe` awaits a name lookup and then calls `track(name).subscribe()` on the remote in one step. A reader closed in between (from the remote's `track()`, or while either lookup was pending) had `subscribe()` forwarded to a remote it no longer owned. The reader's proxy now refuses both `track` and `subscribe` when the reader is closed, before the remote is called. W2 (bridge), P14, P15 (reader).

**A loss delivered from inside the pin wins: decided, not changed.** On an authentication failure the pin closes the raw subscription with the error (`@moq/e2ee/src/group.ts`, `terminal.ts`) before the read rejects. A remote that takes the reader offline from that `close(error)` does so before the bridge has seen any failure: the probe ends as cut (`probe_ended`, 3 s, no bar), and the rejection that follows is a late result for a probe given up, which B3 forbids passing to C1. Deferring the remote's callback until the bridge had observed the failure would need the adapter to reorder the pin's calls; it does not. The cost is one authentication failure not charged when a loss arrives in the same step: the epoch is probed once more after 3 s and is barred then. W1 pins this, with the bar at the next failure. O1 keeps the other order: when the bridge has heard the failure and itself releases, the bar is set before the remote is closed.

### 15.4 The smaller findings

- **`mjolnir-rurh.9.2.12`.** `close()` left C1's probe record in place while the connector's signal was aborted. It ends the probe in C1 first, as `offline()` does. Test C1 (the policy's snapshot inside the abort listener and after).
- **`mjolnir-rurh.9.2.13`.** A thrown value is foreign too: its `message` and `name` can be getters. Every catch reads the error once, into plain values, before the guard that follows it, and never again; a value that throws when read is reported as `error` (`errName`). Tests E1 (manifest replacement), E2 (a group), E4 (a value that throws). The `TRACK_INFO` of a subscription that has been replaced is no longer compared with the manifest: E3.
- **`mjolnir-oqi4`.** The diagnosis in §14.7 is corrected by the review: the pin does end the raw manifest subscription; what accumulated was the reader's wrapper, one per failure, with no lifetime bound. The failed manifest subscription is now closed where a failed media one is, after the retry is recorded and before the report. M1: five failures across two of C1's windows, one subscription a name in the reader and on the remote after each, none after close.
- **`mjolnir-rurh.9.2.14`.** Of the six changes §14.6 lists as failing no test, the review showed three are observable. Two are now caught: O5 counts routes made on the local origin (a route was made after the terminal close), and both seventh-failure B2 cases read the retry's time and timer inside the report's callback, before the cut. The third, the handoff's `finally`, is covered differently: see §15.6.

### 15.5 §14.2 completed

The review's reading of the table is adopted. Corrections to rows, then the rows it lacked.

- **Rows 1 to 5, 17.** "Once" is **at most once**. A terminal `close()` suppresses the reports that had not been made, the end's included, and a supersession reports no separate end for the previous instance.
- **Row 16.** "The failed track closed" now includes a failed manifest subscription (§15.4).
- **Rows 20 to 22, 25.** What these closes throw is discarded, and the steps after them are taken (§15.1).
- **Rows 23, 24.** An `await` proves nothing about ownership. A read loop can ask a wrapper that was closed meanwhile for one more read; the wrapper refuses locally (`ReadRefused("closed")`) and the continuation's guard then ends the loop. Nothing reaches the remote.
- **Rows 26 to 28** are trusted dependencies, and the class comment of `DecryptBridge` now says so: the pinned local origin, the caller's credential, plain timers and a plain clock. A `consume` hook that closed the reader would find the generation recorded afterwards; not supported, not tested.

| # | Call-out | Where | State when it is called | After it returns |
|---|---|---|---|---|
| 29 | the caller's iterator, in `reconcile(active)` | C1's pass over the set | the call has taken its turn; nothing of the set is applied yet | the turn is looked at after each path and after the last; an overtaken call applies nothing and answers `incomplete` (§15.2) |
| 30 | a thrown value's `name`, `message`, `code` | every catch | whatever the failing step left | read once before the next guard; the guard then looks at the probe or session again (§15.4) |
| 31 | the remote's `track()` and `subscribe()`, called by the pin after its own name lookup | `reader.open`, inside the pin | at rest; the reader may have been closed meanwhile | a closed reader forwards neither (§15.3) |
| 32 | the raw subscription's `close(error)`, called by the pin before a read rejects | inside a read (row 24) | at rest, and **before** the bridge has seen the failure | a loss delivered there wins; the rejection is then a late result (§15.3) |

### 15.6 Changes that the tests reject

One change at a time to `cc/bridge.ts` or `cc/owned-reader.ts`, then `cc/offline.pinned.test.ts` (37), `cc/callouts.pinned.test.ts` (33) and `cc/owned-reader.pinned.test.ts` (18), each stopped at its first failure; the sources restored byte for byte after each.

| Bead | Change | Fails |
|---|---|---|
| 9.2.9 | reader close: the broadcast's close is not isolated | X1; P13 |
| 9.2.9 | reader close: an open in flight's raw close is not isolated | P13 |
| 9.2.9 | track close: the protected subscription's close; the raw one's | P13, each |
| 9.2.9 | group close is not isolated | P13 |
| 9.2.9 | open's failure path: the track's close; the raw close | P13, each |
| 9.2.9 | the cap refusal: the group's close | P13 |
| 9.2.9 | a group that arrives for a closed track: its close | **none: not reached** |
| 9.2.9 | the association refusal: the group's close | **none: not reached with a throwing close** |
| 9.2.9 | `finish`: an unopened remote's close is not isolated | X3 |
| 9.2.9 | `#connect`: a late remote's close is not isolated | X4 |
| 9.2.9 | `#startProbe`: a remote for a probe that is gone, close not isolated | **none: the catch around it already discards the throw** |
| 9.2.9 | `#releaseEpoch`: a mirror's close is not isolated | **none: not reached** |
| 9.2.9 | `#releaseEpoch`: the route's withdraw is not isolated | X5 |
| 9.2.10 | no check after a path of the set | R5 |
| 9.2.10 | no check after the last step of the set | R1 (last step) |
| 9.2.10 | an `offline()` that finds the reader offline does not overtake | R1 |
| 9.2.10 | `close()` does not overtake | R2 |
| 9.2.10 | a nested `reconcile` does not overtake | R3 |
| 9.2.10 | an overtaken call throws | R1 |
| 9.2.10 | every set is wrapped, also one C1 would refuse | R4 |
| 9.2.10 | an overtaken call still brings the reader online | R1 |
| 9.2.11 | `track()` is forwarded by a closed reader | P15 |
| 9.2.11 | `subscribe()` is forwarded by a closed reader | W2; P14 |
| 9.2.12 | `close()` leaves the probe in C1 | C1 |
| 9.2.13 | a group's error is read after the guard | E2 |
| 9.2.13 | a failed track's error is read when it is reported | E1 |
| 9.2.13 | an old subscription's info is compared while the instance lives | E3 |
| 9.2.13 | an error that cannot be read is not caught | E4 |
| 9.2.13 | the probe's error is read after the look at the probe | **none: see below** |
| 9.2.13 | the manifest's error is read after the guard | **none: see below** |
| oqi4 | the failed manifest subscription is not released | M1 |
| 9.2.14 | no look at the session after `manifest_applied` (both guards) | O5 (was: none) |
| 9.2.14 | the retry of a failed track is scheduled after its report | B2 video, seventh failure (was: none) |
| 9.2.14 | the abort of the connector's signal is not in a `finally` | **none: see below** |

38 changes (the rows marked "each" are two); 31 fail a named test. The seven that fail none:

- **Three closes not reached with a throwing object.** A group that arrives for a track closed meanwhile, the group of an association refusal, and a mirror's `close` on the local origin. The first two need a remote that throws from a group's `close` on a path the reader's tests reach only with a well-behaved group; the third is the pinned local origin (row 26). They use the same helper as the eight closes that are caught.
- **One is equivalent**: the remote that arrives for a probe that is gone is closed inside a `try` whose catch already discards.
- **Two error reads** (the probe's, the manifest's). Reading the error after the guard changes what is observable only if the read calls back and the guard would then have passed; in the probe's case the result is a C1 call that C1 refuses (the handle is dead), in the manifest's the error kinds the tests can raise read the same before and after. Kept in the order the rule gives.
- **The handoff's `finally`.** The review showed this one with a throwing previous close: the new signal stayed un-aborted. With §15.1 nothing in `#accept` throws any more, so removing the `finally` again changes nothing a test sees; X1 asserts the abort directly for the reviewer's case. The `finally` is kept: it is the last line of defence for an exception nobody foresaw, and it costs nothing.

**The new tests against the sources before the fix** (`f2cd4b9e`'s `bridge.ts` and `owned-reader.ts` swapped in, then restored): X1 to X4 fail and P13 fails (9.2.9); R1 twice, R2 and R3 fail, R4 passes, as a guard of C1's refusal words must (9.2.10); W2, P14 and P15 fail, W1 passes, as a test of a decision that changes nothing must (9.2.11); C1, E1, E2, E3 and M1 fail. X5, R5, E4 and O5b were added after that run, each against the change that it catches in the table (O5b beside O5).

### 15.7 What was checked

On the Mac of §5 (Bun 1.3.14, Node 26.3.0), 2026-12-27.

- **Counts.** `cc/callouts.pinned.test.ts` 33 (was 12). `cc/owned-reader.pinned.test.ts` 18 (was 15). `cc/offline.pinned.test.ts` 37, two tests strengthened.
- **§15.6**: 38 changes, 31 caught, 7 named with the reason. The change "no check after a path of the set" was caught only after R5 was added and was rerun.
- **Repeats** on the final sources, ten fresh runs of each file, nothing else running: `callouts`, `owned-reader`, `offline`, `probe-capacity`, `session-close`, `c2-review`, `bridge`: 70 of 70.
- **The package's runner** (`cc/scripts/test.sh`) on `cef9ecb8` with the two commits after it (`23406682`, `8361b3c2`), rebased on `main` at `2eecd91d`, nothing else running: `ALL OK`. bun 809 of 809 in 27 files and one declared skip, node 663 of 663 in 16 files, the other steps as in §14.7, tsc 0, the pinned tree verified (1,379 files). Not run for want of their inputs: page-parsers, watch-pinned, artifact-stage, artifact-acceptance, pinned-deps-mutants.
- **The runner was red on `main` before `23406682`** for a reason outside the reader: under Bun 1.3.14 `t.skip()` inside a test throws, so the collection probe of `cc/call/session.test.ts` (`mjolnir-hqdn.11`) failed where its author listed a skip. The skip was moved to the test's options; nothing else in that file was touched.

**Not checked, and not changed.** No browser, relay, production or artifact; `sources_sha256` moved. Rows 26 to 28 have no test of a call back from them. The three closes of §15.6 that are not reached. A report callback that returns a rejected promise is not caught by `#emit` (the review's note on decision 3): a page must not return one.
