# Tasks

Revision 3 (path trial). Product boxes stay open until a fresh advise accepts this contract. Spike boxes record what was run on 2026-11-26 and what was not. Logs redact tokens.

## Gate

- [x] Fresh advise of revision 3 at `82078ec767cab2bd24cb65c0b9ace201ec6595fe`: independent accept in `reviews/2026-11-26-advise-2.md`. Contract/trial only; PENDING remains PENDING. Do not treat this as activation, product completion or deployment authorization.

## Trial decisions (Duke, 2026-11-26: try the path)

These are the trial's contract. They are not an advise accept.

- [x] **ASK 1 Path, not claim.** Open and protected with the same owner and name are two identities for this trial. The claim revision stays history. No kind claim, no patched verifier, no `RoomKinds` store.
- [x] **ASK 2 Mixed mints.** Both succeed. No 409. No durable record. The cost is the second identity in D5.
- [x] **ASK 3 Marker.** Literal `~open`, outside the mint room alphabet.
- [x] **ASK 4 Mint authority.** Body field only, scope stays `relay:join`, owner is verified `sub`.
- [x] **ASK 5 Credentials.** A protected credential is used only on a protected join, including renewals. Handoff to `.15` and `add-call-e2ee`. Not built here.
- [x] **ASK 6 Enforcement.** The edge (`.13`) is the WebRTC gate. The buggy-edge residual is accepted and written in D4.
- [x] **ASK 7 Deploy.** Controller only, after accept. No relay deploy for this mechanism. Rollback is the previous mint plus fail-closed explicit-open clients. Outstanding open tokens live until `exp`.

## Spike (this revision)

- [x] **H-clock.** `spikes/logs/path-offline.log`. kio `Manual` clock installed on the runtime. `KeySet::verify` and `assess` both see it: admit at t0+599, `token has expired` at t0+600, future `iat` refused by `profile`, host clock refuses the manual-time token. Marker `%` and double-encoded spellings are outside the grant. Wide root is admitted on both paths.
- [x] **H-wt.** `spikes/logs/path-live.log`. Production decider, dummy key, literal `~open`. Open marker 14 frames / 266 bytes on the open root; protected marker 14 frames / 266 bytes on the protected root. Cross-root sessions `unauthorized`. Encoded and double-encoded paths `unauthorized`. Subscribe-only publish `unauthorized`. Wide token held on both URLs. Each announcement set named only its own marker.
- [x] **H-iroh, bounded pair.** `path-pair.log` / `path-follow.log`. Publisher ready, then `Node::subscribe` bounded at 6s. Open own-read 16 frames / 144 bytes `PAIR-OPEN`. Protected own-read 16 frames / 144 bytes `PAIR-PROT`. Both cross-reads and the protected read of a stolen path: `subscribe-timeout call=Node::subscribe`, not `unroutable`. One live announcement on the open subscribe token named only the open marker. Local publish byte counts are not delivery.
- [x] **H-chromium MoQ and HTTP boundary.** `path-chromium.log`: pinned `@moq/net` subscriber, literal open URL, `frames=20 bytes=380 first=mjolnir-relay-frame`. `new URL` kept `%7Eopen` and `%257Eopen` in `pathname`; those dials did not finish inside 15s. `path-mint-http.log`: Bandit called today's `Mint.issue`. `kind` is ignored, no response `kind`, root `t/<owner>/standup`, six claim names. `~open` and Bandit-decoded `%7Eopen` are 400 `bad_segment` with room param `~open`. `%257Eopen` stays room param `%257Eopen` and is also 400. Product `Router` does not compile (`authorize_app/4` and the deploy/record plugs).

## Mint (after accept)

- [x] `mint_test.exs` "open root": body `%{"kind" => "open"}` yields root `t/<owner>/~open/<room>`, claim names exactly today's six, response `kind` `open`. Red first.
- [x] `mint_test.exs` "protected root unchanged": omitted `kind` and `%{"kind" => "protected"}` yield `t/<owner>/<room>`, today's claim names, response `kind` `protected`. The existing first test gains one `kind` assertion and no claim-name change.
- [x] `mint_test.exs` "bad kind": `"Open"`, `"open "`, `""`, `nil`, `1`, `true`, `["open"]`, `%{}` are 400 `bad_kind` with and without the env file. Red first.
- [x] `mint_test.exs` log: validated `kind=open` or `kind=protected` only. A rejected raw value is absent. The token is absent.
- [x] Router test: body versus `x-room-kind` and `?kind=` . The root follows the body. `Cache-Control: no-store`.
- [x] Old-controller fixture, captured before the mint change: body `%{"kind" => "open"}` has no response `kind` and root `t/<owner>/<room>`. `.15` consumes it. Red is not expected; the fixture records today's silence.
- [x] Classifier unit corpus: the three-way table in D1, including wide, encoded, double-encoded, case-folded marker, and non-canonical owner. No product relay change.

