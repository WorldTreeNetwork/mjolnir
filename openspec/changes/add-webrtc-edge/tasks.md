# Tasks

PENDING until a fresh accept of this revision and of the reconciled `.12` contract. The 2026-11-26 build grant is already on the bead. Do not ask for it again. Do not deploy.

- [x] Fresh advise of this contract and ADR 0020. Accepted at `7f9195cb2b5178071d507dc2b5ad44ea91a5f4cd`: `reviews/2026-11-26-advise-4.md` (contract only).
- [x] After `.12` K0–K1 and this accept: admission and connection pool as design D1–D4. Local unit tests in `native/mjolnir_relay/src/edge.rs` cover mint-shaped open claims, protected and wide roots, zero dials on refusal including `/admit`, one dial for two legs, and the DELETE matrix. A disposable relay with coloured frames is not in this slice. Ubuntu binary still open.
- [x] Two legs, one token, one connection; a second token does not share it. DELETE matrix: owner, repeat, other token, unknown id. Failed renewal leaves the old id. Expiry during catalog wait stops all same-token legs and preserves other-token legs.
- [x] Coloured frames and fixture tone both ways on a disposable relay. Before expiry, codec miss and missing catalog return `409` with no registered id; expiry takes precedence as `403 bad_token`.
- [x] Invalid verify-set reload refuses new admissions and leaves a live session until drain closes the relay connection.
- [x] Ubuntu 24.04 build of this binary. Do not cite `claim8-linux.log` for it; that log is Arch x86_64.
- [x] Handoff for `.15`: `/admit` response, status codes, `Location`, configured origin, DELETE with the admitting bearer. `RoomJoin` is not this binary.

## Out of scope

- `.14` roster. `.12` viewer path. Production flag. `.4` quotas. Safari and eight-PC proofs.

## Fresh independent re-review of 6abb5065

Send-back: `reviews/2026-11-26-advise-2.md`. Keep the fresh gate open; no activation or product work from this review.

- [x] G1/G3: make /admit run operation/grant/expiry checks, define its room input and exact RoomClass grammar, and include key_file_trusted parity.
- [x] G2: correct same-token expiry assertions; start the deadline before pool/dial; define timeout precedence, single-flight reservations, natural runner cleanup and finite DELETE tombstone retention.
- [x] G4: require accepted video rather than mere m-line presence; cover canonical path decode/bounds and coordinate actual admission error mapping with the browser.

## Reconciliation after second review

- [x] Fresh independent review of corrected admission/setup/lifecycle contract. See `reviews/2026-11-26-advise-4.md`; implementation and media gates remain open.
- [ ] Implement and exercise every boundary/race regression added to design D8; report real media results separately from contract acceptance.

## Third review: remaining G2 consistency

Send-back: `reviews/2026-11-26-advise-3.md` (a1be084f).

- [x] Reconcile proposal expiry journey and original expiry task with whole-token expiry; qualify catalog timeout by pre-expiry and apply D8 precedence throughout D2/D3/spec. Fresh gateway gates remain open.

- [x] Separate timeout-before-expiry regression: candidate resources released, same-token incumbent continues; at exp all same-token legs stop. Verify D8 error precedence on every setup exit.

## Independent CODE review of 4169315 — send-back

Review: `reviews/2026-11-27-code-review-4169315.md`. Contract acceptance remains intact; these are implementation obligations on `.13`. No `.15` activation, closure, fold or deploy.

- [x] R1: own every acquired reservation through cancellation/runner completion; watch relay closure per generation, clean the gateway session/ref/link maps, and verify a different token stays alive.
- [x] R2: preserve min(exp, start+5s) through acquisition, dial and negotiation; precise expiry timer, every-exit expiry precedence, relay-close race and final pre-201 generation/expiry check; prove candidate timeout preserves incumbents.
- [x] R3: tie queued/delivered HTTP answer to pending-session ownership; dropped body and failed socket delivery cancel only that candidate and release its hold.
- [x] R4: reserve notified followers against a connection generation; test rejected/cancelled leader, cancelled waiter, last release and new acquire with controlled interleavings.
- [x] R5: validate the raw URI broadcast before Axum decoding; one decode and identical grant/moq path; real Router encoded separator/double-decode/bounds regressions.
- [x] R6: preserve typed setup errors; real absent broadcast with valid viewer is 409 not_started, expired viewer is 403 bad_token, relay death is 503 before expiry.
- [x] R7: configured origin allowlist with same-origin default and max-age 600; /admit no-store and ordered JSON error envelope; remove global concurrent dial-counter assertions.
- [x] R8: finalize DELETE/expiry/completion through digest-only exp+30s tombstones; foreign bearer 403, owner repeat 204, periodic reaping without another DELETE.
- [ ] R9: configure the relay token ceiling; separate drain from key health; reload cannot reopen drain; exercise live invalid reload, recovery and emergency teardown.
- [x] R10: apply the recorded default ingest rate cap before actual WHIP accept; verify TIAS/REMB and over-cap termination while preserving adopted keyframe trial defaults.
- [ ] Consolidate production-path regressions instead of treating fabricated-answer attach tests as runtime coverage; cfg-gate mock-only helpers, redact Checked Debug, verify valid foreign CA and hostname rejection.
- [ ] Re-run repaired binary with recorded hash and real Mint-issued media/refusal/expiry/isolation cases; repeat early/late tone checks on the repaired hash (current a8e6b9b7 diagnostics pass both); preserve the outstanding Ubuntu 24.04 gate.

