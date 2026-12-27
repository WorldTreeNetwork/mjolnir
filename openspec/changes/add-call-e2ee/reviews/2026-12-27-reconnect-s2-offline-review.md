**Verdict — ACCEPT WITH CHANGES.**

**May these commits ship in a new page build for the owner's own testing? Yes.**

# Reader capacity follow-ups and reconnect S2

Reviewed `347a3970`, `d1e3ef2d`, `5a4f2d54`, `8515e843`, `82f10a61`, `3db7af57` and `886907ed` at HEAD `886907ed`. Code paths start at `clients/call-crypto/`. Line references to r3 mean `proposal-2026-12-27-reconnect-r3.md`. No P0. I found no duplicate delivery, reuse of a producing key and counter, or regression in a healthy call on the existing page. Nothing on the page calls `offline()`. The connector fence works. The broader promise that callbacks always observe finished state does not. The changes marked before S6 fit the existing contract.

## Findings

### P1 · Before S6 · Closing the previous remote can undo loss or terminal close · mjolnir-gerk

C1 switches to B at `reader-policy.ts:624–642`. The bridge detaches B's probe, then closes A's reader **before** installing B (`bridge.ts:1049–1051,1115–1146,1783–1789`, `owned-reader.ts:143–148`). I accepted A, offered greater B and wrapped A's remote so its `close()` called `offline()`. The bridge tried to end A, which C1 had already replaced. After `offline()` returned I saw `accepted(B)`, manifest reports, two media entries and two timers. Video written afterward moved B's mark to (10000, 0). A second offline did nothing. Reoffering B left the connector count at two, still on the old input.

With terminal `close()` the epoch count went from zero back to one and video still moved the mark. This also happened on `a31763b0`, before Part A. With a silent open publisher my scratch close did not settle in 5 s. K12 exercises the new probe's abort and report, missing the previous reader's close. Detach old resources into locals, transfer B's generation, epoch and session first, then release A and recheck B is still current before reporting or reading. Include old mirror withdrawal in the release phase. Test both callbacks with two publishers.

### P1 · Before S6 · Some exits still call out before recording the outcome · mjolnir-oqx9

- On a corrupt manifest, `bridge.ts:1057–1065` closes the reader before checking and reporting the failure to C1. My remote called `offline()` from close. I got `probe_ended`, a 3 s retry and no bar for an already observed authentication error. The same hook on a working remote returned at 1,500 ms produced a policy `tick` **after** `offline()` returned (`bridge.ts:1014–1023`). Check ownership and commit the failure or timeout first, then detach and close through the common release path. Include the defensive second capacity check.
- On normal publisher retirement, calling `offline()` from `instance_ended` produced two `endInstance` calls and two reports. Only the first call succeeded. The report at `bridge.ts:1773–1779` still sees the session installed. Clear the slot and end the session locally before closing or reporting.
- With an accepted publisher plus a higher pending probe, its abort listener saw **two** session timers still pending, zero after return. At `bridge.ts:1832–1841` the probe is released before session timers are cancelled. Split timer and track detachment from reader close, and detach both sides first. Existing B1 at `offline.pinned.test.ts:384–444` counts calls inside the callback but checks timers later.

### P2 · Before S6 · Reports can restart work on an ended session · mjolnir-oqx9

Calling offline from `manifest_applied` caused two later C1 `track` calls, two stale `track_refused` reports and an announced empty mirror (`bridge.ts:1194–1195,1243–1291`). Calling it from the seventh `track_failed` for video or manifest left the session ended, then set a **60,001 ms** timer for it (`bridge.ts:1681–1696,1750–1763`). It will wake and return without charging. The early manifest retry path at `bridge.ts:1166–1169` has the same shape. Check session identity and `ended` after callbacks before more work, including within snapshot iteration, and guard the timer helper. Preserve the C1 retry grant.

### P2 · Before S6 · Full-cache refusal leaves an unowned wake · mjolnir-lbq6

I filled 256 slots with the spent-epoch fixture and used held timers. One fresh refusal left **two** pending wakes. Offline cleared one. Calling offline from `probe_refused` also left one. The precheck fails synchronously, so `finish` kicks recursively before the outer kick records its timer (`bridge.ts:880–889,972–976,986–1000`). A stray wake is inert during the outage but can tick and reschedule after resume. Arm the single wake before starting a probe, or skip the outer arm if a nested kick already armed one or the bridge stopped. Assert zero pending in B5.

### P2 · Before S6 · Capacity reads stale during acceptance · mjolnir-zyuz

