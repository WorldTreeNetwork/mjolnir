# add-call-e2ee — owed work

ACTIVE BUILD (Duke answered the build-gate ASKs 2026-11-24). Third advise ACCEPT at `reviews/2026-11-24-advise-3.md` (7cc6222); six pre-code conditions are recorded below. Current authorized unit: I7 → I6 → I8 → transport-free C1; stop for Fable code review before C2. Production/deploys are outside this unit. Checkmarks below record preparation/document corrections, not delivery of product code; the Fresh advise entry records the conditional ACCEPT once its conditions commit exists. Complete harness evidence is in `spikes/complete/finding.md` and `README.md`; it does not close implementation/release boxes. `mjolnir-rurh.5` owns the shipped page experience.

## Preparation

- [x] P1. Historical room-token/path admission observation, `spikes/e2ee-path.out`. Unequal path strings do not establish label binding; old security claim is refuted and replaced by R1.
- [x] P2. Historical browser frame API test, `spikes/e2ee-js.out`. Complete real Hang media now has `spikes/complete/logs/b-chromium.log` and `b-firefox.log`; original bundle failure is historical only.
- [x] P3. Historical synthetic Node bridge test, `spikes/e2ee-iroh-live.out`; no epoch path segment was tested there. Complete label-layout native media now has `spikes/complete/logs/b-native.log`.
- [x] P4. Historical second-broadcast/finish-close test, `spikes/e2ee-rekey.out`, with out-of-band epoch; not announcement discovery proof. Complete rekey uses announcements in the new layout (`spikes/complete/logs/b-rekey-run1.log`, `b-rekey-run2.log`).
- [x] Fresh advise after preparation — ACCEPT: `reviews/2026-11-24-advise-3.md` (review commit `7cc6222`); all six conditions landed in `c483bc9`. Duke answered all six ASKs on 2026-11-24 (recorded below); build gate open.
- [x] ASK (build gate, answer 2): Duke accepts epoch-in-path for `01-wip`, or chooses lite-07/upstream instance transport. Recommendation: use the tested path fallback only for this profile and revisit at the profile bump. Evidence: `spikes/e2ee-path.out`, `spikes/complete/logs/b-native.log`; design D2. ANSWER: epoch-in-path approved for `01-wip` only; the layout is decided again at the profile bump. Duke 2026-11-24, shown the recommended option for each of the six questions: "Looking good. Go with the recommended options for all of these questions."
- Recorded decision (not an open ASK): operator-served JavaScript trust boundary. Answered by Duke 2026-11-23 for this iteration, recorded in the review; non-extractable keys are only a partial mitigation. Evidence of export refusal but allowed use: `spikes/complete/logs/crypto-browsers.log`. This does not answer invite persistence or default-on profile.

## Send-back 2026-11-23

Unchanged review: `reviews/2026-11-23-advise.md` (Fable, contract `847f60d`). Checked R boxes mean the requested contract edit is present for a second review, not that the reader accepted it.

- [x] R1 (B1). D1/D2, proposal, first two requirements and ADR use label-in-context/path("call"); transplant scenario swaps both segments and aliases physical names. Evidence: 5a NO-GO / 5b GO in `spikes/complete/logs/b1-relabel.log`; regression already copied to `spikes/rust/tests/b1_relabel.rs`; original review source unchanged.
- [x] R2 (B2). D7/ADR record “not ready yet”, decided/not-landed successor at the pin, exact upstream source references, per-key limits and exhaustion behavior. Layout/ordering/manifest belong to the profile and must be re-decided at upgrade.
- [x] R3 (B3a). Encryption spec constrains content delivery only. Proposal/D3 name invite lifetime from mint, guest inability to renew and shared label on forwarded links; `mjolnir-rurh.5` owns the guest experience under room-auth. No delegated-invite change is currently named.
- [x] R4 (B3b). Replace guest-thaw requirement with per-process-instance producing state. ADR owns future VMGENID-only/observed-reseed conditions, legacy refusal and host trust boundary for guest readers and publishers.
- [x] R5 (B3c). Spec says current session-history entry, never global-history erasure; D3/proposal/ADR record both persistent-history failures and Chromium session files. C3 carries the product history check and delivery ASK; logs: `spikes/complete/logs/b3c-history-chromium.log`, `b3c-history-firefox.log`.
- [x] R6 (B3d). D5/spec pin immediate retirement after announce, read-only retention and same-session scope only for in-app credential recipients. Link guests baseline is replacement invite/rejoin; proposed paste flow and Duke's choice stay open. New-credential injection in the harness is not a delivered handoff.
- [x] R7 (B4). D6/ADR include active-relay table, no platform content-processing consequence, two-sentence SFrame/MLS alternative and accepted trusted-origin boundary. Timestamp and key-handle limitations have logs.
- [x] R8 (B5). D4/spec/ADR select one manifest JSON format for both bridges, periodic refresh and duplicate handling; catalog-only discovery is explicitly unrun. Real cross-direction evidence and H.264 native constraint are recorded; conformance edge cases stay C2/H1.
- [x] R9 (B6). D9/A1/spec/ADR name the same-crate harness relay only, no production capture or shipped runtime keylog switch.
- [x] R10. Correct all four review evidence labels in design's table and C5. Historical second-read edit used greatest canonical UUIDv7 with no rollback only for WIP (superseded by authenticated advancement/fall-through in S1); F2 explains why first-live-match fails, and upstream removal of ordering is recorded. No-rollback implementation/test remains C1.
- [x] R11. Proof order reconciled: complete spike now supplies real Hang wrappers with upstream Vite plugins, then native/interop/rekey under label layout. These are evidence, not product completion. C1 requires authenticated announcement discovery. Remaining product order: adapter/discovery and bridge conformance → secure credential handoff → removal/mixed media → acceptance repeat, with C5 pin checks throughout.

