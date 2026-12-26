# C4 rekey: implementation contract, round 2

**Status: PROPOSED.** Design only. No product code, no test and no tracker entry was changed for this round, and this round ran no tests. Every count quoted below comes from the S0 finding or from the review, and says which.

Round 1 is [`proposal-2026-12-26-c4-rekey.md`](proposal-2026-12-26-c4-rekey.md) (`c39803ba`). It stays as history. Where the two differ, this document is current.

Inputs:

- the review that sent round 1 back, [`reviews/2026-12-26-c4-rekey-architecture-advise.md`](reviews/2026-12-26-c4-rekey-architecture-advise.md) (`bc58aac1`): one P0, thirteen P1, one P2;
- the S0 measurement, [`spikes/complete/c4-s0-backfill-finding.md`](spikes/complete/c4-s0-backfill-finding.md) (`746d1853`);
- the accepted spec delta [`specs/call-e2ee/spec.md`](specs/call-e2ee/spec.md) (written `S<line>`), `design.md`, and the C4, I1 and I3 lines of `tasks.md`;
- the product source under `clients/call-crypto/` (written `cc/`) and the moq pin `4a6f522483168ace392718d68b58a402533c897d`, JavaScript and Rust.

Words used the same way throughout:

- **Generation.** One `EncryptBridge`: one protected broadcast under one kid at one opaque path segment.
- **Adoption.** The commit step of section 1.3. Nothing before it is adoption.
- **Fence.** The point after which no seal under a key is admitted.
- **Hop.** Reader to relay is the reader hop. Relay to publisher is the upstream hop.
- **Budget.** The transport `delay.max` of a subscription. It is not the authenticated ordering window.

No latency bound is stated anywhere in this document. Where a number of milliseconds appears it is either an accepted spec value or a rule for cancelling local work.

---

## 1. The P0: one adoption boundary

Round 1 reported `adopted` and then started the new publisher, retiring the old one when the new one announced. A start that never finished left the old key sealing the microphone without limit. Round 2 removes that path by moving the fence into adoption itself.

### 1.1 Rule

**The old key stops sealing in the same task that adopts the replacement. The new generation starts afterwards and never holds the fence open.**

### 1.2 Stage (asynchronous, changes nothing)

`CallSession.stage(text)` parses and validates the whole handoff and imports the new key. It may await. Until commit, the token, the credential map, the readers and the publisher are untouched, so a refusal or a hang here leaves the call exactly as it was. The old key keeps sealing, which is correct: no replacement has been adopted.

Stage refuses with one named reason and no partial effect: `wrong_call`, `wrong_label`, `stale_kid`, `kid_overflow`, `list_missing`, `list_invalid`, `not_cumulative`, `removes_self`, `same_secret`, `token_invalid`, `token_expired`. Details are in section 4.2.

Stage returns a `Staged` value carrying a serial number. A later `stage` call makes every earlier `Staged` value stale.

### 1.3 Commit (one synchronous task, no await)

`CallSession.commit(staged)` first rechecks, because awaits happened since validation: the session has not left, `staged` is the newest staging, and its kid is still greater than the current kid. A failed recheck returns `stale` or `left` and changes nothing.

Then, in this order, with no await between the first step and the last:

1. **Fence the old generation.** `EncryptBridge.fence()` sets a flag read before every seal request: in the frame copy before `writeFrame` (`cc/bridge.ts:381–398`), in the manifest publish (`:406–428`) and before any new group is created in the pump (`:338–379`). The manifest refresh timer is cancelled.
2. **Abort every open old group.** Media groups, detached or draining copies, and the manifest group. At the pin a group abort makes each queued write throw before nonce admission (`pin/e2ee/src/group.ts:63–114`), so queued work cannot seal.
3. **Request `finish()` on every old track and on the manifest track**, then `close()` on each producer. This is a finish, not a track abort (section 1.5).
4. **Cancel any generation start still pending** for an older kid (section 1.6).
5. **Move custody.** The new token, the credential map and the session's current kid change together. The old key is now referenced only by readers that retention permits (section 4.4). No sealer holds it.
6. **Apply `removedLabels`.** Close the readers of removed labels and flush their sinks, buffered audio included.
7. **Write the old key's retention deadline once**, from this instant on both clocks (section 4.4). A deadline already written is never changed.
8. Return `adopted`.

Only after that does the session begin the new generation, as its own cancellable attempt.

`CallSession.replace(text)` is `stage` then `commit`. The page uses it. Tests use the two halves.

### 1.4 What "no old seal after adoption" means, exactly

Three things are counted separately, because round 1 and the old tests counted only the first:

| Counter | Where | Rule after `commit` returns |
|---|---|---|
| Seal requests by the bridge | `EncryptBridge` | 0 |
| `crypto.subtle.encrypt` calls **begun** under the old key | patched `encrypt`, as `c2-review.pinned.test.ts:49–110` (V5, V5b, V5c) does | 0 |
| Ciphertext written to an old track | tap on the old track's writer | 0 |

One `encrypt` call per old track may have begun before the fence and still be running. It may finish. The pinned group writer discards its output because the group is aborted. That is a call begun before adoption, not a seal after it, and the third counter proves nothing reaches the track. This is read from pin source and listed as assumption A11.

### 1.5 Finish is requested at once and observed separately

The review is right that finish is possible and that it is queued. At the pin, `Track.Producer.finish()` runs behind the track's serial pump and is skipped only if the **track** was aborted (`pin/e2ee/src/track.ts:80–106`). Today's `retire()` aborts whole tracks (`cc/bridge.ts:434–461`), which is not what the spec asks.

So:

- Commit requests finish synchronously (step 3). It does not wait for it.
- Each old track's end is a separate observed event. The bridge exposes `retired: Promise<RetireReport>` listing, per track, `finished` or `open`.
- The old broadcast is closed and its route withdrawn when every finish has settled. That waits only on local work, never on a reader or the relay.
- If an admitted `encrypt` call never returns, that one track cannot finish. It stays open and fenced. Nothing can seal on it. It is **not** aborted as a substitute while the call continues. `leave` and page teardown abort whatever is left, as they do today.

Whether closing the broadcast right after the finish requests would cut a queued finish short is not known from the source I read (A10). The contract therefore waits for the settle and does not rely on it.

### 1.6 The new generation: a finite, cancellable start

After finding 2 (section 4.1) a new generation is only a new `EncryptBridge` and its self observer on top of the local source that already exists. Its start can still wait: on the local source, on creating the manifest, on anything a later pin introduces.

Rule, in counts and events:

- Each attempt has an identity `(connection, kid, serial)`. Every continuation after an await checks that identity before acting. `EncryptBridge.start(live)` checks `live()` after each await and **in the same task as `route.announce()`**, so a stale attempt can never announce.
- Each attempt is cancelled when the session clock passes `GENERATION_START_DEADLINE_MS`. The proposed value is `STARTUP_BOUND_MS` (10 000, `cc/call/media-state.ts:13`), so the page has one startup rule. This cancels local work. It promises nothing about when media returns.
- At most `GENERATION_START_ATTEMPTS` (proposed 3) attempts per connection and kid. After the last, the state is `publish_failed` and the participant stays silent.
- A further attempt needs a new trigger: a new connection, an explicit action by the user, or a newer replacement. Only the newest kid is ever started.
- An attempt is cancelled at once by: a newer commit, supersession by another tab, loss of the connection, token or call expiry, `leave`, and `pagehide`.
- A start that resolves after its attempt went stale returns a bridge that is fenced and retired on arrival and never installed. With K2 pending, K3 adopted and K3 started, a late K2 result cannot displace K3.

There is no state in which the old key resumes sealing. Failure of the new generation means silence.

### 1.7 The media gap this accepts

Stated so the owner can weigh it:

| Gap | Who is affected | How long |
|---|---|---|
| **Publisher gap.** From commit until the new generation announces | Everyone, including holders of the new key | The local start work. Without limit if the start cannot complete; the participant is silent and shows `publish_failed` |
| **Reader gap.** From the publisher's commit until a reader accepts the new instance: announcement through the relay, probe, manifest, first authenticated group, and for video the next group that opens with a keyframe | Each reader holding the new key | Not bounded here. Measured in acceptance (section 8.4) |
| **Hand-out gap** | A reader that has not yet received the replacement | As long as delivery takes, minutes for a link sent by hand. The spec already says this (S96) |
| **Stagger** | Two participants who adopt at different times | The later adopter cannot read the earlier one until it adopts. The earlier one may read the later one's old generation for at most 10 minutes from its own adoption |
| **Tail** | Any reader | Frames sealed before the fence and already delivered or buffered may still play (S95) |

Every rotation has the publisher gap, even when nothing goes wrong. Round 1 avoided it by keeping the old key live, which is the P0.

### 1.8 Spec amendment this needs (AM-1)

S83 says a publisher "SHALL mint and announce a new generation, then immediately stop old-generation sealing". The scenario at S93–97 is written with the announce before the retire. S81 says old credentials "SHALL NOT be used to produce after adoption". With an asynchronous start those two cannot both hold: either the old key seals after adoption, or the stop comes before the announce.

Round 2 keeps S81 and changes the order. Proposed text for S83: "A remaining publisher SHALL stop old-generation sealing in the step that adopts the replacement, request the end of every old track, and then mint and announce a new generation. A new generation that cannot start leaves the publisher silent." This is stricter than the accepted text. It still needs the owner's approval because it changes accepted wording and makes a gap part of every rotation. It is decision D1.

