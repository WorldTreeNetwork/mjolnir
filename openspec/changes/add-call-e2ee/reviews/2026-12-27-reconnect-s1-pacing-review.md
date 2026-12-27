# ACCEPT WITH CHANGES

Review of `7c63afd5` against reconnect r3 §4.8, §7 S1, §7a F2 and [the earlier review](2026-12-27-reconnect-r3-review.md) lines 19–25. No P0. F2 still needs a counting fix. The fixes fit the planned supervisor. S1 stays within scope. The module has no imports, timers, I/O or page callers. The commit also registers the tests and records the decisions. No shipped behavior changes.

File references below are under `clients/call-crypto/call/`. Times in traces are milliseconds since Join unless marked otherwise. I drove the public API with fake time and minimum jitter in a temporary copy.

## Findings

### P1 · before S6 · A short loss after the cutoff goes uncounted

`pacing.ts:342–363`, `pacing.test.ts:159–162,751–767`, `pacing.random.test.ts:267–285`. Install at 1,799,999 and lose at 1,800,001. The call survives the cutoff and then pauses correctly. With no previous failures I read 0, still 0 after visibility restarts the same outage. With 82 earlier failures the test explicitly expects 82. P3, F2 and note 1 require 83. P5 stops work, but the loss still happened.

Increment `o.failures` once in the cut branch without drawing jitter or arming a retry. Check the count through both restart paths, including a duplicate loss. Update both tests and the oracle.

### P1 · before S6 · A pending handoff can lose its only wake

`pacing.ts:390–396,432–441,485–492`. Install A at 1,769,000. Click at 1,796,000, fail B immediately, click again. The slow floor gives 1,806,000, beyond the stop. Both `eligibleAt` and `wakeAt` are null. Yet at 1,799,000 A becomes stable, the outage ends and `begin()` accepts the click. An owner waiting on the advertised wake may wait forever. Away from the stop I also saw an admission handoff advertised at 58 s when it could start at 33 s after A stabilized at 30 s.

For a pending connected request, consider the fast floor at or after stability if stability beats the cutoff. Take the earlier legal time, preserving the busy hold. Apply that projection to the window check too. Test the two traces using only the advertised wakes. The oracle projects stability at `pacing.random.test.ts:118–135`, but checks earlier or missing times only for `waiting` at lines 357–377.

### P1 · before S6 · Cancelling B can spend A's loss retry again

`pacing.ts:317–323,349–362,469–482`, r3 §4.4 and note 7. Install A at 0. At 30,000 start handoff B, receive `refused` at address 0 and dial address 1. At 30,001 lose A and locally abandon B. Under §4.4, B already serves as the outage's first round. The pending `first: "loss"` survives abandonment and I could start automatically at 32,000 in the slow tier, instead of 60,000. With an unstable A I got 7,000 instead of 10,000 after a handoff at 5,000. The loss timer wins over the new hint.

Clear `#retry` when abandoning a live round while disconnected, then arm the hint. Keep A's charge, any refusal and the busy hold. Add both cases to the tests and correct the oracle at lines 250–255. This breaks the cancellation rule without breaking the per-window total.

### P1 · before S6 · A restart can hide the device-release transition

`pacing.ts:197–224,426–440`, `pacing.test.ts:826–835`, r3 M6, P5 and T15. Start a round at 1,797,000. Let the timer sleep. If the first event at 1,801,000 is `request("visible")`, the old candidate is fenced but the only subsequent view is already `waiting` with a new deadline. A click does the same. A supervisor that releases devices only on seeing `paused` can keep live sources and pending acquisitions through the stop.

Specify one owner path that processes the expired window before forwarding the trigger. Use one clock sample for both operations or have the restart report that it passed through a disconnected stop. Abort the old work, record the pause and release sources once before redial. Test both events as the first call after sleep, including a pending permission result and the installed-call exception. Actual device handling belongs in S7. This is an integration risk, with no device code in S1.

### P2 · specification amendment · Settle simultaneous stability and cutoff

`pacing.ts:432–441`. A installed at 1,770,000, B started at 1,799,000. At exactly 1,800,000 I could install B. The strict comparison lets stability win, although B was outstanding in the expiring window and note 2 says an install at the boundary is refused. Apply the cutoff to that candidate first on equality (`<=`), keep A and then end the outage as stable. Test the tie and both neighboring milliseconds, including a late wake. If stability should win, state the exception to P5 explicitly.

