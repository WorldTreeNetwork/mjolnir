# SEND BACK

**Keep fresh epochs. Change what feeds them and how a failed attempt releases its place before starting slice 1.** I received a stopped screen and media written during the outage under the new epoch. I also reproduced a reader that permanently refuses a healthy new publisher. A never-settling publisher in the proposed queue would block every retry, including the host's only way back without discarding the key. These are the reasons to send this back. I found no producing counter reuse or new persistent storage. The 30-minute retry pause is fine with a working manual restart.

Reviewed [round 2](../proposal-2026-12-27-reconnect-r2.md) (P, `ae3754e5`, `36f1d282`) after [round 1](../proposal-2026-12-27-reconnect.md) and [its review](2026-12-27-reconnect-proposal-review.md). Started on `7bf55ffa` and repeated checks on `6a304c8f` after `48d3f6b9` and `0e24a286` landed. Client paths start at `clients/call-crypto/`, JS at MoQ `4a6f522`'s `js/`. S is this change's `specs/call-e2ee/spec.md`, C3 its `amendment-2026-12-06-h264-c3.md`, R is `openspec/specs/relay-room-auth/spec.md`. All runs were local. No browser, real relay, production request or deployment.

## Findings

### 1 · P0 · A stopped screen can be published again

**Before starting.** P:76–91,226,384,415,417. I ran the pinned `publish/src/broadcast.ts` with the page's options, video, screen and audio renditions, real encrypt/decrypt bridges and synthetic frame markers. I wrote all three at 1 s, waited for mirror marks, retired the first bridge, closed the screen rendition, waited for effects, wrote video and audio at 2 s during the gap, then started a second bridge over the same broadcast. Its snapshot included **screen**. The decrypted mirror yielded `before-screen`, both `before-video` and `offline-video`, and both corresponding audio markers. Live audio and video then advanced to 3 s. This demonstrates delivery to a key holder even if a player hides the track. I did not exercise a hardware encoder.

Unregistering retains the network track (JS `publish/src/broadcast.ts:255–270`, `video/encoder.ts:352`). The default is continuous video and retained audio (:94–102,202, `audio/encoder.ts:160–161,489–494`). The bridge lists network tracks and subscribes with 60 s delay allowance (`bridge.ts:59,304–306,358–364`). In my G3 rerun **10 of 10** cached video groups were sealed again with no new input (`c4-backfill.pinned.test.ts:607–621`). “Under one keyframe interval” has no support.

Keep the live camera/mic source tracks and choices. Give each renewal a clean local broadcast and fresh encoder outputs, or prove equivalent exclusion at the source including retained PCM. Bind the bridge to that exact local route. Require fresh catalog and decodable keyframe. Cancel pending screen acquisition, stop the source, clear the button and require a new gesture. Never attach a disabled rendition's history. Prove this with markers and real encoders before merging R5, including mute during loss, repeated renewal and no second permission request. The full restart fallback changes P:226 and T6 and needs an explicit change if used. Tracked in `mjolnir-ixd1`.

### 2 · P0 · A reader can run out of room for every future epoch

**Before starting.** P:55–59,223–224. In a pinned `DecryptBridge` with a manual clock I reconciled one new real epoch at a time, returned undefined from the connector, let the probe end, reconciled empty and advanced 5,100 ms. After 256 misses I offered one live publisher, then offered it again 61 s later. Both probes reported `generation_limit`. One candidate, 256 retained generations, still only 256 connector calls. A clean reader accepted that publisher. This is a policy-clock reproduction, not a measured outage rate.

Allocation precedes connection. Only acceptance can free lower generations and the new one cannot even be tried (`bridge.ts:68–73,823–840,874–887`). Repeated short-lived announcements can now do this without any failed authenticated open. Neither time nor Reconnect clears it. This is independent of `mjolnir-a8tt`.

