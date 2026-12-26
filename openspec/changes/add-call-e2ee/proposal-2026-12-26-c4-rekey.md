# Proposal: C4 credential replacement (rekey) and the backfill bound

Date: 2026-12-26. Status: proposed, not accepted. Scope: gate C4 of `add-call-e2ee` (`tasks.md:77`) and the open P1 `mjolnir-rurh.9.2`.

This is the implementation contract for C4. It changes no product code. Paths are relative to the repository root. `clients/call-crypto/` is written `cc/`. The pinned moq JavaScript is written `pin/` and means `js/` of moq at `4a6f522483168ace392718d68b58a402533c897d`.

## 0. Summary

- Most of C4 is not built. What exists is the invite field parser, the join-time announcement filter, the publisher's retire call and the reader's close call. There is no way to give an open session a second credential.
- The churn has a mechanism that code and one log support. Every protected subscription asks for "everything still fresh under a 60 second budget, from the oldest group". On the default wire (moq-lite-06) each missing group key below the first group received costs one FETCH stream, and each refusal answers one key. Group keys are timestamps, so the walk is long and grows with call age. A plain join log shows 372 such fetches, keys 373 down to 0. I have not shown that this walk is the cause of the 23 to 25 second stretches. That needs the measurement in slice S0.
- The design is small. Subscriptions start at the newest group and carry a short named budget. Old-key readers are closed by rule, not left to end. The session core gains one `replace()` call, one retained reader per label at most, and one deadline per old credential that is written once. The probe budget is one object per label shared by both kids.
- No change to the accepted spec or to the pin is required by the recommended design. Four places where a spec sentence or the pin could change are listed as separate decisions in section 6.

## What I read and what I did not

Read in full: `tasks.md`, `design.md`, `specs/call-e2ee/spec.md`, `spikes/complete/i6-finding.md` and the I6 and rekey logs, the spike `bridge.ts`, `page.ts`, `rekey-drive.mjs` and `i6-diagnostic.mjs`, and these product files: `cc/bridge.ts`, `cc/call/session.ts`, `credential.ts`, `invite.ts`, `owner-invites.ts`, `admission.ts`, `lifetime.ts`, `bootstrap.ts`, `owner-token.ts`, `cc/page/call-session.ts`, `ports.ts`, `app.ts`, `copy.ts`.

Read in part: `cc/reader-policy.ts` (the limits, the constructor and the attempt window only).

Not read: `cc/owned-reader.ts`, `cc/manifest.ts`, `cc/call/media-state.ts`, `cc/page/video-player.ts`, every test file, and the `cc/browser/` drivers. Sections 3 to 5 name these files from their role and file name only.

The pinned source is not in this checkout. `cc/node_modules` does not exist here and `~/c2-proof/moq` does not exist. I read the pin from a cargo git checkout whose HEAD equals the pin and whose `js/` tree is clean: `~/.cargo/git/checkouts/moq-71b39088639cef96/4a6f522`. From it I read these parts of `js/net/src`: `track.ts` (the `Delay`, `Range`, `Anchor` and `Subscription` documentation, `appendGroup`, `skipGroups`, `#staleAt`, `#askFills`, `#reopen`, `#askFetch`, `#askMiss`), `fill.ts` (ask, wanted, rejectGroups), `lite/subscriber.ts` (the fill loop and FETCH request), `lite/publisher.ts` (resolve, subscribe, FETCH serving), `lite/version.ts`, `lite/group.ts`, `broadcast.ts` (fetchGroup), `ledger.ts`, `window.ts` (missable), and from `js/hang` and `js/publish` only the track info, the catalog track creation and the group append calls.

Not read in the pin: `resume.ts`, `origin.ts`, `tail.ts`, about nine tenths of `track.ts`, all of `js/watch` and `js/e2ee`, and the whole Rust tree. The Rust relay is the peer that receives a reader's FETCH and decides whether to forward it. Its behaviour here is unknown to me.

I ran no tests, no builds and no browser. The local unit tests need `scripts/pinned-deps.sh` to install first, and I did not run it.

## 1. What exists and what is missing

Each row is one clause of the C4 line (`tasks.md:77`) or of the requirement "Removal retires old publication immediately" (`specs/call-e2ee/spec.md:80-104`).