### P2 · specification amendment · Carry a small automatic budget across outages (limit a)

`pacing.test.ts:1045–1062`, r3 P3–P4. I reproduced 334 starts in 30 minutes with 26 instant failures and one 30 s success per 147 s. That is 12 complete cycles and 10 more starts. Each complete cycle spends 117 s disconnected. Repeatedly resetting the fast burst for that experience is a poor trade. The rollout example uses one address (`docs/runbooks/call-page-rollout.md:797`), so 334 full passes mean 334 port calls and up to 668 constructors per tab. Four addresses allow 2,672 constructors. The relay checks grants on received admissions (`native/mjolnir_relay/src/lib.rs:165–201`). Constructors do not measure received admissions or server capacity. I would not accept that recurring burst across many tabs without load evidence. I did no production probing.

Add one per-call token bucket for automatic starts, including automatic handoffs. Start full at 24, refill continuously at one token per 30 s up to 24, charge one per automatic start, and retain credit across stability and window restarts. When empty, wait for the next token in addition to existing floors. A click that advances the start still uses the click and busy floors and counts separately. This qualifies P3's immediate retry by at most 30 s and avoids a long lockout. In any half-open 30 minutes the initial credit plus refill is less than 84. My separate simulation preserved P4's exact 83 times and reduced the 334 trace to 83. This is a proposed new rule.

### P2 · optional · Restrict the clock to safe numeric readings

`pacing.ts:35–38,426–429,445–475`. Backward readings, NaN and infinities hold the previous time. Flooring first coerces a runtime string such as `"2000"` into a valid wake. At the artificial finite value `2 ** 66`, adding 2,000 or 5,000 no longer moves time. I started 229 automatic rounds at that one instant by failing and requesting `online` each time. This is outside realistic browser time. Reject non-numbers before flooring and ignore values above `Number.MAX_SAFE_INTEGER - AUTO_STOP_MS`, or document the input range. Keep the bound in whole clock ticks. Flooring both endpoints can shorten elapsed fractional time by less than 1 ms.

The injected clock and jitter make traces deterministic. Jitter is drawn once per scheduled charge, clamped to [½, 1] (NaN gives 1), and the delay rounded up. The exponent is capped well past saturation. A long sleep applies the elapsed cutoff and stability before the next action, with no catch-up burst. In two separate 24-hour simulations I saw 2,903 failures over 48 windows of one outage and 43,186 total starts with a stable call and repeated clicks. Even 43,200 rounds × 4 × 2 opens per day are comfortably exact.

## Bound and handoffs

For safe millisecond inputs I found no event order above 83 automatic or 228 total starts **in one window of one outage**. I reached both, ending at 1,797 s and 1,798 s respectively. The latter split was 5 automatic and 223 click-advanced.

The proof needs a sum of gaps. Cancellations can delay the first charge, so the shortest gaps need not come first. After the first automatic start, allow 5 s for each fast automatic gap. A charge can save at most 3, 3, 3, 3, then 1 s, once each. Later charges save nothing. Uncharged hints and handoffs need 5 s. A click inserted between automatic starts still consumes time and clears the previous retry. A stable loss begins another outage. Thus 28 fast automatic starts need at least 27 × 5 − 13 = 122 s. At most 27 fit before 120 s and 56 fit at 30 s spacing in [120, 1800). With clicks, 60 fit at 2 s spacing and 168 at 10 s. Later windows of the same outage are slow throughout, at most 60 automatic. The pending B in §4.4 can serve an outage whose counters exclude its earlier start. Count starts by timestamp.

**Limit b can stay in S7** under A4 and F9. I got 360 automatic handoff starts in a healthy half-hour by repeating the same request every 5 s and failing it. S1 has no revision identities. S7 must schedule only when due, revalidate the pair at dispatch, consume it once when starting, and prevent a repeated notification, a failed B or a superseded paste from reusing the grant pair. Test distinct pairs, a stale scheduled request and A expiring during B. Keep this gate before activation.

## Readings and supervisor contract

