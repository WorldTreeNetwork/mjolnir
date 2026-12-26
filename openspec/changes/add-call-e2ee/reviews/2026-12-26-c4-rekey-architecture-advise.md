**SEND-BACK — C4.** Start S0 as measurement only. S2 can start once its contract includes mutual exclusion and cancellation. Hold S1 and S3–S6. The proposed adoption can leave an old microphone live indefinitely, the second publisher can lose the active renditions, and the proposed range cannot bound requests at both hops.

Independent source and receipt review at Mjolnir `c39803ba02bbc0519ec870f11e38df14d0ae79d5`. P means [the proposal](../proposal-2026-12-26-c4-rekey.md), S means [the spec delta](../specs/call-e2ee/spec.md), and client paths start at `clients/call-crypto/`. Spike paths start at `spikes/complete/`. No browser, relay execution, build or unit run. Counts below are from the supplied logs. Wire conclusions are source analysis.

### 1. P0 — Adoption can precede the last old seal by an unbounded interval

P109,138–145,164–168,261–262 gives a synchronous success followed by asynchronous start. S81,83,93–97 and design.md:105 prohibit old production after adoption. A pending start need never succeed or fail. Even success has a gap. `bridge.ts:244–263` waits for local input, creates a manifest and calls local `route.announce()`. `page/ports.ts:294–336` returns later via an await, with no relay acknowledgement. U19 checks order alone. A delayed K2 success after K3 can reinstall a retired publisher.

**Repair.** Specify one commit point. Prepare a hidden generation, then announce locally and synchronously fence/retire the predecessor in that task before reporting adoption. If preparation can wait after a validated replacement is taken, fence old writes at once, including queued work. On failure, timeout or offline adoption retire anyway, stay silent and retry only the latest kid. Cancel stale starts on another replacement, supersession, expiry and leave. Test a hung start, reverse completions and seals across both boundaries. Keeping the old key live requires a security amendment.

### 2. P1 — The second publisher would displace its own source

P35,164,312–314 assumes two encryptors see one live plaintext feed. `page/ports.ts:212–215,294–310,339–346,362–374` makes a new Hang broadcast on the same local path and binds each encoder once. Pin `publish/src/broadcast.ts:454–464` and `net/src/origin.ts:1472–1479` replace the previous route. Camera, screen and microphone lifetimes descend from the retiring publisher (`call/session.ts:525–545,613,710`). The new route can have no renditions. Retiring via supersession also fences capture (`:568–576`).

**Repair.** Give the call a single local broadcast and capture/encoder lifetime across rotations. Rotate only protected output and its own scoped observer. Preserve explicit supersession and user mute/stop. Exercise live camera, screen and microphone without reacquisition, toggles during startup, retry, and leave with a real local origin.

### 3. P1 — Token admission, credential custody and replacement are not atomic

P138–158,189,203–205 admits the token before R7 can refuse and accepts a greater kid with the same secret. A kid change cannot revoke knowledge of that secret. `call/invite.ts:111–133` checks token shape and supplied expiry. Only the relay accepts the token. `call/admission.ts:3–5,44–75` mutates the next token and fixes guest call end. `page/app.ts:303–336` and `page/call-session.ts:100–111` retain the initial credential. A map deletion alone cannot release it.

**Repair.** Stage and validate the whole trusted owner handoff, including same call/label/root, safe kid, expiry, cumulative canonical list and fresh secret. Reject known secret reuse using `call/credential.ts:27–49`. Recheck session and kid after awaits. Commit token, credential map and core together or leave all unchanged. Preserve the original guest end and distinguish a locally staged token from successful admission. Clear superseded closures, invite text and owner raw bytes (`call/credential.ts:96–123`). Reject self-removal on paste **and rejoin**. If a removed party received the link, treat that key as disclosed and rotate again. Refusal cannot recall it. State the trusted delivery assumption for unsigned list metadata.

### 4. P1 — A replacement can miss a peer that already switched

P174–183,207 requires acceptance, but `call/session.ts:431–468,486–514` records paths and reconciles once per connection. A K2 announcement already offered to K1 will not necessarily recur. A late K1 factory can also finish after removal. Simply cancelling that factory can exit the whole feed at line 449. `page/ports.ts:228–263` reduces reports to status booleans. `bridge.ts:821–830,909–911` accepts **before** snapshot application or mirror availability.