On recovery with a held epoch, my `accepted` handler read `held: 0, refusals: 2, sustained: true`. Immediately afterward the run was cleared. At `bridge.ts:1145–1154` a listener can even take the reader offline before the old transition emits `capacity_restored`. Save and clear any ended run before calling out. Order the two reports and check for reentry so the getter is consistent and no old report follows loss. Keep the run on a same-mark return that frees no room.

### P2 · Before S6 · A full candidate table can forget the second timeout · mjolnir-nrtl

This is the C1 candidate limit, independent of the generation limit. I accepted A, got no remote for higher B, then kept both listed alongside 254 fresh paths. I advanced 4 s with timers held and cut the live probe. On return I reconciled B and a new highest D. Both missed. B's second miss cost **3 s**. The control with 253 extra paths cost **6 s**.

After `reconcile([])` all records are unavailable. C1 admits the new highest path first. At 256 records that purges even B, which is in the incoming set but whose first wait elapsed (`reader-policy.ts:379–392,425–442,504–509`). The elapsed wait was respected, but the lost timeout count contradicts r3:552. The bar and generation tables are separate. Before admitting new paths, set existing records' availability to `kept.has(e)`. That one-line change in scratch gave 6 s in both cases. Add the boundary pair.

### P2 · Before S6 · Both missing cases are testable here · mjolnir-ujhd

**B4 was incomplete as submitted. I reproduced its missing positive case.** The clock track at `offline.pinned.test.ts:830` omits publisher `maxAge`, which defaults to zero (`@moq/net/src/track.ts:189–209`). Lite-06 can send cached groups (`c4-backfill.pinned.test.ts:2014`). M11 at 1181–1207 delivers between two **lost** groups, above the previous authenticated mark, on one connection.

In a disposable copy of the B4 pair I set the publisher's clock track to `maxAge: Duration.millis(30_000)`. With the same epoch and held mirror I sent 1000000, held the first 1000010 stream at `WireSubscriber.runGroup` as in M11, then delivered 1000020. I cut the first link, released its held stream after the cut, installed a fresh link and reconciled. The publisher sent 1000010 again. The mirror got **1000000, 1000020, 1000010** exactly once each. The mark stayed at 1000020, the window was 120 and three starts were remembered. Four of four runs passed. Changing `bridge.ts:1437` to resume at the mark lost the third frame. All 28 checked-in offline tests still passed that change, as did my control delaying only on the replacement link. Keep this cross-loss case and correct r3:574. There is no need to wait for S9.

**Late failure.** I held the probe's manifest `OwnedTrack.recvGroup()`, cut it, then rejected the wait with `Failure("authentication")` inside 60 s. No later call to C1, no bar, only `probe_ended`. Letting authentication errors bypass `gone()` at `bridge.ts:1059` passed 28/28 and failed this check. C1 deliberately allows a late failure for a never-accepted probe under conditions at `reader-policy.ts:644–668`. B3 doesn't submit it. Keep this bridge regression too. Both behaviors passed in scratch. The checked-in gate should cover both before S6.

### P2 · Before S6 · Three retained-state resets escape the tests · mjolnir-tpwg

All 28 offline tests passed independently when I cleared C1 bars on empty reconciliation, replaced the epoch's manifest gate at loss, or cleared its reopen times. I caught the first two by accepting a bare epoch, failing a higher protected open, then comparing the actual bar and `applied(low)` immediately across offline. For the third, use W2b's manual publisher (`c2-review.pinned.test.ts:468–485,514–551`). Park and relist six times, cut, reaccept the same epoch, send a fresh snapshot, then park and relist again inside the minute. The bridge refused with `reopen_rate`. The mutant reopened a seventh time. Add these assertions. I found no corresponding reset in the implementation.

### P2 · Specification amendment · A detached promise can retain the reader · mjolnir-tpwg

The slot count is correct. The claim in r3:550 that detached calls retain nothing belonging to the reader is too strong. If an adapter retains its resolver, the call's reactions lead to the tracked continuation and its closure over the bridge (`bridge.ts:1083–1112`). An unreferenced promise can be collected. One externally held promise per loss can accumulate and retain even a closed reader. Require abort-aware settlement for the page, as `followConnector` already provides (`bridge.ts:1881–1911`, `page/call-session.ts:130`). Keep fresh attempts independent of the old promise. If supporting long-lived noncooperative adapters, clear a detachable reference to the bridge on loss and bound the adapter's own outstanding work. I checked four readers sequentially in Bun, each with an outstanding call, then offline and terminal close. I kept only weak reader references and the last two connector resolvers. After six turns with `Bun.gc(true)`, only those last two readers were reachable. After settlement none were. The same result held in three runs. I did not measure retained bytes or browser collection.

