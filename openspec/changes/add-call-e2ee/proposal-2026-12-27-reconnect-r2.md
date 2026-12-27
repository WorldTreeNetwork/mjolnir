# Automatic reconnect in the call page, round 2

**Status: PROPOSED.** Design only. No product code changed. This replaces [`proposal-2026-12-27-reconnect.md`](proposal-2026-12-27-reconnect.md) (round 1), which was sent back by [`reviews/2026-12-27-reconnect-proposal-review.md`](reviews/2026-12-27-reconnect-proposal-review.md). It can be read without round 1.

It is part 1 of the split of the C4 work. Part 2 is [`proposal-2026-12-27-relay-removal.md`](proposal-2026-12-27-relay-removal.md), revised separately; §8 covers where the two meet. Changing the room key during a call is parked and not designed here.

## How to read the evidence

- **[read]** I read the named source this round. **[run]** I ran it locally; the three runs are in [`reviews/2026-12-27-reconnect-r2-probes.log`](reviews/2026-12-27-reconnect-r2-probes.log) with their sources beside it. **[review]** The reviewer ran or read it and I rely on that. **[inferred]** I concluded it and did not run it. No browser, relay, deploy or production request was made.
- `C/` is `clients/call-crypto/`. `S` is `specs/call-e2ee/spec.md` in this change. `C3` is `amendment-2026-12-06-h264-c3.md`. `R` is `openspec/specs/relay-room-auth/spec.md`. `JS/` is the JavaScript tree of the pinned moq revision `4a6f522` as installed in `C/node_modules/@moq/`. `F1`–`F12` are the review's findings.
- Words used below. A **generation** is one run of the page's encrypting publisher; it is announced as `<label>/<opaque>/<epoch>` and the **epoch** is its identifier. A **reader** is the page's per-person receiver. A **round** is one pass over the configured relays, one dial each. A **handoff** is replacing a healthy connection with a new one. The **host** is the person who started the call; the **owner** is the project owner who decides.

## 1. What changed since round 1

1. **Smaller first version.** Slice 1 only makes the page dial again by itself, fixes the dead Reconnect button, and reports why a connection ended. Pausing on expiry, the guest's fresh invite, pacing across several relays and second-device ordering are later slices (§6, §7).
2. **A reconnect publishes under a fresh generation.** Round 1 kept the generation and assumed the old connection was gone at the relay before the new one announced. That assumption was false (F4, F5), and the relay does not move a held subscription to a publisher's new session (R:251, measured). A fresh generation gives every other page a new announcement to follow, whatever the relay still holds. Camera and microphone are not restarted (§5.1).
3. **Readers are told the connection is gone.** Withdrawing announcements does not make a reader let go of the stream it had accepted [review, F5]. The reader gets one new operation, `offline()` (§5.3).
4. **The guest's way back is a new join, not a refresh.** Today's Refresh refuses a normal fresh invite [run, E4]. §7.2 gives the whole sequence.
5. **Claims dropped:** that a second device always wins (F9), that a reconnect never overlaps the old session (F4), that the same key is enough for a guest refresh (F2), that a relay restart is observable as such (F8), that publisher counters continue across a reconnect (F10).
6. **One precondition outside this series:** the reader defect `mjolnir-a8tt` (§4).

## 2. Today, as the review confirmed it

A lost connection destroys only the connection. The room key, the admission token, the publisher, the captures and each reader's accepted epoch, marks and decrypted mirror stay in page memory [review, "Factual checks"]. The defects:

- **G1. Nothing dials again.** After a loss the page shows "Lost the connection to the relay." and waits for a click (`C/call/session.ts:324–331`, `C/page/app.ts:213,281`) [read].
- **G2. The Reconnect button can be dead.** `reconnect()` returns the pending join or `false` (`C/call/session.ts:390`). A first join whose dial failed has cleared itself (`:352–355,366–369`), and nothing calls `join()` again (`C/page/app.ts:285`) [read]. The host's only exit is Leave, which zeroes the room key (`C/page/app.ts:355`).
- **G3. Readers probe a dead connection** and build a delay of up to 60 s that a later announcement does not clear [review: retry times 3, 9, 21, 45, 93 s after immediate failed probes].
- **G4. The host's call ends at the second the host's token expires**, and the key is destroyed (`C/page/app.ts:288–301,355`, `C/call/admission.ts:49–52`) [read].
- **G5. The reason for a close is discarded** (`C/call/session.ts:309–330`) [read], although the pin delivers it: `closed` resolves `null` for a clean close and an error carrying the relay's code otherwise (`JS/net/src/lite/connection.ts:238–242`, `JS/net/src/error.ts:577–581`) [read].

## 3. Every finding, and what changed

