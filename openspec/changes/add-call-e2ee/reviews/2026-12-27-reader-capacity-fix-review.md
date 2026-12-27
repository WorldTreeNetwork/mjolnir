**Verdict — ACCEPT WITH CHANGES.**

**May this ship in a new page build for the owner's own testing? Yes.**

# Reader capacity review of `06cde8d1`

Reviewed against §12 at `5edde673` for `mjolnir-rurh.9.2.8` and `mjolnir-hfnd`. The call package is identical at both commits. Paths below start at `clients/call-crypto/`. Pin references start at `node_modules/@moq/e2ee/src/` unless marked otherwise.

The fix resolves F3's missed-path failure. I received three video frames in order after 257 mixed misses and measured the same accounting object across a failed open, a lower acceptance, 257 misses and a second failed open. I found no new loss of accounting, healthy-call breakage or case that strands someone who could receive before. No P0. The P1 below applies to the next reconnect step. S2 can build on the current allocation rule.

## Findings

### P1 · S2 must fence the wakeup and end the policy probe · mjolnir-wd8o

The assignment proposed in §12.5 point 3 is insufficient. At `bridge.ts:967–994` the identity check guards only the assignment. The completion calls `#kick()` even when its call no longer owns the field. On an idle, open bridge, that calls `nextCandidate(now)`, ticks C1 and sets another 250 ms timer (`bridge.ts:813–823`, `reader-policy.ts:552–555`). I timed out a pending connector, withdrew the candidate, stopped timer dispatch, advanced 800 ms and returned the old remote. It closed once and bound nothing. The policy clock advanced 800 ms and the bridge set a new 250 ms timer. K4 compares snapshots at the same time and cannot detect this. Today's wakeup is intentional for K6.

In S2, mark the reader offline before callbacks can run. Abort and detach the old call, guard both clearing **and kicking** by call identity, and suppress kicks until authoritative reconcile. Keep the close of a late remote. Check the signal before invoking the queued connector. End the live C1 probe once with `probeEnded(sub, now)`. Merely aborting like `close()` leaves the handle live. Test an old completion during offline and during a replacement call, including timer counts, clock, no old report and no change to the replacement. A never-settling connector blocks every later probe today, even with zero bindings. The page uses abort-aware `followConnector` (`page/call-session.ts:130`, `bridge.ts:1709–1739`), so K6 models a noncooperative adapter. Detachment is still required by B1 before reconnect relies on it.

### P2 · C1 can expire a probe before the bridge timer runs · mjolnir-wk4s

`gone()` means done or closed (`bridge.ts:878,890–895,908–924`). C1 expires at 1,500 ms. The bridge requests its timer at 1,501 ms and it may run later (`reader-policy.ts:544–550,612–619`). I held timer dispatch and returned a working remote at +1,600 ms. The reader bound one generation and ended without acceptance. At exactly +1,500 ms, even after a C1 tick had cleared its probe, I also saw one binding. This is conservative accounting, already possible before the fix. An answer after **abort** costs nothing. An answer after the **clock deadline** can still consume a slot.

Check elapsed time before binding. If expired, close the remote, apply the timeout once and finish without opening. Test both orderings with timers held. Do not refund a generation once work started.

### P2 · A full cache can recover, and one refusal can be transient · mjolnir-zyuz

§12.3 line 771 overstates finality. A full cache refuses **new** epochs indefinitely if none of the retained candidates ever succeeds. Elapsed time and reconnect cannot help then. A previously reached epoch can still authenticate, transfer to accepted state and free space (`bridge.ts:836–864,997–1022`). I filled 256 slots with distinct remotes whose manifest tracks stayed open without frames. A fresh publisher was refused. One retained epoch then succeeded without rebinding, leaving 255 slots occupied. The fresh publisher succeeded on retry.

There is also a transient refusal on both bridges. With 255 spent entries and a fresh probe budget, the connector for A synchronously offered a higher B. A bound the last slot. After authentication, `finish(undefined)` kicked B **before** `#accept` moved A and released the lower entries (`bridge.ts:879–887,941–947`). I saw `probe_refused(B, generation_limit)`, then `accepted(A)`, zero held, then acceptance of B after advancing 3.1 s. The refusal was at the precheck.

Correct the note and avoid making one event a permanent page error. Move the success kick after the transfer or recheck capacity on recovery. Keep working playback. For sustained exhaustion show the affected peer and an explicit fresh guest join, and warn owners that Leave destroys their copy. `page/peer-view.ts:113–143` records the reason but `page/ports.ts:298–324` offers no such recovery. Ship that handling with user-facing reconnect. Keep the conservative silent-remote rule. Exhaustion requires 256 distinct retained epochs. Repeated retries of one epoch use one slot. With C1 limited to 12 starts per rolling minute (`reader-policy.ts:47–55`), even the fastest fill takes at least 21 minutes.

### P2 · Test the retention boundary and backoff directly · mjolnir-3a38