## Independent CODE re-review of 952f09a — send-back

Exact product `952f09a59a899d71e27635099760dcde5bd483bf`; `reviews/2026-11-27-code-review-952f09a.md`. Current library 31 and TLS 1 pass; independent real-Response/HTTP suite 10 passes includes three defect characterizations. Local flush boundary is valid; code and builder-owned media/platform readiness remain separate. No `.15` unlock, node close, fold or deploy.

- [x] N1 (P1): distinguish pre-expiry original setup deadline from actual expiry in locked pending insertion; candidate timeout must not return BadToken or drop same-token incumbents. Exercise final-registration deadline/expiry ordering.
- [x] N2 (P1): notify/wake the HTTP driver when a pending ticket is invalidated; terminate stalled/incomplete output on deadline, DELETE, drain or relay death, and terminate on rejected ack. Preserve previously acknowledged sessions. Assert completion without external task abortion.
- [x] N3 (P2): at ack, atomically detach the whole matching token generation on expiry/known relay death; retain candidate-only cleanup for pre-expiry deadlines. Make pending-only cancellation check/removal atomic; test actual Response ownership and other-token isolation.
- [x] N4 (P2): prevent new acquisition from reusing a token slot before its old generation is closed; add a controlled real-connection last-release/redial interleaving.
- [x] N5 (P2): remove settled tickets from the connection context instead of retaining/scanning every historical response; assert pending state is empty after repeated keepalive POST/DELETE cycles.

## Independent CODE re-review of 9356fa2 — send-back

Exact product `9356fa2dc80b9ea17dd6a7faf64e3baca85fc8e3`; `reviews/2026-11-27-code-review-9356fa2.md`. N1/N3/N4/N5 are verified above; N2 remains incomplete. Local exact library 37 passed; independent real-Response/TCP/controlled-IO suite 14 passed includes one intentional defect characterization; strengthened consistent ack-expiry probe passed separately. Builder-owned media/Ubuntu evidence and all broader acceptance obligations remain separate. No node closure/fold/deploy or gateway-dependent `.15` unlock.

- [x] V1 / remaining N2 (P1): guard `DeliveryIo::poll_write_vectored` with the pending cancellation registration/check used by scalar writes (or disable vectored writes). A real pending Response is removed on DELETE while a vectored HTTP write stays Pending even after a socket wake. Test deadline/DELETE/drain/relay closure with vectored support enabled, assert HTTP completion without external abort, and preserve acknowledged sessions as appropriate. Obtain fresh code acceptance before a green local media slice can unlock the authorized named-peer browser work.

## Independent narrow CODE re-review of 4bd94d1d — accept

Exact product `4bd94d1d5187f7d293eea72a3852ef3e36222fc5`; `reviews/2026-11-27-code-review-4bd94d1d.md`. The playback and Ubuntu sentences below are that commit's evidence. They are not a claim about HEAD. V1/N2 verified: real Response/Hyper held vectored deadline, DELETE, drain and same-token relay close terminate without external abort/socket wake and preserve incumbents appropriately. Exact library 37 passed; independent suite 14 passed; added live announced-source/no-catalog probe 1 passed; strengthened malformed-versus-valid HTTP comparison 1 passed. Initial ENOSPC attempt ran no tests, then retry succeeded without reviewer cache cleanup. N1/N3/N4/N5 stay accepted. Corrected evidence in `4aca24a9` explains earlier 503 as malformed v=0 before catalog lookup; valid offer returns 409 independently, so no R6 mapping repair is requested. Builder playback on that commit (320x180 colors and 439 Hz) and Ubuntu incremental rebuild/smoke plus this code acceptance unlocked the already authorized named-peer .15 slice under D7. Broader gates remain; no node closure/fold/deploy.

## Release-record reconciliation (2026-11-29)

Historical reviews above stay as written. `34e078d` and later relay edits are not in the `57a21527` edge binary. Prep: `docs/runbooks/edge-gateway-rollout.md`. `.13.1` is closed on Chromium WebCodecs only.

