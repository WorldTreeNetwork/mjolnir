# C3 product review — f945fe12

**Verdict: SEND BACK.** Review of f42a6ecb / 4604b9ea / 11cab3cb / f945fe12 against architecture acceptance 38840270 and amendment 57d45424 (§§1–5), design D2–D4, spec and C3 task. Both mjolnir-rurh.9 and mjolnir-rurh.5 remain open. This is product/session review only; serving, manifest, packaging and release-build acceptance belong to the separate serving/build review. No implementation, deployment, closure, browser launch or delegated work was performed.

## Prioritized findings

### P1 — R1. Pending work can revive a left or expired call

`clients/call-crypto/page/call-session.ts:121–133,153–169,234–252,269–298,302–320`; `page/app.ts:111–114,165–238,311–319`.

`connect()` installs and reports a connection after its await without checking closure or attempt identity. `startPublishing()` also allocates after awaiting the credential path without a fence. `microphone()` writes the returned track directly into the session and constructs capture/encoder after its await, without testing the audio attempt or closed flag. Leave fences the *state reporter*, not these resource allocations. Remote creation has the same unchecked await before allocating a player, bridge and interval. UI owner-key import, invite paste and refresh also lack a context generation fence; an older continuation can act on a subsequently cleared/replaced context.

The finite local probe confirms (a) resolve a dial after `leave()` → `connected` emitted and returned transport never closed, and (b) resolve microphone permission after `leave()` → a new audio encoder is constructed and the late track is not stopped. Repeated Leave cannot fix the latter: `#closed` makes it return immediately. The real page awaits `connect()` and then calls `startPublishing()`, so the first race also reaches publication startup after teardown. This violates the explicit leave/end/discard boundary, not just UI polish.

Require a session/UI attempt authority checked after every asynchronous boundary; stop/close late results, coalesce or reject concurrent joins/reconnects, and ensure teardown owns pending work. Save and close audio Capture and subscription disposers as well as its encoder/track (the current local `capture` is never closed). Verify delayed permission, delayed dial, delayed credential derivation/remote creation, expiration during join, and replacement of the UI context. No post-leave allocation, reporting or retained credential owner may survive.

### P1 — R2. Own-publisher supersession and reader states are omitted

`page/call-session.ts:262,275–285`; spec “Broadcast instances” and “Adapter states”.

The feed explicitly skips `label === this.#p.label`. No own-label authenticated reader is constructed, and publication has no own epoch wired into an instance policy. A second device using the same invited label can authenticate a greater instance while the first device keeps publishing and says it is in the call. There is no `superseded_by_another_instance` state or explicit resume/new-generation action. Separately, remote DecryptBridge reports are discarded with `report: () => {}`; the UI displays only frame counts/codec. Required facts such as `older_stream_only`, `unavailable_retryable` and `metadata_difference` cannot be surfaced beside playback.

These are actual page integration requirements inherited from D2 and the spec's explicit “browser page SHALL surface” clause. The finding's “not wired” disclosure does not waive them or move them to C4. Wire authenticated self-label observation, retirement on a greater accepted instance, explicit resume with a new generation, and label/track-scoped reader states. Test a forged announcement does not stop publication, an authentic greater instance does, and probing failure does not erase accepted playback. C4-only removal/retention states remain C4 gates rather than a demand to implement C4 now.

### P1 — R3. The offered reconnect can break a healthy call and report failure after success

`page/call-session.ts:127–149,256–278`; mjolnir-rurh.5's inherited reconnect/resubscribe obligation.

`reconnect()` swaps `#relayIn` before the replacement connects and unconditionally closes the old session even if dialing fails. On successful replacement, the old session's unfenced `closed.then` sets `reconnect_failed` because the whole call is still open. The local probe confirms that final status with the new transport still open. Concurrent reconnects can overwrite each other. Old announcement feeds are neither canceled nor identified, and no complete-set reconciliation is invoked after reconnect; old withdrawals and new announcements can mutate the same readers.

A manual button is not itself a requirement violation: automatic reconnect scheduling is not established by the narrow C3 task. But a shipped manual reconnect must work, use the refreshed admission, preserve producing nonce/claim state, retain accepted reader marks/mirrors, and resubscribe/reconcile authoritatively. The documented make-before-break/resubscribe gap in .5 remains an execution/implementation gate, not implicitly accepted by this review. Keep the old connection/input on replacement failure; commit the new input atomically on success; fence callbacks/feeds by connection identity; close the old session only after a safe handoff. Test failure with a still-healthy old transport, successful replacement, overlap and repeated same-epoch resubscription.

### P2 — R4. Audio capability and failure reporting do not cover the constructed paths

`call/codec-policy.ts:87–96`; `page/call-session.ts:241–252,285`.