### P2 · Optional · A throwing report now skips the connector abort · mjolnir-oqx9

I threw from the `accepted` listener. The connector signal was aborted on `a31763b0`. On this revision it was still live after terminal close. Both versions left C1 accepted with no manifest work until close. The call to `#accept` can throw past the abort at `bridge.ts:1050–1059`, and the catch sees an already detached probe. Isolate report exceptions and use `finally` for the successful probe's abort. This requires a faulty observer. The page connector already removes its listener on resolution.

## What holds

- **Part A.** The pre-bind clock check at `bridge.ts:1000–1027` covers the inclusive 1,500 ms boundary, including when C1 ticked first. K8 has the 1,499 ms control. No refund once a remote has been opened. K1 now reads media, K5 keeps a silent subscription open, and K9–K11 catch the three earlier survivors. The K12 cases confirm the fix for both named single-session callbacks. K13 confirms that releasing the accepted entry before probing again avoids a transient refusal. K3 covers the sustained run, recovery and retry, and B5 covers a reacceptance that makes no room. The ordering exceptions above remain. For sustained exhaustion, preserve working playback, offer guests explicit fresh rejoin and warn owners that Leave destroys their copy (`mjolnir-zyuz`).
- **Loss and restart.** With ordinary callbacks, `bridge.ts:1819–1842` marks offline synchronously, releases the slot, and tells C1 `probeEnded` and `endInstance` for the handles present, then `reconcile([])`. An elapsed deadline is charged once by C1. Live loss reports an end, with no bar. A second loss before reconcile and a call after close are inert. I also called offline and announce from an abort listener. The nested offline was inert and the announcement became available without a probe. An inner close suppresses later reports. An inner valid reconcile wins, so the no-work postcondition applies at the cut, only until another reconcile. Announce and withdraw still edit C1. They cannot start a probe. A malformed set throws before resume, and an incomplete valid set resumes (`bridge.ts:850–889`, `reader-policy.ts:468–509`). B1 covers the acceptance report before the first manifest is applied and the abort listener after handoff. B3 submits old handles on both sides of reacceptance.
- **Retry debt.** B2 exercises video and manifest independently, six and seven failures, early and late returns, repeated loss while waiting and a greater epoch (`offline.pinned.test.ts:570–808`). After seven video failures the early/late video open counts are 8/8. After seven manifest failures the manifest counts are 9/8. Each takes one charged retry. Six failures add no clocked retry. On the same epoch C1 retains the grant and the track state. C1 charges when it issues the retry handle. A greater mark drops the old debt (`reader-policy.ts:624–628,693–744,768–798`, `bridge.ts:1155–1177,1265–1286,1734–1747`). This preserves `mjolnir-a8tt`.
- **One-time use.** The reader reuses its accepted or pending consumer, including charges for failed opens. Only the new accepted mark releases lower entries, which C1 cannot select again (`bridge.ts:717–725,903–931,1115–1145`, `reader-policy.ts:578–589,620–642`). The same-epoch tracker keeps the per-group maximum index and irreversible eviction floor. Only a current handle can deliver, and the mirror write follows that decision synchronously (`reader-policy.ts:98–124,222–224,675–678`, `bridge.ts:1607–1638`). Reopening already received ciphertext can spend another decryption admission. It cannot seal a second payload. The writer's claim and counter advance are unchanged (pin `@moq/e2ee/src/generation-internal.ts:143–169`, `group.ts:68–80,152–185`). Already admitted work can finish. Cancelled reads discard the result (`owned-reader.ts:363–399`). Keep the same reader for the credential's lifetime. A new policy would lose this history.
- **The F3 connector and allocation checks pass (mjolnir-wd8o).** `bridge.ts:1083–1112` gives each call a distinct tracked promise. Losing the slot suppresses invocation, clearing and kicking. Abort settles the waiter, a late remote closes, and the post-await check at 1005 covers a result already handed to the waiter. K6 still checks blocking without loss and now accepts a healthy replacement before settlement. B1 checks a real late close and unchanged clock, timers, reports and replacement slot. W3 (`c2-review.pinned.test.ts:577–599`) fires its deadline before yielding and expects exactly one invocation. Identity preserves that observable behavior. Calling an already-aborted connector is not needed for mutual exclusion. The slot does that. A terminal close in the same turn still leaves the call registered and it can run with an aborted signal. Only loss detaches it.

## What S3 and S6 can rely on