- [x] Product Mint `kind=open` root `t/<owner>/~open/<room>`, header `x-mjolnir-root`, Chromium `/usr/bin/chromium` WebCodecs, VP8 and H.264 late join, picture motion and 439.45 Hz tone. Evidence `a6dceef5` and `hang-watch-13.1-product.json`. Debug bins from `ed203461`, not a release build and not installed.
- [x] Release `mjolnir-edge` / relay from test candidate `3a20ef70dd0b68bea474401d761a88497e65375b` (contains `34e078d`), then Mint open-room Chromium checks on those hashes. Edge `ce5ec678f24f8eacd9264401f348e8c82812d4ce65baca11c61ca57612d49ddf`, relay `782217a0fdb9f2c3fb6a5ec9f57a70d9475761ae9e614110c7ca6254c8d9b80a`. Evidence `hang-watch-13.2-candidate.json`. Not an install. `57a21527` and the debug bins do not satisfy this line.
- [x] Ubuntu 24.04 build of that same commit. Image `562111b88caa`, glibc `2.39-0ubuntu8.9`, Rust 1.95.0, `--release --locked --offline`, one job, container exit 0.
- [x] Ingest over-cap termination on the release edge process. Parent closed `.13.4` on `99a12252` (`overcap-ce5ec678-hang-rerun/`). Two WHIP legs, one cap close at `2026-11-29T21:00:43.808325Z` (`cap=2500000`), runners two to one, control video frames `931` to `991` and stamps `32962316` to `34962630` after that line, video `period` at `21:00:45.540982Z`, edge alive, token exp far later. Isolation is that controlled setup (control is the only video leg; hog is audio only), not a named cap span and not `DELETE` `204`. No ingress overshoot figure. The earlier `overcap-ce5ec678/` log is not this close. Not an install. No further over-cap run.
- [ ] Live install. Read-only check 2026-11-29: no `mjolnir-edge` unit or binary; relay UDP 443 stays the existing hash `1178ab38…`. No approval to replace it.
- [ ] Upstream `just ci --all` (`.12.1.1`). Hook phase C is not integrated.
- [ ] Safari on a physical phone (`.15.1`) and three networks (`.15.2`). Eight-PC (`.15.3`) is a separate closed local measurement and is not those gates.

## Acceptance-record reconciliation (2026-12-01, `.13.3`)

Docs only. No product edit, build, test run, host, closure, fold or deploy. Lines above keep their original wording; only boxes with a recorded basis changed from `[ ]` to `[x]`. `.13` stays open. `4842b680` folded `.4` into `relay-metering` (default off, not deployed or enabled), so the "`.4` quotas" and "per-owner quotas" lines above are no longer "not shipped" in the repository. They remain undeployed.

Basis, by box (exact hashes; reviews under `reviews/`):

- **Admission and pool (first `[x]` after the Out-of-scope list), two legs/one token/DELETE matrix, coloured frames and tone, Ubuntu build, `.15` handoff.** Contract accepted `7f9195cb` (`2026-11-26-advise-4.md`). Code accepted `4bd94d1d` (`2026-11-27-code-review-4bd94d1d.md`: library 37 and independent suite 14 passed). Product tests in `native/mjolnir_relay/src/edge.rs`: `admit_open_mint_shape_does_not_dial_and_refuses_protected_and_wide`, `foreign_broadcast_header_mismatch_and_closed_admissions_do_not_dial`, `two_legs_one_token_one_dial_and_delete_matrix` (includes `CodecUnavailable` = `409 codec_unavailable`), `candidate_timeout_keeps_the_other_token`, `preexpiry_deadline_does_not_drop_incumbents`, `ack_expiry_removes_the_token_and_leaves_the_other`, `first_acquire_past_exp_is_bad_token`. A failed second bearer leaving the incumbent (the D6 "failed renewal" row) rests on the two candidate-timeout tests. Missing catalog is `409 not_started` on a real Chromium offer (`reviews/2026-11-27-4bd94d1d-evidence.md`). Media: `evidence/arch-media-2026-11-27.md` and the `4bd94d1d` Arch playback (439 Hz, colours); release-candidate Chromium on `3a20ef70` in `hang-watch-13.2-candidate.json`. Ubuntu: the `3a20ef70` pair in the release-record section above. `.15` consumed `/admit`, `Location`, configured origin and DELETE with the admitting bearer against the real gateway (`room_not_open`, `unexpected_root`): `add-webrtc-room-client/tasks.md`, page `0df60bee`, review `2026-11-27-code-ui-rereview-0df60bee.md`.
- **G1/G3, G2, G4 and the third-review G2 reconcile.** Contract-level send-backs. G1/G3/G4 accepted and the remaining G2 text reconciled by `2026-11-26-advise-3.md` then `2026-11-26-advise-4.md`. Timeout-before-expiry regression: `paused_setup_bound_cancels_only_the_candidate_and_the_http_task`, `preexpiry_deadline_does_not_drop_incumbents`.
- **R1–R8, R10 of the `4169315` review.** `2026-11-27-code-review-cb1481c.md` (disposition table; C1–C6 open), `952f09a` (C1, C3–C6 resolved; N1–N5 raised), `9356fa2` (N1, N3–N5 resolved; V1 raised), `4bd94d1d` (V1 resolved; no R6 mapping repair). R10: `answer_tias` `2250000` on the release hash and over-cap close on the release process (`.13.4`, `99a12252`, edge `ce5ec678`); REMB steering is a vendor test on the test profile (`hang-watch-13.2-candidate.json`), not the release process. Limits recorded there: no ingress overshoot figure, no cap span.