| Finding | What changed | Where |
|---|---|---|
| **F1 P0** pending track retry silences a reader after same-epoch re-acceptance | Not designed here: `mjolnir-a8tt`, in progress elsewhere. Stated as a precondition with the property relied on and a gate test that runs through this design's own `offline()` path | §4, test B2 |
| **F2 P0** fresh guest invite cannot follow the recovery path | Guest recovery is "new invite = new join": validated before the page leaves its state, then leave and join as a new participant. Refresh stays for a same-label token only. Same-label reissue rejected, with reasons | §7.2 |
| **F3 P1** close lost before install or blocked behind media | Each dial latches its end the moment it resolves; a connection already closed is never installed. Loss handling awaits nothing. Publisher work is one serial queue. `join()` resolves at connection plus generation; media is not awaited | §5.2, §5.6, T1, T2, T5 |
| **F4 P1** abandoned dial can attach; refreshed token can miss handoff | Each dial has its own input, abort signal, the pin's timeout and the admission revision it used. An expiry applies only to that revision. Slice 1 keeps today's manual handoff; a handoff triggered by a refreshed token is slice 2 | §5.2, §5.5, §6, T12, T13 |
| **F5 P1** withdrawal cannot guarantee quiet or recovery | Reader `offline()`: empties the candidate set in one step, ends the live probe and the accepted session once, keeps epoch state and budgets. The other side no longer depends on a withdraw and announce pair, because the returning page announces a new epoch | §5.1, §5.3, B1, B3, browser C2 |
| **F6 P1** one failed reader stops discovery | The feed no longer returns on a failed or pending reader, evicts a failed one and retries it, validates a path before storing it, reconciles each reader independently | §5.7, T17 |
| **F7 P1** expiry needs a hard boundary and a media policy | Slice 1 keeps today's end rule and adds the gates that make it hold across sleep and late results. The pause is slice 2, anchored to expiry plus 30 minutes, with capture released and the exact amendment text. Screen sharing stops on a loss. Explicit resume uses the last chosen camera and microphone state | §5.5, §5.6, §6 |
| **F8 P1** refusal pacing and failover | Causes are classified at both boundaries from the pin's typed errors. A clean remote close is an ordinary loss. No "restarting" cause. Rounds are rate-limited across hints and clicks, opaque repeated failure drops to a slow tier, automatic rounds stop after 30 minutes without a connection. Rotation across relays is slice 4 | §5.4, T11, T12, T15, §7.3 |
| **F9 P1** UUID order cannot identify the newest device | No claim about which device wins. The only ordering this design relies on is two epochs minted by the same page, which holds across a backwards clock step [run, E1]. A guard keeps a reconnect from overtaking another device that authenticated while the page was offline. Honest recovery for a device that stays behind is slice 5 | §5.1, T8, §7.4 |
| **F10 P1** frame counts miss stale playback, resets, back-fill storms | Publisher continuity is no longer claimed, so those tests are replaced by "old generation retired, new one separate". Receive-side tests run on a real two-connection lite session and count FETCHes against a limit fixed before the run. Browser checks observe the accepted epoch changing, which stale media cannot produce | §9, B4, B5, C1, C2 |
| **F11 P2** browser checks can pass without the event | Each check names the event it must observe: a confirmed close, a cause counter, a client dial counter, an epoch change. The leave-page prompt is best effort and not asserted. Host and guest get different instructions | §5.8, §9 |
| **F12 P2** commits not independently green | Ten commits for slice 1, bridge before reader wiring, publisher lifecycle before the supervisor, the supervisor behind a default-off switch until the page commit, state text and `typecheck-page.sh` with each interface change | §10 |

Nothing in the review is disputed. Two findings are answered by removing the thing they tested: F10's publisher half and part of F5.

## 4. Precondition: `mjolnir-a8tt`

**Not designed here.** Another agent is repairing it in `C/bridge.ts` and `C/owned-reader.ts`.

**Where reconnect meets it.** A page that loses its own connection reconnects and accepts every other person's *unchanged* epoch again. That is same-epoch re-acceptance, the path F1 breaks. Slice 1 makes that path frequent. The pages that did not drop are not exposed through this path: they move to the returning page's greater epoch, and accepting a greater epoch releases the old epoch's marks and budgets (S:24).

**The property reconnect relies on.** For a reader and an accepted epoch E: after the accepted session ends for any reason and E is accepted again, every track named in the first manifest applied in the new session either has a live subscription or a scheduled retry that will start one within the policy's own budget. A retry grant left pending by the earlier session is consumed by a start that creates the track's entry in the new session. A due manifest retry is consumed on re-acceptance. E's consuming generation, marks, mirrors and budgets are unchanged.

**The test that proves it (B2 in §9).** Real pinned bridge and policy, in process. For each track in {`video`, `bridge.tracks`}, each failure count in {6, 7} and each re-accept time in {before the retry is due, 61 s later}: inject that many authentication failures on the track, end the session through `offline()`, advance the policy clock, reconcile the same path, write one new frame with a payload not written before. Assert that this frame reaches the mirror, that the count of opens equals the count of starts the policy charged, that the mark did not go down, that the mirror and the consuming generation are the same objects, and that no frame below the mark was delivered. On today's code the 7-failure rows fail: seven opens, no active track, silence [review, F1]. This test is in this series so the gate does not depend on how the repair's own tests are written. The supervisor commit (R8) does not merge before it passes.

## 5. Slice 1: redial

### 5.1 A reconnect carries a fresh generation; captures stay

**Rule.** Every connection after the first is given a generation no earlier connection announced. The old generation is retired at the loss. The new one starts once the new connection is installed and the guard below has passed.

**Why.** After a loss the relay may still hold the old session until its own idle timeout, while the page already dials again. Two sessions then hold the same path. The relay does not bridge them: a subscriber that keeps its subscription "receives nothing from the new session… and nothing prompts it to resubscribe" (R:251), and the pin reports no announcement change when availability is unchanged [review, F5]. With the same epoch the other pages can be left on a dead session with no event to act on. A new epoch is a new path that only the new session serves, so every other reader gets an announcement and follows the ordinary "greater epoch" rule (S:22).

**Evidence.**
- [run, E2] Real pinned bridges: a second `EncryptBridge` with a new generation was started over the *same* live plaintext broadcast and tracks. A reader that had accepted the old epoch, and was never told the old path was withdrawn, accepted the new epoch 11 ms after its announcement and received frames written after the swap, with no duplicate.
- [run, E1] Four epochs minted by one page stayed strictly increasing while the wall clock was moved back five minutes between them. The UUIDv7 state is per module and advances a sequence when the clock does not (`uuid/dist/v7.js:3–29`) [read]. This is the only ordering relied on: this page's new epoch against this page's old one.
- [read] `retire()` withdraws the announcement from the page's outgoing origin synchronously (`C/bridge.ts:447–472`), so a connection dialed after a loss cannot announce the retired generation.
- The spec allows it: "A live reconnect MAY retain the generation" (S:151). It is not required to.

**What it costs, stated.**
- The other pages restart that person's playback as for a late joiner. In E2 the new generation first re-sent the newest group that was still in the local track (frames the reader had already shown), then new frames. With real encoders the visible effect is a short freeze or a repeat of under one keyframe interval [inferred; browser C1 records it].
- The other pages' replay marks for the old epoch are released when they accept the new one. That is the existing rule for any greater epoch (S:24).
- If the old generation was retired while a reader was still probing the old path, that probe runs to its 1.5 s deadline first [run, E2 second variant: 1.5 s].

**How, without touching the camera.** Today one factory builds the plaintext Hang broadcast and the encrypting bridge together, and capture slots hang off the same lifetime (`C/page/ports.ts:294–337`, `C/call/session.ts:523–547,613,710`) [read]. The port splits in two:

```ts
interface Publisher { generation(at: Attempt): Promise<Generation> }      // the plaintext broadcast; captures and encoders attach here
interface Generation { readonly epoch: string; onFailed(fn: () => void): () => void }   // one encrypting bridge, retired via its Attempt
```