| Clause | Exists | Missing |
|---|---|---|
| Replacement-credential API | Nothing. The credential is closed over once for the session's life (`cc/page/call-session.ts:100`, kid passed at `:109`). `SessionParams` takes a fixed label and a fixed removed list (`cc/call/session.ts:183-189`). A pasted invite with a different key is refused: `cc/call/admission.ts:70` returns `refresh_wrong_key`, surfaced by `cc/page/app.ts:303-340`. `cc/call/owner-invites.ts:7` says same-session replacement is I1/C4. | The whole API: adopt a greater kid in an open session, validate it, and drive readers and the publisher. |
| Retire-on-announce | The retire primitive: `EncryptBridge.retire()` with a synchronous fence (`cc/bridge.ts:434-461`, contract at `:184-192`), owned by the publisher port (`cc/page/ports.ts:294-337`, retire before start at `:326`). Generation minting exists for supersession only (`cc/call/session.ts:523-547`, `:569-597`). | Starting a new-kid publisher beside the old one and retiring the old one when the new one is announced. Also a conformance gap: the spec says "finish old tracks and close the old broadcast". `retire()` aborts tracks with `Retired` (`cc/bridge.ts:440-453`) and does not finish them. |
| removedLabels encoding | Complete and to the spec bounds: `cc/call/invite.ts:15-17` (4096 characters, 32 entries, label pattern), `:79-96` (canonical unpadded base64url, fatal UTF-8, array, unique, refuse not truncate), parse at `:121-123`, compose at `:150`. `GuestCredential.removedLabels` at `cc/call/credential.ts:57-67`. | The rule "every replacement SHALL include it". The parser treats omitted as empty and does not report whether the field was present. |
| removedLabels delivery and immediate stop-render | A join-time filter only: `cc/call/session.ts:436` skips announcements of removed labels. Owner join passes an empty list (`cc/page/app.ts:171`), guest join passes the invite's list (`:189`). | Delivery to an open session, closing a reader that already exists, flushing its buffered media, and a `removed` peer state. The owner side never sends the list: `cc/call/owner-invites.ts:46` calls `invite(mint)` without it, although `OwnerCall.invite` accepts it (`cc/call/credential.ts:113-115`). |
| Read-only retention ending at new-kid acceptance or 10 minutes | Nothing. One reader per label (`cc/call/session.ts:243`, `:487-498`). The page keys mirrors and remotes by label alone (`cc/page/ports.ts:215`, `:223`), so two kids for one label would collide. | Two readers per label, the per-credential deadline, the non-extension rule, `waiting_for_new_key`, and discard of old handles. |
| No-seal-after-retire instrumentation | The fence exists and is synchronous (`cc/bridge.ts:434-438`). | A counter a test can read. Nothing records a seal call made after retire. |
| Buffered-tail handling | Nothing in the product. The spike measured tails of 14 to 42 frames (`spikes/complete/logs/b-rekey-run1.log`, `b-rekey-run2.log`, `i6-morphie.log`). | A rule for a removed label (flush) and for a rekeyed label (switch). |
| Owner expected-recipient accounting | The owner's set of issued labels (`cc/call/owner-invites.ts:17`). `startOwnerCall(subtle, random, kid = 1)` takes a kid (`cc/call/credential.ts:86-124`) but nothing creates kid 2. | The removal action, the cumulative removed set, kid increment, the per-cycle recipient set, `removal_pending`, the reason `nonpublishing_unobservable`, and `removal_completion_unknown` after reload. |
| `close_old_tab` | Nothing. `cc/page/copy.ts` has no entry for it, nor for `waiting_for_new_key`, `removal_pending` or `removal_completion_unknown`. | The state, its trigger and its copy. |
| Token reconnect and rekey stay distinct | Reconnect is make-before-break and keeps the session (`cc/call/session.ts:387-413`). Refresh with the same key works (`cc/call/admission.ts`). | Proof that a reconnect during retention moves no deadline and resets no counter. |
| N3, shared probe budget | One policy is one kid by construction (`cc/reader-policy.ts:232-233`, scope type at `:8`). The window is a private array per policy (`:249`), checked at `:574-576` against `LIMITS.probesPerWindow` (`:47-49`). | Any sharing. Two policies for one label give 24 probes per minute. |
| Churn and audio convergence, `mjolnir-rurh.9.2` | The I6 timer leak was fixed in the driver. `tasks.md:77` says that is not a product fix. | Everything in section 2 and section 3.1. |
| C4 tests, I1, I3 | None. | All of section 4. |

## 2. The churn bug

### 2.1 What the logs show

L1. `spikes/complete/logs/i6-teardown-diagnostic.log:2` records `Publisher fetch errors seen: 4754`. The driver counts console lines that match `/error|PLAYBACK|published/` (`spikes/complete/i6-diagnostic.mjs:15`). The log keeps the count and not the lines, so it does not say which tracks or keys.

L2. The same log has three `RETIRE_HOT` CPU profiles. The readable names are `gaps`, `now`, `isBefore`, `reset`, `accept` and `set`. The largest entries are minified (`#ve` 3366 hits, `#N` 2085). The log does not say which page each profile came from.

L3. Longest stretch with no rendered frame after retirement, scenario A: 23532 ms (`i6-teardown-diagnostic.log`), 25560 ms (`b-rekey-run3.log`, loaded host), 9501 ms (`i6-morphie.log`, idle host), 5853 ms (`i6-fixed-failure.log`). The two early runs show 156 ms and 201 ms (`b-rekey-run1.log`, `b-rekey-run2.log`).

L4. Scenario B failed to recover once: `recovered:false`, first new-player frame at 20670 ms (`i6-fixed-failure.log`), and "no switch within 20000 ms" in `b-rekey-run3.log`.

L5. `spikes/complete/logs/b-chromium.log:48-434` is a plain join with no rekey. The reader logs `catalog.json group 374` as the first catalog group. The publisher then logs 372 lines of `fetch error: … group=N error=not found`, all for one track, from 373 down to 0, each one less than the last except two keys that are skipped. The audio and video tracks start at keys 466367 and 389275 and show no fetch errors in that log.

L6. A product run shows the same shape. `cc/logs/c3-runtime/2026-12-15-r1-pass/r1-chromium.json` holds four host warnings, `fetch error … group=1078466`, `1078465`, `1078464`, `1078463`. The run `2026-12-15-r1-r3` holds five, keys 619 to 623. These logs keep few console lines, so the counts are a floor.

