> Draft placeholders (non-normative): default-on profile, navigated-link versus paste delivery, and per-call versus standing-room secret policy remain Duke ASKs in tasks.md. The development profile and navigated-link behaviour below are proposed targets; replace the affected behaviour with his choice before folding. These pending decisions are not runtime requirements.

## ADDED Requirements

### Requirement: Content credentials never pass through Mjolnir
A relayed call SHALL protect media, catalogs and semantic names against relay and host processes with client-generated `{profile, kid, secret}`. The origin serving browser code is trusted for this iteration (Duke, 2026-11-23); non-extractable keys do not prevent that origin from using keys or accessing plaintext. The owner's explicit CreateCredential action SHALL generate 32 cryptographically random secret bytes; subsequent invitations in that active credential lifecycle SHALL use the same secret/kid until rekey or end. For `moq-e2ee-01-wip`, each publisher label's credential context SHALL be `mjolnir-call/v1/<owner>/<room>/<label>`. Receivers SHALL derive it from the announced label and known room, rather than trust a transmitted context. Mjolnir SHALL NOT generate, receive, store, log or forward usable content key material. Derived opaque paths, physical names and ciphertext MAY reach the relay. Admission tokens are governed by `relay-room-auth`, independently of this credential; this capability SHALL NOT require a deployed relay change.

#### Scenario: No content credential at the mint
- GIVEN an owner starting a protected call
- WHEN the client obtains admission and publishes
- THEN no secret or usable derived key reaches the mint, relay or their logs
- AND the content secret is never derived from an admission token or server-held secret

#### Scenario: Token-only reader
- GIVEN a valid admitted reader without a content credential
- WHEN it lists the room
- THEN it can see every announcement's label, opaque and epoch
- AND a semantic-name probe returns NotFound
- AND given physical names it can fetch ciphertext but cannot recover the protected catalog or media content

### Requirement: Profile-specific broadcast identity and instance selection
For `moq-e2ee-01-wip`, a publisher SHALL announce `<label>/<opaque>/<epoch>` relative to the room root (Iroh absolute `t/<owner>/<room>/<label>/<opaque>/<epoch>`), with opaque equal to the label-context credential's `path("call")` and epoch the canonical UUIDv7 minted by produce(). A receiver SHALL validate segments and opaque and try candidate epochs greatest first. The first authentic `bridge.tracks` frame under the label-context credential SHALL accept an instance; manifest schema validation SHALL still precede applying its snapshot. An announcement alone SHALL NOT advance the mark. The receiver SHALL retain the greatest accepted epoch per credential/kid/label only in page memory for that page's lifetime. The 1500 ms candidate deadline SHALL start with subscription to `bridge.tracks`. Authentication failure SHALL bar that candidate for the rolling 60-second window; a timeout alone SHALL NOT bar it. Either outcome SHALL fall through to a candidate at or above the mark while keeping accepted playback. A manifest subscription that the transport ends before an authentic frame SHALL count as a timeout. A timed-out candidate SHALL be retried with backoff starting at 3 seconds, doubling on successive timeouts and capped at 60 seconds. A transport end of the accepted instance SHALL NOT retract its announcement; only the relay's withdrawal does. A close of the accepted subscription within 10 seconds of its acceptance is rapid. The first close SHALL allow an immediate reconnect to the same epoch; each further consecutive rapid close SHALL delay re-probing that epoch by 3 seconds, doubling and capped at 60 seconds; a session that lasted 10 seconds or longer SHALL reset the count to zero, so the next rapid close again reconnects immediately. This delay SHALL apply to that epoch only: higher eligible epochs and the probe budget are independent of it. An authentication failure SHALL bar a candidate only when reported for a probe the reader actually started, within 60 seconds of that probe's start, whether or not the probe is still live; the bar SHALL NOT depend on the order of clock advances or on forgetting a withdrawn record. Each probe SHALL report at most one failure; a repeated report SHALL be refused and SHALL NOT extend the bar. A later authenticated acceptance of the same epoch SHALL clear a bar set by an earlier attempt of that epoch and SHALL refuse that earlier attempt's failure reports from then on, including after the later session ends; an authenticated open is stronger evidence than a late report. A failure report about an epoch below the mark SHALL be refused, so that fence survives the acceptance of a greater epoch. A failure from an earlier attempt while its replacement is only probing still bars. Every probe, including a retry, SHALL count toward at most 12 attempts per label per rolling 60 seconds, one at a time. Exhausting this budget SHALL expose `unavailable_retryable` without clearing the mark/accepted stream. It SHALL NOT render a below-mark instance automatically; when only older instances remain it SHALL expose `older_stream_only`. Reload SHALL discard the mark. A publisher SHALL watch its own label using the same authentication rule; when another greater instance authenticates it SHALL stop its own publication and expose `superseded_by_another_instance`. Resuming on that device by explicit user action SHALL mint a new generation. No encrypted room SHALL fall back to plaintext. Reader memory per credential/kid/label SHALL be bounded: at most 256 candidate records (announcements and refusal tombstones); a full table SHALL first forget a below-mark record to admit an epoch at or above the mark, SHALL otherwise be reported distinctly from an invalid path, and the adapter SHALL offer still-active announcements again; a full refusal, or forgetting an active record to make room, makes the reader's candidate view incomplete until the adapter reconciles the authoritative active set (see adapter states). At most 128 distinct track names per accepted instance; a further name SHALL be refused with track-scoped `unavailable_retryable`, and no existing track's mark SHALL be dropped to make room. No counter SHALL be kept for a track name the reader never subscribed. These bounds limit work, not a relay's power to deny service.