The core holds a publisher lifetime with a generation lifetime under it. A renewal closes the generation lifetime (retire) and opens a new one. The self reader is built for one epoch; the retired generation's self reader is kept until the next generation starts, for the guard below. Supersession still closes the whole publisher, as today. Screen sharing is the exception: it is stopped at a loss and needs a click to start again (F7; owner decision 2).

**One guard, so a reconnect does not take over from another device.** A fresh epoch is greater than every epoch minted earlier, including that of a second device that joined with the same invite while this page was offline. Unguarded, the returning page would silently take publication back from the device the person had just moved to. So the retired generation's self reader goes `offline()` with the other readers and stays, and at install the page waits for the new connection's initial announcement set, for at most 3 s, before it starts a generation. If that set holds no own-label epoch above the retired one, the generation starts at once; the page's own old path is equal, not above. If it holds one, the self reader probes it first. An instance that authenticates leaves this page superseded with no generation, as if it had never dropped (S:22, S:49–53). One that fails or times out does not, and the generation starts. A relay that announces forged greater paths can delay this page's publishing by the probe time; it cannot supersede it.

**Not established.** E2 used raw pinned tracks, not Hang's `Publish.Broadcast` with live encoders. Browser check C1 is the first evidence for that. If it fails, the fallback is to restart the whole publisher on reconnect, which is today's `resume()` path and re-requests camera and microphone.

### 5.2 One supervisor owns dialing

`CallSession` in `C/call/session.ts` gets one supervisor. It is the only caller of the dial port.

**A dial is an attempt.** Each has its own input, its own `AbortController`, a time limit and the admission revision it presents (§5.5). The limit and the signal are passed to the pin, which already closes whatever it opened on either and aborts a connection that settles late (`JS/net/src/connection/connect.ts:286–298,350–394`) [read]. The port changes shape and never throws:

```ts
type Cause = "lost" | "refused" | "expired" | "busy" | "incompatible";
dial(url: string, input: I, o: { signal: AbortSignal; timeoutMs: number }): Promise<{ ok: true; transport: Transport } | { ok: false; cause: Cause }>;
interface Transport { close(): void; readonly closed: Promise<Cause> }   // never rejects
```

**The end of a connection is latched.** In the same turn in which a dial resolves, the core subscribes to `closed` and records the cause on the connection. A connection with a recorded cause is never installed. If the cause arrives after the install, the same handler finds the connection current and runs the loss step. Both orders are covered; today the first one yields `connected` with a dead transport [review, F3].

**The loss step is synchronous and awaits nothing.** In order: clear the current connection and close its lifetime (feed, input, transport); call `offline()` on every built reader and the self reader (§5.3); retire the generation; stop screen sharing; record the cause, report the state, schedule the next round. It does not wait for the announcement feed, the publisher or a media permission, so none of them can hold it [F3].

**A late result is fenced three ways:** the attempt must still be the current one, the session must be open, and the admission must still be usable at install time (§5.5). Otherwise the transport and its input are closed and nothing is reported.

**What starts a round:** the schedule's timer, the Reconnect now button, the browser's `online` event, the tab becoming visible, and a change of admission. The last four reach the core through one small port, `wake(fn)`, so the core still touches no browser API. All of them fold into the single pending round, and no round starts within 2 s of the previous one, whatever asked for it [F8].

**The button is never dead (G2).** With no connection it starts a round now, including after a first join that never connected. With a healthy connection it does today's make-before-break handoff unchanged, including `reconnect_kept` when the new dial fails (`C/call/session.ts:397–413`), and then renews the generation on the new connection once the old one is closed. If the publisher failed to start, the same button retries the publisher in place, with or without a new dial.

**`join()`** resolves `true` when a current connection is installed and a generation is ready on it. It no longer waits for camera and microphone, which are reported separately as today; a permission prompt nobody answers cannot hold it [F3]. It resolves `false` on Leave, on the call's end, or on `incompatible`.

### 5.3 Readers: `offline()`, then reconcile

`DecryptBridge` gets one method, and the `Reader` port exposes it:

1. Empty the candidate set with a single `reconcile([])`. An empty set is a valid answer (S, "Adapter states"), and one call cannot start a probe between two withdrawals, which per-path `withdraw` can [review, F5: two withdrawals called the offline connector once].
2. End the live probe, if any, as "ended before an authentic frame". The spec counts that as a timeout (S:22). Cost: that one epoch waits up to 3 s after the reconnect, at most one epoch per loss.
3. End the accepted session through the bridge's existing `#endSession` path, once. This is what makes the same epoch eligible again; a withdraw alone leaves the reader on "ready" with no eligible candidate [review, F5].
4. Keep everything else: the epoch's consuming generation, marks, mirrors, track budgets and pacing.

With no candidate available the bridge does not call its connector, so the outage spends no probe budget and builds no backoff (G3).

The core calls `offline()` in the loss step and also at a handoff, before the new connection's feed delivers anything. On the new connection the existing rule applies unchanged: once the announcement stream reports its initial set complete, each reader is reconciled with the complete active set (`C/call/session.ts:457–469`, S:141). Deferred self-reader events are fenced by connection as well as by generation; today they are fenced by generation only (`C/call/session.ts:476–483`) [F5].

One existing delay is kept and not changed here: a reader whose accepted session ended twice in a row within 10 s of starting waits 3 s, doubling to 60 s, before trying that epoch again (S:22). On a link that drops every few seconds, a person can show as waiting for up to a minute after the last reconnect.

### 5.4 Causes and pacing

The adapter maps the pin's own values, at a failed dial and at a close alike. The core sees the five codes and nothing else: no error object, message, URL or close reason.

| Cause | From | The supervisor |
|---|---|---|
| `lost` | A clean remote close, a transport error, a timeout, anything unlisted | Retries on the schedule |
| `refused` | Session code `Unauthorized` 0x2 or `MalformedAuthToken` 0x16 | Goes to the slow tier at once; state `relay_refusing` |
| `expired` | `Expired` 0x18 | Does not dial again with that admission revision (§5.5) |
| `busy` | `TooManyRequests` 0x7 | Retries on the schedule, starting at 5 s |
| `incompatible` | `Version` 0x15, or no WebTransport in the browser | Stops. Only a current page can help |

There is no `restarting` cause: a relay shutdown reaches the page as a clean close, the same as other closes [review, F8]. A close the page made itself never reaches this table; it is fenced by identity. The page does not infer removal or restart from any code.