### 2.2 What the code at the pin shows

C1. Every protected subscription uses one constant, `SUB = { delay: { max: 60 000 ms } }` (`cc/bridge.ts:59`). It is used for the publisher's local plaintext pump (`:319`), the probe manifest (`:722`), every media track (`:1025`) and a manifest restart (`:1149`). The spike uses the same value (`spikes/complete/bridge.ts:23`). Neither passes `ranges`.

C2. With no `ranges`, a subscription asks for `[{}]`: an omitted start is "the oldest group still around", and the budget decides what is still fresh (`pin/net/src/track.ts`, `Range` and `Subscription.ranges` documentation). The same text says `[{ start: { relative: 0n } }]` "starts at the latest group instead", and the `Delay.min` text says a live join "never fetches upstream for more".

C3. A reader with a non-zero budget asks fills for every key run it reads below the newest group received that the cache does not hold and nobody gave up (`pin/net/src/track.ts:3520-3624`). A run is left alone only when its newest key is already stale under the budget (`:3739-3740`). A group is stale once its successor arrived a full budget ago (`:2899-2935`).

C4. On moq-lite-06 each fill is served one group key at a time, newest first, as one FETCH stream per key (`pin/net/src/lite/subscriber.ts:2032-2105`, `:2331-2443`). A refusal that is not `OLD` refuses only the keys asked, which is one key (`:2439`, and `pin/net/src/fill.ts:621-629`). So a refused run of N keys costs N FETCH round trips in descending key order.

C5. The serving side logs one `console.warn("fetch error: …")` per failed FETCH (`pin/net/src/lite/publisher.ts:1254-1258`). That is the line L1 counts and L5 and L6 show.

C6. moq-lite-06 has no skip message, no ranges on the wire and no group end (`pin/net/src/lite/version.ts`; the GROUP header carries a previous start only on lite-07, `pin/net/src/lite/group.ts`). The default wire is lite-06 (`spikes/complete/finding.md:15`, `c2-finding.md:477`) and the relay build refused lite-07 (`c2-finding.md:496`).

C7. Group keys are timestamps. The catalog track is in milliseconds (`pin/publish/src/broadcast.ts:510-517`). Hang media is in microseconds and appends each group at its timestamp (`pin/hang/src/container/legacy.ts:175`, `:234`; `pin/hang/src/container/track.ts:22-35`). The product manifest is keyed by `Date.now()` in milliseconds (`cc/bridge.ts:413-417`).

C8. Hang's own tracks declare the space between groups: `appendGroup` skips every start below the new group (`pin/net/src/track.ts:2124-2148`). The protected tracks do not. Both bridges copy a group with `createGroup(g.start)` (`cc/bridge.ts:363`, `:987`; spike `bridge.ts:99`, `:157`), and "a gap between created groups says nothing" (`pin/net/src/track.ts:2169-2171`).

C9. Hang media declares a 30 second `maxAge` (`pin/hang/src/container/track.ts:22`), and the catalog track takes the same value (`pin/publish/src/broadcast.ts:513`). The `Delay` text says the budget never reaches past the publisher's `maxAge`, and that a media consumer "waits a missing group for `Delay.max`".

C10. The spike reader never closes a subscription. `decryptBridge` has no close path, and `switchKey()` starts a second bridge beside the first (`spikes/complete/page.ts`). The product reader does close: `DecryptBridge.close()` (`cc/bridge.ts:1197-1219`), and a manifest transport error ends the session (`:859-875`, `:1172-1188`).

### 2.3 The finding, with its confidence

**Established (code and log agree): the join walk.** A protected subscription that starts on a track whose first received key is K asks for the keys below K, one failed FETCH per key, newest first. L5 is this walk on the catalog track, 373 to 0. L6 shows it in the product build on a large key. Confidence: high that this loop exists and that the product has it. It is not caused by retirement. Any new subscription pays it.

**Inferred, not measured: why rekey makes it worse.** A new generation is a new broadcast whose protected tracks copy the same plaintext groups, so its first keys continue from the call's clock. A reader that starts on it has a walk as long as the call is old, in key units. On the catalog that is one key per millisecond. The walk ends only when the run goes stale, which C3 and C9 put at up to 30 seconds after the first group arrived. That is consistent with 4754 fetches in one run and with stretches of 23 to 25 seconds. Confidence: medium. Nothing I have ties the 4754 fetches to a track or to the stretch.

**Not established.** Each line names the measurement that would settle it. All of them are in slice S0 (section 5).