Defer binding until a usable remote exists. Reclaim only provably unused probe state, including cancellation before any open, with late work fenced. Preserve every spent budget, accepted generation and mark. Test 257 successive misses, then a working stream, with a previously charged epoch also present. Keep the fail-closed test for genuinely spent entries (`c2-review.pinned.test.ts:365–391,433–450`). Surface that distinct limit with an explicit new-join recovery path if it is reached. Do not evict reusable spent keys to make this pass. Tracked in `mjolnir-hfnd`.

### 3 · P0 · The publisher queue can block the only retry forever

**Before starting.** P:105–115,184–188,342–345. A never-settling factory never rejects, so it never shows `publish_failed`. Redial can succeed while all new generations, button retries and explicit resumes wait behind it. A check only at dequeue also lets old work finish into a different connection. Today's bridge can wait for a local broadcast and announces inside `start()`, before the core sees its return (`bridge.ts:285–306`). `join()` has no outcome for supersession before first success.

Bound each factory/start with a cancellable attempt. On timeout, replacement, loss or Leave synchronously invalidate its authority, retire its bridge, detach the wait and release the queue. Fence inside the adapter before announcement and after each await. Dispose late results, keep healthy watching and report a retryable failure. Coalesce duplicate starts. Keep permission waits outside this queue, including resume. Record camera/mic intent even before the publisher exists (`call/session.ts:382–384,611–627,690–722`). Specify a settled watching-only outcome for supersession and a fresh operation for explicit resume. Test never-settling and late-success cases across two reconnects and Leave. Remove completed cleanup promises from the session as they settle. The current array grows until Leave and waits for every release before closing the network (`call/session.ts:277–285,754–767`). Abort outstanding dials synchronously.

### 4 · P1 · A speculative handoff already serves the old generation

**Before starting.** P:65,97–113,347,401–403. I connected two independent pinned Lite-06 mock pairs with `publish: sharedOut.consume()` as in `page/call-session.ts:162–173`. Both receiving origins reported the same E1 before my caller took B's result. After retiring E1 and starting E2, B reported absent E1 then present E2. This contradicts “no earlier connection announced” even with a perfect install check. Pin abort after establishment has no effect and graceful close may drain for a second (JS `net/src/connection/connect.ts:293–298,375–394,464–486`, `lite/connection.ts:309–350`).

Give every dial a private, initially empty outgoing origin as well as its input. Pass the winning output into generation creation. Abort discarded sessions immediately. Keep A until B is usable, then fence A's feed, offline its readers, retire A and attach only B's fresh generation. If B fails keep A and its publication. If A dies first, run loss once and let the one eligible B attempt finish. Check both orders, B refused during SETUP and late B after cancellation. Bring reader disconnection forward to the first handoff change.

### 5 · P1 · The self check can choose the wrong device and reset its history

**Before starting.** P:44,87–89,223,234,320,348. A3 minted here only has to exceed A1. B2 can be above both. A delayed initial set, a spent 12/min budget, or a higher dead path ahead of B2 can exhaust the guard. A3 may then supersede an active B2. Conversely, a cached authentic B2 from a device already gone can suppress A indefinitely. If A and B both return to empty sets they may both publish until discovery converges. Repeated losses before authentication let them alternate. Authentication proves an epoch existed, not that a device is still active.

Today a self reader is owned by the publisher and recreated with a new policy (`call/session.ts:549–576`, `page/ports.ts:236–256`). Repeating that on every renewal loses the page's self mark, bars and rolling probe budget (S:22,141). The facts port cannot identify which probe timed out. A still-listening old self reader could even accept A3 as another device.

Keep one self policy and bridge per credential/label, independent of publisher lifetime. Use `resumePublishing` (`reader-policy.ts:670–674`), update the filter **before** exposing the new path, cancel obsolete probes and preserve the greatest authenticated mark even after withdrawal. Refuse to publish a resume below a known higher mark and explain how to correct the clock or use another label. Keep explicit Resume available after a stale authentic takeover. Never answer supersession with automatic minting. The old self reader must outlive the generation attempt but release its old connection work synchronously.