1. Earlier charges set the exponent. A short connection's delay runs from loss. P4 fixes the first exponent at zero. Count the post-stop loss too.
2. Inclusive 120 s slow and 30 s stable boundaries, half-open window and whole ticks are sound. Resolve the tie above.
3. “At once” means earliest legal time under P1, including the previous start and any busy reply. Show the actual delay even in the paused row.
4. A restarted window keeps the outage's count and tier. Only stability ends it.
5. A typed refusal or incompatibility on close makes the outage slow immediately, consistent with C5. P3 still allows the first recovery after stability. A busy close holds every trigger for 5 s from receipt.
6. A short-lived replacement counts. A failed handoff keeping A is the §4.4 exception to “every failed round.” If A ends before B fails, count B's failure as well as any short loss of A.
7. Local cancellation carries no remote charge. The hint floor is a reasonable minimum. It can beat a long unhinted timer, so the claim at `pacing.ts:314–315` is too broad. Fix the retained retry above.
8. Folding events into live work fits §4.10. While connected only a due admission handoff or a click acts. While paused a genuine transition to visible or a click starts a new window under P5. A wake, `online` or an admission change alone cannot. A click on a kept call can reopen the window for a handoff. S7 must retain admission changes even when their pacing hint was dropped.

`pacing.ts:226–341,377–418` gives a useful round fence. Check admission before `begin()`. A second begin returns `round_outstanding`. Require `dial(id,index)` before each port call. It enforces increasing unique indices and allows skips. Report every constructor with `opened`. Up to two count per live round and index. Excess, undialed and stale opens all increment `unaccountedOpens` as well as `opens`. T11 simulates 83 IDs, 332 port calls and 664 constructors. The adapter must measure actual opens and enforce its hedge.

Report each current failed attempt with `answer`, then settle the round once with `fail`, `abandon` or `install`. Duplicate or stale settlements and losses return false. Discard a rejected candidate. A stale attempt within a still-current round shares its ID, and `answer` neither requires a dial nor deduplicates replies. The supervisor must fence each attempt and revision, check D3/D4 and call `lost(installedId,cause)` once. Keep the installed ID and causes locally.

Re-read the view after events and at dispatch. Use `wakeAt` for pacing, with separate attempt, admission and call deadlines. Do not spin on a due time without a usable admission. After the fixes the view suffices for pacing and countdowns. The owner distinguishes first Join from retry and supplies the cause (including refusal versus incompatibility), kept-call text, device state, publishing, checking, supersession and terminal reasons. Route publishing retries in place. Test the combined §4.10 rows in S7/S8.

## Verification

I tested detached `c415b407`. Its entire `clients/call-crypto/` tree and the reviewed r3 files matched `7c63afd5`. `TEST_PORT=28493 clients/call-crypto/scripts/test.sh` passed Node 26.3.0 (462/462), Bun 1.3.14 (579/579) and all 19 runner probes. The script ended `ALL OK`, including strict TypeScript. No page artifact was present (15 build tests skipped). Five steps lacked external inputs and did not run (`page-parsers`, `watch-pinned`, `artifact-stage`, `artifact-acceptance`, `pinned-deps-mutants`).

`node --test --test-reporter=tap clients/call-crypto/call/pacing.mutants.test.mjs` passed 48 checks. The unchanged control passed 51 tests. All 47 named mutants failed the required tests. At the harness setting of 60 seeds × 1,500 steps, the oracle caught 46, missing the exact 120 s scheduling comparison caught by the deterministic test. The adversary caught 13. The ordinary run used 300 seeds × 1,500 steps and 300 adversary policies. The respective maxima were 56 and 83 automatic starts.

I ran both test files on ten more single changes in temporary copies with the default seeds.

| Change | Result |
|---|---|
| Increment the short-loss count after cutoff | Rejected by T11, T15 and oracle, which encode the exception |
| Clear the loss retry on disconnected abandonment | Rejected by oracle alone |
| Skip clock advancement on visibility | Rejected by two T15 cases |
| Ignore a second busy reply during a hold | Rejected by oracle alone |
| Read the last dial's hedge count for every index | Rejected by T11 and oracle |
| Drop connected wakes | Rejected by oracle alone |
| Extend the busy reply hold by 1 ms | Rejected by three tests |
| Apply cutoff on the stability tie | Survived |
| Ignore constructor reports after close | Survived |
| Hide a queued slow click whose floor crosses the stop while stability comes first | Survived |

The literal permission calculation at `pacing.random.test.ts:43–56,117–136` gives useful independent arithmetic coverage. The state transitions closely repeat the implementation, including the post-stop exception and retained retry. The generator also calls `view()` after each move (lines 480–483,582), so first-event-after-sleep coverage depends on directed tests. Add the traces above and an open reported after close. Assert independently that each short loss increments the count and that each pending connected request has a wake if it can start.

Follow-up work is tracked in `mjolnir-cpx8` and `mjolnir-0uws`.