## Send-back 2026-11-24

`reviews/2026-11-24-advise-2.md` (ef9ce97) is unchanged. These S boxes record contract edits for the third diff check, not executed product tests. All new reader/retention/manifest rules are unrun.

- [x] S1 (N1). Reader instance rule: authenticated mark, fall-through, page-memory scope, publisher watches its own label; three scenarios; clock limit. Design D2, spec identity requirement and ADR item 2. Candidates: 1500 ms, 12 new probes/label/rolling minute, keep accepted stream during probes. Harness first-match is not this rule; b1_relabel.rs:297 shows the forged greatest candidate.
- [x] S2 (N2). Removal: retention end, completion at the owner, publisher-side assertion, old-tab limit, cost to waiting readers. Design D5/spec/ADR item 5 use removedLabels, per-label new-kid acceptance and owner's locally issued replacement-label set; C4 tests remain open.
- [x] S3 (N3). Replay row corrected; group-order rule and test, or accepted power. Historical text edit: authenticated group-start mark with zero reorder allowance (now superseded by condition T3: frame index, zero manifest/catalog, media undecided until I8); D6/spec/ADR and C5. No claim that pinned Hang already implements it.
- [x] S4 (N4). H.264 clause fixed or moved; process and pending sentences out of the SHALLs. Codec limitation is D4/ADR-only until I2 and an explicit codec policy. Spec's non-normative placeholders carry profile/delivery choices; D7 carries successor reconsideration/freshness limits.
- [x] S5 (N5). Secret lifetime, reload, owner's copy. CreateCredential lifecycle in D3/spec/ADR, page-memory owner copy, invite required after reload; one-per-call versus standing-link ASK remains open.
- [x] S6 (N6). Manifest reader rules. v=1/context v1 map; 16 KiB/32 entries, name/type/duplicate checks, authenticated metadata authoritative, historical TRACK_INFO mismatch rejection (superseded by T4 reporting without rejection), newest valid authenticated group only; C2 tests remain open.
- [x] S7 (N7). Label corrections and the five small test additions. Tamper scope narrowed, unloaded run exit 2/browser.close explained, ukm_db/off-device limits, source-vs-log codec distinction; C1/C5/A1–A3 expanded below. No review/spike file changed.
- [x] S8. I1 to I7 placed in the build order. Gate and dependency order below follows the review; follow-ups remain unchecked.

## Third ACCEPT conditions (2026-11-24)

`reviews/2026-11-24-advise-3.md` (7cc6222), conditions 1–6. These are completed text edits, not executed regressions; all new policies remain unrun.

- [x] T1. Manifest-frame acceptance; timeout retries at 3 s doubling counted in 12/label/minute; only candidate authentication failure bars it; accepted-instance track resubscription on same consuming generation, mark/mirror kept, ≤6/track/minute; replayed fast-clock limit. Identity requirement, D2/D6, ADR item 2; C1 tests remain open.
- [x] T2. removedLabels since CreateCredential; bounded invite field; retention ≤10 minutes and old-key forgery limit; non-publishing recipients pending. Removal requirement, D3/D5, ADR item 5; C4/I1 remain open.
- [x] T3. Group-start/frame-index pair, equal-group continuation and mirror lifetime; zero manifest/catalog reorder; 20 ms audio cost and media choice undecided until I8. Group requirement, D6/ADR; I8/C1/C5 remain open.
- [x] T4. Manifest metadata authoritative, TRACK_INFO difference reported without track rejection; scale-less lite-06 regression. Manifest requirement, D4/ADR item 4, C2.
- [x] T5. Adapter states exposed and page-surfaced; suggested copy only in D6 for mjolnir-rurh.5. States requirement and ADR.
- [x] T6. I8 and C1/C2/C4 additions; native product boxes H1/H2; first task order I7/I6/I8 without product code, then transport-free C1 rules module driven by regression table. All runtime boxes remain open.

## Duke decisions (answered 2026-11-24, commit 97d8a14)

Duke answered all six below with the recommended options. The build gates are open; decisions come from Duke, not from the ACCEPT. Historical recommendation text is retained beside each recorded answer.