An authentication failure on a track inside an accepted instance SHALL NOT un-accept the instance or bar its epoch as a candidate. At this pin the failure ends that subscription. The reader SHALL resubscribe that track on the **same consuming generation**, keeping its group/frame mark and local mirror, at most 6 resubscriptions per track per rolling 60 seconds. After that it SHALL expose `unavailable_retryable` for that track with the time a retry is allowed; retries SHALL respect the budget. A track subscription's terminal failure SHALL retire that subscription's handle at once, in both cases, so a later frame or failure on it is refused; the replacement or the clocked retry after exhaustion gets a new handle, and each such start SHALL be charged to the 6-per-minute budget exactly once, at the time it starts; a second start of a name that already has a current subscription, or a clocked retry without an outstanding exhaustion, SHALL be refused and keeps the mark, mirror and budget. This path SHALL NOT rebind the generation to reset its failed-open budget. When the accepted instance ends and the same epoch is accepted again, the reader SHALL reuse the same consuming generation and SHALL keep that epoch's group/frame marks, mirrors and resubscription budgets; they are released only when a greater epoch is accepted.

#### Scenario: Two holders
- GIVEN alice and bob sharing the room secret/kid and deriving label-specific credentials
- WHEN alice publishes at alice's derived opaque and epoch
- THEN bob discovers the announcement and decrypts using alice's context

#### Scenario: Relay swaps both label and opaque
- GIVEN alice's ciphertext under `alice/<opaque-alice>/<epoch-alice>`
- WHEN a relay serves it under `bob/<opaque-bob>/<epoch-alice>` and aliases it under the physical track names a bob-context reader requests
- THEN bob-context authentication fails even though the opaque and canonical epoch checks pass

#### Scenario: Stale instance remains active
- GIVEN two matching active epochs under one label and credential
- WHEN the older announcement arrives first
- THEN the reader tries candidates greatest first and accepts only an authenticating instance
- AND when that selected instance disappears the reader does not automatically revert below its authenticated mark

#### Scenario: Forged greater announcement
- GIVEN a real authenticating instance and a relay announcing a greater canonical epoch with the same public opaque
- WHEN its manifest subscription fails authentication or times out within 1500 ms of subscription
- THEN it does not advance the mark and the reader tries the real candidate within the per-label attempt budget
- AND a currently accepted stream keeps playing
- AND a timeout is retried after backoff starting at 3 seconds, with every retry counted in the 12-attempt budget; only an authentication failure bars the candidate

#### Scenario: Second device under one label
- GIVEN a laptop publishes E1 and a phone using the same invite publishes greater E2
- WHEN an E2 frame authenticates at the laptop and other readers
- THEN readers mark E2 and the laptop stops E1 publication and exposes `superseded_by_another_instance`
- AND an explicit resume action on the laptop mints a new generation, rather than resuming E1 counters

#### Scenario: Reload is a fresh reader
- GIVEN the page accepted E2 and scrubbed its invite URL
- WHEN the page reloads
- THEN no instance mark or credential is restored from application storage and the adapter exposes `invite_needed`
- AND after re-entry it is a fresh reader with no persisted E2 mark


### Requirement: One confidential bridge wire surface
Both bridges SHALL carry one protected track per semantic local track, including catalogs, plus a protected `bridge.tracks` manifest. Each manifest group SHALL contain one JSON frame mapping semantic names to `{timescale: units/s|null, maxAgeMs: number|null, priority: i8}`. Publishers SHALL send a complete current snapshot on track-set changes and refresh it every second while live. Receivers SHALL derive physical names from manifest entries and the consuming generation; authenticated manifest metadata SHALL be authoritative for local tracks. Relay-supplied TRACK_INFO SHALL NOT be substituted for manifest values; a difference SHALL be reported through `metadata_difference`, without rejecting the track solely for that difference. Publishers SHALL suppress duplicate track listings within a generation rather than recreate a protected track with the same name. Semantic names SHALL be at most 15 UTF-8 bytes; display names SHALL be encrypted. Plaintext local origins SHALL never be attached to a relay session, including stats/echo paths.

For invite `v=1` and context `mjolnir-call/v1/...`, the manifest SHALL use exactly this map shape; unsupported invite/context versions SHALL be refused. Before creating subscriptions the reader SHALL reject an entire snapshot exceeding 16 KiB of UTF-8 JSON or 32 entries, duplicate keys, empty/non-string names, names longer than 15 UTF-8 bytes, non-object entries, extra metadata fields, or invalid values. Timescale SHALL be null or a positive safe integer; maxAgeMs SHALL be null or a finite nonnegative safe integer; priority SHALL be an integer in [-128,127]. A snapshot SHALL be applied atomically only after authentication and validation, with one frame per group and a group start strictly greater than the last applied manifest group for this kid/label/epoch. Older or duplicate groups and their late frames SHALL NOT replace newer metadata. The reader SHALL NOT partially apply an invalid snapshot.

#### Scenario: Bounded and ordered manifest
- GIVEN a valid authenticated v1 snapshot from group G has been applied
- WHEN an oversized snapshot, invalid metadata, duplicate keys, or an authenticated snapshot at or below G arrives
- THEN subscriptions and metadata do not change
- AND a valid greater snapshot uses its authenticated metadata, reporting a TRACK_INFO difference without substituting relay values or rejecting the track solely for it


#### Scenario: Late reader and re-listed audio
- GIVEN either bridge has added audio after its initial manifest
- WHEN a reader subscribes late and the source lists an existing track again
- THEN periodic manifest snapshots include audio and the reader derives its physical name
- AND the publisher retains the existing protected track without a duplicate-name failure