Still open, with the exact gap:

- **Line 9 and R9 (live invalid reload).** `untrusted_key_file_closes_admissions_and_keeps_old_keys` has no live session. `drain_is_not_cleared_by_a_good_reload` ignores the reload result and restores `snap` by hand. No test shows: good load, session live, invalid reload refuses a new POST while the old session keeps forwarding, then drain closes the relay connection. D6 and R9 ask for exactly that. Tracked as `mjolnir-rurh.13.5`.
- **Line 52 (production-path consolidation).** `moq_paths` is a `Vec<String>` pushed on every production attach (`edge.rs:557`) and never trimmed, so it grows for the life of the process. `952f09a` listed it as owed; no later review mentions it. Also listed there and not re-checked: detached token-expiry task retention. Valid foreign CA and hostname rejection are covered (`edge_tls.rs`, `952f09a`). `Checked` has a manual `Debug`. Test helpers are `cfg(test)`. Same bead (`mjolnir-rurh.13.5`).
- **Line 28.** Not marked: it says "every" D8 regression, and line 9 and line 52 are D8/D6-adjacent. Revisit after those two close.
- **Line 53.** Real-Mint media and late join are proven on the `3a20ef70` candidate pair; refusal, expiry and DELETE isolation on the release hashes are not enumerated. They ride the `.13.2` post-deploy checks. Not marked.
- Lines 83–85: unchanged human, upstream and physical gates.

## Existing-relay rollout preparation — user steer 2026-12-02

- [x] Record existing production relay as the initial target, after compatibility checks (`steer.md`).
- [x] Finish `.13.5` and `.11.1` focused validation; preserve unrun and failed results.
- [ ] Record the exact candidate gateway artifacts and read-only installed-relay identity, then perform bounded authorized compatibility checks described in D9. Do not reuse the old disposable-pair pass as current installed-relay evidence.
- [ ] Independently review the compatibility record and any fixes before declaring the release candidate qualified.
- [ ] Present the concrete release/configuration and rollback for separate deployment approval (`.13.2`). The relay-target choice is decided and does not need to be asked again.

No new UI because this preparation concerns the existing gateway service and its
release record; the room-client surface remains owned by `.15`.

## Records reconciliation (2026-12-27, `.13.3`)

By reading the source at `c5bf74ed` and the accepted reviews. No test was run for this section.

| Line | State | Basis |
|---|---|---|
| Invalid verify-set reload, live session until drain | Ticked | `live_media_survives_invalid_reload_until_drain` (`native/mjolnir_relay/tests/roster_http.rs`), accepted in `reviews/2026-12-02-code-review-b6f55827.md`. It shows the session and publication survive, not RTP continuity. |
| `.13.5` and `.11.1` focused validation | Ticked | Both beads closed; run record `reviews/2026-12-02-runtime-3893b82f.md`. |
| R9 | Open | Ceiling, drain and the invalid half are covered. No test shows a good reload admitting callers again after a bad one (`mjolnir-rurh.13.6`). |
| Every D8 regression | Open | No test found for the path length and depth limits (`.13.6`). |
| Production-path consolidation | Open | `moq_paths` is now test-only. `Edge::enable_test_dial` is still public, and the token-expiry task still outlives its connection (`.13.6`). |
| Real-Mint refusal, expiry and isolation on release hashes | Open | Not run on a release candidate. |
| Upstream `just ci --all` | Open box, gate passed | `.12.1.1` is closed: strict CI run r8, accepted in `f63d333d`. The box stays open only for its second sentence, hook phase C, which was not checked here. |
| Compatibility record, its review, release presentation, live install | Open | Production has no `mjolnir-edge` and still runs relay `1178ab38…`. Candidate `3a20ef70` predates later edge and relay changes and its build host is gone, so a new candidate is needed first. |
| Safari on a phone, three networks | Open | Need a person and devices (`.15.1`, `.15.2`). |
