# Reader call-out order · follow-up review · 2026-12-27

**ACCEPT WITH CHANGES**

**Next test build — Yes.** The original bridge regressions are fixed. I found no new failure with the current page and its pinned connector. The additional failures below require a throwing or re-entrant adapter, a custom iterable or a late result. The terminal policy discrepancy and retained wrappers also occur without custom callbacks, with limited effects.

**Sound base for reconnect S3 — Yes.** S3 can collect the full set, fence old feeds and pass an ordinary snapshot array. It must handle incomplete results and reoffer them. No bridge can identify a stale caller by its paths. Resolve the P2 boundaries before relying on the unrestricted callback promise in S6. Keep the S4/S6 requirement to settle aborted connectors promptly.

I compared `886907ed` to `f2cd4b9e` after reading the S2 review at `98b8ec7e`, the eight issue records, subscription §14 and reconnect r3. File references below start at `clients/call-crypto/` at the reviewed tip. I reviewed the reader, C1, unchanged owned reader and reader tests. Page and pinned dependency references explain callers and observed behavior.

## Findings by severity

### P2 · A throwing release can strand the new instance · mjolnir-rurh.9.2.9

`bridge.ts:996–998,1012–1018,1094–1109,1209–1214,1946–1949,1979–1981` and `owned-reader.ts:143–148,314–322`. I changed G1's old remote to close for real and then throw. C1 accepted B. After 120 ms only A had reported acceptance, B had no applied manifest and zero media. The handoff abort ran, but the outer catch saw a detached probe and returned. No task started reading B. In other exits a throw can skip the next release or abort. A late remote throwing at 1137 also rejects the promise whose success handler frees the slot.

Make independent cleanup run to completion even on a throw. After release, either continue a still-live handoff or end it explicitly. Test a throwing old remote, failed probe and late result, checking both signals, the slot, later playback and teardown. I saw no throw from the ordinary pin.

### P2 · A reconcile already in progress can undo loss · mjolnir-rurh.9.2.10

`bridge.ts:909–914`, `reader-policy.ts:468–513`. The table misses the caller's iterator. I passed a generator that called `offline()` and then yielded one valid path. The outer call published an available candidate, dialed once and left one wake. Substituting `close()` prevented the dial but still published availability after close. This is distinct from a caller explicitly resuming with a later reconcile.

Fence publication and resume against a newer loss, close or nested reconcile during validation. Keep the bounded top-K pass. Test both the policy snapshot and zero calls/timers. Plain arrays like those passed by the page avoid this re-entry.

### P2 · Raw callbacks can run inside the pin before the bridge receives an outcome · mjolnir-rurh.9.2.11

`owned-reader.ts:55–65,112–115,373–378`, `bridge.ts:1080–1114`. I repeated O1 with the same corrupt manifest, moving the loss hook from broadcast close to the raw subscriber's `close(error)`. It saw the live probe. I got `probe_ended`, 3,000 ms backoff, no bar and zero timers. The pin's `@moq/e2ee/src/group.ts:181–184` calls `terminal.ts:25–31` before the read rejects. At this boundary the bridge has yet to observe a failure. Cancellation wins, consistent with B3. O1 still protects the distinct case where the bridge has heard the failure and initiates release.

Separately I took the bridge offline inside remote `track()` after obtaining the track. The pin then called `subscribe()` once on the closed input. It threw, leaving no task or timer. Check ownership before forwarding both operations, including after the pin's name lookup. Add both cases and state whether pin-internal loss wins or the adapter must defer its callback. Do not bypass B3 for late rejections.

### P3 · Terminal close leaves a live probe in C1 · mjolnir-rurh.9.2.12

`bridge.ts:1959–1983`, `probe-capacity.pinned.test.ts:245–265`. With a pending connector that resolved on abort, `policy.inspect().probe` still named the epoch inside abort and after close resolved true. Connecting and timers were zero. K7 compares two post-close snapshots. It cannot detect this. The policy cannot be reused, so I found no resumed work. End the policy probe before release and assert both observations, or explicitly exempt disposed policy diagnostics from the promise.

### P3 · Stale failure and metadata reports · mjolnir-rurh.9.2.13