### Requirement: Removal retires old publication immediately
The owner SHALL deliver a replacement credential with a greater kid, fresh secret and a canonical `removedLabels` list covering every label removed since CreateCredential, including removals missed by this recipient. The v1 invite field SHALL be `removedLabels=<unpadded base64url of a UTF-8 JSON array of canonical labels>`, at most 4096 encoded ASCII characters and at most 32 unique entries; invalid encoding, duplicate/noncanonical labels or overflow SHALL be refused, never truncated. An initial invite MAY omit the field to mean empty; every replacement SHALL include it. A reader adopting it SHALL immediately stop rendering/unsubscribe removed labels, including buffered old media. For every other label it MAY retain an old credential read-only only until that label has an accepted/authenticated instance under the new kid or 10 minutes from adoption, whichever occurs first; it SHALL then stop that label's old subscriptions and discard its old consuming handles. The retention timer SHALL use elapsed page time and SHALL NOT be extended for the same old credential by later replacements. On retention expiry without new-key media the adapter SHALL expose `waiting_for_new_key`. During retention, a removed member with the relay's help can forge old-key media of a retained label; the time bound limits that exposure, not the forgery itself. It SHALL discard the old credential handle when no retained labels need it, or on leave/reload. Old credentials SHALL NOT be used to produce after adoption.

A remaining publisher SHALL mint and announce a new generation, then immediately stop old-generation sealing, finish old tracks and close the old broadcast without waiting for reader acknowledgements. Withdraw alone SHALL NOT count as retirement. Same-session switching applies only to clients supplied the replacement credential in-app; replacement invitation and rejoin remain the link-guest baseline. The adapter SHALL expose `close_old_tab` on rejoin unless a tested same-origin stop mechanism retires the old tab. Owner-side completion SHALL mean every label in the owner's locally maintained set of replacement recipients has an accepted/authenticated instance under the new kid; it SHALL expose missing labels as `removal_pending`, not infer completion from absent old announcements. A recipient that never publishes cannot supply an accepted instance and SHALL stay `removal_pending` with reason `nonpublishing_unobservable`, not be treated as a failed publication. If reload loses the owner's removal-cycle recipient set, the adapter SHALL expose `removal_completion_unknown` until that set is re-established by the owner, never inferred from relay announcements. This observation does not attest termination of other tabs. Buffered and recorded content cannot be recalled.

#### Scenario: Removed member and slow hand-out
- GIVEN carol retains the old key/token and continues her own old broadcast
- WHEN bob adopts a replacement listing carol as removed
- THEN bob stops rendering carol immediately even if her old broadcast never ends
- AND bob may read another non-removed label with the old key only until its new-kid instance authenticates or 10 minutes elapse from adoption
- AND a reader skipping an intermediate replacement still stops every label removed since CreateCredential

#### Scenario: Retirement is asserted at the publisher
- GIVEN alice adopts kid 2 and announces its new generation
- WHEN alice's retire call returns
- THEN instrumentation at alice observes no subsequent old-generation seal calls
- AND the reader may still drain already encrypted buffered frames, which does not establish new sealing
- AND a reader without kid 2 loses alice's media for as long as delivery takes, even minutes for hand-delivered links

#### Scenario: Owner observes completion but an old tab remains
- GIVEN the owner issued replacements to alice and bob and has not accepted bob under the new kid
- WHEN old announcements disappear
- THEN completion remains pending bob
- AND when both new-kid instances authenticate the owner's observed completion condition is met
- AND an old tab still publishing is a stated limit requiring closure or the page's stop mechanism, not proof obtained from that completion condition


### Requirement: Content delivery and browser persistence limits
A link-delivered content credential SHALL be confined to its URL fragment, imported into a non-extractable HKDF handle after length validation, and removed from the address bar and current session-history entry on page load. The page SHALL NOT claim this erases persistent/global history or browser session files: both tested browsers persist the navigated invite before page script runs. The page SHALL NOT send the secret or usable keys in HTTP requests or error reports, or persist raw secret material in application storage. Guest handles SHALL remain in page memory only. The owner's secret/invite copy for later invitations SHALL live only in a private page-memory closure, not persistent storage. Leave, call-end or replacement SHALL discard obsolete application references, apart from read-only consuming handles allowed above; reload SHALL lose the current credential/owner copy, join nothing and expose `invite_needed`. A new call without a retained external invite SHALL create a new credential, not recover from application storage. If an admission token is delivered in a link, it SHALL go only to intended relay admission, not other requests/reports. Derived opaque protocol data MAY go to the relay. The page SHALL serve Referrer-Policy no-referrer and no third-party scripts.

#### Scenario: Join URL scrubbing is narrower than history erasure
- GIVEN a browser navigates to a dummy credential invite
- WHEN page initialization replaces the current URL and the persistent profile is later inspected
- THEN the address bar and current session-history entry omit the fragment
- AND retained invite/key/token in persistent history is reported as a delivery limit, not a failed erasure promised by this capability

#### Scenario: Network leak positive control
- GIVEN a one-minute fixture join and deliberately leaking fixtures
- WHEN page/mint requests and reports are scanned for raw, base64url and hex secret forms
- THEN the join has no secret leak and the deliberate leaks are detected
- AND token use is limited to relay admission

### Requirement: Live readers advance group order only on authentication
For each protected track/kid/label/epoch, the reader SHALL keep a page-memory mark comprising group start and last authenticated frame index. Authentication SHALL advance that pair; manifest snapshot application SHALL additionally require validation. Re-offering the equal group SHALL continue only at frame indices strictly above its last authenticated index; indices at or below it SHALL NOT reopen. The local mirror of the track SHALL live as long as its mark, and resubscription SHALL reset neither; nor SHALL ending and re-accepting the same epoch. Zero reorder allowance SHALL apply to manifest and catalog tracks: older groups SHALL NOT roll back their mirrored state. A non-authenticating high group/frame SHALL NOT advance the mark. A replay to a fresh reader or never-seen delayed content remains outside this protection.