Promise priority only for a greater instance actually authenticated before publication. Bound the entire guard, try eligible greater paths in order, keep observing after it expires, and define the timeout choice. If active-device priority is absolute, unresolved greater candidates or missing sync must lead to watch-only with explicit Publish here. A timer cannot prove absence. Test both clock orders, two simultaneous returns, stale and multiple paths, repeated loss, budget exhaustion and late self callbacks. This part of slice 5 cannot wait.

### 6 · P1 · A Promise alone cannot prevent a dead or late install

**Before starting.** P:97–111,175–182,341,353–354. Attaching `.then` to an already fulfilled promise and installing in the same turn installs first. A delayed timer can also lose to a result after 10 s. Admission time and elapsed attempt time are separate. On Lite-06 the pin can return before peer SETUP (JS `net/src/connection/connect.ts:640–645`, `lite/connection.ts:226–230`).

Expose a synchronous sanitized terminal read backed by `session.closed.peek()` (pending is undefined, null is a clean **end**, JS `net/src/connection/session.ts:94–99`, `signals/src/index.ts:405–446`). Subscribe immediately and recheck in the same synchronous step as install. Record exactly one outcome per attempt, including pre-install closure, local cancellation, timeout and failed dial. Require current attempt, open lifetime, same usable revision, unexpired call and elapsed time below the absolute attempt limit. Pass `Duration.millis(10000)` and signal to the pin. Abort on timeout, Leave, expiry or revision change, dispose both origins and abort late transports. Test settlement before the overdue timer runs.

Separate candidate from usable connection. For Lite-06 require peer SETUP completion with a still-open session and working initial discovery before committing a handoff. Never treat the peer's implementation string as authority. Keep processing closure during setup, guard and media. Reset failure pacing only after stability. A failed speculative dial must not invalidate A or attribute A's expiry to B.

**Typed causes verified.** At both dial failure and close, match the pin's Session error class before reading its code (JS `net/src/error.ts:34–61,139–148,577–581`, `connection/connect.ts:587–612`). Unauthorized 0x2 and MalformedAuthToken 0x16 map to refused, Expired 0x18 to expired, TooManyRequests 0x7 to busy and Version 0x15 to incompatible. Missing WebTransport is a local capability failure. Clean remote close, opaque errors and timeout map to lost. Local abort is teardown. Stream codes are a different registry. Add a same-number stream error and local abort to A1. The pin can collapse a shutdown to Cancel (Rust `moq-relay/src/auth.rs:602–609`, `moq-net/src/error.rs:653–655`). Never infer restart or removal. The reason may contain paths, so expose only a code.

### 7 · P1 · A quiet label or a broken feed may never recover

**Before merge, R2–R3.** P:117–130,194–196,357. “Next announcement” may never happen for an unchanged path. A pending factory blocks that label forever. Feed error or EOF silently returns today (`call/session.ts:417–469`). Pin discovery can also downgrade to blind requests without ending the session (JS `net/src/connection/forward.ts:175–180,203–233`). A close can report sync (`announced.ts:129–140`). A three-part path with a bad opaque segment still throws (`reader-policy.ts:229–230,481–488`).

Collect the authoritative set independently. Validate all segments, enforce expected opaque before probing, propagate full/incomplete results currently discarded by `page/ports.ts:274–278`, and reoffer active paths after capacity returns. Schedule one bounded retry per still-active failed label after 10 s even without another event. Time out factories, cancel stale work and reconcile to the current set on completion. Recover failed or unsynced discovery with a paced new connection, including self. Test T17 with **no** repeated announcement.

Make offline synchronous and idempotent. Clear availability, abort probe and timer, end the exact session once, cancel retry work and fence already queued calls including `bridge.ts:933–944` before they read a replacement input. Pause the 250 ms kick. A probe ended on loss uses existing exponential backoff up to **60 s**, not always 3 s (`reader-policy.ts:385–393,536–541`). Test repeated losses and prior budget use.

### 8 · P1 · Wakeups can defeat the slow tier, and some button states have no action