### 1.9 Alternative considered and not taken

The review's first suggestion was to prepare the new generation hidden, then announce it and fence the old one in one task. That removes the publisher gap when preparation succeeds. It was not taken because preparation can hang, so the fail-closed path of 1.6 is needed anyway, and between a validated replacement and the commit the old key would go on sealing and a removed label would go on being rendered for as long as preparation takes. If the owner refuses AM-1, this is the fallback, with a finite preparation deadline and the same commit.

---

## 2. Every finding, and where it is answered

| # | Sev | Finding | Disposition | Section |
|---|---|---|---|---|
| 1 | P0 | Adoption can precede the last old seal without limit | **Changed.** Fence inside the commit task; finite cancellable start; stale results retired on arrival; tests for hung, failed and reversed starts | 1, 8.3 (K20–K25) |
| 2 | P1 | A second publisher displaces its own source | **Changed.** One local broadcast and one capture and encoder lifetime for the session. A rotation replaces only the protected output and its observer | 4.1 |
| 3 | P1 | Token, custody and replacement are not atomic | **Changed.** Stage validates everything, commit installs everything or nothing; fresh secret required; superseded references cleared; self-removal refused on paste and on rejoin | 1.2, 1.3, 4.2 |
| 4 | P1 | A replacement can miss a peer that already switched | **Changed.** Each new reader is reconciled from the active set at once; continuations carry an identity; an obsolete result is skipped without ending the feed; distinct events | 4.3 |
| 5 | P1 | Retained authority has no reliable end | **Changed.** A defined retained mode with frozen selection, five ending conditions, time checked before every delivery on two clocks, one release of the key | 4.4 |
| 6 | P1 | Two mirror names do not isolate two players | **Changed.** One sink per label, generation-checked detach, one audible source, hand over on acceptance with a visible loading state | 4.5 |
| 7 | P1 | Shared timestamps still allow concurrent probes | **Changed.** A per-label gate holding both the rolling charges and one active permit | 4.6 |
| 8 | P1 | Rejoin can leave the old tab publishing unseen | **Changed.** The close instruction no longer depends on announcements. No stop mechanism is claimed | 4.7 |
| 9 | P1 | Owner completion has no issuance or recovery contract | **Changed.** Per-cycle records, same-label mints in a new cycle, explicit empty list, composer switched, unknown on loss | 4.8 |
| 10 | P1 | A descending fill exists; a walk on every join is unproved | **Accepted in full.** The claim is downgraded to a conditional mechanism and split into three phenomena | 5 |
| 11 | P1 | A relative range does not cross the hop; R3 calls a missing API | **Accepted in full.** A two-hop measurement slice comes before any bridge change. R3 is withdrawn; `appendGroup` is a candidate only where the key conversion is exact | 5.3, 6, 7 |
| 12 | P1 | Finish is possible but queued | **Changed.** Group abort plus finish request at the fence, settled ends observed separately, three counters. No track abort while the call continues | 1.4, 1.5 |
| 13 | P1 | A shorter delay can discard evidence C2 and C5 need | **Changed.** Phase and class are separated; budget and authenticated window are separate constants; delivery controls gate every value; regression list given | 6 |
| 14 | P1 | Acceptance can pass without demonstrating C4, I1 or I3 | **Changed.** Clause-to-test map, red evidence per test, one run count, ceilings fixed here, a close rule that needs two-hop counts and sustained media | 8 |
| 15 | P2 | Slices and runner omit work | **Changed.** Interfaces first, one owner per file, runner owned by one slice with executed-count checks, watch suite separate, teardown assigned | 9 |

Nothing in the review is rejected. Two repairs are narrowed, with reasons:

- **Finding 1, "prepare a hidden generation first".** Not taken as the default. See 1.9.
- **Finding 5, "or explicitly preserve C1 reacceptance".** The review offered three retained modes. This contract picks frozen selection, which gives up reacceptance for the old key only. The spec's wording is a permission ("MAY retain", S81), so reading less is allowed. The cost is in 4.4 and in decision D4.

---

## 3. Accepted requirements round 1 weakened

The review cites accepted text against round 1 in eight findings, and its decision table marks six positions as needing approval or amendment. Each is listed here once. None is left standing.

| Accepted requirement | What round 1 did | Round 2 |
|---|---|---|
| S81, S93–97: no production with an old credential after adoption | Kept the old key sealing until a new generation announced | **Met.** Section 1. Needs AM-1 for the order of words in S83 |
| S83: "finish old tracks" | Kept today's track abort and asked whether that was acceptable | **Met.** Finish is requested at the fence. No amendment |
| S22, S141: one probe at a time, twelve starts per label per rolling minute | Shared the count only, leaving two live probes possible | **Met.** Section 4.6. No amendment; the allowance is not doubled |
| S83, S99–104: `close_old_tab` unless a tested stop retires the old tab | Showed it only when a different segment was observed | **Met.** Shown on every rejoin. No stop mechanism is claimed |
| S81: fresh secret, cumulative list on every replacement; S83: completion from the owner's own recipient set | Accepted a greater kid with the same secret; counted original issues as replacements | **Met.** Sections 4.2 and 4.8 |
| S24, S123: same-generation resubscription keeps mark and mirror | Released mirrors while still retrying | **Met.** Retained readers keep track-level resumption inside their accepted instance and never re-select (4.4) |
| S22–24, S63–65, S123–125: probe, six retries, authenticated order, 120 ms media window | One shorter delay for every use | **Met for every class this contract fixes.** Media stays at a nonzero budget unless measurement shows none is bounded; a zero media budget would be **AM-2** and is not proposed now (decision D3) |
| The pin and the moq-lite-06 wire that C1, C2 and C5 were accepted on | Proposed that a reader-side range was sufficient | **Unchanged for measurement.** A relay or wire change is decision D5 and reopens the gates listed in 7.6 |

---

## 4. The rest of the rekey design

### 4.1 One local source across rotations (finding 2)

Today every publisher start makes a new Hang broadcast on the same local path (`cc/page/ports.ts:294–337`), which replaces the previous route, and the encoders were bound to the earlier broadcast once (`:339–374`). Capture lifetimes hang off the publisher's lifetime (`cc/call/session.ts:523–547, 613, 710`).

Round 2 splits that lifetime in two:

- **Local source.** The plaintext broadcast, the capture tracks and the encoders. Created when publishing starts, and it spans exactly what the publisher lifetime spans today. A rotation does not touch it.
- **Generation.** The `EncryptBridge`, its route on the relay origin, and the self observer. A child of the local source. A rotation closes one and opens the next.

Supersession by another tab, mute and stop still fence capture exactly as today (`session.ts:569–577`), because they close or fence the local source, not the generation. The self observer must recognise the session's own new generation as its own (`session.ts:560`), or a rotation would look like supersession (K46).

The ports change from one `publisher()` factory to `localSource()` and `generation(kid, live)`.

A new generation's pump reads the local source from the live edge. S0 measured why: with today's 60 s subscription a new generation re-seals 10 of 10 cached plaintext groups, and from the live edge it seals 1 (G3).

### 4.2 Handoff validation and custody (finding 3)

Stage checks, all before any change:

- same call and room root as the live credential; same own label;
- kid strictly greater than the current kid and within the bound `parseInvite` already enforces;
- token shape and expiry. Only the relay can accept a token, so stage cannot prove admission; a refused token shows up as a failed reconnect, kept distinct from rekey (K44);
- the `removedLabels` field is **present**, canonical, within 32 labels and 4096 characters, and a superset of the list already held. `parseInvite` today treats an absent field as empty and cannot tell the difference (`cc/call/invite.ts`), and `composeInvite` omits an empty list (`:148–155`). Both change: a replacement always carries the field, an explicit empty list included. An initial invite may still omit it (S81);
- the list does not contain this page's own label: `removes_self`. The same check runs when a fresh page loads an invite, so a removed participant cannot rejoin with a replacement meant for others;
- the secret differs from every key this page holds, by `sameCallKey` (`cc/call/credential.ts:27–49`). A greater kid with the same secret revokes nothing and is refused as `same_secret`.

Commit installs the token, the credential map and the session change together. The guest's original call end is kept. The page's credential is no longer a closure fixed at start (`cc/page/call-session.ts:100`); it is a lookup in a custody object the session owns. Commit clears the superseded entries, the pasted text is cleared on every outcome, and an owner's raw bytes for the old secret are discarded.

**Limit, stated once.** The kid and the removed list are unsigned invite metadata. A replacement is as trustworthy as the channel that delivered it. Anyone holding a valid room token can compose text that passes every check above. The page cannot tell an owner's replacement from that. The page copy says to paste a replacement only when it comes from the owner. This is the accepted design's delivery assumption, not a new one.

### 4.3 Readers and events (finding 4)

- The session keeps the active announced set per label for the connection. A reader created for a label and kid is reconciled from that set immediately, the empty set included, and again on sync, on a full refusal and on handoff. Today reconciliation runs once per connection (`session.ts:457–469`), so a peer that switched before we adopted is never offered again.
- Every continuation is fenced by `(connection, label, kid, reader attempt)`.
- A reader factory result that is obsolete or failed is closed and the feed moves to the next announcement. Today an undefined reader returns out of the feed for the whole connection (`session.ts:448–449`).
- Readers report `accepted`, `refreshed` and `ended`, each with label, kid and epoch, for the self observer too. The port no longer reduces them to booleans (`cc/page/ports.ts:228–263`).
- Authority switches and completion counts on the **first authenticated acceptance**, before the snapshot is applied and even if that snapshot is invalid. `DecryptBridge` already emits acceptance before the snapshot (`cc/bridge.ts:795–831, 885–913`); round 2 makes that the defined event.