Media tracks SHALL use a window of remembered authenticated group starts and last frame indices behind the newest authenticated group start. The window is a reader parameter. Its value is **provisionally 120 ms**, to be confirmed or revised by C2's integrated run under real network impairment; until then 120 ms is not a settled requirement. A start strictly more than the window behind SHALL be refused; already authenticated frame indices SHALL never be reopened. The group-start span SHALL be converted using the authenticated manifest timescale, never relay TRACK_INFO. For a media track whose authenticated manifest timescale is null, the reader SHALL use a zero group-start reorder window; it SHALL NOT infer a timescale from relay TRACK_INFO or frame timestamps. Equal-group continuation above the saved authenticated frame index and all retained mark/mirror rules still apply. Zero reorder remains for manifest and catalog. A track SHALL remember at most 128 group starts; evicting the oldest SHALL raise an irreversible floor at or below which every start is refused, so the bound fails closed. Decision evidence: `spikes/complete/logs/i8-shaper.log` (userspace reliable-delivery/jitter model, not a physical-network guarantee): 9000/9000 audio frames delivered at 120 ms versus 7194/9000 at zero; at most seven remembered starts for 20 ms Opus groups. Integration/playback under real network impairment remains C2 validation. The same model against the C1 tracker delivers 8873/9000 at 150 ms and 8821/9000 at 250 ms retransmission delay (`reviews/2026-11-24-c1-code-review.md`), so the window stops helping once retransmission exceeds about 100 ms.

#### Scenario: Replay and failure inside an accepted instance
- GIVEN an accepted instance whose track has authenticated group G2 after G1
- WHEN a relay replays already opened frames with current public timestamps or supplies a bad frame in the accepted track
- THEN already authenticated frame indices are not reopened and the bad frame advances no mark
- AND the instance remains accepted; the reader resubscribes that track on the same consuming generation with its mark and mirror kept, at most 6 times per track per 60 seconds, then exposes `unavailable_retryable`
- AND an older manifest/catalog group cannot roll back mirrored state

#### Scenario: Equal group resumes after resubscription
- GIVEN the catalog or video mirror contains frames through authenticated index F in group G
- WHEN resubscription offers G again starting at an index above F
- THEN only authenticated frames strictly above F continue into the existing mirror
- AND neither the mark nor mirror is reset, so a long-lived catalog group need not wait for another group

### Requirement: Adapter states are surfaced by the page
The adapter SHALL expose `superseded_by_another_instance`, `older_stream_only`, `unavailable_retryable`, `metadata_difference`, `invite_needed` and `close_old_tab` with affected label/track scope where applicable. For one label, playback, supersession, candidate probing and older-stream facts SHALL be reported side by side, never as one value that a later report replaces: budget exhaustion SHALL expose `unavailable_retryable` for candidate probing beside, not instead of, an accepted stream's `ready` or `superseded_by_another_instance`. `superseded_by_another_instance` SHALL hold while the accepted epoch is greater than the device's own publishing epoch, including immediately after a resume. `older_stream_only` SHALL hold exactly when nothing is accepted, no announced candidate is at or above the mark, at least one announced candidate is below it, and the candidate view is complete. Budget exhaustion SHALL be reported even while the last probe is live. The reader SHALL report first acceptance of an instance (including re-acceptance of the same epoch) distinctly from a manifest refresh of the accepted one. Every callback the adapter reports SHALL carry the identity of the one subscription it came from. Starting a manifest subscription returns an opaque subscription handle; starting a track subscription of the accepted session returns a track handle. Acceptance, refresh, a probe's end, a candidate failure, the accepted session's end, track registration, track failure and every frame and mirror update SHALL present that handle, and the reader SHALL refuse (`stale`, ignored or `false`) a handle that is not the live probe, the accepted session, or that track's current subscription. A late event from an earlier attempt of the same epoch SHALL NOT act on its replacement, while same-epoch marks, mirrors and budgets carry across attempts. C2 holds these handles alongside the subscriptions it opens. A handle carries authority only as the exact reference the reader issued; copies, clones and another reader's handles are refused. Malformed, wrong-type or unknown arguments SHALL be refused before any state changes, including field values inside object arguments: an authentication outcome is the primitive boolean `true` and nothing else counts as authenticated. A callback whose handle has no authority, or whose arguments are unknown, SHALL be refused before the reader's clock moves; only a call with authority may advance the clock, and a live probe's own callback at or after its deadline applies the timeout and is then refused. The adapter SHALL apply a frame to its mirror in the same synchronous step as the reader's `deliver` decision, or check the handle is still current at the mirror if work yielded in between. After a `full` refusal or a session reconnect the adapter SHALL call reconcile with the complete active announcement set for the label (an empty set is a valid answer); only a reconciliation in which every active epoch fits makes the candidate view complete. Every element of the reconciled set SHALL be a well-formed `<label>/<opaque>/<epoch>` string; a well-formed path of another label or opaque is ignored, and any other element refuses the whole call with no change. The reader SHALL keep at most 256 epochs of scratch state while reading the set, whatever its length, and an admission, a duplicate or a partial reconciliation does not. It SHALL also expose `waiting_for_new_key`, `removal_pending` and `removal_completion_unknown` for the retention/completion rules. The browser page SHALL surface these adapter states; page wording belongs to `mjolnir-rurh.5` rather than this adapter contract.

#### Scenario: State rather than page copy
- GIVEN the adapter has no credential after reload or observes a metadata difference
- WHEN it reports the outcome
- THEN it exposes `invite_needed` or `metadata_difference` with relevant scope
- AND the page surfaces that state without requiring a particular sentence from the adapter