**Repair.** Reconcile each new reader immediately from the active set, including empty, and on sync, full refusal and handoff. Fence every continuation by connection, label, kid and reader attempt. Skip obsolete work without ending the feed. Deliver distinct accepted, refreshed and ended events with live identity, including for self. Switch authority and count completion on first authenticated acceptance even with an invalid snapshot. Keep playback and retry facts separate (S22,141). Test preannounced K2, delayed creation across removal, same-epoch refresh, failed manifest validation and reordered callbacks.

### 5. P1 — The deadline is right, but retained authority has no reliable end

P127,176–193,256–259 gets the once-written K1 deadline right. A label still on K1 at K3 must lose K1 at 600 s even when K2 expires at 900 s. S81 permits early discard, so skipping unaccepted K2 costs continuity but is allowed. R4 assumes no reacceptance. `bridge.ts:629–639,1172–1188` actively retries and preserves mirrors. Releasing only mirrors while retrying violates S24,123. A publisher leaving can end the retained session long before U14's asserted open reader. A timer and session reports cannot guard each successful write (`bridge.ts:1054–1075`). R17 also conflates no acceptance with no new media.

**Repair.** Define a retained mode. Cancel candidate work and freeze selection to the accepted source, or explicitly preserve C1 reacceptance with its generation, marks, mirror and budgets. On permanent end close the whole reader, keep any waiting obligation separately and release unused key references exactly once. Never recreate a discarded old reader. Check elapsed time before old work resumes, after async opens and before mirror/output delivery, including after page suspension. Drop the old sink and queues at expiry. Keep a waiting state for expiry without new media, including early end. Test hidden versus departed separately, K2 accepted just before K3, delayed timers, pending reads and last-user cleanup. Exercise the S81 forgery limitation with a distinct old-key holder in a controlled fixture and confirm cutoff at removal, acceptance and timeout. U22's ordinary fake frame cannot establish that boundary.

### 6. P1 — Two mirror names do not isolate two players

P172–183,193,282,292 changes map keys but leaves one label-only sink. `page/ports.ts:264–291` creates an unmuted player and attaches a canvas immediately. `page/app.ts:242–260` removes whichever canvas has that label, even on old cleanup. A probing reader can blank good video and old cleanup can remove its successor. `page/video-player.ts:49–63` gates download on visibility. A hidden player may never present the frame R15 waits for. The full player has a separate audio graph (pin `watch/src/player.ts:174–197,273–274`, `watch/src/audio/emitter.ts:59–108`).

**Repair.** Assign a single presented sink per label with generation-checked detach and one audible source. Specify a visible handoff even for audio-only, invalid catalog or no next frame. Simplest is to flush on acceptance and show loading. If draining preaccepted buffers, keep the old-key warning until gone and bound the drain by removal/expiry. Test actual presentation and audio silence with queues primed, stale disposal and no-audio fallback, alongside `page/ports.test.ts:444–493` and `page/video-player.pinned.test.ts:154–168`.

### 7. P1 — Shared timestamps still allow concurrent probes

S22,141 requires one at a time and twelve starts per label per rolling minute. P197,245–247 shares only the latter. `reader-policy.ts:249,292–293,371–392,558–608` keeps the live probe locally. Each bridge schedules independently (`bridge.ts:629–639,675–703`). Closing during a probe currently cancels it outside normal completion (`:1197–1218`).

**Repair.** Share a per-label active permit as well as the rolling charge history, or prove retained readers cannot probe before enabling the successor. Release the exact permit on every terminal path including close, without refunding starts. Prefer current work, propagate exhaustion beside playback, and cover self-observer recreation. Add simultaneous starts, timeout/close, stale release, starvation and rolling-boundary cases to U9–10. Preserve C1 standalone and randomized cases.

### 8. P1 — Rejoin can silently leave the old tab publishing

P213–215,283–284,338 conditions the warning on observing a different opaque segment. S83,99–104 and design.md:109 require a warning unless the old tab is actually stopped. A hidden, disconnected or other-browser tab can keep sealing. Withdrawal proves nothing. A one-shot channel send gives no confirmation and a bare higher kid is no evidence of owner authorization.