| # | Hypothesis | What settles it |
|---|---|---|
| H1 | The 4754 fetches in I6 are the join walk of the new generation's subscriptions, mostly on the catalog track. | Keep the full `fetch error` lines. Tally by track and key, and compare each track's first received key with the highest key fetched. |
| H2 | The no-frame stretch is the reader waiting on missing groups up to min(budget, `maxAge`), not CPU starvation. | Record per track the time of each delivered group and each fill refusal. Repeat with the budget at 0, 1 s and 60 s. If the stretch follows the budget, H2 holds. |
| H3 | The stretch is CPU starvation of the new media by the FETCH storm on one thread and one session. | Count FETCH streams per second and main-thread long tasks on both pages over the stretch. Repeat with the walk removed (start at the newest group). If the stretch goes with the walk at an unchanged budget, H3 holds. |
| H4 | The spike never closing old subscriptions is needed for the storm. The product's close paths remove that part. | Run scenario A on the product bridge and count fetches whose broadcast is the retired generation, before and after the reader's session-end event. |
| H5 | The relay forwards every such FETCH to the publisher page and adds none of its own. | Count FETCH streams at the reader, at the relay if it exposes a counter, and at the publisher. I did not read the relay. |
| H6 | Aborting tracks on retire (product) leaves readers owing different keys than finishing them (spike). | Unit run at lite-06 over the pinned in-memory transport: retire by abort and by finish, and count the reader's fills after each. |
| H7 | A new generation re-seals up to 30 seconds of cached plaintext, because the publisher's local pump also starts at the oldest group (`cc/bridge.ts:319`). | Count groups sealed by a new generation in its first second, against the count of plaintext groups produced in that second. |
| H8 | The media tracks walk too, queued behind the catalog by priority, so L5 shows one track only because the run ended. | In the S0 unit run, tally fills by track over 60 seconds at a late join. |

The audio and catalog convergence failure in L4 has no supported cause. H1 and H2 would both explain a catalog that arrives late. Neither is shown.

## 3. The design

The rules are numbered so a builder and a reviewer can point at them. "Kid K" means a credential with that kid. "Adopt" means `replace()` returned `adopted`.

### 3.1 Bounding subscriptions (the product fix for `mjolnir-rurh.9.2`)

R1. **Every bridge subscription starts at the newest group.** `SUB` in `cc/bridge.ts:59` is replaced by a function of the track class. All classes pass `ranges: [{ start: { relative: 0n } }]`. This is the pin's own "live join". It removes the walk below the first group at a join, at a probe, at a manifest restart and at a new generation. The publisher's local pump takes the same range, so a new generation starts at the newest plaintext group and re-seals no history.

R2. **The budget is a named constant per class, and finite.**

| Class | `delay.max` | Reason |
|---|---|---|
| Probe manifest and accepted manifest | 0 | Each manifest group is a whole listing (N1). An older one is worthless. |
| Protected media and catalog tracks | `BRIDGE_LIMITS.reorderBudgetMs`, capped by the authenticated manifest's `maxAgeMs` | Lets a group that arrives after its successor still deliver. |
| Publisher's local plaintext pump | `BRIDGE_LIMITS.reorderBudgetMs` | Same producer, same page. |

The first value of `reorderBudgetMs` is chosen in S0 from 0, 250, 1000 and 2000 ms, and the run that chose it is recorded. It is a budget for reordering. It is not a latency promise and is not stated as one anywhere.

R3. **The publisher declares what it will not produce.** This rule is conditional. It is built only if S0 shows fills for keys between two received groups (H8, or the loss injection in U4). The encrypt pump keeps a high-water key per protected track. Before `createGroup(key)` with `key` above the high-water key it calls `skipGroups(highWater + 1, key)`. A plaintext group that arrives below the high-water key is dropped and counted, because the pin refuses a group at a skipped key. On lite-06 the skip travels as a drop, which settles a reader without a FETCH.

R4. **Retired reads are closed, not left to end.** An old-kid reader is closed by the first of: its label is removed (R12), the label's new-kid reader accepts an instance (R15), its credential's deadline passes (R17), or the page leaves. `DecryptBridge.close()` already cancels the probe and the session before it awaits anything (`cc/bridge.ts:1197-1219`). C4 adds the callers. A session that ends because its manifest ended or failed releases its epoch's mirrors and route when the bridge belongs to a retained kid, since nothing can re-accept there.

R5. **A counted guard.** `DecryptBridge` exposes read-only counters: subscriptions open, subscriptions closed, and groups reported ended by the transport. `EncryptBridge` exposes `sealed` and `sealedAfterRetire`. Tests bound the counts. The page does not render them.

R1 and R2 use only the pin's public subscription options. R3 uses the pin's public `skipGroups`. None of them changes the pin or the spec.

### 3.2 The replacement call

R6. The session core gains one method.

```ts
type Replacement = Readonly<{ kid: number; removedLabels: readonly string[] }>;
type ReplaceResult = "adopted" | "stale_kid" | "not_cumulative" | "removes_self";
replace(next: Replacement): ReplaceResult;
```

The core stays free of key material. The page adapter holds one credential object per kid and the ports take a kid: `ports.reader(label, kid, …)` and `ports.publisher(kid, …)`.

R7. `replace` refuses, with no state change, a kid that is not greater than the session's kid (`stale_kid`), a list that is not a superset of the session's current removed set (`not_cumulative`), and a list that names the session's own label (`removes_self`). A legitimate replacement always passes the superset test, because the list is cumulative since CreateCredential. A reader that missed a replacement still stops every label removed since then, because it applies the whole list and not a difference.

R8. The page decides what a pasted invite is, before the core is called:

| Pasted invite, against the open session | Action |
|---|---|
| Same kid, same secret | Token refresh, as today. No replacement. |
| Same kid, different secret | Refused, `refresh_wrong_key`, as today. |
| Lower kid | Refused, `replacement_stale`. |
| Greater kid, `removedLabels` field absent | Refused, `replacement_missing_removed`. |
| Greater kid, field present, different owner, room, label or relay root | Refused, as a different call. |
| Greater kid, field present, token valid | Admit the token, then `replace()`. |

`parseInvite` reports whether the field was present. An initial join still treats absence as empty.