### Requirement: The page says truthfully what each of the person's own devices is doing
Status: PROPOSED 2026-12-27 (`proposal-2026-12-27-firefox-video-and-states.md` §9.2, §10, §11 and §12; `mjolnir-hqdn.1`, `mjolnir-hqdn.5`, `mjolnir-hqdn.7`, `mjolnir-hqdn.9`, `mjolnir-hqdn.11`; implemented in `clients/call-crypto` source, fifth repair not reviewed, not deployed). Whether camera and microphone start on at Join is the owner's decision (§9.6 item 5); this requirement holds for either answer. The page SHALL keep one record of what the person has switched on (camera, microphone, screen share) and SHALL read it at the moment a device would be requested from the browser, on every path: the first join, a join tried again, a reconnect, a retry of video, and publishing again after another instance took over. A device recorded as off SHALL NOT be requested. A track the browser hands over after its device was switched off, or after Leave, SHALL be stopped at once and SHALL NOT be encoded or published. Before the person joins, the page SHALL say in plain words which devices joining turns on. In a call the page SHALL show for each device, in its status line and on its button, one of: off; on and not started; starting; live; switching off; on and not sending, with the cause. It SHALL say off only while the recorded choice is off, no request to the browser for that device is outstanding and no track of it is held. It SHALL say live only while the choice is on and this device's catalog announces the track. While the choice is on and the device is being requested, or is held and not announced, it SHALL say starting. While the choice is off and a request is outstanding or a track is held it SHALL say switching off. All of these SHALL be derived from the one record, the count of outstanding requests, the count of held tracks and the availability code, and from nothing kept separately in the page. The two counts SHALL be those of the page (the document), not of one call: a request made in a call that was left SHALL count, for a call joined afterwards in the same document, until the browser answers it and any track it brings is stopped. Nothing else SHALL pass from one call to the next in the same document: not the choices, not a failure, not a screen share, not a track. Such a track SHALL be stopped by the call that requested it and SHALL NOT be used by a later one. While a request for a device from an earlier call is unanswered, a later call SHALL NOT request that device again; it SHALL request it once that answer is in, if the device is still on then, and not at all if it was switched off or the call was left meanwhile. Leave SHALL NOT wait for the browser's answer. The page SHALL keep nothing of a call on account of that wait once the call has been left, and nothing of a request that was given up (the device switched off, or the request replaced by a newer one): from that moment, and while the earlier request is still unanswered, what the page holds for its device counts SHALL NOT make the call, its callbacks or its credential reachable. The earlier request itself stays counted until its own answer, and stays the earlier call's. A request the browser never answers SHALL keep the device reading starting (choice on) or switching off (choice off) for as long as it is unanswered, and never off. A screen share's choice SHALL return to off whenever its attempt ends holding nothing (no screen-sharing API, a refusal, nothing to share, a setup that failed, the capture ending, another instance taking over), so that the next press starts a share; a failure of the camera or the microphone SHALL NOT change its choice. Live is a statement about this device's setup and announcement only: it is no evidence that anything was received or played elsewhere (`mjolnir-hqdn.3`). Media that left the browser before a device was switched off may still finish playing elsewhere.

#### Scenario: A failed join leaves the devices on, and says so (PROPOSED 2026-12-27)
- GIVEN the person pressed Join with camera and microphone on and the first connection failed
- WHEN the page offers Reconnect
- THEN each device reads on and not started, never off
- AND pressing Reconnect and nothing else requests both devices once each and publishes them

#### Scenario: A device switched off is not opened by a retry (PROPOSED 2026-12-27)
- GIVEN a join that failed, or is still connecting, and a camera or microphone switched off meanwhile
- WHEN the join is tried again, however often
- THEN that device is never requested from the browser, nothing of it reaches another participant, and it reads off
- AND the device that is still on is requested once and published

#### Scenario: A device that is slow to start reads starting (PROPOSED 2026-12-27)
- GIVEN the browser has handed over the microphone and its capture is not yet running
- WHEN the page shows the microphone's line and button
- THEN both read starting until this device's catalog announces the audio, and live from then on
- AND at no moment in between do they read off

#### Scenario: A grant that arrives after the device was switched off (PROPOSED 2026-12-27)
- GIVEN a request to the browser for a device is outstanding and the person switches that device off
- WHEN the browser answers with a track
- THEN the track is stopped at once and is never encoded or published
- AND the device reads switching off from the press until the answer, and off after it

#### Scenario: Left with a request unanswered, joined again in the same tab, switched off (PROPOSED 2026-12-27, fourth repair)
- GIVEN the person joined, the browser has not answered the request for a device, and the person switched it off and pressed Leave
- WHEN they join again from the returned home view without a reload and switch that device off at once
- THEN its line and button read switching off for as long as the earlier request is unanswered, never off
- AND when the browser answers, a track it brings is stopped at once by the call that requested it, nothing of it is encoded or published, the new call has requested nothing, and the device reads off from that answer on
- AND each of camera, microphone and screen share changes with its own answer only

#### Scenario: Left with a request unanswered, joined again in the same tab, left on (PROPOSED 2026-12-27, fourth repair)
- GIVEN the person joined, the browser has not answered the request for a device, and the person pressed Leave
- WHEN they join again from the returned home view without a reload and press nothing else
- THEN the device reads starting, and the browser is not asked for it a second time while the earlier request is unanswered
- AND when the browser answers, the earlier call's track is stopped unused, the new call requests the device once, and its own track is what is published
- AND at no moment are two requests for one device outstanding from this page across the two calls

#### Scenario: Calls joined and left while an earlier request is unanswered are not kept (PROPOSED 2026-12-27, fifth repair)
- GIVEN the person pressed Share in a call, the browser has not answered, and the person pressed Leave
- WHEN they join and leave further calls in the same document, with or without wanting a device in them
- THEN after each Leave the page's device counts hold no callback of that call, while the earlier request is still unanswered
- AND when the browser answers at last, no callback of a call that was left is called and none of them requests a device

#### Scenario: Switched off and on again while waiting for an earlier request (PROPOSED 2026-12-27, fifth repair)
- GIVEN a call joined while an earlier call's request for a device is unanswered, with that device on
- WHEN the person switches the device off and on several times before the browser answers
- THEN the browser is requested once for that device when the answer comes, and only that request's track is encoded
- AND when the device was off at the end, or the call was left, the browser is not requested at all