- [x] ASK (build gate, answer 1): Which profile ships on by default: WIP with label-context fix, or finished `moq-e2ee-01` after it lands and passes validation? Author recommendation: WIP for development, prefer finished 01 for default-on if available after validation, otherwise explicitly decide on WIP limits. Second-reader recommendation: authorize building on WIP now and decide at browser-client readiness; cut over if 01 has landed and validates, otherwise ship WIP with printed limits. Neither is Duke's answer; his build/profile direction is required before product code. Evidence: design D7, pinned upstream quest files. No upstream landing date is assumed. ANSWER: build on `moq-e2ee-01-wip` with the label-context fix now; decide default-on at browser-client readiness (cut over if `-01` has landed and validates, otherwise ship WIP with its limits printed). Duke 2026-11-24, shown the recommended option for each of the six questions: "Looking good. Go with the recommended options for all of these questions."
- [x] ASK (browser client, answer 4): Accept navigated-invite persistence and disclose it in the page security note, or deliver the secret outside a navigated URL? Author recommendation: explicit paste into an already-open page after I1 validates it. Second-reader recommendation: disclosed navigated link with one secret per call for first release, plus paste as a second entry for renewal/rekey. Record both; neither is Duke's answer. A bootstrap-secret/wrapped-call-key link would be a new protocol/change, not an implicit option built here. Evidence: both history logs above; scripts run too late to stop initial history storage. Private browsing or hashchange is not a tested erasure guarantee. ANSWER: the second reader's option, the one shown to Duke: a disclosed navigated link with one secret per call for the first release, with persistence stated in the page security note, plus paste as a second entry for renewal and rekey. Paste-first (author) was recorded but was not the option presented as recommended. Duke 2026-11-24, shown the recommended option for each of the six questions: "Looking good. Go with the recommended options for all of these questions."
- [x] ASK (before C3, answer 3): one secret per call, or a standing room link. Recommendation (author and reviewer): per call; cost is no bookmarkable standing room invite. A standing link leaves a working room secret in every past guest's history. D3 pins page-memory lifetime/reload independently so this decision changes only cross-call reuse/import policy. ANSWER: one secret per call. No standing room link. Duke 2026-11-24, shown the recommended option for each of the six questions: "Looking good. Go with the recommended options for all of these questions."
- [x] ASK (browser client, answer 6): What guest lifetime beyond one token ships: accept calls ending at exp, owner-assisted replacement, higher ceiling, or scoped delegated invites? Recommendation: first release clearly states exp/remaining life and ends at exp; scope delegated renewal separately if longer calls are required, rather than silently extending the removed-member metadata window. Owner-only mint/ceiling and `spikes/complete/logs/b-expiry.log` are the basis; `mjolnir-rurh.5` owns it. ANSWER: calls end at token `exp` with a visible countdown of remaining life; no ceiling raise, no delegated renewal in this change. Duke 2026-11-24, shown the recommended option for each of the six questions: "Looking good. Go with the recommended options for all of these questions."
- [x] ASK (browser client, answer 5): How do remaining link guests obtain replacement credentials: per-guest rejoin or an explicit in-page handoff? Recommendation: paste a replacement per-guest invite in the open page, tested before promising same-session UX; baseline remains replacement invite/rejoin. Evidence: spike rekey injects credentials and leaves B3d handoff INCONCLUSIVE. `mjolnir-rurh.5` owns the interaction. ANSWER: paste a replacement per-guest invite into the open page, rejoin as fallback; same-session UX is promised only after I1 passes. Duke 2026-11-24, shown the recommended option for each of the six questions: "Looking good. Go with the recommended options for all of these questions."

- [x] ASK (codec, answered 2026-12-06). Owner-selectable H.264 or always H.264 in mixed rooms? ANSWER, Duke verbatim: "We'll add selectability as we add more codecs in the native path, H.264 for now, full compatibility pls". Parent's reading: the current publisher policy is always H.264; no compatibility toggle or selector now; selection comes later, when native codecs broaden. Keep Hang's own capability/realtime probes within the RFC 6381 `avc1` family; no silent VP9 fallback; an explicit unsupported state when there is no H.264; verify the emitted catalog codec and native compatibility, never the requested string alone. The contract text is PROPOSED in `amendment-2026-12-06-h264-c3.md` for fresh advise; no codec implementation until the parent reviews it.

## Product implementation after review (not delivered by the spike)

- [x] Fable code review of C1 `f1801c3` before C2. The authorized builder stops after the module/test unit; architecture ACCEPT does not close this code-review gate. First read SENT BACK (`reviews/2026-11-24-c1-code-review.md`, `450c69e`: F1 high, F2–F5 medium, L1–L5). Fix round: 63/63 rows, table and red/green in `spikes/complete/c1-fix-finding.md`. Gate stays open for a second read (a diff check of F1–F5 per the review).