`bridge.ts:167–170,1554–1561,1754,1777–1783`. A video receive rejected with an object whose message getter called `offline()` on the second access. I saw `accepted`, `manifest_applied`, `instance_ended`, then `track_failed`. Argument evaluation ran foreign code after the guard. Separately I held video's first `info()`, failed the receive, waited for the replacement and resolved old info with different priority. The closed subscription emitted `metadata_difference` in the still-live session. The page remembers this flag. Normalize errors once with safe fallback before commit, recheck ownership after foreign access and use the current-track check before reporting info. Pin both sequences.

### P3 · Manifest wrappers accumulate, raw demand ends · mjolnir-oqi4

`bridge.ts:1293–1298,1770–1782`, `owned-reader.ts:117–119,134–148,314–322`. **Keep P3 and correct the diagnosis.** I repeated T4 (`c5-tamper.pinned.test.ts:223–245`) with counters on real manifest subscribers. After each of five failures and replacements exactly one raw manifest subscription was live. The pin closes it on authentication failure. The reader's track count grew from three to seven, ending with video, current manifest and five failed wrappers. Six replacements per minute limits the rate, with no lifetime count bound in a long instance. Injecting a rejection above the pin skips its automatic unsubscribe. Release the failed manifest OwnedTrack after recording the action and before reporting. Assert both counts across multiple windows and at teardown.

### P3 · Three surviving mutations are observable · mjolnir-rurh.9.2.14

`bridge.ts:1096–1100,1257–1258,1311–1313,1331,1367–1370,1780–1783,1844–1858`, `callouts.pinned.test.ts:348–375`, `offline.pinned.test.ts:790–808`. My reading of §14.6, checked with focused mutations, is as follows.

| Mutation | Result |
|---|---|
| Ignore the manifest report's return alone | Redundant here. The helper immediately checks. |
| Also remove the helper entry check | O5 passes, but a counting origin saw one hidden route created **after terminal close**, versus zero on the original. The name guard comes later. Count route creation as well as announcements. |
| Schedule a clocked retry after the report | Both seventh-failure B2 cases pass. Inside the callback the video and manifest deadlines were missing. Reading the deadline before cutting and asserting outside the callback caught both. Also check timer ownership then. |
| Remove the scheduling helper's guard alone | Redundant with current callers. My strengthened B2 checks passed. |
| Remove the handoff finally | O6 passes. With the throwing previous close above, B's signal stayed un-aborted. The original aborted it. Test this independently of report exceptions. |
| Remove the pre-announce check | O5 passes. I agree the first announcement is protected under the supported inputs. A fresh snapshot has at most 32 names against 128 slots and no prior media history. A later snapshot can reach this line ended, but the route is already announced. The unreachable case is a new announcement after loss. |

## Call-out audit and earlier issues

The table covers the direct report sites, connector and explicit releases. It overstates the checks on continuations and omits iteration, error conversion and nested calls inside reads. Here is how I read each group of rows.

- **1–5, 17–21.** Probe outcomes commit before explicit release. A successful transfer installs the instance and clears a recovered run before releasing the old reader. Handoff abort follows acceptance work in a finally. Slot identity fences detached calls even after resume. End and offline detach timers before release. Terminal close suppresses reports, including remaining end reports, and supersession does not send a separate end for A. Thus “once” means at most once for those outcomes. A nested successful reconcile can already have resumed the reader by the second offline report. See the cleanup and terminal exceptions above.
- **6–16, 22–25.** Snapshot iteration, park, reopen, refresh, exhaustion, loss and retries generally stop on session end. Loss accounting follows the group report only while live. Closed owned handles reject further reads locally. A loop can still attempt a read on a closed wrapper (1263, 1279, 1698). The await itself provides no ownership guarantee. See raw calls, info, error formatting and manifest ownership above. Row 16's closed-track claim excludes the failed manifest wrapper today.
- **26–28.** Accept the pinned local origin and credential and non-reentrant timer/clock as trusted dependencies. The class comment at 686–703 should state those limits. For example a custom consume hook could close before the subsequent cache insertion at 966–967. I did not inject calls from these dependencies on the original. The origin counter only observed calls.