K2 accepts below the spent epoch **before** spending it, then accepts above it. W1 seeds only lower entries (`probe-capacity.pinned.test.ts:220–266`, `c2-review.pinned.test.ts:433–465`). Both miss an accidental clear of higher entries during acceptance. K1 checks manifest acceptance, K2 observes the bar, and neither checks the immediate no-remote backoff. K5 waits for any outcome from an empty broadcast (`probe-capacity.pinned.test.ts:306–323`). In my run that fixture ended before I advanced time.

Add a lower acceptance between the two attempts at a spent higher epoch. Assert the retained count during raw subscription, the same binding and cumulative charges on reoffer, and `retryAt = now + 3000` on the first ordinary miss. Hold a real manifest track open through timeout for K5 and read a mirrored frame after K1. Scratch checks caught the surviving mutations below.

### P2 · Synchronous close during acceptance can restore closed state · mjolnir-lp2s

On both bridges I installed a connector abort listener that called `close()` synchronously. A successful probe's `finish(undefined)` fired it after C1 accepted but before the bridge installed the session. After close settled, `load.epochs` was 1 and C1 still showed the accepted instance (`bridge.ts:881–884,941–947,997–1029,1673–1694`). No second binding occurred. The page connector removes its listener before resolving (`bridge.ts:1714–1719`). This is a pre-existing custom-connector case.

Make the handoff own the reader and accepted handle before invoking cancellation callbacks, or stop on reentrant closure and dispose of both as part of closing. Assert zero retained state and no subsequent policy or mirror work. Include offline in this test when S2 adds it.

## Accounting and single-probe checks

- The limit covers 256 **unaccepted** generations plus at most one separate accepted generation per policy (`bridge.ts:68–73,664–688`). The page derives the path once and follows a net broadcast with an epoch and signal (`page/ports.ts:285–312`). No subscription generation goes to that connector. A miss, a throw or a result after abandonment reaches no protected open. A withdrawal alone keeps an existing subscription eligible to finish (`reader-policy.ts:450–458`).
- The pin starts deriving name keys **inside** `credential.consume` (`credential.ts:70–73`, `generation-internal.ts:54–72`, `name.ts:13–34`). The bridge inserts the result synchronously, with no yield before insertion or reader construction (`bridge.ts:849–857,916–924`). `owned-reader.ts:105–125` resolves the name, and pinned `broadcast.ts:85–88` resolves it again and subscribes. `generation-internal.ts:22–26,79–85` creates or reuses group and datagram keys. On a live silent track I counted two name seals, zero payload admissions and one retained generation. Waiting for a frame would count too late.
- A frame spends at admission before asynchronous decryption, including failed authentication (`group.ts:151–185`, `key.ts:37–47,71–76`). Cancellation can leave already-started operations finishing. The owned reader discards cancelled results (`owned-reader.ts:364–397`). I held decryption in flight across timeout, released it and retried. No late acceptance, one binding, same key object, two admissions. In the intervening-acceptance test the higher key went from one invocation and two bytes to two invocations and four bytes. The lower key was separate.
- The two name seals are deterministic for the same semantic name (`name.ts:26–38,68–70`). They do not advance a payload counter. A consumer can retry decryption of the same transport index. Each admitted attempt counts. This differs from sealing two payloads at one counter. The producer claims the track and advances group and frame counters independently (`generation-internal.ts:143–169`, `track.ts:47–77`, `group.ts:72–80`). This patch changes no writer. Reacceptance uses the stored generation. C1 excludes lower epochs permanently (`reader-policy.ts:577–589,620–642`). Ordinary terminal close clears the maps and the same policy cannot be attached again. This guarantee is per policy, with no automatic fresh reader on reconnect.
- `#kick` requires both slots free. C1 issues one handle and the bridge publishes `#probe` synchronously before scheduling connector work (`bridge.ts:813–823,866–878,967–976`, `reader-policy.ts:563–568,594–609`). A reentrant offer only queues a candidate. Clearing `#connecting` before the awaiting continuation still leaves `#probe`. Aborting marks it done before releasing it. Acceptance can start the next probe before the transfer, but that transfer can only free capacity. I observed both offers accepted in order with room, and the last-slot case above. **Keep the second refusal** (`bridge.ts:918–921`). It is unreachable under these invariants, cheap and closes the remote if scheduling changes. Removing the precheck exercised it in scratch. K3 detected that transport was attempted.

## The six S2 claims in §12.5

| Point | Assessment |
|---|---|
| 1 | Correct about zero new bindings before handoff. Cleanup also needs the pending call, C1 handle and wake timer. Close is terminal and cannot be copied verbatim. |
| 2 | Correct once the bridge has taken the wanted remote. Keep accepted and pending generations, marks, mirrors and charges. A promise resolving alone does not imply handoff. |
| 3 | Partly correct. Identity protects the field and abort protects the remote. The unconditional kick remains. See P1. |
| 4 | Correct. Same-turn close produced one connector invocation with an already aborted signal and zero bindings. Guard the queued invocation. |
| 5 | Correct across offline. Keep K6 for the no-loss case too. Add a replacement while the first promise remains pending, then resolve the old call late. |
| 6 | Required behavior for S2, not automatic on abort. Subscribe charges one attempt. Use `probeEnded` once for live loss, letting C1 handle an already elapsed deadline. Backoff starts at 3 s and doubles to 60 s (`reader-policy.ts:385–393,536–550,594–608`). Do not apply an authentication bar. |