#### Scenario: A screen share that fails leaves its button off (PROPOSED 2026-12-27)
- GIVEN a publisher is ready and the person presses the screen-share button
- WHEN the browser has no screen sharing, the share is refused, nothing is found to share, its encoder cannot be set up, or the capture ends
- THEN the screen share's choice is off, its line says why, and nothing of the screen is held
- AND the next press requests a share again

### Requirement: A person's video that this browser failed to decode is tried again without a reload
Status: PROPOSED 2026-12-27 (`proposal-2026-12-27-firefox-video-and-states.md` §13.2; `mjolnir-hqdn.2`; implemented in `clients/call-crypto` source, not reviewed, not deployed). The number of tries, the waits and the two sentences are the owner's to decide.

When the video decoder for one remote person fails in the viewer's browser, the page SHALL build that person's video path again by itself: a bounded number of times, each after a wait, and once more for each press of Reconnect. It SHALL NOT rebuild, interrupt or reconnect anything else for that: the person's audio, the other people, the connection to the relay and the viewer's own devices stay as they are. While a try is ahead the page SHALL say that the video stopped and is being tried again. When the tries are used up it SHALL say that the video cannot be shown and that Reconnect tries again, and SHALL try nothing further by itself. A failure the page does not try again (no rendition this browser can play) SHALL NOT be said to be retried, and SHALL NOT name Reconnect. "Video playing." SHALL return only with newly painted pictures.

#### Scenario: One decoder failure (PROPOSED 2026-12-27)
- GIVEN a viewer who sees and hears another person
- WHEN the viewer's video decoder for that person reports an error once
- THEN the page says that person's video stopped and is being tried again
- AND with nothing pressed, pictures of that person are painted again and the page says "Video playing."
- AND throughout, that person's audio is decoded by the same decoder without a gap of a second, and the connection is the same connection

#### Scenario: The decoder fails every time (PROPOSED 2026-12-27)
- GIVEN a viewer whose video decoder for one person fails again each time it is made
- WHEN three tries in a row have failed
- THEN the page makes no further decoder by itself and says the video cannot be shown and that Reconnect tries again
- AND that person's audio goes on
- AND when the viewer presses Reconnect, one more is made


### Requirement: Producing generation belongs to its process instance
Each new publishing process instance SHALL mint its producing generation with produce(). A live reconnect MAY retain the generation only with its original nonce/claim state intact. A client SHALL NOT restore or reset producing counters under an existing generation. Guest snapshot support is outside this capability.

#### Scenario: New process versus live reconnect
- GIVEN a publisher disconnects from transport
- WHEN the same live process reconnects with intact claims
- THEN it may retain its generation without rekey
- AND a replacement process mints a new generation rather than resuming serialized producing state

### Requirement: Experimental profile and resource limits are explicit
Rust and browser adapters SHALL pin moq `4a6f52248` for the development profile `moq-e2ee-01-wip`. Links SHALL name the profile and clients SHALL refuse unsupported profiles explicitly. A derivation/profile upgrade SHALL be coordinated across clients and revalidate layout, instance selection and bridge wire surface without a relay change. Release checks SHALL include shared vectors in both languages, browser/native relay interop and tamper cases. At the WIP pin, producers reaching 2^36 bytes or 2^24 operations per key SHALL stop and mint a new generation. Consuming exhaustion MAY rebind the same epoch with bounded retry; repeated failure SHALL be visible, never trigger plaintext fallback.

#### Scenario: Unsupported profile or exhausted key
- GIVEN a client has only the pinned development profile
- WHEN an invite names an unsupported profile or a producing key exhausts its budget
- THEN unsupported profiles join no plaintext broadcast
- AND exhaustion advances producing generation instead of resetting the old key's counters

### Requirement: Relay-key acceptance checks content on a test harness
Acceptance SHALL use an in-process harness relay built from the same mjolnir-relay crate with harness-only QUIC keylog. The shipped binary SHALL NOT gain a runtime keylog switch and production SHALL NOT be captured for this test. A plaintext positive control SHALL establish nonempty decrypted/reassembled MoQ data and recover injected media/catalog/name content. A separate passive encrypted two-holder call SHALL reveal no publisher semantic markers or recognizable injected media while both holders play it. A separate token-only run SHALL distinguish its own semantic-name probes from publisher leaks. Captures SHALL test content, including video frames/headers and audio tone correlation, not decoder exit status: Opus can decode ciphertext into noise. Session keys, tokens and pcaps SHALL remain private test artifacts.

#### Scenario: Passive capture versus active probe
- GIVEN plaintext, passive encrypted and token-only captures decrypted with harness session keys
- WHEN reassembled bytes and injected audio/video content are checked
- THEN plaintext recovers recognizable content and passive encrypted traffic does not
- AND token-only semantic probes may appear in transport plaintext without exposing publisher semantic names
- AND successful Opus decoder exit alone counts as neither recovered content nor encryption failure

### Requirement: Publisher video codec is H.264 for this release
Status: PROPOSED 2026-12-06 round 2 (advise 44788aed A1 applied), pending fresh architecture advise (`amendment-2026-12-06-h264-c3.md` §1); not implemented. USER decision: H.264 for all browser call video, including camera, screen share and any new rendition, with no toggle or selector until native codecs broaden. The publisher SHALL pass the codec prefix `avc1` (RFC 6381) to the pinned Hang encoder and SHALL keep Hang's per-candidate capability, quantizer and realtime probes. It SHALL NOT omit the codec, request another family, or fall back to VP9, VP8, AV1 or HEVC. PARENT decision: the adapter SHALL expose `video_codec_unsupported` only on explicit evidence: its own typed capability result (`VideoEncoder.isConfigSupported` false for every Hang `avc1` candidate at the attempted configuration) or a typed exhaustion error from the encoder. It SHALL NOT infer it from missing output, a timer, or console text. Other observable failures SHALL map to `video_api_missing`, `video_permission_denied`, `video_no_device`, `video_disabled` or `video_encoder_error`; otherwise `video_unavailable` with reason `startup_timeout` or `unknown`. The 10-second startup bound SHALL start only once capture is ready, video is enabled and there is demand; SHALL restart only on a new capture, a new encoder config or an explicit retry; and SHALL be cancelled and fenced on mute, replacement or leave. A late valid success in the same attempt SHALL recover; a stale attempt SHALL NOT. Audio and data SHALL be captured and reported independently of video (partial availability), with no combined capture requirement. Acceptance SHALL establish the codec from the emitted catalog video rendition and native-reader decode, never from the requested string.