**Repair.** Give a pre-rejoin close instruction independent of announcements. Keep the warning unless a tested scoped stop is confirmed, with fallback across origins, browsers and suspended tabs. Scope and validate any signal, never send key material, and document its same-origin trust and denial-of-service limit. Test missed signals, unrelated calls, equal/stale kids, hidden routes and actual old seal cessation. Keep owner completion separate. A valid removed token still permits scoped traffic until expiry. P344's claim that no adopted page renders old-key material is too broad given S81 and R20.

### 9. P1 — Owner completion lacks an issuance and recovery contract

P203–209,270–275 treats issued originals as issued replacements, assumes fresh mints and calls a new cycle recovery. `call/owner-invites.ts:27–52` refuses reuse of an issued label and `page/app.ts:122–154` depends on manual mint paste. `call/owner-token.ts:38–55` validates outer metadata. `call/invite.ts:148–155` omits an explicit empty list. The old composer can continue issuing the old secret. After reload `page/app.ts:54–65` has neither owner nor roster. U28 only constructs an empty module. S81–83 and design.md:107 require an owner-reestablished set. Acceptance under a past kid does not establish publication in this cycle.

**Repair.** Separate intended, issued and accepted labels per cycle. Track outstanding issuance explicitly so partial failure cannot appear complete. Specify how the owner obtains and validates same-label mints, changes the active composer, carries removals to later invites, and excludes self, unissued and already removed labels. Encode explicit [] and preflight bounds and kid overflow. Fence stale cycle results. Show unknown alongside invite-needed on loss, with an explicit roster recovery action or state that the old cycle stays unknown. Test partial issue, second-cycle subtraction, past publisher now silent, truly empty versus lost set, never-publisher reason and acceptance with an old tab still active.

### 10. P1 — A descending fill exists. A walk on every join is unproved

P52–90,113 overstates the evidence. I counted 372 distinct descending warnings for the catalog physical name in `logs/b-chromium.log:5–15,48–434`. The only omissions from 373 through 0 are **367 and 312**, exactly the earlier published catalog keys. The first logged decrypted frame is 374. Warnings count failed serves, not all attempts or the source of demand. `logs/c3-runtime/2026-12-15-r1-pass/r1-chromium.json:38–58` shows four adjacent warnings without that mapping. `i6-diagnostic.mjs:15,32` filters and prints, while `logs/i6-teardown-diagnostic.log:2,5–13` preserves an aggregate 4754, profiles, a 23532 ms sampled gap and a returned close. `logs/i6-morphie.log:9–13` passes with 9501 ms. Neither identifies the cause (`i6-finding.md:10–18,25–27`).

Pin `net/src/track.ts:2902–2935,3504–3505,3526–3614` intersects demand, coverage, already owed work, drops, cache and freshness. `net/src/fill.ts:621–629,657–666` and `net/src/lite/subscriber.ts:2032–2064,2090–2104,2331–2443` serve one still-wanted key per FETCH within a fill, descending by default. Fills can overlap. OLD can dispose of a prefix, live delivery or cancellation can remove demand. There is no unconditional K-stream or call-age law, nor a 30-second wall-clock prediction. The product manifest uses wall-clock keys (`bridge.ts:413–417`).

**Repair.** Downgrade P88–90 to a conditional mechanism. Measure first held, served and decrypted keys separately, including manifest, catalog, audio and video. Trace failures, successes, cancellations and outstanding work per hop, kid and track. Preserve the I6 sampling qualifier. Vary range and budget independently, with old subscriptions closed and open, and measure audio separately from CPU and frame gaps.

### 11. P1 — Relative zero constrains the local window only. R3 calls a missing API

Pin `net/src/track.ts:3247–3264,3320–3328,3389–3403` and `window.ts:713–738,788` support latest known local group, or first on an empty track. This excludes the resolved reader's lower prefix. The current group can contain cached frames starting at a keyframe (`hang/src/container/legacy.ts:155–179`, `bridge.ts:381–388`). “No history” and “next group” are both wrong. A lower initial served group leaves interior gaps. Lite-06 transmits **no floor** for both choices (`net/src/window.ts:251–264`, `lite/subscriber.ts:1411–1423`, `lite/publisher.ts:536–541`). Rust `lite/publisher.rs:135–140,3073–3092` starts with zero floor and serves FETCH via a track fetch. `lite/subscriber.rs:13000–13026` has its own paced upstream fill loop. This is a terminating relay, not a transparent stream counter (`moq-relay/src/connection.rs:138–158`).