| Name | Value | Meaning |
|---|---|---|
| `RETRY_BASE_MS`, `RETRY_MAX_MS` | 500, 15 000 | Delay after the n-th failed round: 500 ms doubling to 15 s |
| Jitter | uniform between half the delay and the whole delay | Pages in one room do not dial in the same instant |
| `STABLE_MS` | 30 000 | Only a connection that lasted this long resets the delay |
| `MIN_ROUND_GAP_MS` | 2 000 | Floor between round starts, for timers, hints and clicks alike |
| `SLOW_AFTER_MS`, `SLOW_MS` | 120 000, 60 000 | After two minutes with no installed connection, or at once on `refused`, the delay is 60 s with the same jitter |
| `AUTO_STOP_MS` | 1 800 000 | After 30 minutes with no installed connection automatic rounds stop. Reconnect now, or the tab becoming visible, starts them again |
| `DIAL_TIMEOUT_MS` | 10 000 | Per relay address |

The slow tier and `relay_refusing` hold until a connection is installed or the admission revision changes; a later opaque failure does not put the page back on the fast schedule [F8]. Traffic this allows, per page with one relay: at most about 20 rounds in the first two minutes, then at most 120 rounds an hour (80 on average), so under 80 rounds before the 30-minute stop, each round at most two WebTransport opens, because the pin may start a second open when the first has not opened in 500 ms (`JS/net/src/connection/connect.ts:24–32`) [read]. `AUTO_STOP_MS` bounds an unattended page even when an invite's outer `exp` is wrong, since that field is not authenticated [F8].

Production configures one relay. With several, slice 1 tries them in today's order within a round and promises nothing more (§7.3).

### 5.5 Admission and deadlines: today's end rule, made to hold

Slice 1 does not change when a call ends. The host's call still ends at the host's token expiry, and a guest's at the guest's fixed deadline (C3 §3 item 5). What slice 1 adds is that redial cannot cross those lines.

The core's `token()` becomes a two-method source. The library knows nothing else about where admission comes from, and nothing about any identity provider:

```ts
interface AdmissionSource {
  /** The token for the next dial and its revision, or null when none may be used now. Never throws. */
  current(nowSec: number): { token: string; rev: number } | null;
  /** Called when current() may have changed. Returns a disposer. */
  onChange(fn: () => void): () => void;
}
```

Today's source wraps `Admission` (`C/call/admission.ts`): `current` is null once the token has expired or the call's deadline has passed on the page's clock; `rev` increases with every accepted refresh. A later provider that can obtain a token without a paste implements the same two methods.

- **Checked before every dial and again before every install.** A dial that was pending across the deadline is closed, not installed.
- **Checked first on every wake.** The page's own deadline check runs on the `wake` port before the supervisor's, so a tab that slept past the deadline ends the call before it dials.
- **An `expired` close belongs to the revision that connection used.** If a newer revision exists the supervisor dials with it at once. If not, it stops dialing, reports `admission_expired`, and the page's existing countdown still ends the call at the deadline. Slice 1 therefore never ends a call earlier than today's code does.
- **A changed revision during a dial** aborts that attempt and starts a round with the new token; a connection made with a superseded token is not installed.

Clock limits, unchanged and stated: the page never decodes the token and has no trusted time. A fast page clock ends a call early. A slow one is corrected by the relay's `expired` close.

### 5.6 Publisher work is one queue

Starting the publisher, starting a generation, renewing it, retrying after a failure and the explicit resume after supersession all run through one serial queue. Each step checks, when it starts, that it is still wanted: session open, connection current, not superseded unless it is the resume. Two concurrent requests cannot build two publishers, which today's unserialised path allows while a factory is pending [review, F3]. The queue is independent of the supervisor: a publisher start that never settles leaves the page connected and watching, with `publish_failed` reported when it fails.

A page that was superseded reconnects for watching only and stays superseded. It starts no generation by itself; "Publish from this device again" stays an explicit action (S:22). That action now restores camera and microphone to what the person last chose; today it turns both on (`C/call/session.ts:589`) [F7].

### 5.7 The announcement feed survives a bad reader

A defect in today's feed, fixed here because every reconnect runs a new feed [F6]:

- A reader factory that failed no longer ends the feed for everyone after it (`C/call/session.ts:448–449` returns today). The failed entry is evicted and built again on the next announcement of that label, at most once per 10 s.
- A reader factory that has not settled blocks only its own label: each label has its own ordered queue, and reconcile runs per reader.
- A path is validated (three parts, a legal label, a canonical epoch) before it is stored, so a malformed entry cannot make a later reconcile throw.

### 5.8 States and text

Wording is a proposal for `mjolnir-rurh.5`. Every new state ships with its text in the same commit, and a test fails if any state has none (`C/page/copy.ts:84` falls back to the raw code today).

| State | New? | Text | Leaves when |
|---|---|---|---|
| `connecting` | no | "Connecting…" | Connected; retried without a click |
| `reconnecting` | wider | "Connection lost. Reconnecting…" | Connected, by itself |
| `relay_refusing` | yes | "The relay is not admitting this device. Still trying. If this continues, ask the host for a new invite." | Connected, or the admission changes |
| `reconnect_paused` | yes | "Still no connection after 30 minutes. Press Reconnect now to try again." | A click, or the tab shown |
| `admission_expired` | yes | Host: "The relay says your admission has run out. Paste a fresh one below." Guest: "This invite has run out. Ask the host for a new one." | A valid paste; else the countdown ends the call |
| `page_outdated` | yes | "This page is out of date. Reload it." | Reload |
| `call_ended` | text only | Guest: "This invite has run out. Ask the host for a new invite and paste it below." Host: "The call has ended. Start a new call to host again." | — |
| `left` | text only | Guest: "You left the call. To come back, paste your invite." Host: "You left the call and its key was discarded. Start a new call to host again." | — |
| `reconnect_failed` | removed | — | The supervisor never rests in it |
| `reconnect_kept`, `publish_failed`, `superseded_by_another_instance` | no | unchanged | — |

The guest texts for `call_ended` and `left` describe what the page already does: the view shown after a call ends has a paste box that accepts any valid invite (`C/page/app.ts:82–103,362`) [read]. The host has no invite for itself (`C/call/owner-invites.ts:42`), so the host text never says "open your invite" [F11]. While a key is held the page registers the browser's leave-page prompt; browsers may not show it, and nothing relies on it.

### 5.9 What slice 1 guarantees, and what it does not

**Guarantees**, for a page that stays loaded with a usable admission:

1. After a loss it dials again with no click, on the schedule of §5.4, and never installs a connection past its deadline.
2. The Reconnect now button always does something, including after a failed first join and after a failed publisher start. Leave is never the only exit.
3. When it reconnects, every other page receives a new announcement for that person and follows it, without relying on the relay to withdraw the old one. If another device took over that invite while it was offline, that device keeps publishing and this page comes back superseded.
4. Its own readers spend no probe and build no delay while it is offline, and accept each unchanged stream again on the new connection (given §4).
5. The state shown reflects the cause the relay gave, when it gave one.
6. Camera and microphone are not restarted. Nothing is written to browser storage.

**Does not guarantee:**

- That the host's call survives the host's token expiry. Slice 1 keeps today's rule (G4); slice 2 changes it.
- A way back for a guest from inside the call. After the call ends the existing paste box works; the in-call version is slice 3.
- Seamless media for the others. They see that person's playback restart.
- A return time. Loss detection depends on timeouts the page does not control, and browsers slow timers in hidden tabs.
- Rotation or fairness across several relays (slice 4), or which of two devices on one invite wins (slice 5).
- Screen sharing after a loss, or anything after a reload. A reload needs the invite again (S:108), unchanged.
- That a refusal is shown as one. A refusal the browser reports without a code looks like a loss and is paced by the slow tier.

## 6. Slice 2: the host's call pauses when the host's admission expires

Settled in principle by the owner: pause, not end, for up to 30 minutes. This slice needs a spec amendment, so its exact text is here and its approval is owner decision 1. Until it is approved, slice 1's behaviour stands and is tested as such.

**Rules.**

- **Who.** The host only. A guest's end stays fixed (C3 §3 item 5); a guest's way back is §7.2.
- **When it starts.** At the host's token expiry on the page's clock, or when the relay closes the host's session as `expired` for the revision in use, whichever comes first. It also applies before Join: the host-ready view has no deadline today (`C/page/app.ts:152–181`) [review, F7].
- **The cutoff is anchored to the token, not to the moment of entry.** Cutoff = that token's `expires` + 1800 s. A page that wakes 29 minutes after expiry has one minute left; one that wakes after 31 ends at once. A failed paste, a retry or a wake never moves it.
- **While paused:** no dialing; the generation is retired; camera, microphone and screen capture are released; readers are offline; the last composed invite is cleared from its text box. The room key, the issued-label list and reader state stay in page memory. The camera and microphone buttons stay usable and change only what will be restored.
- **What the host sees:** "Your admission ran out at 14:05. Paste a fresh one to continue. This call's key is kept until 14:35." with the mint command the page already shows, and a countdown to the cutoff.
- **Resume.** A valid host admission for the same root and label ends the pause: the revision changes, the supervisor dials, the new connection gets a fresh generation, and camera and microphone return to the last chosen state. It resumes only this call.
- **Enforced at:** every countdown tick, every wake, every paste, before every dial, before every install, and when a publisher or capture result arrives late. Past the cutoff each of these ends the call and destroys the key exactly as today's call end does.
- **A shorter token cannot end a live call.** A paste whose `expires` is earlier than the token in use is refused ("That admission ends sooner than the one in use. Nothing was changed."). Today it would pull the deadline in (`C/call/admission.ts:49–52,74–75`) [read].
- **A refreshed token is used before the old one expires.** After an accepted paste on a healthy connection the page does the existing make-before-break handoff at once, as R:249 asks. The old session's later `expired` close belongs to the old revision and is ignored (§5.5).
- **Clock limits.** A fast page clock starts the pause early; a paste still resumes. A slow clock is corrected by the relay's `expired` close, but the cutoff is computed from the page clock, so it is late by the clock's error.

**Guarantees:** the host can come back as host, with the same key and the same invites still extendable, for 30 minutes after an admission lapse. **Does not:** keep the host connected or publishing while paused; extend any guest; survive a reload.

**Exact amendment text (owner decision 1).** To be added as `amendment-2026-12-27-owner-admission-pause.md`:

> **Owner admission pause.** For the owner role only, this replaces "the call ends at token `exp` with a countdown" (`amendment-2026-12-06-h264-c3.md`, decision table) and extends item 5 of its section 3.
>
> 1. When the owner's current admission token reaches its `expires` time, or the relay closes the owner's session as expired, the owner's page SHALL pause the call instead of ending it. While paused the page SHALL hold no relay session, SHALL publish nothing, SHALL release camera, microphone and screen capture, and SHALL keep the call's content secret, its issued-label list and its reader state in page memory only.
> 2. The pause SHALL end no later than 1800 seconds after that token's `expires` time by the page's clock, whenever the pause was entered. At that time, or on Leave, the page SHALL end the call and discard the secret exactly as at call end. No failed or repeated paste, retry or wake SHALL move that time.
> 3. A valid owner admission for the same root and label, accepted during the pause, SHALL resume the same call with the same content secret and a new producing generation. It is an admission refresh and never a rekey.
> 4. For as long as the pause lasts the page SHALL show the time at which the secret will be discarded.
> 5. An owner admission whose `expires` is earlier than that of the token in use SHALL be refused without change.
> 6. Guests are unchanged: a guest's call-end stays fixed at the `exp` of its first admitted token.
>
> In `design.md`, D3 "Secret lifetime", after "until rekey or call-end" add: "For the owner, call-end is the end of an admission pause when one is in progress, at most 1800 seconds after the owner's last admission token expired (amendment 2026-12-27)."

## 7. Later slices

### 7.1 Order

| Slice | Needs | Ships as |
|---|---|---|
| 1 Redial | `mjolnir-a8tt` | page artifact |
| 2 Host pause | slice 1, owner decision 1 | page artifact |
| 3 Guest: join with a new invite, from inside the call | slice 1 | page artifact |
| 4 Pacing across several relays | slice 1, and a second relay to test against | page artifact |
| 5 Second-device ordering | slice 1 | page artifact |

Slices 2 to 5 do not depend on each other. None needs a relay or controller change.

### 7.2 Slice 3: a guest comes back with a new invite (F2)

**Why the round-1 path fails.** [run, E4] With the real composer and admission code: the host's composer refused to issue a second invite for a label it had already issued (`mint_paste_label_used`, `C/call/owner-invites.ts:43`). The invite it does issue has the next label and the same key, and the guest's Refresh refused it (`refresh_wrong_label`, `C/call/admission.ts:69`). A same-label token pasted after the guest's deadline was reported as accepted while the call stayed ended.