- [x] C1. Scoped transport-free module complete: `clients/call-crypto/reader-policy.ts` and its test only, 46/46 pass (30 instance,16 group/frame), strict typecheck pass. Full table/red/green evidence: `spikes/complete/c1-finding.md` and `logs/c1-*.log`. All initial42 rows red before implementation; I27–I30 red before hardening fixes. Stop for Fable review before any C2 wiring. Send-back fix round (F1 same-epoch re-acceptance keeps marks/mirrors/budgets; F2 `probeEnded` backoff, `endInstance` no longer retracts; F3 128 track names/instance; F4 `status` facts + `states`, `authenticated()` returns `accepted`/`refreshed`; F5 60 s backoff cap; L1–L5): rows I31–I46, G17, repaired I04/I08/I12/I15/G10/G16; see `spikes/complete/c1-fix-finding.md`. Original criteria / adapter wiring handoff (not a claim of transport integration): first product task: start as a **transport-free instance-selection and group/frame-mark module** driven by a regression table (event, candidate/track scope, clock, saved mark/mirror, budget, expected action/state). Only then wire the thin pinned crypto adapter, label-in-context/path("call"), canonical segment validation and room-token announcement discovery. Add regressions for both-segment transplant, malformed epoch, wrong label/profile/key, missing secret, forged greater candidate failing/timing out without moving mark, greatest-to-lower fall-through, 12 total probes including retries/label/minute, timeout then 3 s doubling retry, acceptance only on first authentic bridge.tracks frame with 1500 ms from subscription, second device/publisher self-watch, fast clock and page-memory mark reset on reload. Below authenticated mark never auto-renders. A plaintext-shaped announcement under a label in an encrypted room must not render or trigger fallback. First-match failure is reported in complete finding F2 (the retained `spikes/complete/logs/b-rekey.log` is the later manifest diagnosis); regression B1 distinguishes expected-vulnerable and fixed tests. Test an auth failure inside an accepted instance: pinned subscription closes, instance remains accepted, same-generation track resubscription retains mark/mirror and key budget, ≤6/track/60 seconds then unavailable_retryable. Test replayed authentic greater/fast-clock recording after each publisher resume, not just a forged epoch. Table assertions use adapter states, not page sentences. No plaintext fallback.
- [x] C1 callback identity (diff check `63e7ff5` S1–S6). Opaque `Subscription` and `TrackHandle` on every callback, epoch-local pacing of rapid accepted closes, probe-bound bars with a 60 s report lifetime, separate exhaustion and incomplete-view facts. Red `spikes/complete/logs/c1-callback-red.log` (9/10 fail), green `c1-callback-green.log` (bun 75, node 75, tsc 0). Finding `spikes/complete/c1-callback-finding.md`. Next: Claude diff check before C2. C2 holds the handles beside the subscriptions it opens.
- [x] C1 round 3 (diff check 2 `deb66ba` A2–A10). Terminal track failure retires its handle with a clocked `retryTrack`; one rejection per probe, cleared and fenced by a later same-epoch acceptance; incomplete candidate view until `reconcile`; argument checks before any change on every method; 10 s session resets the rapid streak; strict tsc over tests. Seeded randomized invariant test (200×2000 default, 2000×3000 soak clean) found E01 (non-idempotent tick). Red `c1-round3-red.log`, `c1-random-red.log`; green `c1-round3-green.log` (bun 95, node 95, tsc 0). Finding `spikes/complete/c1-round3-finding.md`.
- [x] C1 round 4 (diff check 3 `a9c765d`, bead mjolnir-rurh.9.3). Boolean-only authentication outcome; replacement starts charged once at start with single grants, `live` and outstanding-retry refusals; authority before clock on every callback and a non-mutating eligibility check in subscribe; reconcile validates every element in one pass with 256-epoch scratch; below-mark reports refused; typed scope. Lifecycle-directed randomized test with an independent model and asserted reach minima; five mutants caught. Red `c1-round4-red.log`; green `c1-round4-green.log` (bun 107, node 107, tsc 0); `c1-round4-mutations.log`; finding `spikes/complete/c1-round4-finding.md`.
- [ ] C2. Implement both local-origin bridges with D4 manifest format. Test v1/context-version refusal, 16 KiB/32-entry bounds, duplicate JSON keys, invalid names/types/ranges, atomic snapshot rejection, authenticated-metadata precedence/TRACK_INFO difference reporting without substitution or rejection solely for mismatch, including a scale-less track with manifest timescale null reported as 1000 through moq-lite-06 and newest valid authenticated snapshot ordering, equal-group resume strictly above last authenticated frame and persistent local mirror across resubscription. Test complete/periodic snapshots, late audio, duplicate listings, camera toggles and teardown; no plaintext origin or stats/echo reaches relay. Integration gap from I8: public pinned e2ee Frame lacks its authenticated transport index; obtain an index-preserving upstream/adapter hook before wiring C1, never infer index from timestamp or renumber resumed frames from zero. Complete browser proof now exists (`b-chromium.log`, `b-firefox.log`); repeat on the actual adapter. Cross-language logs validate shared shape, not every native periodic-refresh case. (2026-12-06: answered as always H.264, no selector; contract PROPOSED in `amendment-2026-12-06-h264-c3.md`, pending advise.) After I2, choose/test an explicit owner-selected or always-H.264 mixed-room policy; no native-reader presence signal exists, and the current log does not print the emitted codec. Record/verify the actual codec and keep semantic names ≤15 UTF-8 bytes. From the C1 code review (`reviews/2026-11-24-c1-code-review.md`), owed by C2: **frame-index hook** — the pinned public `Frame` (`js/e2ee/src/group.ts:12-20`) is `timestamp`+`plaintext` only; the consumer reads the index (`:161`), uses it for the nonce (`:172`) and drops it (`:179`). Options, not yet chosen: (a) an upstream change adding `index` to `Frame`; (b) a wrapper on `Consumer.make` as `i8-shaper.ts:65` does, an `@internal` call that must be pinned and tested. **N1** the manifest's one frame per group (spec manifest requirement) is not enforced by a zero-window `GroupTracker`, which delivers index 1 of the same group; C2 enforces it, or `GroupTracker` takes a flag. **N2** a media track whose manifest timescale is `null` has no window conversion in the contract; C2 states what it uses (review suggests zero) in the group-order requirement. **N3** C4 holds an old-kid and a new-kid policy for one label during retention, so the label gets 24 probes/minute against "12 per label"; share the budget or change the sentence to "per credential and label" (decide with C4). Same-epoch re-acceptance (`authenticated()` returns `accepted` for an epoch equal to the mark) reuses the same consuming generation and resubscribes tracks through the retained trackers; pass `performance.now()` as every policy clock; call `track()` when subscribing (failures for names never tracked are ignored); compare `tracker.window` with the manifest-derived window to report `metadata_difference`; offer still-active announcements again after `announce()` returns `full`; withdraw every announcement when the reader's own session drops.
- [ ] C3. Implement profile/fragment parsing, current URL/session-history scrubbing and non-extractable handles; no app raw-secret storage or key leakage in requests/logs/reports. Apply CSP/no third-party script/Referrer-Policy. Repeat the 60-second scan and deliberate-leak controls on product (`spikes/complete/logs/fragment.log`), inspect Chromium and Firefox persistent profiles, and implement whichever delivery/security-note choice Duke makes. Do not promise global-history erasure. Test owner secret/invite kept only in its private page-memory closure, discarded on leave/end/replacement, with both owner and guest reload asking for invite and joining nothing. No IndexedDB/sessionStorage/localStorage credential or mark restore; external history retention is a separate limit. Cover the chosen per-call/standing-link policy after Duke answers. **2026-12-06 implementation (contract 57d45424 accepted by 38840270):** parser/lifecycle f42a6ecb, CallOriginPlug/serving 4604b9ea, WebCodecs-only closed build and protected page in the following commits; finite Chromium 158 acceptance 29/29 on synthetic media through a disposable relay (`spikes/complete/c3-finding.md`, `logs/c3-accept-chromium.json`). Not closed: Firefox, physical media/network, real relay trust, long product scan and profile inspection, C4/I1, .5 wording, and the packaging decision (finding gap 1).
- [ ] C4. Implement replacement-credential API and immediate retire-on-announce, removedLabels delivery/immediate stop-render (all removals since CreateCredential; v1 fragment field removedLabels, unpadded base64url JSON, ≤4096 encoded characters/32 unique canonical labels, reject invalid/overflow without truncation), per-nonremoved-label end to read-only retention on new-kid acceptance or 10 minutes from adoption (later replacements never extend the same old-credential deadline), publisher-side no-seal-after-retire instrumentation, buffered-tail handling and owner-local expected-recipient completion accounting. Test two removals with a reader missing the first replacement, timeout even when a new instance is hidden or publisher left, waiting_for_new_key on expiry and old-key forgery exposure during retention. A recipient that never publishes stays removal_pending/nonpublishing_unobservable rather than failing. Test a removed label continuing its old broadcast, a missing recipient despite empty old announcements, two publishers rekeying at different times, waiting readers losing media for the hand-out duration and old-tab close instructions/stop signal. Resolve retirement/backfill request churn and audio convergence under mjolnir-rurh.9.2; I6 teardown timer cleanup is not a product fix. Reload losing the owner's expected-recipient set must show completion unknown, not an empty-set success. Regress against `spikes/complete/logs/b-rekey-run1.log`, `b-rekey-run2.log`; do not promise zero stall or a latency bound. Keep token reconnect and rekey distinct; preserve counters on live reconnect, mint for a new process. From the C1 code review: **N3** one `InstancePolicy` is one kid, so an old-kid and a new-kid policy for one label during retention give that label 24 probes/minute against "12 per label" (spec instance requirement); share the probe budget across both policies or change the sentence to "per credential and label". **N1/N2** (manifest one-frame-per-group enforcement, null-timescale window) are C2's but apply to both kids' manifests here.
- [ ] C5. Maintain both pinned shared-vector suites, browser/native relay interop and tamper tests on the actual adapter. Primitive agreement already existed in review (JS 9/205 and Rust 51); complete `spikes/complete/logs/js-unit.log` has 61 JS passes and `b-interop.log` has both primitive directions and timestamp limit. Through-relay directions are in `b5-cross-*.log`; vectors inside both browsers remain a release check. Rust repeat below is still open. Add explicit frame-index, kid and epoch tamper cases: b-interop.log does not contain those three. Test authenticated group-order marks with replayed older groups/current timestamps, duplicate groups, high unauthenticated groups and continued frames in the current group; keep zero manifest/catalog reorder and use I8's selected 120 ms media window, not implicit Hang behavior. Mark is group-start/last-authenticated-frame index, same-group indices strictly increase; mirror and mark survive same-generation resubscription. C2/C4/C5 depend on C1's tested transport-free rules. Add exhaustion/duplicate-name behavior tests (use a bounded test harness to lower the pinned budget constants); preserve dependency/license provenance. **2026-12-06 note:** epoch tamper (E1/E2), real older-group replay (O1, O4; ~~with current timestamps~~: raw frames, timestamps unchanged), duplicate groups (O5), and the 120 ms media / zero manifest-catalog windows on reordered authentic groups (O2 ×2, O3) now run on the actual pinned adapter, with mutants (`spikes/complete/c5-order-finding.md`, b03b92b2). Browser vectors accepted (f1998b83). ~~Still open: the Rust vector repeat, through-relay browser/native interop, and a parent decision on the forward-only mirror GAP recorded there.~~ **Corrected by review d19a4cd4 (`reviews/2026-12-06-c5-order-review.md`):** the ten rows are accepted for their actual assertions, and full C5 is not. The "forward-only" GAP was false as a universal claim: the fixture's default `maxAge` 0 suppressed late groups. With `maxAge` null or 30 s (Hang media declares 30 s) the same live mirror reader receives the in-window late groups. No new buffer, no window change. Repair round R2 adds O2 ×6 with explicit `maxAge` (0 as the control), O6/O7 retimestamped relay replay with the media gate unmasked, and mutants M6/M7 for metadata precedence. Rust shared vectors are credited in review 21341c49 and not reopened. Still open for C5: product browser/native through-relay interop, and a named full-runner result.
- [ ] H1. Package the native helper/bridge without a fork, conforming to the same manifest and per-instance state as browser. Real LocalBroadcast and RemoteBroadcast media proof exists in `spikes/complete/logs/b-native.log`; it is not a packaged client.
- [ ] H2. Repeat real native and both cross-direction media tests against product, including demand, late tracks, manifest refresh, teardown and codec negotiation. Complete native→browser both browsers and Chromium→native are logged in `b5-cross-*.log`; Firefox→native is open below. No fallback factory-hook architecture is selected: the real bridge now works.