P125,131 cannot compile as stated. `bridge.ts:305–319,340–364` already refuses nonincreasing starts. Pin `e2ee/src/track.ts:25–106` exposes append/create, not net `skipGroups`. For a declared in-range skip, JS `net/src/lite/publisher.ts:1377–1391,1439–1459` emits a drop on 06. Rust `lite/subscriber.rs:12492–12523` records a final drop and `lite/publisher.rs:5387–5421,5508–5517` can forward a drop. JS `lite/subscriber.ts:2564–2579` settles it. This supports propagation, not delivery before a racing FETCH or coverage below the served start.

**Repair.** Make S0 prove a two-hop bound on cold and warm copies, sparse prefixes **and** interior gaps, without assuming local ranges travel. Test protected append only where timestamp conversion preserves the exact start, including null and nonstandard scales. Otherwise require a reviewed API change or a different measured bound. Include manifest groups. Retain a failing control and leave the P1 open if the product path still walks.

### 12. P1 — Finish is possible but is queued

P166,235,239,346 asks the right question at the wrong layer. Pin `e2ee/src/group.ts:63–90,97–114` aborts an individual group without aborting its writer. `e2ee/src/track.ts:80–106` queues net finish behind writes unless the **track** was aborted. Net `track.ts:2470–2483` permits finish while open. `e2ee/src/broadcast.ts:58–59`, `net/src/broadcast.ts:530–532` and `net/src/origin.ts:1472–1479` do not certify subscribed tracks have finished. Current `bridge.ts:434–461` aborts entire tracks.

**Repair.** Keep immediate fencing and abort each outstanding group, including manifest and detached work. Request finish before broadcast close and withdrawal. Observe settled track ends separately from synchronous calls and group errors. Instrument actual seal admission as well as bridge requests on both paths. Repeat held, queued, detached, failed and pending-start cases (`c2-review.pinned.test.ts:49–110`, tasks.md:172–180). No spec exception is justified by group abort.

### 13. P1 — A shorter transport delay can silently discard the evidence C2 and C5 need

P113–123,199,310 combines publisher input, first read, probe and same-epoch recovery. A newer cached group can hide a valid equal-group continuation or the only usable catalog. A zero-delay probe can miss a usable snapshot behind an invalid or stalled newer one. A static catalog may be written only once (pin `publish/src/broadcast.ts:500–522`). A manifest refresh every second does not refresh it. S22–24,63–65,123–125 and tasks.md:75,77–78 keep the 1500 ms probe, six track retries, authenticated order and mirror rules independent of delay. `manifest.ts:225–235,271–292` implements zero manifest/catalog/null and provisional 120 ms scaled media, with only index zero applicable. `owned-reader.ts:58–63,224–231,267–290` preserves raw options, cancellation and index association.

**Repair.** Split join from resume and define null versus zero max age. Require delivery controls before choosing any delay. Re-run C1 deterministic/randomized, manifest M10–13, owned-reader, bridge B01–08, C2 review/errors, lite06 and session-close, C5 T1–4, E1–2 and O0–7 without weakening expected delivery. Especially retain B05 (`bridge.pinned.test.ts:146–210`), T3/T4 (`c5-tamper.pinned.test.ts:184–228`) and O2–4 (`c5-order.pinned.test.ts:341–432`). Add both-kid N1/N2, real late join after a static catalog, wrong high group before restart, open GOP, loss/jitter and periodic/changed listings. Repeat affected browser/native relay interop, shared vectors, page build/closure, media runtime and teardown on the candidate artifact. Preserve open gates as open.

### 14. P1 — Acceptance can pass without demonstrating C4, I1 or I3

P225–239,254–264,288–301,350 confuses silence with a bound. U4 sets its own target from the baseline. U3 can miss all churn before session-end. A browser warning omits successful fetches. B1 lacks a seal-to-output identity, and one audio group does not establish continuing playback. B5 never hands over. B8 does not force stagger or retention. No I1 network or persistent-history check exists (tasks.md:91,96). Whole console capture risks credential disclosure (S6,108). `logs/b-rekey-run1.log:1–4` and `b-rekey-run2.log:1–4` show 34/46 pre-retire advances and 21/14 buffered frames, then watchdogs. B5's literal immediate silence contradicts permitted tails.