**Before merge, specify in R1.** P:111–115,148–156,179,206–213,326,343–355. A 2 s floor alone permits 60 starts in two minutes and 900 in 30 minutes with repeated hints. A 60 s jittered wait is 30–60 s. “Under 80” is not a hard bound. An immediate open/close loop can reset both outage clocks on each install. The pin may hedge once per address and four addresses are allowed (`call/relay-config.ts:5–16`, JS `net/src/connection/connect.ts:772–803`).

Use one outstanding round and one next-eligible time. Enforce the 2 s start gap even on change. Preserve refused/slow and busy minima across hints and clicks, define whether 5 s is a floor or a jitter base, and measure the outage until 30 s stable. Count actual opens. T3's 500 ms requires an old-enough previous start. Test floods over minutes, immediate closes, and manual restart after an unattended stop. Rotation can wait for slice 4, but never declare the whole page incompatible from one relay while another could work.

| State | Action in slice 1 |
|---|---|
| First join, dialing, guard, or handoff pending | Show progress, coalesce clicks, never start a parallel dial |
| Waiting, busy or refused | Request one earliest permitted retry and show when |
| Paused after 30 minutes | Click or visibility starts a new bounded window with the same usable admission. Keep the button available on a continuously visible page |
| Healthy | Make-before-break, keep incumbent on failure |
| Publisher failed | Retry in place, including timed-out work. If offline, dial first |
| Superseded | Reconnect for watching only. Separate explicit Publish here |
| No usable revision or expired | Stop automatic and manual dials for that revision. Host can paste. Guest can Leave and use the home paste box until slice 3 |
| Missing API, incompatible, ended or left | Replace Reconnect with accurate supported-browser, reload or role-specific rejoin actions |

The stop itself strands nobody under this rule. Stop only automatic work, keep Leave and refresh available, and never silently renew the window on an online event. Dispose wake and admission listeners on end.

### 9 · P1 · Admission and call end need separate authority

**Before merge, R7.** P:162–182,245–268. A null `current()` cannot distinguish a shorter guest token running out from the fixed call end. A host who pastes after waking past expiry but before the timer runs can move the deadline first. A shorter paste can end a live call early. Owner-ready has no deadline element. A late generation or capture can start before the next tick (`page/app.ts:154–182,346–395`, `call/admission.ts:39–76`). A slow clock is corrected only if the relay actually delivers Expired, and only for dialing.

Keep a provider-neutral snapshot with call deadline, active and candidate revisions, next token expiry and a reason when unusable. Check before mutation, on wake, after every await that can enable media or installation, and at the point of use. End/dispose before processing an overdue paste. Reject shorter host replacements now. Keep the live grant distinct from any shorter guest replacement. Expiry of A still tears down current A even if B was pasted. Never reject B for it. Changing revision while disconnected wakes the supervisor. While healthy, explicitly trigger a handoff for an eligible replacement before A expires as R:249 requires, or document this existing gap until slice 2. No provider login or token decoding belongs in the core.

### 10 · P1 · The proposed gates can fail on success and pass on stale media

**Before merge.** P:59,369–385. Separate three measurements.