## Docs

- [x] `docs/runbooks/edge-relay.md`: open roots are `t/<owner>/~open/<room>`; no relay deploy and no switch for this mechanism; wide tokens still span both. Controller-only deploy and rollback steps are written there and are not an authorization to run them.
- [x] `CLAUDE.md` relay line: body `kind`, the two roots, no kind claim. `Agents.md` has no copy of that route sentence, so it was left unchanged.
- [x] ADR 0019 marked with the advise verdict. It stays draft. Not folded.

## Production

No production step in this trial. After accept, the owner gate is a controller deploy only (`--app-only`), then an open mint whose root the live relay admits with `wt-session`, and a protected mint of the same name that does not see that broadcast. No test key is added to the production key set.

Handoffs in design D4 and D5 remain owned downstream; the release/preparation obligations below track their completion without marking those products built here.

## Owed by fresh path review (2026-11-26)

Review: `reviews/2026-11-26-advise.md`, contract `3a64e421`, send-back. These are contract/evidence corrections; no product activation or deployment grant.

- [x] R1: Design D4 and the edge-relay delta name full `assess` on one snapshot, original root, checks before relay I/O or SDP, expiry teardown, and exact expected full-root equality for both kinds on join, replacement, and renewal. The pure classifier stays separate. Fresh advise still owes the accept.
- [x] R2: Relay-room-auth delta now has the complete MODIFIED room-path requirement: both roots, relative WebTransport, absolute Iroh, participant confinement, sibling isolation, HTTP segment behavior kept.
- [x] R3: D5 records `.15` fail-closed before open issuance, versioned full-root KDF before encrypted open, full-root roster and metering before those paths ship, and TURN class `c2` in `<unix>:<class>.<owner>[.<room>.<participant>]`. Until that TURN task lands, open rooms get no TURN username. Plaintext open does not wait on E2EE. No deploy approval.
- [x] R4: Evidence in `spikes/path/finding.md` (section after `fea6caf6`). Browser MoQ receipt is 20 frames of `mjolnir-relay-frame`. Iroh positives are `PAIR-OPEN` and `PAIR-PROT`. Cross-root Iroh is a bounded `Node::subscribe` timeout beside that positive control, not a refusal string. HTTP spellings are today's mint through Bandit. WT `q/track` was admitted and not announced; `p/track` was received. Encoded browser pathnames did not collapse. Repeat against the future open mint is still owed. Fresh advise remains unchecked.

## Implementation and downstream gates retained by fresh accept (2026-11-26)

The historical R1–R4 wording above records the author's amendment. Fresh advise is now checked only at the Gate above. Its independent sustained-publisher check supersedes the weak serial Iroh timing in `path-pair.log`; see `reviews/2026-11-26-advise-2.md` and its adjacent check log.