The accepted §4 gate checks AudioEncoder, AudioDecoder and AudioWorklet before constructing either audio publish/watch path. `audioPublish` omits AudioDecoder; the local probe confirms it returns true when that API is absent. More seriously, `#remote()` always constructs Watch.Player with audio unmuted and never consults `audioWatch` at all. The “missing AudioEncoder” solo-owner receipt never creates a remote playback path, so it does not cover this. No audio error subscription clears a previously live microphone, and a cleared catalog is ignored.

Apply the agreed gate to the actual publish and receive construction boundaries, report a bounded audio state, and keep supported video operating. Add finite adapter tests for independently missing AudioDecoder and AudioWorklet with a remote present, plus audio failure after success. A no-libav throwing build alias is a last refusal, not a substitute for the promised gate and honest partial UI.

### P2 — R5. Video state/probe wiring falls short of the exact §1 contract

`call/codec-policy.ts:28–55`; `page/call-session.ts:178–211`.

The classifier deliberately omits bitrate and bitrate mode and assumes that a weaker unsupported configuration proves the actual Hang configurations unsupported. §1 requires explicit false answers for the configurations Hang would attempt, including bitrate. That monotonicity assumption is not established by the accepted contract or these tests. The page samples settings once, supplies fallback dimensions/framerate, and does not observe later encoder configuration changes to restart the ten-second attempt. Demand is equated with bridge-object existence. Catalog callbacks ignore disappearance and the enabled flag; capture-ended/muted events are not wired. For example, stopping screen capture using the browser's own control can leave the page's “live” state unchanged unless a separate encoder error happens.

Keep the centralized `codec: "avc1"` path (camera and screen share both use it); no VP9 fallback was found. Match classifier probes to the pinned encoder's actual attempted configs, or return inconclusive. Wire observable capture/config/demand/enabled changes and catalog withdrawal into availability, fence old attempts, and test browser-side capture end, config change, no demand, disable after success and late recovery. The pure VideoAvailability tests do not establish that the page supplies those inputs.

### P2 — R6. Invalid invites still import the full application graph

`call/bootstrap.ts:51–56`; `page/boot.ts:19–21`; `call/call.test.ts:438–472`.

Scrubbing is correctly synchronous and precedes parsing/import. Scrub failure blocks everything. However, an invalid/unsupported invite becomes `invite_error` and still calls `loadApp`, dynamically importing app, CallSession and their dependency graph. §5 requires that import only after validation succeeds; its acceptance row explicitly says no application import before successful validation. The current test actually requires the app callback even for malformed inputs, so its green result does not prove this condition.

Render the bounded invalid-invite recovery surface without loading the session/media graph, or split that graph behind a subsequent valid action. Preserve the empty-URL owner-start journey. Test invalid/oversize/duplicate/unknown invites with an import spy as well as “no join”; do not silently amend the accepted import boundary.

### P2 — R7. Refresh needs key-derived-buffer cleanup and a truly fixed guest deadline

`page/app.ts:271–302`; `call/admission.ts:59–62`.

The actual HKDF comparison is substantively better than kid-only equality: it compares 256-bit derivations from both non-extractable handles, uses a local application-specific info string and a salt/info domain distinct from the pinned media/path/name derivations. Root and label are checked by Admission too. Keep actual key equality; kid alone is insufficient. This is a local equality check, not authentication of the token and not C4 rekey.

But the resulting `x` and `y` are key-derived secret material, despite the comment calling the probe “non-secret”; neither is zeroed. `Promise.all` rejection also loses custody of a successful sibling result. Own each output through success/failure and zero it in `finally`, including partial failure; catch derivation failure as a bounded UI code. Do not persist or report this stable fingerprint. Add real-WebCrypto same-kid/different-secret rejection and identical-secret acceptance tests, with success and partial-failure cleanup spies and the R1 UI attempt fence.

Also, refreshing a guest with a shorter valid token changes its deadline via `Math.min(firstDeadline, next.exp)`. This does not extend access, but contradicts §3's fixed first-exp countdown. Keep the initial call deadline immutable and treat the replacement token's earlier expiry as an admission constraint (or explicitly obtain a contract change). Cover shorter and longer replacements; existing tests cover the longer one. Owner refresh changes the owner's deadline, while shared copy says the end time is unchanged: make that copy role-accurate.

### P2 — R8. Joining removes the owner's only invitation controls

`page/app.ts:88–132,165–181`; amendment §3 owner journey.

The owner can compose invitations only in `renderOwnerReady`. Join replaces that view with controls, playback, refresh and Leave; there is no invitation action in the call and no route back while retaining the call. The copy even says “Ready. Join, then invite guests.” A running owner therefore cannot admit another guest using the specified private-owner-key journey; leaving discards that key.