## Build order and INCONCLUSIVE / unrun follow-ups

Duke approved WIP with label context and epoch-in-path on 2026-11-24 (97d8a14). First I7, I6 and I8, with **no product code**; then the authorized C1 unit. Then C1 starts as the transport-free rules module/regression table before any bridge code; C2, C4 and C5 depend on those instance/group rules.

1. First cheap runs:
   - [x] I7. Re-run upstream Rust vectors at the pin. 51 unit + 5 integration + 2 compile-fail doc tests pass (58 total); upstream revision verified. Evidence: `spikes/complete/logs/i7-rust-vectors.log`, `spikes/complete/i7-finding.md`.
   - [x] I6. Morphie/archbox successful idle-host run: Chromium159, both scenarios pass, browser.close36ms, driver exit0; uptime/vmstat before/after in `spikes/complete/logs/i6-morphie.log`, method/results in `i6-finding.md`. Mac failures retained. Uncleared watchdog/race timers fixed; recovery false now fails the driver. C4 bug mjolnir-rurh.9.2 stays open: idle run still shows a sampled A gap9501ms / tail1958ms; B immediate recovery280ms. No latency/removal bound is claimed.
   - [x] I8. GO for policy counts/resume: `spikes/complete/i8-finding.md`, `logs/i8-shaper.log`. Selected media 120 ms (9000 delivered/0 refused vs zero 7194/1806; 60 ms 8895/105), zero manifest/catalog. Userspace virtual delivery shaper: ~2% loss with 80 ms retransmit, 0–50 ms jitter, real pinned AEAD/MoQ + Opus, not physical network impairment. Video/catalog each resume to saved index4 with same mirror and five unique frames. Original run criteria: in the disposable harness, run authenticated group/frame marking under induced loss and reordering (for example 2% loss, 50 ms jitter); record audio frames refused/delivered and compare zero against a short window of remembered starts. Audio has one 20 ms frame/group. Keep zero for manifest/catalog. Decide the media allowance from this result, then update the contract parameter before media bridge integration. Resubscribe mid-video-group and on the long-lived catalog; re-offered equal groups resume strictly above last authenticated frame index with local mirror/mark intact. This ran as a harness-only test; physical packet impairment/playback quality is not established.