- [x] Before product HTTP validation: `mix test` on Elixir 1.20.4 / OTP 29 compiled `Mjolnir.API.Router` and the mint tests. No auth helper was edited. `MIX_ENV=dev mix run` still loads stale `_build/dev` beams and reports `authorize_app/4`; that is the cache the review already compiled past, not a source gap. Bandit in `relay_mint_router_test.exs` records path_info: literal `~open` and `%7Eopen` both dispatch `~open`; `%257Eopen` stays `%257Eopen`; all three are 400 `bad_segment`.
- [x] Before implementation acceptance: `spikes/logs/path-mint-live.log` uses `Mint.issue` tokens on a disposable local relay. Iroh own-reads: `MINT-OPEN` and `MINT-PROT`, 11 frames / 99 bytes. WT own-reads: 15 frames / 285 bytes on `alice/marker` for each root. WT cross-root is `unauthorized`. Iroh cross-root is exit 124 (`Node::subscribe` timeout), not a refusal string. Publishers were ready for the own-reads; they had finished their 14s before the later bob read, so that timeout is not participant confinement. Bob's WT publish of `alice/marker` printed local bytes and exit 0; no subscriber confirmed delivery. Browser MoQ was not repeated: the pinned JS checkout has no built bundle, and disk was about 3 Gi. Resubscribe-on-announce is unchanged. No renewal implementation.
- [x] `.13` preparation and release: reconcile its contract to D4 full admission from one validated key snapshot, original root, expected invitation identity, operation checks before I/O/SDP, and expiry teardown. Test wrong owner/room/kind and response/token mismatches on join/replacement/renewal; retain key-unavailable/drain fail-closed behavior.
- [x] Before first open issuance, `.15` client guard: `Mjolnir.Relay.RoomJoin.check/4` is an unwired reference comparison requiring a trusted full-admission result bound to the exact token. It does not authenticate tokens or prove join/replacement/renewal integration. `mjolnir-rurh.15` and `mjolnir-rurh.5` have no landing tree in this repo, so the guard is not wired to a page. That wiring is still this gate. Explicit-open on an old mint response is refused; with the expected open root it returns `:unexpected_root`. A protected ask does not accept an open root.
- [ ] Before encrypted open, `add-call-e2ee`: reconcile versioned full-root invite/KDF context, incompatible-version refusal and same-secret cross-kind vectors in both directions. Protected-only E2EE and plaintext open do not wait for this.
- [x] Before open roster/accounting, `.14`/`.4`: reconcile full-root membership and usage attribution and test same-owner/name siblings. No sibling mixing; tenant-wide aggregation remains deliberate and must not permit quota evasion.
- [ ] Before integrating TURN with open issuance, `add-turn-service`: reconcile its current unconditional configured-room `c1` response with D5. Omit open TURN credentials until explicit `c2.<owner>.<room>.<participant>` support lands; then test equal-expiry sibling inequality, delimiter/collision behavior and existing expiry limits. TURN is not MoQ admission and has no deployment grant here.
- [ ] After implementation and readiness evidence, obtain separate controller deployment authorization and run the real-mint/live validation. Fresh advise and the path trial do not satisfy this gate.

## Acceptance-record reconciliation (2026-12-01, `.11`)

Docs only. No product edit, build, test run, host, closure, fold or controller deploy. Original wording above is kept; only the two boxes with a recorded basis changed. `.11` stays open and unfolded. `.4` is closed and folded (`4842b680`, living spec `relay-metering`; default off, not deployed). `.14` is accepted locally at `330b11df` and not folded.

- **`.13` preparation (`[x]`).** Contract reconciled and accepted: `add-webrtc-edge/reviews/2026-11-26-advise-3.md` (G1/G3: `/admit` runs operation, grant and expiry checks, expected-root context, trusted-file checks on load/reload) and `advise-4.md` (`7f9195cb`). Local code accepted at `4bd94d1d`. Product tests in `native/mjolnir_relay/src/edge.rs`: wrong kind is `RoomNotOpen` and a wrong expected root is `UnexpectedRoot` (`admit_open_mint_shape_does_not_dial_and_refuses_protected_and_wide`, `foreign_broadcast_header_mismatch_and_closed_admissions_do_not_dial`), closed admissions refuse with zero dials, `drain_during_dial_does_not_register`. Replacement and renewal are new POSTs through the same admit path (design D4). This box does not cover production release. That stays on the last box of this file and on `.13.2`. The live-session half of key-unavailable fail-closed (invalid reload with a running session, then drain) has no test yet: `mjolnir-rurh.13.5`.
- **`.15` client guard (`[x]`).** Satisfied by the page, not by wiring `Mjolnir.Relay.RoomJoin`, which stays an unwired reference seam. `native/mjolnir_room/src/room.js` `compareAdmission` refuses an absent `kind` on an explicit-open ask (`kind_mismatch`), refuses a protected ask against an open root (`protected_refused`) and an open ask against a protected one (`open_refused`). Real-gateway `unexpected_root` and `room_not_open` are mapped (`gatewayError`). `native/mjolnir_room/test/room.test.js` covers join, replace and renew, including a failed replacement leaving the incumbent. Accepted at `0df60bee` (45 unit tests, 17 + 4 reviewer probes): `add-webrtc-room-client/reviews/2026-11-27-code-ui-rereview-0df60bee.md`. Page code runs under Node and DOM doubles, not a native browser. No open token has been issued from a deployed mint.
- **Mixed-room sibling box (stays `[ ]`, half proven).** `.4` half: the owner is the verified root's owner segment for open, protected and wide roots, so `t/<owner>/~open/room` at the session cap refuses `t/<owner>/room`, a wide root and the bare tenant root with `SessionsFull` while another owner is admitted (`native/mjolnir_relay/src/assess_tenant.rs`, `assessed_owner_is_the_setup_key_and_outlives_the_slot`). The living spec has the scenario "Sibling rooms do not evade". Per-room accounts stay separate: `enforce.rs` `late_callbacks_on_same_owner_rooms_never_reach_a_sibling`. Accepted with the metering gate `c21f6833`. `.14` half: roster tests use a second owner (`roster_http.rs`, `roster_browse.rs`) and independent probes cover sibling-root isolation (`add-edge-roster/reviews/2026-11-28-code-codex-517e03d.md`), but no roster test puts the same owner and name under both the open and the protected root. That is the remaining test, in a product file.
- **Real-mint transport box (stays `[ ]`).** Builder logs now exist beyond the ones named in that box: `spikes/logs/path-mint-sustained.log` (`be329b84`) and `spikes/logs/path-mint-confine.log` (`0e8475ca`), and the browser half is covered by the `.13` Chromium runs on Mint-issued open roots (`hang-watch-13.1-product.json`, `hang-watch-13.2-candidate.json`). No independent assessment of the two builder logs is on record. `code-review-2` note 5 asked for one. The sustained log itself records that Alice's WebTransport publish of `bob/marker` returned local bytes and exit 0, which is not a relay refusal, and that same-root sibling reads are allowed. Remaining minimal action: a read-only independent review of those two logs, stating what they do and do not show about participant confinement.
- **Unchanged:** E2EE KDF box (`add-call-e2ee`, `.9`), TURN `c2` box (`add-turn-service`, `.10`), controller deployment box (human gate).