**The choice.** *New invite = new join.* The alternative, reissuing the same label, would need the composer to issue a label twice, which its own comment forbids because two holders of one label supersede each other; it would need `Admission` to move a guest's fixed deadline, which is an amendment to C3 §3 item 5; and it would tie the guest's return to the label that part 2 removes by. The new-join path needs no spec change: a pasted invite is already a way to join (C3 §3 item 4), the old credential is discarded as on any replacement (S:108), and the old admission's deadline is never moved, because the new participant has its own first token. It adds no credential path that does not exist today. The only new behaviour is that the page leaves for the person, after it has checked the invite.

**Validation, in this order. Until every step passes, nothing about the current call changes, and the pasted text is cleared as soon as it is read.**

| # | Check | On failure the guest sees | Call |
|---|---|---|---|
| 1 | Invite format and version | "That invite is not valid. Ask for a new one." | kept |
| 2 | The key imports | "This browser could not use that call key." | kept |
| 3 | Its `exp` is in the future | "That invite has already run out. Ask for a new one." | kept |
| 4 | Same room root and same call key (kid, then the existing `sameCallKey` comparison) | "That invite is for a different call. To join it, leave this call first." | kept |
| 5 | Label differs from the current one | Same label: handled as today's Refresh, under today's rules | kept |

**The sequence.**

| Step | Host does | Host sees | Guest does | Guest sees |
|---|---|---|---|---|
| 0 | — | Guest's tile | — | "Reconnecting…", "The relay is not admitting this device…", or, after the deadline, "This invite has run out. Ask the host for a new invite and paste it below." |
| 1 | — | — | Asks the host, out of band | — |
| 2 | Runs the command shown under "Invite a guest" (`mj relay token <room> <next label> --json`), pastes the output, presses Create invite link, sends the link privately. Unchanged from today | A new link; the command advances to the next label | — | — |
| 3 | — | — | Pastes the link into "Join with a new invite" and presses it. After the deadline: pastes into the box already on that view, presses Use invite, then Join | On a failed check: the message above, and the call exactly as it was. Otherwise "Rejoining with your new invite…" |
| 4 | — | A new tile for the new label. The old tile stays on "Waiting for this person's stream." | — | The page leaves, joins as the new label, and shows the new end time. Camera and microphone start again |

**Guarantees:** a guest holding a valid new invite for this call is in the call again after one paste and one click, and a wrong paste costs nothing. **Does not:** extend the old invite; keep the guest's label, tile or the others' replay marks; remove the stale tile, which belongs to the per-person display work (gap 3 of `proposal-2026-12-26-subscription-fix.md`); help a guest whose host has left, because only the host's page can compose an invite.

If the new join's first dial fails, slice 1's supervisor keeps trying. The old session is gone by then; the guest chose that with the click.

### 7.3 Slice 4: several relays

Slice 1 tries the configured relays in today's order within a round. Not guaranteed there: that a relay which opens and closes at once does not starve the next one, or that the dial count per hour stays at the single-relay figure. Slice 4 defines success as a connection that reaches `STABLE_MS`, rotates the starting relay after an early failure, and bounds opens per hour across all addresses. It is deferred because production has one relay and there is nothing to test it against.

### 7.4 Slice 5: two devices on one invite

The only promise: on every reader, the greatest *authenticated* epoch of a label wins (S:22). Nothing is claimed about which device minted it; two devices' clocks decide, and a device whose clock is behind can mint below the other's mark even on an explicit resume [review, F9]. Slice 1 changes nothing here: supersession stays sticky across a reconnect, a superseded page starts no generation, and resume stays explicit. Slice 5 adds the honest state for a page that resumed and is still below ("Another device's stream still takes priority. Check this device's clock, or ask the host for a separate invite for this device.") and its tests in both orders. No mark is ever lowered.

## 8. Where this meets part 2, relay removal

Part 2 was revised while this was written: [`proposal-2026-12-27-relay-removal-r2.md`](proposal-2026-12-27-relay-removal-r2.md) (`124cb838`). Its §8 asks one thing of this design: "a refused page must not retry fast, and after a restore it should get back in on a later retry with the invite it already holds".

- **Met, with one stated gap.** A page cut by a removal is closed with the typed "unauthorized" code, goes to the 60 s tier at once and stays there through later failures (§5.4). After a restore it gets in on its next round, while it is loaded, its admission is usable and fewer than 30 minutes have passed without a connection; after that, on a click or when the tab is shown. The gap: a page that was offline when it was removed may see refusals without a code, and then retries on the ordinary schedule for two minutes, at most about 20 rounds, before it slows.
- **No return deadline** is promised by either document. Round 1 of part 2 said "within 30 seconds"; round 2 dropped it.
- **The page never says "removed".** `relay_refusing` is shown only for a typed refusal, and its text names no cause.
- **Reinvite after removal works through §7.2.** Part 2 matches a removal on label and issue time. The host's next invite has a new label, so the old entry never matches it.
- **Session counts.** A reconnecting page can briefly have two sessions at the relay, the old one not yet timed out and the new one. Part 2's per-label counts should expect that.
- **Order of release.** Part 2's relay restarts drop every call once each. Its own gate already requires slice 1 to be live first.

## 9. Tests

Rules: a test that claims a defect is gone names the current-code behaviour or the mutant it fails on; a compile failure is not a failure; every new test file is added to `C/scripts/test-manifest.json`; browser checks record named counters, never a console.

**Core** (`C/call/session.test.ts`: real core, fake ports, fake timers and random).