2. Delivery proof before C4 promises same-session switching and before the delivery ASK is answered with paste:
   - [ ] I1. Hand a replacement to an open page with removedLabels through the chosen paste/hashchange flow; capture network/persistent-history behavior. Fixture injection is not delivery proof. Validate the common handoff for new content credential and fresh admission without old-tab leakage.
3. Codec proof before C2 fixes its mixed-room codec policy:
   - [x] I2 (scoped criterion only, 2026-12-06). Firefox 157 → native H.264 decode accepted for the requested `avc1` prefix (actual encoder `avc1.42E01E`, software, normal pinned browser trust; the native hop uses `tls.insecure`): run `spikes/fixture/run-2026-12-06/avc1/` (15f4a0e9), audit `reviews/2026-12-06-i2-avc1-evidence-review.md` (8a2525bc). This is not a default-codec or default-Firefox-interop claim, and it chooses no mixed-room codec policy. Original text: Firefox publishes H.264 to native on a fresh fixture (`cross-drive.mjs firefox <priv> 1`); print and check emitted codec as well as playback. Existing Chromium log proves native decode/WebCodecs support, not the emitted codec; native H.264-only support is from source. No presence-based codec SHALL is assumed.
4. C1 with finding N1 instance regressions precedes C4, which uses the same discovery rule; C2's N6 manifest and C5's N3 ordering tests accompany bridge implementation.
5. With C4 and A2 respectively:
   - [ ] I3. Firefox rekey with immediate retirement, removed-label filtering, staggered publishers and read-only retention after explicit credential handoff.
   - [ ] I4. Firefox plaintext/passive encrypted/token-only captures with content checks and the full marker list.
6. Before packaging the native helper (product H1):
   - [ ] I5. Iroh-ingress publisher expires mid-media and recovers with fresh admission; b-expiry.log times only bare Iroh close, and WebTransport media tests do not close this gap.

## Acceptance repeat against the implementation (Chromium harness evidence already exists)