## Real-mint evidence review (2026-12-01)

The historical first-run limits above remain recorded. Independent review
`d20e30bd` (`reviews/2026-12-01-real-mint-logs-review.md`) accepts the subsequent
sustained and confinement logs narrowly: own-root delivery, scoped discovery,
WT cross-root Unauthorized, bounded Iroh cross-root non-delivery with live
controls, and participant-path non-observation. Local publisher output is not
relay delivery or refusal. Encoded browser dials remain bounded incomplete
results, not in-band errors. This checks the real-mint evidence review gate only;
production, full browser, downstream and deploy gates are unchanged.

## Final local gate reconciliation (2026-12-02)

**ACCEPT — local fold ready**, independently reviewed at `caa77471`; see
`reviews/2026-12-02-final-local-gate.md` for complete delta requirement coverage.
This current note supersedes the dated missing-evidence statements above without
rewriting their history. No fold, closure or deploy is performed here.

The mixed-room box is now checked: same-owner/same-name roster test
`open_and_protected_same_name_do_not_cross_announce` passed in the recorded
Framework run `b6f55827` and was independently accepted at `caa77471`;
`.11.1` is closed. Full-root metering and deliberate verified-owner aggregation
remain accepted/folded (`c21f6833` / `4842b680`). Roster itself is folded at
`a53cad04`. The `.13.5` reload/drain repair is also accepted and closed;
its runner/publication evidence is not RTP continuity. Real-mint log assessment
is accepted narrowly at `d20e30bd`; no new refusal or production claim is added.

The remaining unchecked boxes are conditional handoffs: encrypted open `.9.4`,
TURN identity `.10.1`, and separate human-authorized rollout `.13.2`. TURN D5's
room/participant c2 form still conflicts with TURN's owner-only grammar; open
TURN credentials stay omitted until the owner resolves it. Carry these conditions
into any eventual fold; do not erase them or clear wider release/C2/CI gates.
The JavaScript gateway-backed guard supplies client integration evidence;
Elixir RoomJoin remains unwired, and Node/DOM tests are not native browser runs.

## Fold (2026-12-02)

Folded into the living specs `openspec/specs/relay-room-auth/spec.md` and
`openspec/specs/edge-relay/spec.md`. MODIFIED: the mint requirement, the
room-path requirement and the token-profile requirement. ADDED: the
classifier. Carried verbatim. `fold_base.py check` found no stale and no
unstamped rows. The only scope is local plaintext open. The three unchecked
boxes above stay unchecked. They are conditional handoffs, and the living
`relay-room-auth` fold notes record them: `.9.4` encrypted open, `.10.1`
TURN identity (the D5 `c2.<owner>.<room>.<participant>` grammar conflicts
with TURN's owner-only grammar; open TURN credentials stay omitted), and
`.13.2` the human-gated controller rollout. No bead is closed, and nothing
is deployed, enabled or published.