### 4.4 Retention (finding 5)

**Retained mode.** At commit, each label that is not removed and has an accepted instance under the old kid keeps that one reader, changed as follows:

- Selection is frozen. Any candidate probe is cancelled and none is started. The reader never looks for another instance under the old kid.
- Inside its accepted instance nothing changes: track resubscription under the C1 rule of six per track per minute, marks and mirror kept (S24).
- A label with no accepted old-kid instance at commit keeps nothing. Its old-kid probe is cancelled.
- At most one retained reader per label: the newest kid under which that label was accepted.

**Ending.** A retained reader ends at the first of:

1. the current-kid reader for that label reports its first authenticated acceptance (hand over, section 4.5);
2. the old key's deadline: 600 s from the commit that retired that key, on either clock;
3. its accepted instance ends for good. The whole reader closes. Nothing probes the old kid again;
4. the label appears in a later removed list;
5. `leave`.

On ending, in one task: the old sink and its queues are dropped, the reader is closed, and the key reference is released exactly once. A discarded reader is never recreated.

**What stays owed.** Whether a label is still waiting for the new key is tracked apart from the reader. If a retained reader ends before the current-kid reader has accepted, the label shows `waiting_for_new_key` until it does.

**Time.** The deadline is written once per old key. A later replacement never moves it: a label still on K1 when K3 is adopted loses K1 at 600 s from the K2 adoption, even though K2's own deadline is later. The deadline has passed when **either** the monotonic clock or the wall clock says so, because a suspended page may stop one of them and a clock correction may move the other. Elapsed time is checked before any old-key work continues: on every timer, after every awaited open, before each write to the mirror or the output (`cc/bridge.ts:1054–1108`), on restart (`:1140–1159`), and when the page becomes visible or resumes. A read that was pending at the deadline delivers nothing.

**Costs the owner should know** (decision D4):

- *Restart under the old key.* A participant who reloads and rejoins with the old invite during the 10 minutes gets a new instance under the old kid. Frozen selection ignores it. That participant is dark to everyone who has adopted until they adopt too.
- *Skipped middle.* A label retained on K1 when we adopt K3 has no K2 reader on our side. If that label then adopts K2 but not K3, it is dark to us until it reaches K3.

**Forgery during retention.** For up to 10 minutes any holder of the old secret, a removed participant included, can produce frames that authenticate under the old key for any label. Frozen selection means a forged new instance is never probed. What remains is a holder who can publish on the exact path of the accepted instance; such frames are rendered until hand over or the deadline. The spec accepts this exposure (S81). K43 exercises both halves with a distinct old-key holder.

### 4.5 One sink per label (finding 6)

Today the reader port creates an unmuted player and attaches a canvas at once (`cc/page/ports.ts:264–291`), and the page removes whichever canvas carries that label (`cc/page/app.ts:242–260`). With two readers for a label, a probing one can blank good video and an old cleanup can remove its successor.

- The page owns one `LabelSink` per label. It presents one source at a time, identified by `(kid, epoch, reader serial)`.
- A reader creates no player and no audio graph until its instance is accepted.
- Detach carries the identity and does nothing unless it names the source currently presented.
- **Hand over is on acceptance, not on the first frame.** The sink flushes the retained source, removes its canvas, shows a loading state for the label, and attaches the new source. This holds for an audio-only publisher, an invalid catalog, or no next frame.
- One audible source per label at any time. The old audio graph is closed before the new one is unmuted.

Round 1's rule of waiting for a presented frame is withdrawn: the video-only player downloads only while its canvas is visible (`cc/page/video-player.ts:49–63`), so a hidden player might never present the frame being waited for. The cost of the new rule is a short visible loading state per label at each hand over.

### 4.6 Probe gate (finding 7)

A `LabelProbeGate` per label lives in the session for the session's life. It holds the rolling charge history (twelve per 60 s, S22) and one active permit. `InstancePolicy` takes the gate at construction. Starting a probe needs the permit and a free charge. The charge is made at start and never refunded. The exact permit is released on every terminal path: accepted, rejected, deadline, instance end, and close during a probe (`cc/bridge.ts:1197–1219` cancels a probe outside normal completion today).

Because the gate outlives policies, a recreated reader, a self observer made again, and the readers of successive kids all draw on one history. With frozen selection the old-kid policy does not probe at all, so the current kid always has the permit to itself.

This edits `cc/reader-policy.ts`, an accepted C1 file. C1's deterministic and randomized suites are repeated and the randomized model gains the shared gate (K53).

### 4.7 The old tab (finding 8)

A page that loads a replacement invite cannot know whether an older tab is still publishing under the old key. A hidden, disconnected or other-browser tab keeps sealing, and the absence of its announcement proves nothing.

- On every rejoin with an invite whose kid is greater than 1, the page shows `close_old_tab` before it joins. It does not depend on what is announced. It stays until the user dismisses it.
- No stop mechanism is built or claimed. A same-origin stop signal can be added later as defence in depth. It would not remove the instruction without its own tested proof (S83).
- The claim round 1 made, that no adopted page renders old-key material, is narrowed to: after a reader accepts a label under the new kid, or after the deadline, it renders nothing from that label's old tab.
- Paste into an open page involves no second tab of that page. A second tab elsewhere under the same label is today's supersession.

### 4.8 Owner cycles and completion (finding 9)

Each rotation by the owner opens an `OwnerCycle`: the kid, the cumulative removed list, and three sets of labels kept apart: **intended** (the roster minus the removed), **issued** (a replacement was composed for it in this cycle) and **accepted** (the owner's own reader saw a first authenticated acceptance under this cycle's kid).