PROPOSED 2026-12-27, revised three times after three reviews (`proposal-2026-12-27-firefox-video-and-states.md` §2, §8, §9 and §10, `mjolnir-rurh.5.2`; implemented in `clients/call-crypto` source, not deployed, owner decisions of §9.6 pending; the third review asked for the wording corrections marked "third repair" below and left this text PROPOSED). A browser's `VideoEncoder.isConfigSupported` answering true SHALL NOT by itself be taken as proof that an `avc1` candidate encodes. For each of Hang's `avc1` capability probes the page SHALL try a throwaway encoder with that configuration, and SHALL keep three outcomes apart. *Verified*: a chunk came out; the candidate is accepted, except where the Baseline rule below passes it over, and the publisher's encoder is configured in the latency mode the chunk came out under. *Refused*: the browser said no to both latency modes, or an encoder ran and gave nothing in every mode the browser allows, or the browser gave no answer in the time allowed. *No claim*: the test could not be run, ran out of time or was cancelled; the browser's own answer SHALL then be returned as it is and the encoder configured as Hang asked, exactly as without the test. (Third repair: where the browser gave no answer at all there is no answer of its to return and no normalised configuration of its to copy; the candidate is then answered `supported: false` with the configuration that was asked, which is a refusal for this selection and no evidence about the codec. A candidate whose realtime test ran and gave no chunk or an error, and whose quality test could not judge, is likewise refused for this selection and contributes no diagnosis.) A no-claim answer is not a verification and SHALL NOT be logged or reported as one; Hang's own probes still follow it. Where a candidate gives no chunk under `latencyMode: "realtime"`, or the browser refuses realtime for it, the page SHALL try the same candidate under `latencyMode: "quality"` when the browser says it supports that. A candidate that encodes in quality mode only by holding frames until a flush SHALL be passed over only when the Baseline candidate of the same question was measured in the same run and did not hold frames; when that comparison fails or cannot be made, the candidate is accepted. A candidate that gives a chunk under realtime is accepted whether or not that chunk came out only at the flush. The test is three synthetic frames and establishes that the encoder gives output, not that its delay stays low. This changes the sender's encoder tuning only: the codec family, the candidates and their order, the Annex B output and the catalog are as above, and no other codec family is tried.

The rule above for `video_codec_unsupported` is unchanged by this paragraph: the test encode never establishes it. Only the browser's own `supported: false` for every candidate at one size, asked in both latency modes, does. Where for every candidate each latency mode was either refused by the browser or ended in an error reported by the test encoder, and at least one was such an error, the adapter SHALL report `video_encoder_error` (this counts an error from a test encoder, which the 2026-12-06 text did not name; owner decision §9.6 item 4). A flush that completes with no chunk, a test that times out, is cancelled or cannot be run, and a browser answer that does not arrive SHALL establish nothing; the 10-second rule then applies.

A measured latency mode SHALL apply only to the probe it was measured for and to the configurations Hang derives from that probe, and SHALL NOT be changed or removed by any other question, publisher or attempt, whatever its outcome. As implemented a derived configuration is recognised by carrying the probe's own `avc` member object, with the probe's codec string and hardware preference and a size no larger; every other configuration is configured as it was given. This rests on the pinned Hang deriving each configuration as a shallow copy of its probe and SHALL be re-established when the pin moves. A diagnosis SHALL be given only to an attributable attempt: from questions asked while that attempt was the only one alive, all of one size. An attempt during which any question was asked while another attempt was alive SHALL get no diagnosis. Camera and screen share are separate attempts, so a screen share started while the camera's attempt is alive gets none (a known limit, `mjolnir-rurh.5.2.1`). A diagnosis SHALL be applied only to the attempt it was asked for and never over video that is live. The answer returned to the caller SHALL be a copy of the browser's own normalised configuration, made for that caller; a question that is not exactly one of Hang's probes SHALL get the browser's own answer untouched and no test.

One bound (8 seconds as implemented) covers a run of questions: the page's extra tests, the Baseline comparison, and the wait for the browser's own answers to those questions. A run is questions with no pause longer than 1 second between them; a later question starts a new run with a new bound. A browser answer not received by the end of the bound, or within 250 ms when the bound is already spent, SHALL be answered `supported: false` with no evidence, so the caller's wait is bounded too. The bound does not cover Hang's own probes that follow. Exception as implemented (third repair, recorded and not fixed, `mjolnir-hqdn.7`): Hang's quantizer question for a probe that stays in realtime is passed to the browser untouched and its wait is not bounded by the page; for a probe moved to quality mode the wait is bounded as above, and is not ended early when the last publishing attempt ends. When the last publishing attempt ends, every test still running SHALL be stopped, whichever run started it, and SHALL NOT record a mode. Still open (`mjolnir-rurh.5.2.1`): no retry of a test when a hidden tab becomes visible, no release of tests on suspension, no memory of a refusal across runs. Decoding by another browser engine supplements the native-reader decode required above and does not replace it; the native reader has not been run on the quality-mode Baseline stream.