R9. A token reconnect is not a replacement. `reconnect` (`cc/call/session.ts:387-413`) keeps every reader, every deadline, every probe budget and every counter. A new process mints a new generation as today.

### 3.3 The publisher

R10. On adoption the session starts a kid-K' publisher, which mints and announces a new generation. When the port reports it announced, the session calls the old publisher's `retire()` in the same task. It does not wait for any reader. The old credential is never used to seal after that call returns, and `sealedAfterRetire` stays 0.

R11. `retire()` follows the spec's order: fence, abort groups still open (their remaining frames will never be sealed), **finish** each track and the manifest, close the broadcast, withdraw the route. Withdraw alone is never used as retirement. If the pin refuses to finish a track that holds an aborted group, the builder records that and the choice returns to the owner as a spec deviation (section 6, decision 8).

R11a. If the new generation cannot announce, the old publisher is retired anyway when the port's start attempt fails. The page then shows the existing publish-failure state and keeps retrying under the new kid. This is decision 3.

### 3.4 Readers, removal and retention

R12. **Removed labels stop in the adopting task.** For each label newly in the removed set the session, before `replace` returns: tells the page port to stop rendering (detach the sink, close the player so its decoded and queued media are dropped), closes every reader for that label, deletes the label's probe budget, and reports peer state `removed`. Later announcements of the label are ignored by the same test as today (`cc/call/session.ts:436`), now against the session's mutable set. A removed label that keeps publishing under the old key is never read again.