## Local evidence

`clients/call-crypto/scripts/test.sh` returned **ALL OK** on the default port. The runner's deliberate port-conflict test passed. The main checkout supplied dependencies, verified against all 1,379 locked files at pin `4a6f522483168ace392718d68b58a402533c897d`.

| Step | Result |
|---|---|
| Bun 1.3.14 | 586/586 in 23 files |
| Node 26.3.0 | 462/462 in 14 files |
| Other steps | runner-self 11, events 11, R1 harness 47, lifecycle 4, runner probes 19, page policy 2, header policy 2, probes 27, lowered-budget 5, vectors 7, strict TypeScript 6.0.3 passed |
| Page build | 1 passed, 15 skipped without an artifact |

I ran the [original probe](2026-12-27-reconnect-r3-probe-reader-capacity.ts) unchanged as `bun test ./p2.test.ts` in scratch copies of the package. I used the new tests with only `bridge.ts` replaced by `git show 06cde8d1^:clients/call-crypto/bridge.ts` for the old comparison.

| Check | Previous bridge (`c415b407`) | Fixed bridge |
|---|---|---|
| P2a after 256 misses | 256 held. Refused immediately, +61 s and +3,661 s. Calls stayed at 256. | 0 held. Accepted on call 257. No later offers needed. |
| P2b, P2c | Both passed | Both passed |
| K1, K2, K4, K6, K7, revised W1 | All failed | All passed |
| K3, K5, V8 | All passed | All passed |

K1 had 86 ordinary ends, 171 timeouts and zero bindings before success. K2 and K3 really reach the failed open. The independent lowered-budget K4 (`c5/budget.lowered.test.ts:106–161`) also passed with 16 failed admissions and two later refusals on one binding. W1 now shows 0 after three missing paths, 3 after three reached paths and 0 after acceptance. An initial combined negative run hit Bun's nested-test error after expected failures. I reran those files in separate processes to confirm every result.

I also ran 16 local checks in a disposable copy using the K fixtures, a manual clock and in-process origins. They included the deadline, admission counts, delayed decrypt, silent-cache recovery, media delivery and reentrant cases above. Several deliberately recorded existing behavior, including the late wake and the restored state after close. Only this review is committed.

### Mutation results

One change at a time in disposable copies. The table names only the checks exercised. No checkout source or pinned dependency was changed for these experiments.

| Change | Result |
|---|---|
| Original early binding (parent bridge) | K1, K2, K4, K6, K7, W1 failed |
| Omit close of the late result | K1, K2, K4, K7 failed |
| Omit the post-connect `gone()` guard | K7 failed, K4 passed |
| Omit the capacity precheck | K3 failed on connector count |
| Evict oldest when full | K3 and V8 failed |
| Never store a new binding | K2, K3, K5, V8, W1 failed |
| Report an ordinary end at capacity | K3 and V8 failed |
| Clear retained entries on a miss | K2 failed |
| Clear all pending entries on acceptance | K1–K7, V8, W1 passed. Scratch intervening-acceptance check failed. |
| Remove the entry while manifest open is pending and restore it on success | K1–K7, V8, W1 passed. Scratch check at the remote's `track()` saw 0 instead of 1. |
| Skip C1 `probeEnded` for no remote | K1 and K2 passed. Scratch immediate-backoff check failed. |

### Repeats and remaining limits

Five fresh single-file Bun runs per suite, running different files concurrently. Probe-capacity passed 7/7, c2-review 20/20, session-close 18/18, owned-reader 15/15 and c4-backfill 69/69 in every run. Bridge passed 10/10 four times and 9/10 once.

**P2 test reliability, already tracked by `mjolnir-rurh.9.15`.** B05 alone failed in that bridge run. It hit the subscription max-delay error reading the mirror (`bridge.pinned.test.ts:202–210`, `@moq/net/src/group.ts:1161–1168`). In ten additional paired whole-file runs B05 failed four times on the fix and once on the parent with the same error. In isolation it passed 50/50 on each. The full runner passed it. Use a controlled clock for the fixture and keep the four-frame and duplicate assertions. These samples cannot establish a change in failure rate.

No browser, external relay, production contact, deployment or page artifact build. The runner lacked inputs for page-parsers, watch-pinned, artifact-stage, artifact-acceptance and pinned-deps-mutants. The S2 operation and page recovery remain unimplemented here. The reconnect proposal §3 row at line 141 still reports the old P2a result. Update it when recording the S2 preconditions.