**Repair.** Require live baselines, per-publisher sequence markers, positive old-reader control, a finite post-switch observation with continuing decoded/presented audio and video, catalog and end-of-run quiescence. Count opens through retirement and drain at both hops. Predeclare zero prefix work and a numeric loss-case ceiling independent of key distance. Specify five total throttled runs or 25, fixed seeds, bounded waits and cleared harness watchdogs. Record gaps without a product latency promise. Reproduce both spike scenarios with staggered handoff including Firefox. Actually deliver after a delay and verify loss then recovery. Use sanitized network, history and fresh-admission receipts. Add explicit C4 cases for publishing counters across reconnect, fresh process mint, two-kid N1/N2, real forgery boundary, full buffered audio removal, previous publisher missing despite empty announcements and active-old-tab completion. U18 checks reader identity only. Do not close the P1 on console silence or unexplained convergence failures.

### 15. P2 — The slice graph and test runner omit required work

P219–225,305–326 assigns the same backfill file to S0/S1, schedules S5 alongside prerequisite S4, and puts U6's page behavior in S1. S0 cannot run the nonexistent replacement API. S3 needs bridge events and a clock. R29 has no owner. `call/lifetime.ts:13–19,42–63` ignores async results and `bridge.ts:1190–1218` explicitly permits a pending connector. `scripts/test.sh:39–48` enumerates tests and omits the new files. The watch suite uses `scripts/test-watch-pinned.sh:24–26`.

**Repair.** Give S0 a transport fixture with explicit ownership transfer. Freeze the lifecycle, clock, event, credential and sink interfaces before S1/S3. Put shared runner changes under one owner, require executed test counts, and run the watch suite separately. Complete S4 before S5 integration, move U6 there, then S6. Assign R29 to session and page with tracked cancellation, bounded settle failures and explicit scope for external promises. Run pending-start, pagehide, stalled fill and leave races.

### Owner decisions

| # | Disposition |
|---|---|
| 1 | Share and serialize. Engineering under S22. Doubling the allowance needs approval. |
| 2 | Measure by use case. Delay is engineering. Dropping required recovery or changing the late-join product guarantee needs explicit review. |
| 3 | Stop even on pending or failed start. Continuing old sealing changes the security contract. |
| 4 | Keep instructions. A scoped stop is optional defense in depth. Replacing instructions needs tested assurance. |
| 5 | Refuse consistently and report disclosure. Owner must reissue a fresh key if delivered to a removed holder. |
| 6 | One retained reader is permitted. Document the skipped-middle outage and let the owner assess continuity. |
| 7 | Keep token expiry separate. Disclose continued relay access, old traffic and forgery exposure. Revocation is separate scope. |
| 8 | Finish. Group abort permits it. Track abort as a substitute requires amendment. |
| 9 | Keep pin and lite-06 for measurement. Require proof before promising sufficiency. A wire change reopens compatibility gates. |
| 10 | Reject the proposed close rule. Require finding 14's independent counts and sustained convergence. |
| 11 | One real expiry run per candidate affecting timing or lifecycle plus deterministic boundary tests. A historic run cannot cover later timing changes. |

### Source boundary

Pin `4a6f522483168ace392718d68b58a402533c897d` from `logs/c3-repair/f4-refresh/producer/artifact-provenance.json:8–10`, verified against the local Cargo Git checkout `moq-71b39088639cef96/4a6f522`. Targeted source reads and searches, not whole-tree coverage. Under `js/` I inspected `net/src/{track,window,fill,resume,broadcast,origin}.ts`, `net/src/lite/{publisher,subscriber,subscribe,version}.ts`, `e2ee/src/{track,group,broadcast}.ts`, `publish/src/broadcast.ts`, `hang/src/container/legacy.ts`, `watch/src/{player,audio/emitter}.ts`. Rust line numbers refer to that base's `rs/moq-net/src/lite/{publisher,subscriber}.rs` and `rs/moq-relay/src/connection.rs`. I checked Mjolnir's `native/mjolnir_relay/src/{main,iroh_sessions,moq_session}.rs`, Cargo.toml:27–32,44–64 and the carry patch paths/hunks (`carry/runtime.patch:256,650`, `carry/runtime-setup-account.patch`). The materialized carry was absent. Verify the actual relay artifact in S0.