- [ ] A1. Same-crate in-process harness only, keylog enabled only there; shipped binary has no runtime keylog switch. Repeat `spikes/complete/capture.sh plaintext`, decrypt/reassemble streams without filling holes and recover injected media/markers. Existing instrument proof: `spikes/complete/logs/capture-plaintext.log`, `capture-plaintext-results.json` (171 distinct VP8 frames, .995 tone ratio). Negative regression: run the shipped binary with `MOQ_QUIC_KEYLOG` and `SSLKEYLOGFILE` set to distinct private sentinel paths, exercise a session and assert neither keylog is created/written. This has not run; current evidence is source inspection. Keep keys/pcaps/tokens private.
- [ ] A2. Passive encrypted capture with holders only: actual holders play media while all reassembled relay bytes have no publisher semantic markers or recognizable injected media. Existing Chromium proof: `capture-encrypted.log`/`capture-encrypted-results.json` (zero video frames/headers, .005 tone ratio). Content comparison, not decoder exit, is required: Opus accepts ciphertext as noise. Add literal `bridge.tracks` to the capture marker list; retained extractor checked the manifest JSON keys but not this name, so no pass is claimed for that new marker. Repeat with product and Firefox.
- [ ] A3. Separate token-only active capture: record all visible announcements, failed semantic probes and physical ciphertext access. Existing `capture-tokenonly.log`/`capture-tokenonly-results.json`: video probe appears ×6 in transport, zero recovered video and .007 tone ratio. Attribute probes to the requesting client rather than call them publisher leaks. Investigate token-only audio `remote error: 52`, reproduce and record its meaning/impact rather than label it a successful access test; it was not investigated in the spike. Compare against passive capture and actual media controls, then repeat on product.

## Scope handoff

- No guest publisher/thaw behavior ships; the VMGENID-only future constraint is ADR 0017, including guest readers inside host trust boundary.
- No product recording/transcoding/transcription/composition of protected calls; endpoint processing with a credential is a different trust boundary.
- Guest renewal/delegation, per-guest invite UX and replacement delivery belong to `mjolnir-rurh.5` or a newly scoped change; Duke answered their ASKs on 2026-11-24: disclosed navigated per-call links plus paste entry, paste replacement/rejoin fallback, and calls ending at exp with a countdown. Implementation remains with the browser client; no delegated renewal or ceiling raise is authorized.

## C1 gate accepted (2026-12-01)

The historical send-back chain above is resolved by `2f16eac7`, independently
accepted by Claude2 Opus review `1173bf81` (`reviews/2026-12-01-c1-diff-check-5.md`).
Node and Bun each pass 109 tests, strict tsc passes, and the required delayed-start
and accessor mutants are caught. C2 is now authorized as the next implementation
unit; C3–C5/native packaging and deployment remain their own gates.

## C2 prep (2026-12-02)

Frame-index hook resolved as a public-API subscriber/group tap with zero `@internal` calls (`spikes/complete/c2-brief.md`, `c2-index-tap.ts`, `logs/c2-index-tap.log`: indices preserved, resumed 2..4, renumber → authentication failure). N1 enforced in the manifest reader. N2 null-timescale window 0 is a recommended contract sentence awaiting fresh advise. Codec policy waits for I2. No bridge code yet.

## C2 architecture review of 4c77a78a (2026-12-02)

Fresh reader SEND-BACK: `reviews/2026-12-02-c2-architecture-advise.md`.
Follow-up is tracked in `mjolnir-rurh.9.5`: specify per-group owned/bounded read
transactions and cancellation/pin guards; paste the null-timescale zero-window
exception into the spec/D6/ADR; carry the review's N1 and implementation tests.
The independent overlap probe shows shared subscriber tap contamination (frame 0
reported as index 2). The public-wrapper approach remains viable once specified.
C1 acceptance is unchanged. I2 is a separate codec-policy gate, not a prerequisite
for accepting a codec-agnostic bridge contract. Whole-C2 integration remains owed.

## C2 implementation (2026-12-02, for fresh code review)

Bridges, manifest and owned reader in `clients/call-crypto/` (`bridge.ts`, `manifest.ts`, `owned-reader.ts`); evidence `spikes/complete/c2-finding.md`, `logs/c2-bridge.log` (node 123/123, bun 146/146, tsc 0). Corrects the prep repros' zero-`@internal` claim (product uses public `Broadcast.Consumer`). C2 box stays open: needs fresh code review; lite-06 wire case, browser/native playback and I2-dependent codec lines remain listed in the finding.

## C2 round 2 (2026-12-02, mjolnir-rurh.9.6)

Repairs for product review c17cba40 F1–F5 (retire fence/abort, owned cancellation and settle, admit-before-allocate and lifetime caps, verified pinned inputs with lock, own-property-safe encoder). C1 unchanged. Evidence in `spikes/complete/c2-finding.md` round 2 and `logs/c2-bridge-r2.log`, `c2-review-redgreen.log`, `c2-pinned-deps-mutants.log`. C2 stays open for re-review.

## C2 round-2 product review (exact 5f6fac0c)