| Existing issue | Follow-up |
|---|---|
| mjolnir-gerk | Fixed. Both G1 variants end B, including the no-later-mark checks. |
| mjolnir-oqx9 | Original reproductions fixed. O1–O9 and three report-driven B2 cases pass. The pin-internal close precedes bridge observation and is tracked separately. |
| mjolnir-lbq6 | Fixed. B5 at capacity leaves one wake online and none after loss, including refusal re-entry. |
| mjolnir-nrtl | Fixed. C1 sets availability for retained paths before admission at 505–512. The second miss costs 6 s at 255 and 256 records. |
| mjolnir-ujhd | Both cases covered. Late rejection leaves the bar untouched. The delayed in-window group crosses loss once with the higher mark preserved. |
| mjolnir-tpwg | Covered. B1 checks attempt count, bars, gate and reopen history. The amended detached-promise warning and adapter settlement obligations are accurate. |
| mjolnir-zyuz | Bridge fixed. K3 and B5 observe the cleared run, including suppression on loss. Keep open for page messaging and explicit rejoin. |

## Four decisions and page impact

1. **Accept an unpaired instance_ended.** The policy switched before the old remote stopped B. Reporting acceptance afterward would describe a dead instance. Treat end as invalidation, never as a decrement requiring a matching notification.
2. **Accept omission of capacity_restored after acceptance ends the instance.** The getter already reflects recovery. Sample it on changes and resume.
3. **Accept discarding synchronous report exceptions.** Observers must not interrupt release or playback. The page must capture its own errors. This does not catch rejected promises returned by async observers.
4. **Accept accepted before capacity_restored.** This preserves order and lets the consumer establish the instance before handling recovery. Both observe the updated getter.

The recorded test build `ba38e312c76910872938` used `c5bf74ed` (artifact note line 26). Its three reader files match `886907ed`. The running artifact does not change. For a rebuild, `call/session.ts:655–660,757` supplies snapshots, `page/ports.ts:314–340` samples policy facts and forwards reports, and `page/peer-view.ts:148–150,336–340` tracks acceptance without requiring paired ends or capacity notifications. Neither directory calls offline. No ordinary playback or API migration is expected from these reader changes. Exceptions now stay local, callbacks see settled state, full-table retries can wait longer and duplicate wakes disappear even without offline. The existing withdrawal path can still probe a lost input until S6. I did not evaluate unrelated page changes or run a deployed build.

## Execution record

- Node 26.3.0 and Bun 1.3.14. Verified 1,379 pinned files against the lock after copying the installed dependency tree from the main checkout. Ran `TEST_PORT=29873 scripts/test.sh`. Load fluctuated during the run and I paused the runner between stages during spikes. Node 579/579, runner self-checks 11, events 11, R1 model 47, lifecycle 4, runner probes 19, page policy 2, header policy 2, probes 27, lowered budget 5, vectors 7 and strict tsc passed. Page build ran the no-build case and skipped 15.
- The first suite invocation exited nonzero. B05 at `bridge.pinned.test.ts:209` hit the stream delay budget, then Bun rejected later test registrations as nested. B05 passed alone. I reran the complete Bun command from the script with its JUnit reporter and manifest file list. Exit 0, **738/738 across 25 files**, verified by the manifest counter. I did not rerun the other passing steps.
- In a disposable copy with today's tests, swapped in both old sources. Callouts failed 11/12 (O8 passed), the selected B1 boundary and B2 report cases failed 4/5 and K3 failed. On the reviewed code all 18 passed. I also recreated the older accepted-A, missed-B, pending-filler, four-second jump and new-D experiment through the bridge. At 255/256 candidates the second waits were 6/3 seconds with old C1 and 6/6 with new C1.
- Ran the focused re-entry, T4, survivor and strengthened checks above. Additional scratch mutations clearing the gate, resuming at the mark, forwarding late auth, omitting wake cancellation and suppressing recovery failed B1, B4, B3, B5 and K3 respectively. Adding 1,000 ms to the scheduled retry passed both seventh-failure callback cases but failed both with the inside-deadline observation. I reviewed the 68-row account and did not rerun all 68 edits or the repeat campaign.
- No real browser, production, relay, build, deployment, restart, garbage-collection experiment or future adapter test. The runner lacked inputs for page-parsers, watch-pinned, artifact-stage, artifact-acceptance and pinned-deps-mutants. The only tracked change is this review.