R13. **At most two readers per label.** A label has one current reader (the session's kid) and at most one retained reader (an older kid, read-only). Mirror paths and the page's remote map are keyed by label and kid, `mirror/<label>/<kid>`, so the two never collide.

R14. On adoption of K', for each label not removed:
- If its current reader has an accepted instance, that reader becomes the retained reader, and any older retained reader is closed.
- If its current reader has no accepted instance, it is closed, and an existing retained reader stays as it is.
- A new current reader is started under K'.

The page keeps rendering from the retained reader.

R15. **Acceptance ends retention.** When a label's current reader reports first acceptance of an instance (the C1 `accepted` result), the session switches the label's rendering to the current reader's mirror and closes the retained reader in the same task. The page hides the old element when the new player presents its first frame or the old buffer runs dry, whichever is first. No timer is involved.

R16. **One deadline per old credential, written once.** The session keeps `Map<oldKid, deadlineMs>`. When K is replaced, `deadline(K) = now + 600 000` is written only if K has no entry. `now` is the session clock's monotonic elapsed page time. A later replacement gives the credential it replaces its own deadline and does not touch any other entry. A retained reader carries the deadline of its own kid.

R17. **Expiry.** At `deadline(K)` every retained reader of kid K is closed. A label left with no accepted instance reports `waiting_for_new_key`. The deadline is checked by one timer per old kid and again on every reader event for the label, so a throttled timer cannot keep an old key rendering past the first task that runs after the deadline. The timers belong to the session's `Lifetime`, so `leave()` clears them.

R18. **Old handles.** When no reader and no publisher of kid K remain, the session tells the page port `credentialUnused(K)`, once. The page drops that kid's credential objects. Leave and reload drop all of them.

R19. A consequence, stated so it is not a surprise. A participant who adopts K2 only after this page has adopted K3 is not read at K2, since this page holds no K2 reader. The page shows their old K1 media until `deadline(K1)` and then `waiting_for_new_key`, until they adopt K3. The owner issues K3 to every remaining recipient, so this resolves when the link arrives.

R20. The spec's stated limit holds and is not hidden. During retention a removed member with the relay's help can forge old-key media for a retained label. The page keeps the retained label's tile marked as "old key" while the retained reader is the one rendering.

### 3.5 The probe budget (N3)

R21. The 12-per-minute window becomes an object, `ProbeBudget`, with the same arithmetic as today's private array (`cc/reader-policy.ts:249`, `:574-576`). `InstancePolicy` takes an optional third constructor argument. Without it a policy creates its own budget, so every accepted C1 test runs unchanged. The session core holds one budget per label and gives it to every policy of that label, whatever the kid. The budget lives as long as the label is in the session, across replacements and reconnects, and is deleted on removal. The spec sentence "12 attempts per label per rolling 60 seconds" stays true as written.

N1 and N2 are C2's rules. They apply to both readers of a label with no change, because each reader is a whole `DecryptBridge`.

### 3.6 The owner

R22. `OwnerCall` gains `next()`: a new owner call with kid + 1 and a fresh secret. `OwnerRemovals` is a new transport-free module. It holds the cumulative removed list, the current cycle's kid, and the cycle's recipient set.

R23. `remove(label)`: add the label to the removed list (the 33rd label is refused, since the field holds 32), make kid + 1, set recipients to the issued labels minus the removed ones minus the owner, compose one replacement invite per recipient with a new token, the new secret, the new kid and the whole removed list, and call `replace()` on the owner's own session. The owner hands the links out as today.

R24. A recipient is `done` when the owner's session accepts an instance of that label under the cycle's kid. Until then the call reports `removal_pending` with the missing labels. A recipient for whom the owner never accepted any instance, under any kid, carries the reason `nonpublishing_unobservable`. Absent old announcements never count as completion. A second removal starts a new cycle. Its recipients are computed afresh, and the earlier cycle's pending labels stay pending under the new kid.

R25. The recipient set lives in page memory only, like the rest of the owner's custody (design D3). After a reload the owner page reports `removal_completion_unknown` and stays there until the owner starts a new cycle. It never reports an empty set as success.

### 3.7 Rejoin and the old tab

R26. A page that joins from an invite whose `removedLabels` field is present is a rejoin. While it sees an announcement for its own label under another credential's opaque segment, it reports `close_old_tab`. The state clears when that announcement is withdrawn.

R27. A same-origin stop signal, if the owner chooses it (decision 4). A page that adopts or joins with kid K posts `{ kid: K }` on a `BroadcastChannel` named from the call's owner, room and label. A page of the same call and label with a lower kid retires its publisher and leaves. The message carries no secret and no token. `close_old_tab` is still reported while an old announcement remains, because the old tab may be in another browser.

### 3.8 Teardown

R28. `leave()` runs in two steps. First, in one task and with no await: fence every publisher, close every reader's subscriptions, stop every player, clear every timer. Second: await the settles of tasks that have already been cancelled, then close the connection. No await in the second step waits on the network. The page's `pagehide` path runs the first step and closes the connection.

R29. After `leave()` resolves, the counters of R5 show no open subscription, the session holds no timer, and no task is pending.

## 4. Acceptance tests

Unit tests run under `cc/scripts/test.sh` with the pinned in-memory transport. Browser runs use the built page against a local relay. No test asserts a duration against a threshold. Where a duration is named it is recorded in the evidence log and nothing else.

### 4.1 Unit tests

**Backfill, in a new file `cc/c4-backfill.pinned.test.ts`, at lite-06, with a counter of FETCH streams on the serving side.**

| # | Run | Passes when |
|---|---|---|
| U1 | A publisher has produced for a while, so a millisecond track's first key is 5000 and a microsecond track's is far higher. A reader bridge joins. | FETCH streams opened: 0. The count at the commit before the change is recorded first. This is the test that would have caught L5. |
| U2 | A second generation starts on a publisher that has cached plaintext. A reader subscribes to it. | The new generation's first sealed group on each track is the newest plaintext group, the sealed count in the first turn is at most one group per track, and FETCH streams opened: 0. |
| U3 | The old generation is retired while a reader holds its subscriptions. | After the reader's session-end event, FETCH streams opened for the retired broadcast: 0. `sealedAfterRetire` is 0. Each track ended by finish. |
| U4 | One group is dropped mid-stream on a microsecond track. | The next group is delivered. FETCH streams opened is at most the fixed count recorded by S0. If that count is above the number of dropped groups, R3 is built and this test then requires the smaller count. |
| U5 | A reader is closed while a fill is unanswered by a publisher that never replies. | `close()` resolves. Open subscriptions: 0. Timers: 0. |
| U6 | Two readers of one label under two kids. | Mirror paths differ. Closing the retained one leaves the other's mirror delivering. |
| U7 | A retired publisher. | Every seal call after `retire()` returns is counted in `sealedAfterRetire`, which is 0. A mutant that seals once after retire makes the test fail. |

**Probe budget, in `cc/reader-policy.test.ts` and `reader-policy.random.test.ts`.**

| # | Run | Passes when |
|---|---|---|
| U8 | The whole existing C1 suite, unchanged. | Green with no edit to an existing case. |
| U9 | Two policies of one label share a budget, under random announce and timeout sequences. | In every rolling 60 seconds the probes issued by both together are at most 12. |
| U10 | The budget is exhausted by the old-kid policy. | The new-kid policy reports `unavailable_retryable` beside its other facts, and issues a probe when the window frees a slot. |

**Session core, in a new file `cc/call/replace.test.ts`, with fake ports and a fake clock.**

| # | Run | Passes when |
|---|---|---|
| U11 | `replace` with an equal kid, a lower kid, a list that drops a removed label, and a list naming the own label. | Each is refused with its result and no port call is made. |
| U12 | Adopt K2 removing carol while carol's reader is rendering and her old broadcast continues. | Before `replace` returns: stop-render was called before reader close, carol is `removed`, and a later carol announcement starts nothing. |
| U13 | Two removals. A reader misses the first replacement and adopts the second, which lists both labels. | Both labels are stopped. |
| U14 | Adopt K2 at 0. No K2 instance ever appears for bob (hidden, or bob left). | At 599 999 ms bob's retained reader is open. At 600 000 ms it is closed, bob is `waiting_for_new_key`, and `credentialUnused(1)` was called once. |
| U15 | Adopt K2 at 0 and K3 at 300 s, with bob still accepted only under K1. | Bob's K1 reader closes at 600 s and not at 900 s. The K2 deadline is 900 s. |
| U16 | Alice and bob rekey at different times after K2 is adopted. | Alice's retained reader closes at her K2 acceptance. Bob's stays until his own, or the deadline. |
| U17 | Random sequences of replace, announce, accept, withdraw and reconnect. | No label ever has more than two readers, and no deadline entry is ever rewritten. |
| U18 | A reconnect and a same-key token refresh during retention. | Deadlines, probe budgets and reader objects are the same objects before and after. |
| U19 | Adoption with a publishing session. | The new publisher's announce precedes the old publisher's retire. Retire is called once. |
| U20 | Adoption when the new publisher's start fails. | The old publisher is retired, per decision 3. |
| U21 | `leave()` during retention. | Timer count is 0 and every reader is closed before the first await. |
| U22 | A retained label receives a frame sealed with the old key after adoption. | It is delivered and the label is marked as rendering from the old key. This records the forgery exposure the spec states. It is not prevented. |

**Invite and owner, in `cc/call/call.test.ts` and a new `cc/call/owner-removals.test.ts`.**

| # | Run | Passes when |
|---|---|---|
| U23 | Parse with the field absent, present and empty, and present with entries. | Presence is reported. The existing bound cases are unchanged. |
| U24 | `remove` twice. | The kid rises by one each time, the list is cumulative, and the recipients are the issued labels minus the removed ones. |
| U25 | The 33rd removal. | Refused. Nothing changes. |
| U26 | A recipient that never published. Old announcements all gone. | The recipient stays `removal_pending` with `nonpublishing_unobservable`. Completion is not reported. |
| U27 | Both recipients accepted under the new kid. | The completion condition is met. |
| U28 | An owner module built with no memory of a cycle, as after reload. | `removal_completion_unknown`. |

**Page, in `cc/page/ports.test.ts` and `cc/page/video-player.pinned.test.ts`.**

| # | Run | Passes when |
|---|---|---|
| U29 | Each row of the table in R8. | The listed action and no other. |
| U30 | Stop-render on a removed label. | The sink is detached and the player closed before the bridge is closed. |
| U31 | A rejoin with an old own-label announcement present, then withdrawn. | `close_old_tab` is reported, then cleared. |
| U32 | The stop signal, if chosen. | A lower-kid page of the same call and label retires and leaves. A page of another label does nothing. |

### 4.2 Browser runs

Each run writes its console lines whole, including every `fetch error` line, to an evidence log.

| # | Run | Passes when | Recorded only |
|---|---|---|---|
| B1 (I1) | Chromium. Owner, alice and bob in a call. The owner removes bob and the replacement is pasted into alice's open page. | Alice and the owner each render the other from the new kid: at least 15 video frames and at least one audio group decoded after the switch, and a catalog received under the new kid. No frame for bob's tile is presented after the `removed` event on either page. On both publishers `sealedAfterRetire` is 0. Bob's page decodes no frame sealed after the retire calls returned. `fetch error` lines after adoption: 0. | Longest stretch with no frame per tile, time to first new-kid frame, tail frames on the rekeyed tiles. |
| B2 | B1 repeated five times with the CPU throttled four times through the browser's own throttle. | Every pass condition of B1, in all five runs, and the driver exits 0 with no watchdog. | The same durations, per run. |
| B3 | B1 on an idle host, once. | Every pass condition of B1. | The same durations, set beside `b-rekey-run1.log`, `b-rekey-run2.log` and `i6-morphie.log`. |
| B4 | Pages are closed during retention, under the throttle. | `browser.close()` returns and the driver exits 0 with no watchdog. | Time for close to return. |
| B5 | Alice is never given the replacement. The owner has adopted. One run of 11 minutes. | After 10 minutes the owner's tile for alice reads the `waiting_for_new_key` text and presents no further frame. Alice loses the owner's media from the owner's retire onward. | The time the tile changed. |
| B6 | Alice opens her replacement link in a new tab with the old tab open. | The new tab shows the `close_old_tab` text until the old tab is closed. With the stop signal chosen, the old tab's `sealed` counter stops rising after the new tab joins. | None. |
| B7 | The owner reloads during a pending cycle. | The page shows the `removal_completion_unknown` text. | None. |
| B8 (I3) | B1 with Firefox as alice. | The pass conditions of B1. | The same durations. |

`mjolnir-rurh.9.2` closes when U1 to U5 are green, B1 and B3 pass, and B2 passes five runs of five. A clean teardown alone (B4) does not close it.

## 5. Build slices

Two builders, A and B. No file appears in two slices. Slices on one row of the order table can run at once.

| Slice | Builder | Files owned | Depends on | Done when |
|---|---|---|---|---|
| S0. Measure | A | New `cc/c4-backfill.pinned.test.ts`. New `cc/browser/c4-churn.mjs`. New logs under `openspec/changes/add-call-e2ee/spikes/complete/logs/c4-s0-*.log`. | Nothing | U1 to U4 exist and their counts at the current commit are recorded. H1 to H8 each have a recorded answer or a stated reason they could not be answered. A value for `reorderBudgetMs` is proposed with the run that supports it. No product file changed. |
| S1. Bridge | A | `cc/bridge.ts`, `cc/bridge.pinned.test.ts`, `cc/owned-reader.ts`, `cc/owned-reader.pinned.test.ts`, `cc/c4-backfill.pinned.test.ts`. | S0 | R1, R2, R4, R5 and R11 built. R3 built if S0 called for it. U1 to U7 green. Every existing pinned bridge test green. |
| S2. Probe budget | B | `cc/reader-policy.ts`, `cc/reader-policy.test.ts`, `cc/reader-policy.random.test.ts`. | Nothing | R21 built. U8 to U10 green. |
| S3. Session core | B | `cc/call/session.ts`, `cc/call/session.test.ts`, new `cc/call/replace.test.ts`, `cc/call/invite.ts`, `cc/call/admission.ts`, `cc/call/call.test.ts`, `cc/call/media-state.ts`. | S2, for the budget type | R6, R7, R9, R10, R11a, R12 to R19 and R28 built against fake ports. U11 to U23 green. |
| S4. Owner | A | `cc/call/credential.ts`, `cc/call/owner-invites.ts`, new `cc/call/owner-removals.ts`, new `cc/call/owner-removals.test.ts`. | The `replace` signature in R6 | R22 to R25 built. U24 to U28 green. |
| S5. Page | B | `cc/page/call-session.ts`, `cc/page/ports.ts`, `cc/page/ports.test.ts`, `cc/page/app.ts`, `cc/page/copy.ts`, `cc/page/video-player.ts`, `cc/page/video-player.pinned.test.ts`, `cc/page/style.css`, `cc/page/index.html`. | S1, S3, S4 | R8, R13 (paths), R18, R20, R26, R27 if chosen, and the page half of R12, R15 and R28 built. U29 to U32 green. The page build and its closure checks pass. |
| S6. Browser acceptance | A | New `cc/browser/c4-accept.mjs` and `c4-accept.sh`. Evidence logs. | S5 for the runs. The driver can be written during S5. | B1 to B8 run and recorded. I1 and I3 marked from B1 and B8. |

Order:

| Step | Builder A | Builder B |
|---|---|---|
| 1 | S0 | S2 |
| 2 | S1 | S3 |
| 3 | S4, then the S6 driver | S5 |
| 4 | S6 runs | Fixes from S6 |

`cc/reader-policy.ts` is an accepted C1 file. S2 reopens it for one additive constructor argument. Its review should confirm that no existing case changed.

## 6. Decisions for the owner

Each has my recommendation and what happens under the alternative.

1. **N3: share the probe budget, or change the sentence.** Recommend sharing (R21). The spec stays as written and a label costs the relay 12 probes a minute at most. Under the alternative the spec sentence becomes "per credential and label", a label can draw 24 probes a minute during retention, S2 is not needed, and the accepted spec changes.

2. **Start subscriptions at the newest group with a short budget, in place of the blanket 60 seconds.** Recommend it (R1, R2). A late joiner then gets no history: it sees a participant from the next group on. Under the alternative the 60 second budget stays, the join walk stays, and the only bound is closing old readers. I do not expect that to close `mjolnir-rurh.9.2`, because L5 shows the walk with no rekey at all.

3. **When the new generation cannot announce: stop the old key anyway, or keep talking.** Recommend stopping (R11a). The participant goes silent to everyone until the relay accepts the new generation. Under the alternative they stay audible under a key the removed member holds, for as long as the relay is unreachable for the new generation.

4. **The old tab: an instruction only, or a stop signal as well.** Recommend building the same-origin stop signal (R27) and keeping `close_old_tab`. The signal closes the leak for the common case of a second tab in one browser. Under the alternative an old tab keeps sealing under the old key until the person closes it or the token expires, and the page can only ask.

5. **A replacement that names the reader as removed.** Recommend refusing it (R7, `removes_self`). Under the alternative the page adopts it and leaves the call, which gives a person a key for a call they were removed from and then ejects them. Either way it is an owner mistake.

6. **A second replacement during retention: one retained reader per label, or one per old kid.** Recommend one (R13, R14). The cost is R19: a participant one step behind is not read at the middle kid. Under the alternative a label can hold three or more readers, the probe budget is split further, and the page must render the newest accepted of several.

7. **The removed member's relay token.** Recommend accepting it for C4. A removed member keeps a valid token until `exp`. They can keep publishing old-key media that no adopted page renders, and can still fetch ciphertext they cannot open. This matches the recorded decision that calls end at token `exp`. Under the alternative the relay needs per-token revocation, which is new relay work outside this change.

8. **Finish or abort on retire.** The spec says finish. The product aborts. Recommend following the spec (R11). If the pin refuses to finish a track that holds an aborted group, the choice is between changing the spec sentence to allow abort and waiting for those groups, which would delay retirement. I recommend changing the sentence in that case, since stopping the old key at once matters more than a clean end.

9. **The pin and the wire.** Recommend staying on the pin and on moq-lite-06. Nothing in the recommended design needs more. Under the alternative, moving the relay and the client to lite-07 would give skips and ranges on the wire and would likely remove the per-key FETCH loop at its source. That is a separate change: the current relay build refuses lite-07, and every accepted gate would need its wire runs again.

10. **What closes `mjolnir-rurh.9.2`.** Recommend the rule at the end of section 4: the counted unit tests green, plus the idle run and five throttled runs passing on counts. Under the alternative of closing it on B1 alone, a loaded host can still hide the failure, as it did between `b-rekey-run2.log` and `b-rekey-run3.log`.

11. **The 10 minute browser run (B5).** Recommend running it once for I1 and relying on U14 and U15 after that. Under the alternative of running it in every acceptance pass, each pass takes eleven minutes longer.

## 7. What this proposal does not establish

- That the join walk causes the long stretches. It is the supported candidate. H1 to H3 decide it.
- The cause of the audio and catalog convergence failure.
- Why the media tracks show no walk in `b-chromium.log`.
- Anything about the relay's part, since I did not read it.
- That the pin lets a track finish after one of its groups was aborted, and that `skipGroups` on a protected track reaches a lite-06 reader as a drop through the relay.
- That the live-join range behaves on the publisher's local pump as its documentation says.
- The page's player internals, since I did not read `cc/page/video-player.ts`.
- Any latency. This proposal states none.