- `owner.rotate(remove)` checks limits first (32 labels, 4096 characters, kid bound, not the owner's own label), then makes a fresh secret and the next kid, and the owner's own session adopts through the same stage and commit as anyone.
- The active composer switches to the new cycle. The old composer is discarded and cannot issue the old secret.
- A label issued in an earlier cycle can be issued again in a new one. Today `OwnerInvites` refuses any label it has issued before (`cc/call/owner-invites.ts:27–52`); the refusal becomes per cycle, with an explicit reissue action inside a cycle.
- Every later invite, to a newcomer too, carries the cumulative removed list.
- An invite for a removed label is refused. If the owner reports that a replacement reached a removed person, the cycle is marked `key_disclosed` and only a new rotation clears it.
- Results are fenced by cycle kid. An acceptance under an older kid changes nothing.

Completion is `intended ⊆ accepted`. Otherwise the state is `removal_pending` with the missing labels and a reason each: `not_issued`, `issued_not_seen`, or `nonpublishing_unobservable` for a recipient who never publishes (S83). Old announcements disappearing changes nothing.

**Loss.** When the owner module is gone, by reload or by ending the call, the recipient set is gone, and the page has no stored record that it ever was an owner (S108). Completion is then `removal_completion_unknown`, never success over an empty set. How the reloaded page shows that is decision D7.

### 4.9 Teardown (finding 15, round 1's R29)

`Lifetime` today records synchronous releases only (`cc/call/lifetime.ts:13–19, 42–63`). It gains tracked asynchronous work: each pending start, open and settle is registered, `leave` waits for them to settle or to be cancelled, and a settle that fails or does not finish is reported in a bounded list. Promises owned by the browser or the pin, which the page cannot cancel, are named as outside that scope. The session owns `leave`; the page owns `pagehide`. Timer cleanup found in I6 is fixture hygiene and is not counted as a fix for anything.

---

## 5. The mechanism, corrected

Round 1 said the catalog walk happens on every join and that a live-edge range removes it. Neither is established.

### 5.1 What kind of evidence each statement is

**Measured in process** (S0, three runs, 24 tests, product bridges over a real moq-lite-06 session on the pin's in-memory transport; `START` was held back by the test):

- A join where `START` is processed first costs 0 FETCH on every track (J1).
- A join where `START` is processed after the first group walks: catalog 5000 FETCH, one per key from 4999 down to 0; video and audio at least 7021 and 7019 before the test cut them off; manifest 0 (J2).
- The same join from the live edge costs 0 at budgets of 0, 250, 2000 and 60 000 ms (J3).
- A new generation behaves like a join: 5000 with `START` late at 60 s, 0 from the live edge. The retired generation cost 0 in every row (G1, G2).
- A quiet catalog that changes after 39 s costs 999 at every budget above 0, and 0 at budget 0 (Q1). A quiet period of 29.5 s costs 0; 31.5 s costs 999 (P3). Declaring the gap moves the threshold; it does not remove it: 0 at 31.5 s, 999 at 38 s (P3).
- A steady track with one group lost costs 1999 at every budget above 0, and 0 at budget 0 or with gaps declared (P5). The lost group was one the publisher aborted before its first frame.
- A walk ends at the smaller of the budget and the publisher's max age (P6).
- A group produced after its successor is delivered at 60 s and at 250 ms, and **not** at 0 (P7).
- After a track ends, 0 FETCH is served, for abort and for finish (P4, G2), on a direct session.

**Read from source, not run:**

- On moq-lite-06 the reader asks nothing below the start that `SUBSCRIBE_START` names. Until that message is processed there is no floor, and every key below the first group is a miss (`pin/net/src/lite/version.ts:398`, `pin/net/src/track.ts:2385–2412`).
- `START` and the first group travel on separate streams, and the pin's own publisher notes that a group stream can beat the upstream `START` (`pin/net/src/lite/publisher.ts`, near 1779).
- A subscription's **range does not travel** on lite-06. `SUBSCRIBE` and `SUBSCRIBE_UPDATE` carry the max delay, the min delay, and a start group only for a time anchor. A live-edge range is sent with no start, which a lite-06 publisher reads as no floor (`pin/net/src/window.ts:225–270`, `pin/net/src/lite/subscriber.ts:1395–1430`, `pin/net/src/lite/publisher.ts:520–550`).
- The Rust relay treats an unknown upstream start as 0 and removes nothing from its candidates (`rs/moq-net/src/model/track/miss.rs`, near 999), and runs its own fill loop upstream, one FETCH per wanted key (`rs/moq-net/src/lite/subscriber.rs`, near 13000). It terminates sessions; it is not a pipe.
- At the pin the e2ee track producer offers `appendGroup` and `createGroup` and no `skipGroups` (`pin/e2ee/src/track.ts`). Round 1's R3 could not compile.

**Unknown:**

- How often `START` loses the race in a real call, at either hop. S0 forced it.
- Anything through a real relay or a browser. No relay was run; a local relay build failed for lack of disk.
- Whether the relay artifact in use matches the source read. The review found the carry patches not materialized where it looked.
- Whether any of this caused the 4754 fetches, the stretches without frames or the audio that did not converge in the I6 and rekey logs. Those logs do not carry tracks or keys to match. The review counted 372 descending warnings in `logs/b-chromium.log`, missing exactly the two keys that had been published; warnings count failed serves only.
- Why the manifest never walked. It declares no max age, which the pin reads as 0, and P6 would predict no walk. That is an inference (A5).

### 5.2 Three phenomena, not one

| | A. START-race join walk | B. Quiet-track burst | C. Lost-group burst |
|---|---|---|---|
| Trigger | The first group is processed before `SUBSCRIBE_START` for that subscription | A track is idle longer than the pin's cache idle window (30 s, `pin/net/src/cache.ts:18`), then gets a group | A group between two delivered groups never arrives |
| Needs a rekey? | No. Any join, any new generation | No. A camera toggle or an unmute | No |
| Size measured | Every key below the first group, down to 0, limited only by staleness | One whole gap in key units: 999 on a millisecond track | One whole gap in key units: 1999 on a millisecond track with 2 s groups |
| Scales with | The first key, so with the track's timescale and how long it has run | Group spacing times timescale. On a microsecond media track a one-second gap is about a million keys | The same |
| **Proposed bound** | 0 FETCH below the first delivered key, per subscription, at each hop | 0 for classes with budget 0; for media at most `QUIET_CEILING` per resumption, per subscription, at each hop | At most `LOSS_CEILING` per lost group, per subscription, at each hop |
| Reader-side change sufficient at the reader hop? | **Measured yes, in process only**: live-edge range, any budget | **No**, unless the budget is 0 | **No**, unless the budget is 0. A publisher change (declared gaps) is needed |
| Can the upstream hop reintroduce it? | **Yes, by source.** The range does not travel; the relay sees a subscriber with no start and a budget, and treats its own unknown start as 0 | **Yes, by source.** The relay keeps its own cache and its own fill loop. Not measured | Declared gaps are forwarded by source reading. Whether that arrives before a racing FETCH is not measured |
| What does travel upstream | The reader's budget; a named time start; the publisher's declared max age | The same | The same, plus declared gaps |

The ceilings are fixed in section 8.1.

### 5.3 The levers, and what each can and cannot do

| Lever | Where | Reaches the upstream hop? | Cost |
|---|---|---|---|
| Live-edge range | Reader | No | On an in-process origin it is an exact read filter, so a reader no longer receives older cached groups |
| Budget 0 | Reader | Yes, the budget is on the wire | A group that arrives after its successor is dropped (P7) |
| Named time start at a known group | Reader, on resume | Yes, as the start group | Needs a known key. Not measured (A6) |
| Protected track max age | Publisher | By inference yes, since it belongs to the track (A5) | Bounds what a late joiner can be given |
| Declared gaps through `appendGroup` | Publisher | By source reading, forwarded | Only valid where the timestamp converts to the exact key (A7). Forgotten after a long idle period (P3) |
| Relay change, pin move, or wire version | Relay and both clients | — | Reopens accepted gates. Decision D5 |

---

## 6. Subscription plan: phase and class kept apart

### 6.1 Two parameters that must not be confused

| | Authenticated ordering window | Transport budget |
|---|---|---|
| What it is | How far below the newest authenticated group start a group may start and still be accepted | How long a superseded group stays worth delivering at each hop |
| Units | The track's authenticated group-start units | Time at each hop |
| Decided by | C1, after decryption | The pin and the relay, before decryption |
| Accepted value | 120 ms for positive-timescale media; 0 for manifest, catalog and null-timescale tracks (S123–125, `cc/manifest.ts` `windowFor`) | Not specified. Today one constant, 60 s (`cc/bridge.ts:59`) |
| Lives in | `cc/manifest.ts`, unchanged | New `cc/subscription-plan.ts` |

The window cannot accept a group the transport never delivered. A media budget of 0 therefore empties the accepted 120 ms window in practice; I8 chose 120 ms because a zero window delivered 7194 of 9000 audio frames. That is why a zero media budget is an amendment (AM-2) and not an engineering choice. K12 keeps the two constants from being derived from each other.

**Null timescale and zero max age are different things.** A null timescale is a property of a track's timestamps and gives a zero authenticated window. A zero or omitted max age is the publisher saying only its newest group is worth serving. The effective budget at a hop is the smaller of the subscriber's budget and the publisher's max age (P6). The plan sets both explicitly per class and no longer leaves either to a default.

### 6.2 Phases

| Phase | Where in the code today | What it must get |
|---|---|---|
| **Pump** | Publisher reading its own local source, `cc/bridge.ts:319` | New plaintext only |
| **Probe** | Candidate manifest read, `:722` | The newest valid manifest snapshot |
| **Join** | First open of a track in a newly accepted instance, `:1025` | The current catalog and the current media, with no history |
| **Resume** | Reopen inside an accepted instance: track failure, parked reopen, clocked retry, manifest restart, `:1149` | **The same group again**, so reading continues above the last authenticated frame (S "Equal group resumes after resubscription"; test B05) |
| **Mirror** | The page's player reading the local mirror | Unchanged |

Round 1 gave all of these one setting. A live-edge range on resume can hide the group being resumed if a newer one already exists, which breaks B05's requirement.

### 6.3 The plan

Values marked *candidate* are inputs to the measurement in section 7. They are fixed only by its result and by the delivery controls in 8.3. Values marked *fixed* are measured in process and carry no delivery cost.

| Phase | Class | Range | Reader budget | Protected max age | Status |
|---|---|---|---|---|---|
| Pump | all | live edge | today's value; no FETCH exists in process | — | fixed (G3: seals 1 of 10) |
| Probe | manifest | live edge | 0, made explicit | 0, made explicit | fixed. Today's effective value is already 0 by inference (A15) |
| Join | catalog | live edge | 0 *candidate* | 0 *candidate* | needs K08 and K09: a late joiner still gets a catalog written once, and a bad newest group is recovered by resubscription |
| Join | media, positive timescale | live edge | `MEDIA_TRANSPORT_BUDGET_MS`, *candidate* 250 first | equal to the budget, *candidate* | needs gaps declared and the two-hop ceilings; else D3 |
| Join | media, null timescale | live edge | 0 *candidate* | 0 *candidate* | zero window already |
| Resume | all | named time start at the mark group, *candidate* | as for join | as for join | needs A6 measured; fallback is today's oldest start for resume only |

Why resume may keep today's setting if the named start fails: a resume happens at most six times per track per minute and inside an instance whose `START` has normally been processed, so it is the least exposed phase. It still counts against the ceilings.

### 6.4 Accepted tests that must be repeated, and why

No expected delivery may be weakened to make a repeat pass.

| Suite | Tests | Why this work can disturb it |
|---|---|---|
| C1 deterministic and randomized | `reader-policy.test.ts`, `reader-policy.random.test.ts` | The probe gate edits the accepted file (4.6) |
| Manifest | M10–M13 in `manifest.test.ts` | Probe plan; both kids' manifests live at once |
| Owned reader | P01–P12 | It passes subscription options straight through to the pin |
| Bridge | B01–B10, **B05 above all** (`bridge.pinned.test.ts:146–210`) | B05 expects the equal group again after a resubscription. Phase split, fence and finish all touch this file's subject |
| C2 review | V2–V9, **V5, V5b, V5c** (`c2-review.pinned.test.ts:49–110`), W1–W5b | Retire changes from track abort to group abort plus finish. Held, queued, detached, failed and pending-start cases must hold for `fence()` |
| C2 errors | G1–G4 | Error paths through the new retire |
| lite-06 | L1, L2a, L2b, L3 | The only accepted tests on a real wire session |
| Session close | S1, S3 | Teardown with tracked asynchronous work |
| C5 tamper | T1, T2, **T3, T4** (`c5-tamper.pinned.test.ts:184–228`) | Forged high groups; a shorter budget can hide the valid group behind them |
| C5 order | E1, E2, O0–O7, **O2–O4** (`c5-order.pinned.test.ts:341–432`) | Late and replayed groups against the 120 ms window |

Two cautions the repeats alone do not cover:

- **Most of these run on in-process origins** (`cc/pinned-support.ts` `world()`), where a live-edge range filters exactly. Over a lite-06 session cached groups inside the budget still arrive (P2: 3, 2 and 1 groups at 2000, 250 and 0 ms). A plan can pass in process and behave differently on the wire. Each affected behaviour needs a wire-level twin (K06–K10).
- **The C5 order and tamper tests inject above the pinned subscriber.** They hold or forge groups after the transport has delivered them, so they do not notice the budget at all. A budget that drops late groups would leave them green. K07 produces the late group at the publisher, through both bridges.

Also repeated on the candidate artifact: both shared-vector suites, browser and native relay interop, page build and closure, the media runtime check, the watch suite (`scripts/test-watch-pinned.sh`, run on its own) and teardown.

---

## 7. Slice S-M: the relay-hop measurement

This runs before any bridge change. It changes no product file.

### 7.1 Step 0: know what is being measured

Build the relay from `native/mjolnir_relay` with its carry applied (`moq-carry.sh`). Record the source revision, the hash of each carry patch, the hash of the binary, and whether the unknown-start line read in 5.1 is present in the built tree. If the artifact differs from the source read, section 5.1's source statements are re-read before any run. The relay runs as a disposable instance on loopback on the development machine. The production relay is never used.

### 7.2 What is run

Clients are the page in Chromium and in Firefox, built from product source plus a fixture-only shim, and the native subscriber and publisher examples for one cross-check per scenario. The shim substitutes plan candidates where a subscription reaches the pin and counts at the pin's prototypes, as S0 did. It can also hold a `SUBSCRIBE_START`, at the reader as S0 did, and at the publisher so that it arrives late at the relay's upstream side.

**Plans compared.** Today's (oldest start, 60 s) as the failing control; live edge at 60 000, 250 and 0 ms; named start on resume; subscribe at budget 0 then widen by update.

**Publisher variants.** Today's `createGroup`; `appendGroup` with declared gaps; protected max age 0 on the catalog.

**Scenarios**, each with the relay cache **cold** (no other subscriber has asked for the broadcast) and **warm** (one has, for longer than the idle window):

| Id | Scenario | Phenomenon |
|---|---|---|
| H-J | Join a running broadcast. Two publishers whose first keys differ tenfold, to show the count does not depend on the first key | A |
| H-G | New generation after the old one is retired, old subscription still open at the reader | A, and work for a retired generation |
| H-Q | Catalog written once, quiet 40 s and 120 s, then changed. Microphone muted 40 s and 120 s, then unmuted | B |
| H-L | Interior gap: a group the publisher aborts; a group stream reset between publisher and relay; one reset between relay and reader | C |
| H-R | Track failure and resubscription in the middle of a video group | resume |
| H-E | Track ended by finish and by abort with the reader still subscribed | work after an end |
| H-D | A group written after its successor, starting within 120 ms of it | delivery control |

**START order**, for H-J, H-G and H-R: as it naturally falls (recorded, not forced); held at the reader; held at the publisher.

Each cell runs 3 times.

### 7.3 What is recorded at each hop

| Place | Recorded |
|---|---|
| Reader | Each SUBSCRIBE sent with its range, budget and start group. For each subscription, which of `SUBSCRIBE_START` and the first group was processed first. Each FETCH opened, with generation, track and key, and how it ended: served, refused, cancelled. Demand changes |
| Publisher | Each SUBSCRIBE received from the relay with the start group and delay it carried, which shows what crossed the hop. Each FETCH received, with track and key, and how it ended. Whether its `START` was held |
| Relay | Its own log of subscribe and fetch events if the build exposes one (A17). Process CPU |
| Media | Decoded and presented frame counters for audio and for video, per reader and publisher. Long tasks on both pages |

A FETCH the publisher received for a key the reader never asked is the relay's own. That difference is the measure of a relay-originated walk, and it needs no relay instrumentation.

Capture is by an allow-list of counter events. Whole consoles are not stored, since they can carry credentials (S108).

### 7.4 Finite pass rule

A plan and publisher variant is **eligible** for a class when all of these hold:

1. In every cell, in all 3 runs, at **both** hops, the counts are within the ceilings of 8.1.
2. In H-D the late group is delivered, and in every cell the media counters keep advancing.
3. Today's plan, in the cells with `START` held, shows a walk at that hop. If the control does not fail, the instrument is not measuring the mechanism and the result is void.

A failed run fails its cell. A repeat is a new matrix run with a new id, reported beside the first.

The naturally ordered cells also answer the open question of 5.1: in how many subscriptions the first group beat `START`, at each hop.

### 7.5 What the slice decides

The plan table of 6.3 with candidates replaced by values, or a statement that no candidate is eligible for a class. In the second case the P1 bug stays open and the choice goes to the owner as D3 or D5. The slice does not choose for them.

### 7.6 If the relay can start a walk by itself

Then no reader-side range is sufficient, and the options are:

| Option | What changes | Consequences |
|---|---|---|
| **R-a. Effective budget 0** on the affected class, by reader budget and protected max age | Product bridge only | No walk at any hop by P1 and P6. Late groups are dropped. Free for manifest, catalog and null-timescale tracks, which have a zero window. For media it is AM-2 |
| **R-b. Carry patch on the vendored relay**: no fill below the first group while the upstream start is unknown | `native/mjolnir_relay/carry/`, relay redeploy | We own a behaviour change against upstream and must carry or upstream it across pin moves. Native interop and the relay runbook are repeated. Page artifact unchanged |
| **R-c. Move the pin** to a revision that fixes it upstream | Both clients and the relay | Whether such a revision exists is unknown. Reopens every pinned result: C1, C2, C5, vectors, tree receipts, the page artifact |
| **R-d. A newer wire version** where the range travels | Both clients and the relay | The relay build in use refused lite-07. Reopens the compatibility gates |
| **R-e. Publisher sends `START` before any group stream** | Product publisher | Lowers the odds only. Separate streams have no order, so it is not a bound |

This is decision D5.

---

## 8. Acceptance plan

### 8.1 Rules

**Two kinds of test.** A **fix test** proves a defect is gone and must be red before the fix. A **control** proves an accepted behaviour survived and must be green before and after; each control names a mutant that must turn it red, so it cannot be an assertion that never bites.

**Red evidence.** For each fix test one of:

- *checked*: S0 already ran the scenario on today's code, with the count given;
- *check on today's code*: the behaviour exists today; the test is run against `746d1853` before the change and the red log is a deliverable of its slice;
- *check on a mutant*: the behaviour does not exist today (there is no replace API), so the test is run against a named mutant of the finished code. A compile failure for a missing symbol does not count as red.

Named mutants: **M1** retire the old generation when the new one announces (round 1's P0). **M2** no attempt identity on generation start. **M3** a new local broadcast per generation. **M4** reconcile once per connection. **M5** resume from the live edge. **M6** media budget 0. **M7** two gates per label. **M8** detach without identity. **M9** deadline rewritten by a later replacement. **M10** selection not frozen in retained mode.

**Ceilings, fixed now, before any acceptance fixture runs.** Per subscription, at each hop:

| Name | Value | Applies to |
|---|---|---|
| `PREFIX_CEILING` | 0 FETCH for any key below the first delivered key | every join, new generation and resume |
| `STEADY_CEILING` | 0 FETCH | lossless steady flow |
| `LOSS_CEILING` | 2 FETCH opened per lost group | any group spacing, any timescale |
| `QUIET_CEILING` | 0 for manifest, catalog and null-timescale tracks; 2 FETCH opened per resumption for media | any quiet length tested |
| `RETIRED_CEILING` | 0 FETCH opened for a retired generation after the reader's `ended` event | every rotation |

A run's total ceiling is computed from the events its script injects: the number of losses, resumptions, subscriptions and hops. It is never taken from a baseline run. If a ceiling cannot be met, the work returns for review; the ceiling is not moved after seeing results.

**One run count.** Scenarios KB1 and KB2 run 5 times each in Chromium and 5 in Firefox, with seeds 1 to 5: 20 runs. Runs 4 and 5 of each set run under the fixture's CPU limit, applied the same way to both browsers. KB3, the real 600 s expiry, runs once per browser: 2 runs. KB4, KB6 and KB7 run once per browser: 6 runs. **28 browser runs in all, and all 28 must pass.** Every wait is bounded by a fixture timeout that fails the run. Every watchdog is cleared before the driver exits. Fixture timeouts are test parameters; no observed time becomes a product promise.

**Executed counts.** Every slice reports the number of tests executed per file. The runner fails if a listed file ran none (9.3).

### 8.2 Every clause has a named test

**C4 (`tasks.md:77`).**

| Clause | Tests |
|---|---|
| Replacement-credential API | K30, K31 |
| Immediate retirement (under AM-1, at adoption) | K21, K22, KB1 |
| `removedLabels` delivery; all removals since CreateCredential; field format and limits; no truncation | K30, K37, K72 |
| Immediate stop-render of removed labels | K36, KB1 |
| Per-label end of read-only retention on new-kid acceptance | K41, K70, KB2 |
| …or 10 minutes from adoption; later replacements never extend | K41, KB3 |
| Publisher-side no-seal-after-retire instrumentation | K20, K21, K25 |
| Buffered-tail handling | K36, K70 |
| Owner-local expected-recipient completion | K60, K61, KB7 |
| Two removals with a reader missing the first replacement | K37 |
| Timeout even when a new instance is hidden or the publisher left | K41 |
| `waiting_for_new_key` on expiry | K41, K71, KB3 |
| Old-key forgery exposure during retention | K43 |
| A recipient that never publishes stays pending and unobservable | K61 |
| A removed label continuing its old broadcast | K36, KB2 |
| A missing recipient despite empty old announcements | K61, KB7 |
| Two publishers rekeying at different times | KB2 |
| Waiting readers lose media for the hand-out duration | KB2 |
| Old-tab close instruction and stop signal | K71, K74, KB6. No stop signal is built; the instruction is the tested part (4.7) |
| Request churn and audio convergence under `mjolnir-rurh.9.2`; teardown cleanup is not a fix | K01–K05, S-M, KB1, KB2, rule 8.5 |
| Owner reload shows completion unknown | K62 |
| Regress against `b-rekey-run1.log` and `b-rekey-run2.log`; no zero-stall or latency promise | KB1 and KB2 record the same counters those logs hold; none is promised |
| Token reconnect and rekey distinct; counters kept on live reconnect, fresh mint in a new process | K44 |
| N3: one probe budget for both kids | K50–K53 |
| N1 and N2 on both kids' manifests | K13 |

**I1 (`tasks.md:91`).**

| Clause | Tests |
|---|---|
| A replacement with `removedLabels` handed to an open page through the paste flow | KB4. The text enters through the real input and paste event |
| Network behaviour captured | KB4: sanitized record of every request made during and after the paste |
| Persistent-history behaviour captured | KB4: the browser profile is inspected for the replacement fragment, in Chromium and in Firefox |
| Fixture injection is not delivery proof | KB4 forbids any call into the page other than user input |
| New content credential and fresh admission in one handoff | KB4: the relay admits the new token on a new connection, and media under the new kid is presented |
| No old-tab leakage | KB4, KB6: a tab left on the old key receives no new key material and presents nothing of the new generation |

**I3 (`tasks.md:96`).** Each is a Firefox run.

| Clause | Tests |
|---|---|
| Rekey with immediate retirement | KB1 in Firefox |
| Removed-label filtering | KB1, KB2 in Firefox |
| Staggered publishers | KB2 in Firefox |
| Read-only retention | KB2, KB3 in Firefox |
| After an explicit credential handoff | KB4 in Firefox |

### 8.3 Deterministic and pinned tests

Transport tests use S0's instrument: FETCH counted where it is served, `START` held by the test. **Round 1's U1 and U2 would have passed on today's code**, because without holding `START` a join costs 0 (J1). K01 and K02 hold it.

**Transport plan** (slice S-B, step 1).

| Id | Kind | Asserts | Red evidence or mutant |
|---|---|---|---|
| K01 | fix | Join with `START` held, each class: 0 FETCH below the first key | checked: J2, catalog 5000 |
| K02 | fix | New generation with `START` held: 0 for the new, 0 for the retired | checked: G1, 5000 |
| K03 | fix | Catalog quiet 39 s then changed: 0 | checked: Q1, 999 |
| K04 | fix | One lost group on a microsecond media track at the chosen budget: at most `LOSS_CEILING` | check on today's code through the bridges. P5 gave 1999 on the pin alone |
| K05 | fix | Media quiet 40 s and 120 s then resumed: at most `QUIET_CEILING` | check on today's code. P3 gave 999 on the pin alone |
| K06 | control | Over a wire session, a resubscription after an authentication failure gets the equal group again and continues above the last index | M5 |
| K07 | control | A group written after its successor and starting within 120 ms of it is delivered through both bridges; one starting further back is refused by C1 whatever the budget | M6 |
| K08 | control | A reader joining 120 s after a catalog written once gets it, and media starts | mutant: catalog excluded from the join range |
| K09 | control | A forged higher group before a restart does not move the mark, and the valid content is delivered after resubscription, on the wire | mutant: resubscription disabled |
| K10 | control | Joining in the middle of a video group never renumbers frames; reading starts at a group's first frame | mutant: resume index reset to 0 |
| K11 | fix | A new generation's pump seals at most the current group of cached plaintext | checked: G3, 10 of 10 |
| K12 | control | The budget constants and `MEDIA_WINDOW_MS` are independent, by source and by behaviour | mutant: budget derived from the window |
| K13 | control | One frame per manifest group and the null-timescale zero window hold for two kids' manifests at once | mutant: second kid's gate shares the first's state |
| K14 | control | A track with max age 0 does not walk with `START` held; the same track with 30 s does | proves or refutes A5 |
| K15 | control | A track added late and a catalog changed by a camera toggle are followed under the plan | mutant: budget 0 with a stale join range |

**Publisher boundary.** K20, K22 and K25 run on the real bridge in S-B step 2. K21, K23, K24 and K26 run on the session with fake ports in S-S, as 9.2 assigns.

| Id | Kind | Asserts | Red evidence or mutant |
|---|---|---|---|
| K20 | control | After `fence()` returns, the three counters of 1.4 are 0 for: steady flow, a held seal released later, writes queued behind it, a detached copy, a manifest refresh that was due, a bridge whose start is pending | the V5 family repeated on `fence()`; mutant: fence flag not read in the manifest publish |
| K21 | fix | After `commit` returns `adopted`, 0 old-key seals when the successor start never settles, rejects, or resolves late | M1 |
| K22 | fix | Every old track and the manifest end by finish. A reader of the old generation sees an end with no error. Finish is requested before close and withdrawal. Settled ends are reported per track | check on today's code: today's `retire()` aborts tracks |
| K23 | fix | K2 pending, K3 adopted and started, K2 then resolves: K2 is retired on arrival and never announced | M2 |
| K24 | fix | A hung start is cancelled at the deadline; attempts are counted; no attempt for a superseded kid; each trigger and each cancelling event of 1.6 | M2, and a mutant with no deadline |
| K25 | fix | With a sequence marker in every frame, each frame is sealed under exactly one kid, none under the old kid after commit, and no new-kid group is readable before its announce | M1 |
| K26 | fix | After a rotation the camera, microphone and screen renditions flow into the new generation with the same encoder objects and no new capture request; supersession still fences capture | M3 |

**Session and custody** (slice S-S).

| Id | Kind | Asserts | Red evidence or mutant |
|---|---|---|---|
| K30 | fix | Each of the eleven refusals leaves token, custody and session unchanged, including a refusal after an await | mutant: token admitted before validation |
| K31 | fix | Commit changes token, custody and session in one task; no observer sees a mixed state | mutant: custody updated in a later task |
| K32 | fix | A greater kid with the same secret is refused | mutant: `sameCallKey` check removed |
| K33 | control | The guest's original call end survives a replacement | mutant: deadline taken from the new token |
| K34 | fix | After commit no sealer references the old key; pasted text is cleared on every outcome; the owner's old raw bytes are discarded | mutant: closure retained |
| K35 | fix | An invite that removes the page's own label is refused on paste and on a fresh load | mutant: check on paste only |
| K36 | fix | Removed labels stop in the commit task with buffered audio dropped, and are never rendered again while their old broadcast continues | mutant: removal applied after the next announcement |
| K37 | fix | A reader that missed K2 and adopts K3 with the cumulative list stops both removed labels | mutant: list replaced by the last delta |
| K38 | fix | A peer already announcing the new kid before our commit is accepted with no further announcement | M4 |
| K39 | fix | A failed or obsolete reader result does not end the feed; later labels still get readers | check on today's code: `session.ts:448–449` |
| K40 | fix | `accepted`, `refreshed` and `ended` carry label, kid and epoch, for self too; acceptance counts with an invalid first snapshot | mutant: acceptance emitted after snapshot |
| K41 | fix | Retention table on a test clock: deadline written once; K3 does not extend K1; new instance hidden versus publisher gone; K2 accepted just before K3; a timer that fires late; a read pending at expiry delivers nothing; either clock ends it; `waiting_for_new_key`; one key release; no recreation | M9 |
| K42 | fix | A retained reader starts no probe, and closes when its instance ends, leaving the label waiting | M10 |
| K43 | fix | With a distinct old-key holder: a forged greater instance is never rendered; frames on the accepted path are rendered until hand over or deadline; nothing after | M10 |
| K44 | control | Token reconnect does not rotate; publishing counters survive a live reconnect; a new process mints | mutant: epoch reset on reconnect |
| K45 | fix | `leave` during a pending start, `pagehide`, and a stalled fill: tracked work settles or is cancelled, failures are reported, no timer remains | check on today's code: `bridge.ts:1190–1218` allows a pending connector |
| K46 | control | The self observer treats the session's own new generation as its own; another tab still supersedes | mutant: own epoch not updated on rotation |

**Probe gate** (slice S-G).

| Id | Kind | Asserts | Red evidence or mutant |
|---|---|---|---|
| K50 | fix | One live probe per label across two policies and across a recreated self observer | M7 |
| K51 | fix | Twelve starts per label per rolling 60 s across kids and recreated readers | check on today's code: two policies allow 24 |
| K52 | fix | The permit is released on every terminal path, close during a probe included; no refund | mutant: release missing on close |
| K53 | control | The randomized invariant with a shared gate in its model | five mutants, as C1 round 4 did |

**Owner** (slice S-O).

| Id | Kind | Asserts | Red evidence or mutant |
|---|---|---|---|
| K60 | fix | Cycle records; a label issued before can be issued in a new cycle; the old composer cannot issue; removals reach later invites; an explicit empty list is written and required; limits and kid bound checked first; stale-cycle results ignored | check on today's code: `mint_paste_label_used`, and the omitted empty list |
| K61 | fix | A recipient who never publishes stays pending and unobservable; a missing recipient stays pending though no old announcement remains; completion only on acceptance under the cycle's kid; completion with an old tab still publishing | mutant: completion inferred from announcements |
| K62 | fix | With the owner module gone, completion is unknown, never success | mutant: empty set counted complete |
| K63 | fix | An invite for a removed label is refused; a reported disclosure requires a new rotation | mutant: refusal removed |

**Page** (slice S-P).

| Id | Kind | Asserts | Red evidence or mutant |
|---|---|---|---|
| K70 | fix | One presented source per label; a probing reader makes no player and no audio graph; an old detach cannot remove a successor; hand over on acceptance for audio-only, invalid catalog and no next frame; one audible source; buffered audio removed in full | M8, and check on today's code for the canvas removal at `app.ts:242–260` |
| K71 | fix | The states and their copy exist: `close_old_tab`, `waiting_for_new_key`, `removal_pending`, `removal_completion_unknown`, `publish_failed` | check on today's code: `page/copy.ts` has none of them |
| K72 | fix | A replacement pasted into the box is staged and adopted; the box is cleared; no key material in any log line or request | mutant: fragment logged |
| K73 | control | The video-only player presents after a hand over (watch suite) | mutant: player created hidden |
| K74 | fix | A rejoin with a replacement shows the close instruction before joining, with nothing announced | mutant: instruction tied to observed segments |

### 8.4 Browser fixture (slice S-X)

All runs go through the real relay build of 7.1 on the candidate page artifact.

Common to every run, answering finding 14 point by point:

- **Seal-to-output identity.** Each publisher puts its label, kid and a frame counter into its media: drawn into the video, and as a tone pattern in the audio. A reader's presented output therefore says which generation it came from.
- **Live baseline.** Each run opens with a period on the old key in which every pair's counters advance. A run whose baseline does not advance is void, not passed.
- **Positive old-reader control.** One extra reader keeps only the old key. It must see the old generation stop and must present nothing of the new one.
- **Two-hop counts** from before the rotation, through retirement, until the old generation has drained, at the reader and at the publisher, by generation, track and key.
- **Sustained convergence.** After the switch there is an observation period of fixed length, set before the run. In each of its sampling intervals the decoded and the presented counters must advance, for audio and for video, for every reader and publisher pair that holds the current key, and the catalog must be present. One audio group is not convergence.
- **Quiescence.** In the last interval no FETCH is opened anywhere.
- **Sanitized receipts.** Allow-listed counter events only. The stored output is scanned for the secret and fragment markers, with a deliberate-leak control proving the scan works.

| Id | Scenario |
|---|---|
| KB1 | Three participants. The owner removes one. Both others receive the replacement and adopt. The removed one keeps publishing |
| KB2 | Two publishers adopt at times the script forces apart, with the replacement delivered by paste after the delay. During the stagger the earlier adopter reads the later one through retention and the later one cannot read the earlier. Then both converge |
| KB3 | One participant never adopts. At the real 600 s the adopter drops the old sink and shows `waiting_for_new_key`. The adopter's tab is hidden for part of the interval. Repeated for any later candidate that changes timing or lifecycle |
| KB4 | I1: paste into an open page, with the network record, the profile inspection, the fresh admission and the old-tab check of 8.2 |
| KB6 | A rejoin in a new tab with the old tab left open. The instruction is shown. The old tab keeps publishing under the old key, which demonstrates the stated limit. The owner's completion is reached through the new tab |
| KB7 | The owner issues to two recipients. One never appears. Old announcements end. Completion stays pending that one |

I3 is KB1 to KB4 in Firefox, already inside the 28.

### 8.5 Closing `mjolnir-rurh.9.2`

The bug closes only when **both** hold, on the candidate artifact, through the real relay:

1. the two-hop request counts are within the ceilings of 8.1 in every S-M cell of the chosen plan and in every KB1 and KB2 run; and
2. sustained convergence, as defined in 8.4, holds in every KB1 and KB2 run.

A clean teardown, a quiet console, an absence of warnings, or timers cleaned up are not evidence and close nothing. If the product path still walks at either hop, the bug stays open whatever else passes.

---

## 9. Slices

### 9.1 Order

```
S-M  measurement ──────────────┐
S-G  probe gate ───────────────┤
S-I  interfaces and runner ────┼─► S-B bridge ─┐
                               └─► S-S session ┴─► S-O owner ─► S-P page ─► S-X acceptance
```

S-M, S-G and S-I can start now and do not depend on each other. This matches the review: measurement only, and the gate once its contract has mutual exclusion and cancellation. S-B waits for S-M's result and S-I's types. S-S needs only S-I and can proceed beside S-B against fake ports, as `call/session.test.ts` already does. S-O needs S-S. S-P needs S-B, S-S and S-O. S-X needs everything.

### 9.2 File ownership

No file appears twice. Paths are under `clients/call-crypto/` unless they start with `spikes/` or `native/`.

| Slice | Owns | Tests it owns |
|---|---|---|
| **S-M** | `spikes/fixture/c4-hop/**`, `spikes/complete/c4-hop-finding.md`, its logs | the H cells |
| **S-G** | `reader-policy.ts`, new `label-probe-gate.ts`, `scripts/c4-tests.d/gate.txt` | `reader-policy.test.ts`, `reader-policy.random.test.ts`, new `c4-gate.test.ts` (K50–K53) |
| **S-I** | new `call/rekey-types.ts` (types only), `call/lifetime.ts`, `scripts/test.sh`, `scripts/test-watch-pinned.sh`, `scripts/c4-tests.d/README` | new `call/c4-lifetime.test.ts` |
| **S-B** | `bridge.ts`, new `subscription-plan.ts`, `owned-reader.ts`, `pinned-support.ts`, `scripts/c4-tests.d/bridge.txt` | `c4-backfill.pinned.test.ts`, `bridge.pinned.test.ts`, `c2-review.pinned.test.ts`, `c2-errors.pinned.test.ts`, `lite06.pinned.test.ts`, `session-close.pinned.test.ts`, `c5-tamper.pinned.test.ts`, `c5-order.pinned.test.ts`, `owned-reader.pinned.test.ts`, new `c4-plan.pinned.test.ts` (K01–K15), new `c4-fence.pinned.test.ts` (K20, K22, K25) |
| **S-S** | `call/session.ts`, `call/admission.ts`, `call/credential.ts`, `call/invite.ts`, new `call/replacement.ts`, new `call/custody.ts`, new `call/retention.ts`, `scripts/c4-tests.d/session.txt` | `call/session.test.ts`, `call/call.test.ts`, new `call/c4-session.test.ts` (K21, K23, K24, K26, K30–K46) |
| **S-O** | `call/owner-invites.ts`, `call/owner-token.ts`, new `call/owner-cycle.ts`, `scripts/c4-tests.d/owner.txt` | new `call/c4-owner.test.ts` (K60–K63) |
| **S-P** | `page/ports.ts`, `page/call-session.ts`, `page/app.ts`, `page/copy.ts`, `page/video-player.ts`, `page/style.css`, `page/index.html`, new `page/label-sink.ts`, `scripts/c4-tests.d/page.txt` | `page/ports.test.ts`, `page/video-player.pinned.test.ts`, new `page/c4-page.test.ts` (K70–K72, K74), K73 in the watch suite |
| **S-X** | `spikes/fixture/c4-accept/**`, `spikes/complete/c4-accept-finding.md`, its logs | KB1–KB7 |

`manifest.ts` and `manifest.test.ts` are owned by no slice and are not edited. `OwnerCall` lives in `call/credential.ts`, so its `rotate` is written in S-S and used by S-O.

S-B is one slice with three ordered steps, each its own reviewed commit: (1) the subscription plan, (2) fence, finish and cancellable start in `EncryptBridge`, (3) events, retained mode and time checks in `DecryptBridge`. Step 1 alone is the first-release cut of section 10.

### 9.3 Interfaces frozen in S-I, before S-B and S-S begin

`call/rekey-types.ts` holds types only and changes afterwards only by review:

- `Staged`, the refusal reasons of 1.2, and the commit outcomes `adopted | stale | left`;
- `LocalSourcePort` and `GenerationPort` with `start(live)`, `fence()`, `retired`;
- reader events `accepted | refreshed | ended` with label, kid and epoch;
- `LabelSinkPort` with identity-checked attach and detach;
- `SessionClock`: monotonic time, wall time, and a cancellable timer;
- `Custody`: current key, retained keys with their deadlines, and a count of sealers per key;
- `Lifetime` with tracked asynchronous work and a settle report.

### 9.4 Runner integration

`scripts/test.sh` names its test files one by one. A new file is type-checked and never run unless it is added, which is how `c4-backfill.pinned.test.ts` sits today. S-I changes the script once, and no other slice edits it:

- `c4-backfill.pinned.test.ts` is added by name;
- a step runs every `c4-*.pinned.test.ts` under bun and every `call/c4-*.test.ts` and `page/c4-*.test.ts` under node and bun, and the type-check step includes them;
- each slice lists its test files and their expected executed counts in its own file under `scripts/c4-tests.d/`. The runner prints the executed count per file and fails if a listed file is missing, ran no test, or ran a different number.

The watch suite stays separate (`scripts/test-watch-pinned.sh`, frozen `MOQ_ROOT`, its own bun version) and is reported on its own line. That script already runs `page/video-player.pinned.test.ts`, the file S-P adds K73 to, so K73 needs no runner edit.

Each slice delivers: its red log, its green log with executed counts, its mutant log, and the repeats of 6.4 that its files can disturb.

---

## 10. A first-release cut, if protected rooms ship before removal exists

All three phenomena of section 5 occur without any rekey. S0 measured the walk on a **plain join** with `START` held (J2), the burst on a camera-style change after quiet (Q1), and the burst on a lost group (P5). A first release needs them bounded whether or not a participant can ever be removed.

**The smallest subset:**

1. **S-M**, the relay-hop measurement.
2. **S-I's runner change only**, so the transport tests actually run.
3. **S-B step 1**: `subscription-plan.ts` and its use at the four subscription sites in `bridge.ts`, plus declared gaps in the publisher pump if S-M selects them. Tests K01, K03–K10, K12, K14, K15.
4. The repeats of section 6.4 and the candidate-artifact checks.
5. A browser run of plain joins, quiet changes and losses against the ceilings of 8.1 with sustained convergence, in both browsers.

**Not needed:** `stage`, `commit`, generations, retention, the probe gate, sinks, owner cycles, any new page state or copy. K02 and K11 concern a new generation and wait for rekey.

**What it changes in the page artifact:** the bundled bridge code only. Subscription options per phase and class, and possibly how the publisher creates groups. No HTML, style, copy, header or policy change. The bundle hash and build id change, so the artifact is produced again and its hash is supplied on the next controller deploy. If S-M selects option R-b, there is also a relay deploy and no further page change.

**What it leaves open:** without removal, the only way to exclude someone is to end the call and start a new one, and the product must say so. `mjolnir-rurh.9.2` names retirement churn, so the cut can evidence joins, quiet and loss but not retirement. Whether to split that bug is the owner's call (D6).

---

## 11. Owner decisions

Round 1 listed eleven. The review settled six as engineering, and they are removed: the probe allowance is shared and serialized (was 1); the old tab gets instructions and no stop mechanism for now (4); self-removal is refused everywhere (5); old tracks are finished, not aborted (8); the bug's close rule is 8.5 (10); the real expiry runs once per candidate (11).

What remains, in plain words.

### D1. Stop the old key before the new one is announced? **Security decision.**

- **Yes (AM-1).** The moment your page accepts a new key, it stops sending under the old one. Others lose your audio and video for the short time your page takes to start sending under the new key. If that start fails, you are silent until it succeeds, and the page says so. Nothing you say after accepting can be read with the old key.
- **No.** Your page prepares the new stream first and switches in one step, so others usually lose nothing from the switch itself. While it prepares, you keep sending under the old key and a removed person keeps being shown, for as long as preparing takes, up to a fixed deadline.

Recommendation: **yes.** Reviewer: stop even on a pending or failed start; the review's first repair was the second option with the first as its fallback. Needs approval because it changes accepted spec wording.

### D2. A removed person keeps relay access until their token expires. **Security decision.**

Removing someone changes the key. It does not cancel their room token. Until that token expires they can still connect, see who is present and when, receive the encrypted traffic they can no longer read, and send old-key media, which everyone who has adopted ignores. For 10 minutes they can also forge old-key media on a path an adopted reader still retains (4.4).

- **Accept and disclose.** The owner's screen says so when removing someone.
- **Hold removal until tokens can be revoked.** Removal does not ship until a relay-side revocation exists. That is separate work.

Recommendation: **accept and disclose.** Reviewer: the same; revocation is separate scope.

### D3. If no nonzero media budget can be kept within the ceilings. **Conditional, after S-M.**

- **Keep a nonzero budget and fix the cause** (declared gaps, and D5 if the relay is the cause). Late audio and video inside 120 ms keep being played. More work before the bug can close.
- **Set the media budget to 0 (AM-2).** No request storm is possible. Any audio or video group that arrives after the next one is dropped. On a lossy network that is audible; the I8 run with a zero window delivered 7194 of 9000 audio frames.

Recommendation: **the first.** Take AM-2 only if D5 has no acceptable option. Reviewer: the delay is engineering, but dropping required recovery or changing the late-join guarantee needs explicit review. Not a security decision.

### D4. How much of the old key a reader keeps during the 10 minutes.

- **One retained stream per person, selection frozen (proposed).** Simple, and the least exposure to old-key forgery. Two visible costs: a person who reloads on the old invite during those minutes goes dark to everyone who has moved on, and a person who lags two replacements behind goes dark until they catch up.
- **Keep looking for old-key streams and keep each skipped key for its own 10 minutes.** Fewer blackouts for people who lag or reload. More old-key readers alive, more probing, and more room for a removed person to inject.

Recommendation: **the first.** Reviewer: one retained reader is permitted; document the skipped-middle outage and let the owner assess continuity. The forgery side makes this partly a security decision.

### D5. If the relay itself starts walks. **Conditional, after S-M.**

The options are R-a to R-e in 7.6. In short: turn late delivery off for the affected track class; patch the relay we vendor and redeploy it; move to a newer upstream revision; or change the wire version.

Recommendation: **R-a for manifest, catalog and null-timescale tracks**, where it costs nothing; **R-b for media** if measurement shows the relay walks there. R-c and R-d reopen every accepted pinned result and are a last resort. Reviewer: keep the pin and lite-06 for measurement, require proof before promising sufficiency, and note that a wire change reopens the compatibility gates.

### D6. Ship protected rooms before removal exists?

- **Yes, with the cut of section 10.** Rooms are protected and joins are bounded. To exclude someone the owner ends the call and starts another. The bug stays open, or is split so that its join part can close.
- **No.** Nothing ships until the whole of C4 passes.

Recommendation: **yes, if S-M yields an eligible plan.** The cut is needed either way and its page change is small. The review did not address this.

### D7. What an owner sees after reloading in the middle of a removal.

After a reload the page holds no key and no record that it was an owner.

- **A standing notice on every page without a credential (proposed):** "if you were removing someone, whether that finished is unknown". Nothing is stored. Guests see a line that does not concern them.
- **A non-secret marker kept in the tab's history state.** Only an owner in mid-removal sees the notice. The browser's session file then records that this tab owned a call with a removal pending, and the C3 persistence scan is repeated.

Recommendation: **the first.** The review asked only that unknown be shown beside invite-needed. The second option adds stored data, so it touches the persistence limits.

---

## 12. What is still unverified

Each is relied on somewhere above. Each has the test that settles it.

| # | Assumption | Settled by |
|---|---|---|
| A1 | `START` can lose the race in a real call, and how often | S-M, cells with natural order, at both hops |
| A2 | A live-edge range gives 0 prefix FETCH at the reader hop over a real relay, as it does in memory | S-M H-J, H-G |
| A3 | The relay treats an unknown upstream start as 0 and walks. Read, not run | S-M with `START` held at the publisher |
| A4 | The reader's budget and a named start reach the publisher's side of the relay | S-M: the SUBSCRIBE the publisher receives |
| A5 | A publisher's max age bounds a walk at every hop, and is why the manifest never walked | K14; S-M publisher variant with max age 0 |
| A6 | A named time start at the mark group travels, sets the floor while `START` is pending, and re-offers the equal group | K06; S-M H-R |
| A7 | `appendGroup` declares the gap, and the timestamp converts to the exact key for microsecond media, millisecond catalog, null and nonstandard scales | a conversion test per scale in K04; where it is not exact that class keeps `createGroup` |
| A8 | Declared gaps hold a loss in transit, not only a publisher abort, within `LOSS_CEILING` | S-M H-L |
| A9 | The relay forwards declared gaps before a racing FETCH | S-M H-L |
| A10 | What closing a broadcast does to a finish still queued, and what a reader behind a relay sees for finish versus abort | K22; S-M H-E |
| A11 | The pinned group writer discards the output of a seal that was in flight when its group was aborted | K20 |
| A12 | One long-lived local broadcast can feed successive generations, and a pump that starts late still gets a catalog written long before | K26, K08 |
| A13 | A player created at acceptance, not before, gets catalog and media from the mirror | K70, K73 |
| A14 | The either-clock rule ends retention correctly across page suspension | K41; KB3 with the tab hidden |
| A15 | The manifest's effective budget is already 0 today | K14 with a manifest-shaped track |
| A16 | The relay artifact matches the source that was read | S-M step 0 |
| A17 | The relay build exposes subscribe and fetch events. If not, only publisher-side counts and forced order are evidence | S-M step 0 |
| A18 | Phenomena A to C explain the stretches without frames and the audio that did not converge in the I6 and rekey logs | Not assumed by the close rule. 8.5 measures convergence directly |
| A19 | Firefox behaves as Chromium does through all of this | the Firefox half of the 28 runs |
| A20 | A replacement is delivered over a channel the recipient trusts | Not testable. A stated limit (4.2) |
| A21 | `parseInvite` bounds the kid so that overflow is refused | K30 |
| A22 | The self observer can tell its own new generation from another tab's | K46 |
| A23 | In-process fixtures and the wire differ under a live-edge range only as P2 shows | the wire twins K06–K10 beside the in-process repeats |
| A24 | Ceilings of 2 per lost group and per media resumption are attainable at the pin | S-M. If not, the work returns for review with the ceiling unchanged |

---

## 13. Not in this contract

- Token revocation at the relay (D2).
- A same-origin stop signal for old tabs (4.7).
- Any change to `manifest.ts`, to the 120 ms window, or to the C1 limits other than the shared gate.
- Native helper work (H1, H2) beyond the one cross-check per scenario in S-M.
- Any latency or stall bound.