- **Opens and charges.** `mjolnir-a8tt` landed in `0e24a286`. I verified the required recovery for admitted, retryable names with a fresh applicable manifest. The bridge keeps the accepted epoch, takes due manifest retries, closes an early probe subscription while waiting, reconstructs owed media on its issued handle and cancels a delisted wait (`bridge.ts:963–1017,1076–1119,1502–1587`). S4–S7 passed. After seven failures, early/late video opens were 8/8, manifest opens **9/8**, with **one** retry charge in the new window (`session-close.pinned.test.ts:312–385`). Ordinary starts and candidate probes are separate. Replace B2's opens-equal-charges assertion with these counts and a charge per actual replacement. Include six failures, both names, repeated loss during the wait and the real offline path. S:24 does not authorize resetting spent keys or exceeding track limits.
- **Freshness.** A cached authenticated manifest can advance acceptance before its frame is refused or its snapshot validated (`bridge.ts:906–914,994,1027–1035`). Require per-epoch, post-switch identifiable video **and audio** in both directions, plus actual playback, and exclude stopped/muted media. Count repeats separately. Existing page audio stats count bytes (`page/ports.ts:301–309`). Keep the player attached across the switch. E2 closes and reacquires its mirror. B3 must actually submit stale handles. B4 must test equal-group continuation, duplicates, a lower epoch and delayed unseen media inside the authenticated window (S:123–125). “No frame below the mark” is too strong for reordered media.
- **FETCH.** B4's direct pair (`lite06.pinned.test.ts:1–5,40–49`) has no Rust relay. My rerun of `c4-backfill.pinned.test.ts` confirmed steady 10.1 s START now recovers on the second try and M4/M5 product cases sent zero. M4 with throttled timers and no manifest still generated **2,658** requests in the mock, 2,215 below the mark. The [repair review](2026-12-26-subscription-fix-repair-review.md) predates `48d3f6b9`. The [updated note](../proposal-2026-12-26-subscription-fix.md) §§9.6–9.8 reports zero on 16 short clean joins. The [relay findings](2026-12-27-relay-fetch-and-covered-group-findings.md) §2 measured zero from readers and up to eight **relay-originated** requests under disturbance. Eight is an observation, no ceiling. Add a real two-hop reconnect test over 60 s with reorder, first/last loss, quiet and suppressed timers. Count reader requests, forwarded requests and relay-originated requests separately. Require zero on clean runs, retain the existing two-per-lost-group reader target for injected loss, predeclare a separate relay limit and fail any sustained walk. Keep START and authenticated floors. If the no-progress case walks, fix it before claiming bounded recovery or explicitly scope that claim and keep the wider-release gate (`mjolnir-rurh.9.2.6`).

### 11 · P1 · The host pause wording permits accidental extension or premature destruction

**Before slice 2.** P:245–268. “Current” could be the last paste, the still-live A or the rejected B. Shape and matching outer metadata do not establish admission (`call/owner-token.ts:3–6,50–62`). A well-formed refused paste with a later expiry must not buy more retention. A late A close must not pause admitted B. “End of an admission pause” also describes successful resume. D3:76 still says calls end at exp. The host cannot extend issued guest deadlines.

Keep §6 items 4–6, compare item 5 against the governing grant, and replace items 1–3 and the D3 insertion with the following. Amend C3:15,171–176 and both `design.md:71,76` explicitly.

> For the owner only, the governing expiry E is the expiry of the initial accepted mint until the relay admits a session, then that of the last successfully admitted owner revision. A candidate paste does not replace it. Before Join and in call, at E by page clock or earlier relay Expired for that governing revision, the page SHALL pause locally. It SHALL close the session, retire publication, take readers offline, release all capture, clear invite output and retain the secret, issued labels and reader state only in page memory. It SHALL show the cutoff and preserve media choices. Guests' call ends do not change.
>
> The cutoff is E + 1800 seconds by page clock. Leave or call end discards the secret immediately. At or beyond cutoff the page SHALL end and discard before any further action, including the first runnable action after suspension. A wake, retry, repeated token or unsuccessful paste SHALL NOT move the cutoff.
>
> Only an explicit fresh same-root, same-label owner admission may start a bounded resume attempt during pause. Only that attempt may dial. No media may start before successful admission and a final cutoff check. On failure the original cutoff remains. Success before cutoff SHALL resume the same call with the same secret, a fresh producing generation and the last camera and microphone choices. Screen requires a new gesture. Before first Join, a paste SHALL NOT start capture or join without consent.
>
> For the owner, expiry begins this bounded pause. Successful resume continues the existing call. Leave, reload or an unresumed cutoff discards the owner copy. Guest deadlines remain fixed at first admission.

Treat a pre-Join replacement as provisional until Join. Say that the bound is by page clock, with disposal on the first runnable turn. If a real-time maximum from an early relay close is wanted, also cap by elapsed time since that close. Test a syntactically valid rejected token, late A, and sleep over cutoff.