Fresh reader SEND-BACK: `reviews/2026-12-02-c2-product-r2-review.md`, independent
Q1–Q4 probes/log adjacent. Remaining work tracked in `mjolnir-rurh.9.6`: preserve
spent probe-key accounting on eviction; retain actual mirrors or obtain the
explicit removal-contract decision; cancel/bound pending connections; coalesce
and bound publisher pending manifest work. F4 registry provenance and F5 encoding
pass. Node124/Bun159/strictTS pass. C1 and separate I2/C5/browser/native gates
are unchanged; no C2 completion or bead closure.

## C2 round 3 (2026-12-02, mjolnir-rurh.9.6)

Repairs for re-review 23db37c9 R1–R4: non-rebinding probe generations (fail closed at 256, release only below mark, single policy owner); parking keeps mirror with mark (epoch-scoped reopen budget, failures charged via C1); cancellable single-outstanding connector; coalesced manifest writes and bounded media copies incl. draining. C1/manifest/pins unchanged. Evidence `spikes/complete/c2-finding.md` round 3, `logs/c2-bridge-r3.log`, `logs/c2-r3-redgreen.log`. Parent decision requested: removal = transport park with persistent mirror. C2 stays open.

## C2 round-3 product review (exact 8782e100)

Fresh reader SEND-BACK: `reviews/2026-12-02-c2-product-r3-review.md`; local suite
and independent P1–P4 probes/logs adjacent. R1–R3 and manifest coalescing pass,
including a targeted same-epoch session-replacement reopen-budget probe.
Parent confirms transport-only parking. Remaining R4 in `mjolnir-rurh.9.6`:
account/admit draining media across detached pumps; 80 same-name local track
replacements behind held encryption retain 83 tasks while copies reports zero.
Add the inverse regression and align stale ownership/parking/cache comments.
Node124/Bun165/strictTS pass. C1/pins and separate real-wire/browser/I2/C5/native
gates remain unchanged; no C2 completion or bead closure.

## C2 round 4 (2026-12-02, mjolnir-rurh.9.6)

Repair for 111ef5cd: media copy permits held on the published track until each copy task settles (across pump replacement); admission, retire and diagnostics count them. W5 (P1 inverse) and W5b red on 8782e100, green now; P1 fails, P2–P4 pass. Comments aligned. Evidence `c2-finding.md` round 4, `logs/c2-bridge-r4.log`, `logs/c2-r4-redgreen.log`. C2 stays open for fresh review.

## C2 round-4 final repair review (exact 52620b58)

Fresh reader **ACCEPT, C2 code stage only**: `reviews/2026-12-02-c2-product-r4-review.md`.
Cross-pump permits repair the remaining P1 replacement bypass: independent
80-replacement observation is 32 copies/35 tasks; W5/W5b pass and fail on old
8782e100 for actual accounting defects (not a missing diagnostic). Independent
R5 confirms retire waits for held detached copies, releases to zero, and starts
no new seals. Node124/Bun167/strictTS pass; C1/manifest/pins byte/hash-verified
unchanged. Literal permit insertion follows synchronous group allocation; the
capacity check precedes it with no interleaving. Separate real-wire, browser/media,
I2 and C5 gates remain open. No full media acceptance, C2 checkbox completion,
bead closure, product edit, native work or deployment.

## Current gate (2026-12-06)

The paragraphs above are history and stay unchanged. Where they conflict with this
section, this section is current.

**Accepted:**
- C1 (2f16eac7, review 1173bf81);
- C2 at the code stage (52620b58, review 5d6cde70);
- the narrow source/build preparation and the normal-pinned-trust Chromium C2 subrun
  (`reviews/2026-12-05-c2-fixture-evidence-review.md`);
- the .9.10 fixture lifecycle and two-phase close ordering (637406e2, accepted cb0847d7;
  .9.10 closed);
- the scoped I2 H.264 result (15f4a0e9, audit 8a2525bc), with the caveats in the I2 line;
- the C5 browser vectors (f1998b83).

**Open** until each one's whole criteria are met:
- C2 as a whole: the mixed-room codec policy and the full media acceptance;
- C5: the new rows in `spikes/complete/c5-order-finding.md` are recorded for review, not
  accepted;
- C3 and C4;
- H1 and H2;
- I1, I3–I5 and A1–A3.

**Pending:**
- ~~**Codec setting** (owner-selectable H.264 versus always H.264) waits for Duke. Nothing
  here chooses or implements it.~~ Answered by Duke 2026-12-06: always H.264, no selector
  (see the Duke decisions section). Contract PROPOSED in `amendment-2026-12-06-h264-c3.md`
  round 2 (advise 44788aed A1 applied: explicit-evidence `video_codec_unsupported`, fenced
  10 s `video_unavailable`, independent audio and data); no implementation until the parent
  reviews it.
- **C3** is planned only: `spikes/complete/c3-ready-brief.md`. Parent decision: option (b),
  the page under `clients/call-crypto/` (AGPL). Round 2 of the amendment brief applies
  advise 44788aed A2–A5 (dedicated call origin and early plug, CLI/API paste journey with no
  in-page mint, WebCodecs-only closed build, scrub-first bootstrap), each with finite
  acceptance tests. Returned for fresh advise before any page code.
- ~~**Parent decision:** C5 found that the media window admits in-window late groups which
  a live mirror reader never receives (forward-only delivery at the pin).~~ Withdrawn
  (review d19a4cd4): that was the fixture's zero `maxAge`, not the pin. No mirror decision
  is pending.