Keep an in-call owner invitation action backed by the same private owner credential, without adding in-page mint or an owner bearer token. Verify owner joins first, then mints/pastes a new participant and copies an invite for the active call. Keep the explicit leave/rejoin fallback for a *different* content key; same-session replacement remains I1/C4, not token refresh.

### P2 — R9. Connection error output is not a bounded code

`page/call-session.ts:134–136`; `call/relay-config.ts:45–50`.

The page logs `redact(String(error.name))`. That is arbitrary exception data, not an allowlisted code; redaction only strips query/fragment tails and JWTs beginning `eyJ`, so it does not enforce the promised absence of arbitrary input bytes. Replace this with a fixed code or a strict finite name map and test an error whose name contains synthetic key/token/URL material. Distinguish this controllable application log from Chromium's own WebTransport failure console, which may print the JWT URL and is a separately documented browser-delivery limit. Do not claim the browser console leak has been suppressed.

## Evidence credited and coverage required

Inspected the maintained `logs/c3-fullrun/` receipts: Node **202/202**, Bun **287/287**, build **13/13** (none skipped), shared JS vectors **7/7**, events **11/11**, lifecycle **4/4**, and strict tsc rc **0**. Inspected the nine killed phase-1 mutants and five killed serving mutants; those are finite receipts, not fresh reruns here. Fresh local `node --test clients/call-crypto/call/call.test.ts` passes **76/76**. The adjacent review probe and log reproduce R1, R3 and R4 from the actual session source with dependency stubs, without modifying it or opening a runtime/network. They establish control-flow defects, not real-media behavior.

The maintained tsc command covers root and `call/*.ts`, **not `page/*.ts`**. Vite transpilation and a happy browser run are not typechecking. This is material given the untyped adapter boundary, `as never` constructor assertions and guessed player output shapes. Before product acceptance, add genuine strict page type coverage against the verified pinned publish/watch/Hang types (including the browser WebCodecs/worklet declarations), without replacing those APIs with `any`/blanket assertions to obtain green. Behavioral fencing/receive-path tests remain necessary even after typechecking. No extra workspace installation or heavy build was attempted here.

The 29/29 Chromium receipt is explicitly **TLS BYPASS**, fake media, a disposable local relay, and a built-asset local page. It records browser↔browser H.264 High `avc1.640028` decode, camera/screen publishing, URL scrub, empty application storage, short page-request scan with image-leak positive control, leave/reload and four capability cases. Its request scan explicitly excludes WebTransport admission. It does not exercise R1–R3 or the remote missing-audio APIs. Treat 29 green as that exact evidence, **not normal certificate-trust acceptance**.

Parser/custody strengths retained: canonical bounded invite fields, duplicate/unknown rejection, u53 kid, canonical 32-byte key, protected canonical root/label, bounded removedLabels, secret-free parser errors, non-extractable HKDF import and temporary import buffers zeroed on success/failure; raw owner secret private with explicit discard. Trusted relay selection ignores mint `relay_host`, query and invite overrides; WebSocket fallback is disabled. No window diagnostics or application credential-storage writes were found. Those positives do not erase the asynchronous custody gaps above.

## Remaining execution gates and scope coordination

- Product 60-second network scan with deliberate-leak control: **unrun**, not satisfied by the short 12-request receipt. Include transport-aware observation and distinguish the allowed relay-admission JWT from any content-secret leakage.
- Product persistent Chromium/Firefox profile inspection: **unrun**, not credited as clean. Existing history/session-file retention is a disclosed limit, not erasure; keep the accepted navigated-link disclosure and paste entry.
- Normal relay certificate trust, Firefox product run, physical capture and three browsers across different networks (.5): outstanding. Browser TLS bypass and the native `tls.insecure` caveat are separate gates.
- New High-profile browser↔browser evidence is **not native compatibility evidence**. Scoped I2 acceptance (15f4a0e9 / 8a2525bc, Baseline `avc1.42E01E`, old native binary identity) remains unchanged. Exercise actual emitted High/Main profiles with native decode before claiming full compatibility; do not extend Baseline evidence to this new profile or to a rebuilt native binary.
- C4 removal/retention, I1 same-session credential handoff, whole C2/C5/media acceptance, and .5's complete product journey remain separate and open. R2's own-label stop and R3's correctness of the existing reconnect control are not quietly moved into those deferred gates.
- Serving/build reviewer owns the optional packaging path, missing/stale build refusal, runtime versus compile-time allowlist and closed asset/header provenance. This report neither accepts nor duplicates those findings. Preserve moq `4a6f522483168ace392718d68b58a402533c897d`, lock/source identities and vector provenance. Preserve AGPL call-page placement, MIT-to-AGPL helper attribution, vendored MIT OR Apache-2.0 notices and no AGPL import into the MIT room page.

Required next action is finite repair and focused product re-review of R1–R9 plus genuine page type coverage; no closure or deployment is authorized by this report.