### 12 · P2 · The evidence and commit sequence need smaller corrections

**Before the affected commit.** P:341–359,373–409. No R commits exist to compile. The current build passes, but the sequence is not independently green as written.

| Commit | Assessment and minimum adjustment |
|---|---|
| R1 | Pure and independent after finding 8 clarifies the schedule. Inject monotonic time and jitter. |
| R2 | Dependency now present. Correct B2 accounting, add the capacity case and stale-handle checks. |
| R3 | Can stand alone with retry, validation, feed recovery and fakes. |
| R4 | Add synchronous close read, timeout disposal and isolated output. Test T1 rejection here. Its automatic next round belongs to R8. |
| R5 | Needs R6's offline wiring before renewal. Land disconnection first or keep renewal dormant. Include the self guard, media boundary, adapter types and fakes. Existing tests at `call/session.test.ts:444–461,568,725,846–877` assume old semantics. Update affected cases here, including the failed-join retry. T6 can use manual redial here and automatic redial in R8. |
| R6 | Move offline ahead of R5. B4 can run as a bridge test once R2 exists. Require its recovery result before R8. |
| R7 | Revisions plus disposal and expiry checks. Admission changes that now prevent an expired dial are observable. Test them here. |
| R8 | A default-false parameter can gate automatic supervision only. R3–R7 already change the page. Keep the old entry path and terminal tests in off mode, then run the new tests in on mode. Include state text and test actual missing entries rather than fallback strings. |
| R9 | Turn on in the candidate. Keep the off path through integrated validation if rollback by switch is intended. Removing it here leaves artifact rollback only. Replace terminal tests with new assertions. |
| R10 | Evidence alone is fine if R9 and R10 are gated together. No activation on the strength of typechecking. |

C2 needs evidence that A's old subscription is still held across B's announcement. Two sessions alone do not prove it. Force the overlap in the harness. For C4 separate controlled early relay expiry from a local countdown that can win the race. For C5 distinguish a typed Unauthorized close from an opaque refusal, which must also retry slowly after the threshold. C6 should measure from wake, with throttling. Run C7 on a live reload and restoration as well as after Leave. Keep C9's sentinel-only check for pin logs (JS `net/src/lite/connection.ts:387–395`). Keep role context through `endCall`, which clears it before rendering (`page/app.ts:406–420`). An already-expired invite at :189 currently shows only Leave. Give that view the promised paste path.

## Round 1 disposition

| Finding | Status | Reason |
|---|---|---|
| F1 | Answered for the original defect | Landed and verified. Offline integration and corrected B2 remain. |
| F2 | Answered by design | Explicit new join works with normal new labels. Until slice 3, explain Leave and paste. |
| F3 | Partly answered | Loss no longer waits for permission. Queue and close races remain. |
| F4 | Partly answered | Separate input and revision help. Shared publishing and pre-expiry handoff remain. |
| F5 | Partly answered | Fresh paths remove dependence on a same-path restart event after loss. They do not cancel old work, solve handoff or prove the held player follows. |
| F6 | Partly answered | Isolation helps other labels. A quiet failed label, failed feed and invalid opaque still need handling. |
| F7 | Partly answered | Good cutoff anchor and capture intent. Late actions, retained media and provisional admission still matter. |
| F8 | Partly answered | Cause taxonomy works. Hints, flaps, counts and failover remain. |
| F9 | Partly answered | §7.4 recognizes clock order. §5.1 and the takeover guarantee still exceed it. |
| F10 | Partly answered | Same-writer continuity is fairly removed. Key/counter separation, retirement, source freshness and both FETCH hops remain. |
| F11 | Partly answered | Better event counters, still ambiguous C1–C6 and reload evidence. |
| F12 | Partly answered | Better split and typecheck. R4–R6 test dependencies and switch scope remain. |

## Factual checks and experiment timing