#### Scenario: H.264 available
- GIVEN a browser whose encoder supports an `avc1` candidate
- WHEN the publisher starts camera or screen video
- THEN the emitted catalog's video rendition codec starts with `avc1.`
- AND a native reader decodes the video frames

#### Scenario: H.264 explicitly unsupported is never a silent fallback
- GIVEN `VideoEncoder.isConfigSupported` reports no supported `avc1` candidate
- WHEN the publisher starts video
- THEN no video rendition is published and no other codec family appears in the catalog
- AND the adapter exposes `video_codec_unsupported`

#### Scenario: The browser refuses every H.264 setting (PROPOSED 2026-12-27, third repair: the scenario above, scoped)
- GIVEN a publishing attempt that is the only one alive while its candidates are asked about, all at one size and frame rate
- AND `VideoEncoder.isConfigSupported` answers `supported: false` for every `avc1` candidate Hang asks about, in both latency modes
- WHEN the publisher starts video
- THEN the adapter exposes `video_codec_unsupported`, no video rendition is published and no other codec family appears in the catalog
- AND with any candidate unanswered, any test encoder error, or a second attempt alive while a question was asked, it does not

#### Scenario: Realtime H.264 gives no output but quality mode does (PROPOSED 2026-12-27)
- GIVEN a browser that reports every `avc1` candidate supported and whose encoder errors with no chunk under `latencyMode: "realtime"` (Firefox 161.0.1 on macOS)
- AND an `avc1` candidate that puts out chunks under `latencyMode: "quality"`
- WHEN the publisher starts camera video
- THEN the publisher's encoder is configured with that candidate in quality mode
- AND the emitted catalog's video rendition codec starts with `avc1.` and another browser decodes it (the native-reader decode of the requirement above is still owed for this stream)
- AND no other codec family appears in the catalog

#### Scenario: An encoder that errors is an encoder error, not unsupported (PROPOSED 2026-12-27)
- GIVEN a publishing attempt that is the only one alive while its candidates are asked about, all at one size
- AND for every candidate each latency mode is either refused by the browser or ends in an error reported by the test encoder, at least one of them such an error
- WHEN the publisher starts camera video
- THEN the adapter exposes `video_encoder_error`, never `video_codec_unsupported`

#### Scenario: A test that shows nothing gives no diagnosis (PROPOSED 2026-12-27)
- GIVEN a browser that reports every `avc1` candidate supported
- AND any one of these: for some candidate the test's flush completes with no chunk; the test times out, is cancelled or cannot be run; the browser's answer does not arrive; a question is asked while a second publishing attempt is alive
- WHEN the publisher starts video
- THEN the adapter exposes neither `video_codec_unsupported` nor `video_encoder_error` from the test
- AND `video_unavailable` follows under the 10-second rule if no rendition is published

#### Scenario: A test that could not judge hands the browser's answer back (PROPOSED 2026-12-27)
- GIVEN a candidate whose realtime test could not be run or ran out of time, and for which quality mode gave no chunk either
- WHEN Hang asks about that candidate
- THEN it receives the browser's own answer and normalised configuration, and the encoder is configured as Hang asked
- AND the candidate is logged as not tested, never as verified

#### Scenario: Another publisher cannot change a working encoder's mode (PROPOSED 2026-12-27)
- GIVEN a camera encoder verified and running in quality mode
- WHEN a second publisher asks the same or other questions, and its tests are refused, fail or are cancelled
- THEN every later configuration the first encoder derives from its probe is still configured in quality mode
- AND a configuration that was not derived from a verified probe is configured as it was given

#### Scenario: No output is unavailable, not unsupported
- GIVEN capture is ready, video is enabled and the track has demand
- AND the encoder produces no catalog rendition and no error within 10 seconds
- THEN the adapter exposes `video_unavailable` with reason `startup_timeout`, never `video_codec_unsupported`
- AND a valid success later in the same attempt clears it, while a success from a replaced attempt does not

#### Scenario: Partial availability
- GIVEN camera capture is denied and the microphone works
- THEN the adapter exposes `video_permission_denied` and audio is live
- AND availability is reported per kind

### Requirement: Call page origin and route boundary
Status: PROPOSED 2026-12-06 round 2 (advise 44788aed A2, PARENT), pending fresh advise (`amendment-2026-12-06-h264-c3.md` §2); not implemented. The call page SHALL be served static-only by the existing controller only on the canonical origin named by trusted configuration `MJOLNIR_CALL_ORIGIN`, with no fallback to the API origin; when it is unset no call route SHALL be served. A plug placed before body parsing, vanity hosts, AIE and Auth SHALL select the call host from the configured origin (never forwarded headers) and SHALL halt every request on that host, serving only `GET` or `HEAD` with no query and no upgrade on the raw paths `/call`, `/call/` (the same shell, no redirect) and manifested `/call/assets/<build-id>/<name>`. All other paths, methods, encoded, traversal or backslash variants SHALL be denied. Call paths on other hosts SHALL NOT be served. Call responses SHALL set no cookie, and existing terminal cookies SHALL be unchanged.

#### Scenario: Shell without redirect
- WHEN a client sends `GET` or `HEAD` to `/call` or `/call/` on the configured call origin
- THEN both return the same shell with the shared security headers and no `Location`

#### Scenario: Everything else denied before Auth
- WHEN a client sends `/api/relay/...`, `POST /call`, a WebSocket upgrade, `/call?x=1`, `/call/%2e%2e/x`, `/call//x` or `/call\x` to the call origin
- THEN the response is 404 and the Auth, vanity and AIE plugs are not reached

#### Scenario: Forwarded host does not select the call origin
- WHEN a request to the API host carries `X-Forwarded-Host` equal to the call host
- THEN no call route is served

#### Scenario: Scrub before parse
- WHEN the page loads with any fragment, valid or malformed
- THEN the URL is synchronously replaced with the canonical `/call` before parsing
- AND if the scrub fails, nothing connects