| # | Observes | Fails on |
|---|---|---|
| T1 | A dial that resolves with a transport already closed: no `connected`, connection id 0, a next round scheduled | today: `connected`, join true [review] |
| T2 | Transport dropped while the publisher factory is pending, and while a permission is pending: `reconnecting` and a second dial are recorded before either settles; `join()` is true only with a current connection and a generation | today: join true with connection id 0 [review] |
| T3 | After a drop, advancing the fake clock 500 ms produces a second dial with no outside call | today: one dial (G1) |
| T4 | First dial fails; pressing Reconnect now adds a dial and `join()` later resolves true | today: `reconnect()` false, one dial (G2) |
| T5 | Publisher factory rejects: readers still fed, `publish_failed`; the button causes a second factory call with no new dial; a second request while the first is pending adds no factory call | today: no retry. Mutant: unserialised queue, two factory calls |
| T6 | After a redial: one publisher, two generations, second epoch greater, first retired exactly once and before the second dial resolved, capture `stop` count 0 | mutant: keep the generation. Mutant: restart the publisher (stop count 1) |
| T7 | Handoff: the old generation is not retired until the new connection is installed; a failed handoff dial gives `reconnect_kept` and one generation | mutant: renew before the dial |
| T8 | On the new connection the page's own old path and own new path are both announced: the self reader's log has neither and the state is never superseded. A second device's greater epoch in the initial set, authenticated by the kept self reader: superseded, generation count still 1. The same path never authenticating: a generation starts after the probe | mutant: feed the self reader equal or lesser epochs. Mutant: start the generation without waiting for the set (two generations, never superseded) |
| T9 | A superseded page redials: generation count unchanged. Explicit resume restores camera off, microphone on when that was the last choice | mutant: start a generation on every install. Today: resume turns both on |
| T10 | On a loss each built reader and the self reader records `offline` exactly once, before the next dial; none records an announce or withdraw from the dead connection afterwards, deferred self events included | today: no call. Mutant: per-path withdraw |
| T11 | Delays 500 ms to 15 s within half to whole of each step; a 30 s connection resets, a 1 s one does not; after 120 s the delay is 60 s; 100 wake calls in one second add at most one dial per 2 s | mutants: reset on every success; hints bypass the floor |
| T12 | For a failed dial and for a close alike: `refused` goes slow and survives a following `lost`; `expired` stops dialing for that revision only, and a new revision dials at once; an `expired` close from an older revision changes nothing; `busy` starts at 5 s; `incompatible` stops | one mutant per cause mapped to `lost`; mutant: expiry charged to the current revision |
| T13 | A dial unresolved at 10 s: its signal is aborted; its late success is closed, its input closed, nothing installed | mutant: no abort |
| T14 | Clock jumps past the deadline during a pending dial: its result is not installed and no further dial occurs | mutant: check before the dial only |
| T15 | 30 minutes without a connection: `reconnect_paused`, no timer left; a click dials | mutant: no stop |
| T16 | Leave during a wait, a dial, an install and a renewal: nothing dials, installs or starts a generation afterwards | mutant: supervisor not bound to the session root |
| T17 | First remote reader factory rejects, then a second person is announced: the second reader is built and fed; the first label is rebuilt after 10 s; a pending factory for one label does not delay another; a malformed path is skipped and reconcile does not throw | today: only the first factory, state `connected` [review, F6] |
| T18 | No state, cause or log line contains the sentinel token, URL or close reason | mutant: pass the error text through |
| T19 | Every member of the state list has text | removing any entry |