**Verified.** `scripts/pinned-deps.sh verify` checked 1,379 files. Bun 1.3.14 and Node 26.3.0 ran the supplied generation and invite probes in scratch. E1 produced four increasing epochs across a five-minute reversal. JS `e2ee/src/epoch.ts:26–29` uses no-argument v7. `uuid/dist/v7.js:3–29,47–64` holds time and increments the sequence, advancing time on wrap. I checked the installed tree receipt against the producer pin, ran `scripts/typecheck-page.sh` with TS 6.0.3 and built `79b79675e9ea5be3045a` with `bash scripts/build-page.sh`. Vite's per-chunk graph had one epoch module and one v7 module, both in `app-C5yQr48h.js`. Its bytes matched the finalized app after build-ID substitution. Repeat the per-chunk check at R5 and reject a non-increasing local mint before publication. This evidence covers one loaded page, never independent tabs.

**Counters.** S:151 permits fresh generations. JS `e2ee/src/derive.ts:128–136,163–168` and `key.ts:79–101` bind context, epoch, kid, semantic name and domain to the key. The nonce combines group and frame. `generation-internal.ts:114–119,153–171`, `track.ts:73–79,115–119` and `group.ts:72–90` claim the name, reserve groups and spend indices before encryption. With two successive real bridges on the same source I compared fixture key derivations and counted seal admissions for manifest, catalog, audio and video. Eight distinct keys, zero repeated IVs within a writer. Numeric counters can recur across different keys. Always call `produce()` for each new writer, including failed starts. Never reconstruct a producer from an old epoch. Retirement fences synchronously (`bridge.ts:227–234,477–503`). V5/V5b passed. Keep B5 for overlapping retirement and creation.

**Verified with limits.** E2 overlap took 11–12 ms and retire-first about 1.51 s on passing runs. In one unmodified rerun the latter timed out after two frames. With diagnostic logging one of five runs also timed out. Both received frames in that case were the fresh 20,000 pair, mark (20000,1). The probe requests four, including two cached frames (`2026-12-27-reconnect-r2-probe-generation.ts:33–51`). Assert fresh markers exactly once and measure old markers independently. E4 reproduced `mint_paste_label_used`, `refresh_wrong_label`, an accepted late refresh with unchanged deadline 2000, and a new admission valid at 2100 until 5000. It exercises neither UI nor relay admission. In scratch, Bun passed 95 tests across session-close, c4-backfill, owned-reader and lite06, plus 30 across c2-review and bridge.

**Storage.** No proposed application persistence. Keep tokens out of state, diagnostics and logs. Dispose listeners and timers, clear text and discard obsolete references on Leave, replacement or end (`call/credential.ts:71–82,96–119`, `page/app.ts:406–420`, S:108). A browser may retain navigated links in global history. The four-store and bundle leak tests for the future implementation remain unverified.

**Experiment order.** The retained-broadcast assumption needed a pre-start experiment. Finding 1 records the failure. Decide on clean outputs now. Test that design on live encoders before R5 merges. Actual visible restart, audio, held player and relay overlap can gate the candidate before merge. No same-path relay experiment is a prerequisite once finding 4 is fixed. Connection detection, physical opens, browser close delivery and permission behavior remain unmeasured.

## Owner decisions and later slices

1. Approve the **host pause** with finding 11's edits. Keep manual reload and no browser storage.
2. **Stop screen sharing on loss.** One explicit gesture restarts it. Enforce this at the outgoing media boundary.
3. **Accept a short playback restart** with fresh media. Do not promise its duration or permit replay of stopped content.

Keep slice 3's explicit new join and the old deadline. Preserve mute intent, fence double pastes and validate root, key, kid, expiry and changed label before leaving. Local validation cannot guarantee acceptance of an opaque token. Say when the old call will be left. After end there is no old key to compare. The existing home flow needs Use invite then Join, so qualify P:310's one-click promise. Slice 4 can add rotation if attempts already carry address and outcome. Slice 5 can refine messaging after finding 5. Keep identity providers and mid-call key changes out of this work. Remaining lifecycle and acceptance work is tracked in `mjolnir-s1ja`.