Use a single owner of the reader port. Fence the old feed **before** teardown, including queued snapshots, derivations, timed rebuilds, retries and late factory results. Check feed identity again immediately before every reconcile. Use materialized full sets, including empty. Propagate incomplete and retry it on candidate capacity returning. This is separate from the generation cache's `capacity_restored`. A token on the bridge adds little if only the supervisor has this authority. A stale reconcile is a real resume, even inside a report. Test a delayed old set after loss and again after replacement.

Clear current input and cut every reader, self included, in the same synchronous loss step. Route the connector to the installed input before reconciling. Keep reports observational or defer supervisor actions until all readers have been cut. Recheck current lifetime after callbacks. A transport close alone can spend attempts on a dead input. A usable connection does not imply media is ready. The cut probe spent one of 12 starts per rolling minute, with 3 s backoff doubling to 60 s. Separately, consecutive accepted lifetimes under 10 s allow the first immediate return and then hold that mark 3 s, 6 s, up to 60 s. A 10 s lifetime resets the count. Higher epochs bypass that hold, subject to other limits (`reader-policy.ts:521–529,575–589`). Keep this cost on flapping networks and distinguish it from dial pacing. No offline tick means no periodic purge. An unlisted candidate is purgeable only once its retry time permits (`reader-policy.ts:379–383,434,545–551`). Bars and budgets still age against elapsed time.

## Local verification

`TEST_PORT=27961 clients/call-crypto/scripts/test.sh` returned **ALL OK**. The main checkout supplied dependencies, verified against all 1,379 files at pin `4a6f5224`. Bun 1.3.14 passed 677/677 in 24 files. Node 26.3.0 passed 539/539 in 14. Runner self 11, events 11, R1 harness 47, lifecycle 4, runner probes 19, page policy 2, header policy 2, probes 27, lowered-budget 5, vectors 7 and strict TypeScript 6.0.3 passed. K1 recorded 86 ends and 171 timeouts in 257 attempts, zero bindings, then fresh media.

Compared the blobs at `82f10a61^` and `82f10a61`. From K1 to EOF all 417 lines match after excluding the relocated `EMPTY` declaration. The helper declarations match after stripping `export` and one new explanatory comment. Imports moved. All 18 cases stayed intact. K6 changed separately in `3db7af57`.

I tested one mutation at a time in disposable copies using Bun. I sampled §13.6 of `proposal-2026-12-26-subscription-fix.md` and added new mutations. Results refer to the named cases in the final files. I ran all 28 offline cases for each survivor.

| Change | Result |
|---|---|
| Use a strict greater-than deadline | K8 failed both exact-boundary cases |
| Clear all pending on acceptance, drop the generation during open, skip the no-remote end | K9, K10, K11 failed respectively |
| Abort before installing the session, kick before transfer | K12 abort case timed out at its own 60 s limit, K13 failed |
| Remove the invocation guard, wake on stale completion, free a replacement's slot, omit late close | B1 two candidates or B1 detached failed in each case |
| Use signal alone to suppress invocation | W3 failed, zero calls versus one |
| Omit C1 probe end | B1 live and the later added elapsed-deadline test failed |
| Clear pending generations or end the refusal run | B1 live or B5 failed respectively |
| Reset rapid-close state or probe attempts at empty reconciliation | Later added B1 two losses or B1 two candidates failed respectively |
| Reset trackers, erase the retry grant, bind a late remote | B1 accepted and B4 same epoch, both early seven-failure B2 cases, B1 detached failed respectively |
| Clear bars, reset manifest gate, reset reopens, pass through late authentication error, raise initial floor to mark | Each passed 28/28. Each failed the targeted check above |

I also cut at six microtask offsets from resolving a healthy connector. The first three had zero bindings and the last three had one already. No binding or policy call followed the cut. Each remote closed once and no timer remained. A connector calling offline synchronously also produced one end, one late close, zero timers and zero bindings.

**Repeats.** After restoring the scratch sources I ran three fresh Bun processes per file, serially. All **24/24** runs passed. Per run, offline passed 28, probe-capacity 18, c2-review 20, session-close 18, owned-reader 15, bridge 10 including B05, c4-backfill 69 and lite06 4. This sample does not rule out the previously reported timing flake.

## Limits

No browser, page artifact build, external relay, production contact or deployment. Page-build ran one check and skipped 15 without an artifact. The runner lacked inputs for page-parsers, watch-pinned, artifact-stage, artifact-acceptance and pinned-deps-mutants. The S3 feed fence, S6 integration, S9 impairment cases and recovery display remain unverified. The delayed group used real pinned Lite over the in-memory pair. The late failure was injected at the reader boundary. The scratch tests and mutations are not committed.