**Adapter** (bun, the pin's own error types). **A1:** a table from `Session` errors with each code, `null`, the pin's `ConnectTimeout`, an abort and a plain error to the five causes, at dial and at close; the dial passes `timeout` and `signal` to the pin; a `Session` error whose reason holds a sentinel path yields only the code. Fails on: each row mapped to `lost`.

**Bridges** (bun, real pinned bridge and policy).

| # | Observes | Fails on |
|---|---|---|
| B1 | `offline()` with two eligible candidates: zero connector calls. With an accepted session: `instance_ended` once and status not ready; reconcile of the same path: accepted again, same consuming generation and mirror objects, equal mark, a new frame delivered. With a live probe: ended once, no later timeout report | today's path of two withdrawals: one connector call [review]. Mutant: `offline` without ending the session, no re-accept |
| B2 | The `mjolnir-a8tt` gate of §4 | today, 7-failure rows [review] |
| B3 | Old path never withdrawn, greater path announced: accepted; frames written after the swap delivered once each; a frame on the old session's handle afterwards is refused | E2 is the passing run. Mutant: no probe while a session is accepted |
| B4 | A real lite session pair, torn down and replaced under one reader (the harness of `C/lite06.pinned.test.ts`): after `offline()` and reconcile, new identifiable video and audio frames arrive, nothing is delivered twice, old handles are refused, a lower epoch is refused, budgets and mirror are kept. Repeated with a cached-only manifest then a fresh one, a delayed START, loss of the first and last group, and more than 30 s of quiet. FETCH messages on the wire are counted against a limit written in the test before it is run | permanent silence or a FETCH count over the limit. If it fails, a bounded recovery fix is owed before R8 |
| B5 | Renewal with a seal pending: after `retire()` returns no ciphertext of the old generation is written; the page's outgoing origin announces exactly one own path; the two generations share no path | mutant: skip the retire, two own paths |

**Real browsers** (the harness under `C/browser/`, a relay built from this repository in a disposable VM, Chromium and Firefox, the candidate artifact; never production). The page exposes, as data attributes only: counts of dials and of closes by cause, and per person the accepted epoch and video and audio frame counts.

| # | Event that must be observed | Then |
|---|---|---|
| C1 | Relay process restarted; each page's close counter rises | Both return to `connected` with no input. On each page the other person's accepted epoch **changes** and both frame counts rise after the change. No page shows superseded. Recorded separately: seconds to detect the loss, seconds from detection to frames, and whether pre-outage frames were shown again |
| C2 | One page's UDP to the relay dropped until *that page's* close counter rises, then restored within 2 s, so the relay still holds its old session (checked: two relay sessions for that label when the new announcement arrives) | The other page's accepted epoch for that person changes and frames rise, with no input on either side. This is the held subscriber on a real relay [F5] |
| C3 | As C2 with a 60 s outage | The returning page's dial counter rose on schedule; its readers play within a bound fixed before the run; its counter of probes during the outage is 0 |
| C4 | A short-lived token, page left connected: the `expired` close counter becomes 1. Separately, the path held down across expiry: the client dial counter stops at the deadline | `admission_expired`, then `call_ended` at the deadline. Shows code 0x18 arrives, which holding the path down cannot [F11] |
| C5 | A token the relay refuses | `relay_refusing`; over five minutes the client dial count and the relay's count of handshakes both stay within the §5.4 bound |
| C6 | Relay restart with one page hidden; and a hidden page woken after its deadline | Returns when shown at the latest; the woken page shows `call_ended` with zero dials after the wake |
| C7 | Three reconnects, then Leave, then a reload | `localStorage`, `sessionStorage`, IndexedDB and Cache Storage are empty at each point; the C3 leak controls (C3:313–322) pass with sentinel-only results |
| C8 | A loss while sharing the screen | After the reconnect the other page receives camera and microphone but no screen track; the share button is off |
| C9 | A session closed with a reason holding a sentinel path, on the built artifact | The sentinel is in no DOM text or attribute, and a console capture reports only whether it contains the sentinel. The pin builds a reason-bearing error and logs by itself, so a core stub cannot certify the bundle [F11] |
| C10 | By hand, once per engine on real hardware: lid closed two minutes mid-call | Recorded as observed |

C1 and C2 fail on today's artifact: the page rests in `reconnect_failed`.

**Slices 2 and 3**, tests named now and detailed with their commits. *Pause:* sleep across the expiry and across the cutoff; an early relay `expired`; slow and fast clocks; an invalid paste and a shorter paste change nothing; capture tracks stopped on entry and no publication from a late capture; and, in a browser, a guest whose invite outlives the host's token keeps exchanging new media with the host after the host resumes, which a page that had silently made a new key would fail [F11]. *New invite:* each row of the validation table leaves session, admission and credential identical (object identity) and the dial count unchanged; and, in a browser with the real composer, a wrong paste keeps frames rising under the same epoch, then the right paste joins under the new label.

## 10. Commits

`mjolnir-a8tt` lands first and is not part of this series. Every commit below compiles, passes `C/scripts/test.sh` and `C/scripts/typecheck-page.sh`, and carries its own tests and manifest counts. The package typecheck alone does not cover the adapter and the page (`C/scripts/test.sh:126–130`), so the second script is part of every gate [F12].

| # | Commit | Behaviour change | Tests |
|---|---|---|---|
| R1 | Schedule and the cause type, pure. New `C/call/retry.ts` | none; nothing imports it | schedule table |
| R2 | `DecryptBridge.offline()` in `C/bridge.ts`. Nothing calls it yet | none | B1, B2, B3 |
| R3 | Feed isolation in `C/call/session.ts` | a failed reader no longer stops discovery | T17 |
| R4 | Typed cause and cancellable dial: the port shapes of §5.2, the adapter mapping, the latch. The core still rests in `reconnect_failed` after a loss | a dead transport is no longer installed; a slow dial is aborted | T1, T13, T18, A1; existing dial fakes updated here |
| R5 | Publisher lifecycle: the `Publisher`/`Generation` split in `C/page/ports.ts` and the core, the serial queue, `join()` at connection plus generation, publisher retry, last-chosen media on resume, renewal after a manual handoff | others follow a manual reconnect; resume respects mute | T5–T9, B5, `C/page/ports.test.ts` |
| R6 | `Reader.offline()` wired at loss and at handoff | readers stop probing a dead connection (G3) | T10, B4 |
| R7 | `AdmissionSource` in place of `token()`, with revisions | none | revision and change tests |
| R8 | The supervisor, in the core only, behind a session parameter that defaults to off. New states enter the state list with their text | none for the page | T2, T3, T4, T11, T12, T14, T15, T16, T19, with the parameter on; the existing terminal-failure tests still pass with it off |
| R9 | Page activation: parameter on and then removed, Reconnect now, the `wake` wiring with the deadline check first, role-specific text, screen stop note, the leave-page prompt, `reconnect_failed` deleted with the tests that described it | slice 1 is live in the page | page typecheck; harness cases for C1–C9 |
| R10 | Integrated evidence only: the artifact record and the C1–C10 results | none | — |

The order the review required holds: the bridge change (R2) before readers are told to go offline (R6), and the publisher lifecycle (R5) before the supervisor (R8). Slice 2 is four commits: the approved amendment; `Admission` pause, cutoff and shorter-paste refusal; core and page pause handling with the refresh handoff; evidence. Slice 3 is three: a pure validation function with its table test; the page wiring and text; evidence. Each page change ships as a new call page artifact, which a controller deploy on production must carry (`docs/runbooks/call-page-rollout.md`).

## 11. Not established

- **How the relay treats a held subscription when its publisher's session ends or overlaps.** R:251 is a recorded measurement, not a promise. The design no longer depends on it; C2 measures it.
- **Hang's `Publish.Broadcast` under a second encrypting bridge.** E2 used raw pinned tracks. C1 is the first real evidence; the fallback is in §5.1.
- **What the others see at the swap.** E2 showed the newest local group sent again. Whether real encoders and the player make that visible is unmeasured. If it is, the new bridge can start at groups created after it started; that is a later change.
- **One UUIDv7 state per page in the built bundle.** E1 holds for one module instance. If the build ever duplicated that module in two chunks, order across them would depend on the clock. A build check for a single instance is owed with R5.
- **How soon a browser reports a dead transport, and whether encoders go idle with no subscriber during an outage.** C1–C3 record the first; the second affects battery, not correctness [inferred from the `active` signal, `C/page/ports.ts:44–45`].
- **Whether a refused dial reaches the page with a code.** The design handles both cases.
- **Whether Firefox asks for camera and microphone again after a pause (slice 2) or a new join (slice 3).** Both release and re-request capture. Slice 1 does not.
- **The shape of the `mjolnir-a8tt` repair.** Only its property is fixed here (§4).

## 12. Decisions for the owner

Treated as settled, from the earlier round and the review's support: **(a)** when the host's admission runs out the call pauses for up to 30 minutes instead of ending, with a visible cutoff and camera and microphone released meanwhile; **(b)** a reload stays manual and nothing is stored in the browser; **(c)** a guest may paste a fresh invite to come back, as an explicit new join and with the old invite's end time unchanged.

1. **May the written rule change so the host's call can pause?** The accepted rule says the call ends when the host's admission expires. Pausing contradicts that sentence, so it has to be amended in writing; the proposed wording is in §6. In short: the call's key is kept for at most 30 minutes after the admission ran out, nothing is sent and the camera is off during that time, the page shows when the key will be discarded, and guests are unaffected. *Recommended: approve the wording.* Without it, slices 1 and 3 still ship and the host's call keeps ending at expiry as today.

2. **After a dropped connection, should screen sharing come back by itself?** Camera and microphone do. A shared screen can show anything, and after an outage of unknown length the person may no longer expect to be sharing. *Recommended: no.* Sharing stops when the connection drops and one click starts it again. The cost is a click after every drop for someone presenting on a poor network.

3. **When someone reconnects, the others see that person's video restart, a short freeze, instead of continuing without a break. Is that acceptable for the first version?** Restarting is what guarantees the others find the returning person again even when the relay has not yet noticed the old connection died. Continuing without a break is possible only if the relay cooperates in a way we measured it not to. *Recommended: accept the restart.* Seamless continuation can be revisited if the relay changes.
