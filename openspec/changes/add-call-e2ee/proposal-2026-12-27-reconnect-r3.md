# Automatic reconnect for the call page, round 3: the slice-1 specification

**Amended after review `19f409e9`; implementation may start at S1 when the preconditions listed are met (§3).** There is no round 4: this file is the specification, and `reviews/2026-12-27-reconnect-r3-review.md` (cited below as RV, findings F1–F12) is its acceptance list, turned into commit gates in §7a.

Status: design specification, no product code. Replaces `proposal-2026-12-27-reconnect-r2.md` for slice 1.

Evidence tags: **[run]** I ran it on 2026-12-26 and the output is in `reviews/2026-12-27-reconnect-r3-probes.log`; **[read]** I read the code, line numbers as at `main` `ec874cb9`; **[review]** established by the round-2 review; **[RV]** measured by the round-3 review; **[inferred]** reasoned, not observed. `C/` is `clients/call-crypto/`. `S:` is `specs/call-e2ee/spec.md`, `R:` is `openspec/specs/relay-room-auth/spec.md`.

**Settled, and not reopened.** By the owner: the host is paused, not ended, for 30 minutes after expiry (slice 2, wording per Appendix A); a reload is manual and nothing is stored; a guest returns by an explicit new join with a fresh invite; screen sharing stops on a drop and needs a click; a short playback restart on reconnect is acceptable provided nothing stopped or captured offline is in it. From RV's decisions: after three unresolved seconds the returning page publishes, and the copy says this may displace another device (§4.5, §4.11); camera and microphone are released at the 30-minute stop, choices are kept, and only an explicit action reacquires them (§4.8); permission and encoder evidence gates S5, not S1; proof of the publisher gate on the real core is mandatory at S7; automatic mode is tried through a visible, unchecked, memory-only control on the same artifact, never a URL (§4.11).

## 1. What changed since round 2

1. A new generation no longer reuses the plaintext broadcast. Each generation gets its own Hang broadcast, local path and encoder outputs. Camera and microphone *sources* are kept; what they produced before the renewal cannot reach the new generation (§2.1).
2. A second reader defect is a precondition of slice 1, beside `mjolnir-a8tt`: `mjolnir-rurh.9.2.8` (§2.2, §3).
3. Starting a generation is a bounded, cancellable attempt. A factory that never settles fails after 10 s and holds nothing (§2.3).
4. Every dial has its own outgoing origin as well as its own input, so a connection that is only a candidate announces nothing (§4.2).
5. There is one self reader for the whole session. A renewal yields to another device that authenticates; it never mints in answer to supersession (§4.5).
6. A connection is installed only when it is *usable*, and its end is read synchronously in the step that installs it (§4.2).
7. Pacing has one next-eligible time and per-trigger floors that hints and clicks cannot lower (§4.8). The Reconnect button is specified in every state (§4.10).
8. Everything slice 1 adds sits in a new core beside today's, chosen by an opt-in control that is off by default (§4.11). The commit order and test ownership are fixed (§7), and every remaining review finding is a gate on a named commit (§7a).
9. *Amendment.* A generation starts with the catalog only; media is attached afterwards, and every attachment is fenced (§2.1, M2).

## 2. The three blocking findings

### 2.1 Stopped screen sharing and offline media were republished (P0, `mjolnir-ixd1`)

**Reproduced [run, P1a].** Hang's pinned `Publish.Broadcast` with the page's options, three renditions, the real `EncryptBridge` and `DecryptBridge`, marker frames in place of encoder output. Generation 1 was retired, the screen rendition closed, video and audio written during the gap, then a second bridge started over the same broadcast, as r2 §5.1 proposed. A reader that had only ever seen generation 2 received:

```
manifest: audio, catalog.json, screen, video
video:  before-video, offline-video, live-video
screen: before-screen
audio:  before-audio, offline-audio, live-audio
```

The cause is as the review says: unregistering a rendition keeps its network track with the broadcast, and the bridge lists every track of the broadcast it follows and subscribes with a 60 s allowance [review; read `C/bridge.ts:285–306`].

**Design.** Split what is kept from what is rebuilt.

| Kept across a renewal (belongs to the session) | Rebuilt for every generation (belongs to that generation) |
|---|---|
| Camera and microphone `MediaStreamTrack`s, once acquired | The Hang broadcast, on local path `local/<session>/g<n>`; `n` is never reused |
| The person's choices: camera on/off, microphone on/off | The Hang capture and encoder for each source, and its rendition |
| | The encrypting bridge, bound to that path and to the outgoing origin of the connection it starts on |
| | The catalog (it is the new broadcast's own) |

Rules:

- **M1.** Outputs exist only while a generation exists. The loss step (§4.3) closes the generation synchronously: encoders and captures closed, bridge retired, broadcast closed once retirement settles (as today, `C/page/ports.ts:324–328`). Between generations nothing encodes, buffers or retains.
- **M2.** **Start sequence, mandatory.** After the install and the guard (§4.5):
  1. allocate a new path, a new Hang broadcast and a new writer from `produce()`;
  2. start the bridge **with the catalog only**: no output exists yet, so nothing can have been written;
  3. once the gate reports the generation ready (§2.3), attach each slot whose source is current, live and wanted, to that exact generation;
  4. every attachment checks, when it starts and after each wait: the current connection, this generation, the source's identity, the slot's revision, live, wanted. An off, an end, a replacement or a loss fences pending output work before anything is disposed.

  There are no speculative media writes. A second drop retires a half-built generation. A generation that held any output before its bridge started is discarded whole.
- **M3.** A choice is recorded even when there is no publisher. Camera or microphone turned off while offline stops that source then; a renewal does not re-acquire it. Turned on while offline, the source is acquired then (the permission wait is outside every queue). A late acquisition that is still wanted is attached only by the current generation; a stale one is stopped on arrival.
- **M4.** Screen sharing is stopped, its pending gesture revoked, its choice set to off and its button cleared on a loss, on supersession and on a successful replacement of the connection. A failed handoff keeps the current share. Only a click on a ready publisher starts it again. No renewal ever attaches it.
- **M5.** The bridge is given the exact local path of its own generation. A local path is never shared by two generations.
- **M6.** At the 30-minute stop (§4.8) the kept sources and pending acquisitions are released and the choices stay. Reacquiring needs an explicit action; a tab becoming visible never turns a camera or microphone on.

**Why the order matters [run, P4a; RV F1].** With outputs attached before the bridge, as r3 first had it, a fresh generation on its own path still published media from sources turned off before its first announcement:

```
P4a outputs first, both turned off, then the bridge:  manifest audio, catalog.json, video
    fresh reader received: video on-before-cam-off, audio on-before-mute
P4b bridge first:   manifest catalog.json; mirror serves no video or audio track
    camera on  → video on-after-toggle only;   microphone on → audio mic-after-unmute only
P4c off, and source replaced, during the attachment's wait: nothing attached; manifest catalog.json
    loss during the wait: late attachment does nothing; next generation carries g4-video only
```

**Isolation between generations [run, P1b].** Same real components, one Hang broadcast and path per generation, sources modelled as emitters that keep running:

```
gen2 (after a drop; screen stopped; frames emitted while offline):  manifest audio, catalog.json, video
     fresh reader received: g2-video, g2-audio          mirror serves no "screen" track
gen3 (after a second drop during which the microphone was muted):   manifest catalog.json, video
     fresh reader received: g3-video                    mirror serves no "audio" or "screen" track
sources acquired in total: 3 (camera, microphone, screen: once each)
```

**Why the path is per generation [run, P1c].** Today the previous Hang broadcast is closed only after its retirement settles. A bridge started in the factory's order on a path that the previous broadcast still holds bound the previous broadcast, and `start()` rejected with `broadcast is closed`. A unique path removes the case.

**Not shown by the probes.** Real captures and encoders. Three things rest on them and gate the media commit S5, not S1 (C1):  a closed audio encoder keeps no PCM for the next one [review cites `audio/encoder.ts:160–161,489–494`]; the first video frame of a new encoder is a keyframe [inferred]; building a new capture over a live track asks for no permission in Firefox and Brave [RV read the adapters and found no new request; a real-device pass is still required]. P1b closes the old broadcast before waiting for retirement, so it does not exercise M1's delayed close [RV].

### 2.2 A reader can refuse every new epoch for good (P0, `mjolnir-hfnd`)

**Reproduced against `main` [run, P2a].** Real `DecryptBridge`, manual clock, no reconnect code. 256 real epochs were offered one at a time; for each the connector returned no remote and the probe ended. Then a healthy publisher was offered:

```
misses: probe_ended ×256; generations held: 256; connector calls: 256
healthy publisher: now → probe_refused, +61 s → probe_refused, +1 h 1 min → probe_refused; connector calls still 256
after 255 misses instead [P2b]: accepted; generations held after: 0
```

**It is a defect in today's reader, independent of reconnect and of `mjolnir-a8tt`.** The bridge binds a consuming generation before it asks for a remote (`C/bridge.ts:823–840,874–887`), keeps it for the life of the policy, and refuses before any transport once 256 are held. Today a relay that announces paths it never serves reaches it. Slice 1 makes it reachable without a hostile relay, because every reconnect of a publisher is a new epoch. So it is a precondition, not a design change: §3.

What the design does on its own side: readers do not probe while the page has no connection (§4.7), and a page mints an epoch only on a usable connection (§4.5), so a page's outage causes no probing by that page, and a page adds one epoch per generation it starts: one for each connection it installs, plus one for each retry of a failed start or "Publish here" on the same connection.

### 2.3 A stalled publisher factory blocked every retry (P0)

**Reproduced on today's core [run, P3a].** Real `CallSession`, a publisher factory that never settles, then a relay drop:

```
states: connecting > connected > reconnect_failed      (publish_failed never shown)
join(): pending for good; Reconnect returns that same pending promise; dials: 1; factory calls: 1
```

**The real bridge can be cancelled [run, P3b].** `EncryptBridge.start()` with no local broadcast stays pending; `retire()` wakes it and nothing is announced. So a bound needs no new bridge code, only an owner that calls `retire()`.

**Design: the publisher gate.** One generation at a time; every start is a numbered attempt with its own authority (a `Lifetime`) and a 10 s limit.

```
            start()                     factory resolves, attempt current, authority open
   idle ───────────────▶ starting ─────────────────────────────────────────────▶ ready
    ▲                      │  │                                                    │
    │   loss / replaced /  │  │ 10 s limit, or factory rejects                     │ loss / replaced /
    │   superseded         │  ▼                                                    │ superseded
    ├──────────────────────┘ failed ── start() (button or next install) ──▶ starting
    └──────────────────────────────────────────────────────────────────────────────┘
   Leave from any state ──▶ closed (start() answers "cancelled" and calls nothing)
```

- **G1.** `start()` while `starting` returns the same pending outcome. Outcomes are `ready`, `failed`, `cancelled`; the promise always settles.
- **G2.** Timeout, loss, replacement, supersession, Leave, a rejection and a synchronous throw of the factory all go through **one idempotent finish**, keyed by attempt and connection, in this order: detach the attempt, clear its timer, latch it closed so that nothing re-enters, then close its authority (which runs the releases the adapter registered, so `bridge.retire()` runs now), settle once, and report only if it is still current. Nothing is awaited. The absolute deadline is compared on every path, so a timer that was not dispatched cannot let a late result in.
- **G3.** A late result is fenced three times. The bridge itself checks the deadline, the live transport, the admission and the authority immediately before it announces (`C/bridge.ts:298–302`; the check is optional so that manual mode is unchanged). The adapter checks authority after every await, and registers each resource with the attempt the moment it exists (today's contract, `C/page/ports.ts:317–351`). The core installs a result only if the attempt is still the pending one and its authority is open, checked in the step that installs it.
- **G4.** Media permission is never inside the gate. `join()` and `resume()` settle on the gate's outcome; camera and microphone start separately and report per slot.
- **G5.** `join()` settles `{connected: true, publishing: boolean}` when a connection is installed *and still live* and a start on it has an outcome (`ready`; or `failed`, superseded: watching only). If a loss cancels the start it follows the next live install; it never reports connected on a dead connection. It settles `false` on Leave, call end, the 30-minute stop, a terminal admission failure or a missing API, also before any install. "Publish here" has its own result and stays retryable after a failure. A ready generation that later fails is retired before any retry.
- **G6.** Cleanup promises are dropped from the settling list as they settle. Leave aborts every outstanding dial synchronously.

**Proof of the ordinary paths [run, P3c–P3g]**, a 60-line model in the probe file: a factory that never settles ends `failed` at exactly 10 s and the next `start()` calls the factory again; its result arriving after the second attempt is live announces nothing and is released at once; a loss during a start settles it `cancelled` in the same step; a success arriving two reconnects late is disposed; three duplicate starts make one factory call; Leave settles a pending start and later starts call nothing. The model does not prove exactly-once on every exit: RV made it install a result after the deadline with the timer undispatched, and re-enter `start()` from a release during Leave. G2 and G3 as amended close both; proving them on the real core is mandatory at S7 (§7a, F7).

## 3. Preconditions

State as of `origin/main` `e99a25f4` (2026-12-26), brought up to date with commit S2; the table as first written described `19f409e9`. S1 is a pure module and needs no code precondition; each item below gates the commit named. All are fixes outside the opt-in control.

| Item | State | Needed before | Gate |
|---|---|---|---|
| `mjolnir-a8tt`: a retry owed by an ended instance no longer silences the reader | **Landed** (`0e24a286`), bead closed | S2 | Its use through `offline()`: B2, in `C/offline.pinned.test.ts`, with S2. |
| `mjolnir-rurh.9.2.8` (reported as `mjolnir-hfnd`): unreachable epochs use up the 256 consuming generations | **Landed** (`06cde8d1`), bead closed; reviewed (`reviews/2026-12-27-reader-capacity-fix-review.md`: accept with changes). The review's follow-ups in the bridge landed: `347a3970` (`mjolnir-wk4s`), `d1e3ef2d` (`mjolnir-3a38`), `5a4f2d54` (`mjolnir-lp2s`), all closed, and `8515e843` (`mjolnir-zyuz`, the bridge's side; the page's display of exhaustion is open) | S2 | Below; P2a green. The gate is K1–K13 in `C/probe-capacity.pinned.test.ts` and the changed W1. |
| `mjolnir-3yr3`: an error on the probe's first manifest group stranded the accepted session (`reviews/2026-12-27-subscription-followups-review.md`, second P1) | **Landed** (`2bfffb91`), bead closed | S2 | Its own test in `C/session-close.pinned.test.ts`; nothing further here. |
| `mjolnir-hqdn`: Reconnect is inert after a failed first join | **Fix landed** (`8dfc3176`; browser checks `c8703fa8`). The bead is still open: by its notes the fix is not reviewed, built or deployed, and its children `mjolnir-hqdn.1` (a fix on `main`, `a1f9b967`), `.2` and `.3` are open | S8 | A real page click after the first failed dial: an immediate retry in manual mode; in automatic mode exactly one retry at the earliest permitted time, with the timer racing. The old core's refusal tests are never run as automatic-mode expectations. |

**The capacity gate, expanded [RV F3].** Property: nothing is bound or counted for an epoch until the connector returns a remote; a binding may be reclaimed only when no open could have spent anything and late work is fenced; a generation that opened a remote is never reclaimed above the mark; budgets, backoff, bars, the accepted generation and marks are unchanged; nothing is reset by a reconnect; the limit is a distinct reader fact. Tests, landing with the fix and before S2:

- 257 misses, mixed: no remote, aborted, never-returning and late connectors. **Zero new bindings** on every miss. Then fresh media is accepted (P2a, extended).
- A spent higher epoch is seeded and reoffered above the mark: the same generation, the same charges, bar and backoff, and the lower accepted state unchanged. Acceptance alone does not prove this; P2b's zero after acceptance is not evidence of a correct release.
- A cache full of genuinely spent entries still refuses, with the distinct fact (`C/c2-review.pinned.test.ts:365–391`, with spent fixtures).
- Remotes that are returned but silent are exercised separately. **Stated limit:** the conservative rule can still fill on 256 of these; that is a refusal by design, not a regression.
- **W1 must change** (`C/c2-review.pinned.test.ts:433–450`). It expects three bindings for paths whose connector returned no remote [RV logged this], which contradicts the property. Expect zero there, and seed real bound lower entries separately to keep W1's proof of release. r3 first listed W1 as a test to keep green unchanged; that was wrong.

On genuine exhaustion the page says so: a guest is offered an explicit fresh rejoin; the host is told that Leave destroys their copy. A spent reader is never silently rebuilt on the same credential.

## 4. Slice 1: redial

### 4.1 What owns what

```
session ─┬─ sources: camera, microphone (kept); screen (stopped at a loss)
         ├─ choices: camera, microphone, screen
         ├─ readers, one per other person            (kept; taken offline at a loss)
         ├─ self reader, one for the session         (kept across loss, renewal and supersession)
         ├─ supervisor: at most one round, one next-eligible time
         ├─ connection, at most one current and one candidate
         │     each: its own input, its own outgoing origin, transport, announcement feed
         └─ generation, at most one, started on the current connection and ended with it
               Hang broadcast g<n>, bridge, outputs
```

The supervisor is the only caller of the dial port. The gate (§2.3) is the only caller of the generation factory.

### 4.2 A dial is an attempt; a connection is a candidate until it is usable

```ts
type Cause = "lost" | "refused" | "expired" | "busy" | "incompatible";
dial(url, o: { input: I; output: O; signal: AbortSignal; timeoutMs: number }):
  Promise<{ ok: true; transport: Transport } | { ok: false; cause: Cause }>;   // never throws
interface Transport { close(): void; ended(): Cause | undefined; readonly closed: Promise<Cause> }
```

- **D1.** Each attempt has its own input, its own *initially empty* outgoing origin, an `AbortController`, the admission revision it presents and one absolute limit of 10 s from its start. The adapter passes `Duration.millis(10000)` and the signal to the pin, which closes what it opened on either [review].
- **D2.** `ended()` is a synchronous read backed by the pin's `session.closed.peek()`: pending is `undefined`, a clean close is `lost` (`JS/net/src/connection/session.ts:94–99`) [read]. Causes are taken from the pin's `Session` error class first and its code second: `Unauthorized`, `MalformedAuthToken` → `refused`; `Expired` → `expired`; `TooManyRequests` → `busy`; `Version` → `incompatible`; everything else, including a stream error that carries the same number and a local abort, → `lost`.
- **D3.** A resolved dial is a **candidate**. Its close is subscribed to at once and its announcement feed opened and collected (§4.7). It is **usable** only when all five hold: the peer's SETUP has completed (on Lite-06, `peerImplementation` has settled; its value is ignored), the feed's initial set has been drained, discovery is working, the feed is open, and the session is open. A synced feed alone is not enough: RV obtained `synced` with SETUP still pending, and `synced` with discovery broken and the session open. Discovery is watched continuously afterwards; its loss is a loss of the connection. A candidate not usable when the limit passes fails with cause `lost`.
- **D4.** An attempt has exactly one outcome: installed, failed with a cause, or abandoned. It is installed only if, in one synchronous step: it is the current attempt, the session is open, the five conditions of D3 hold, `ended()` is `undefined`, its admission revision is still usable, the call has not ended, and the limit has not passed. Otherwise its input and output are closed, and an established session is discarded with `session.abort()` (the signal does nothing after connect, and a graceful close drains). Every failure of a current attempt is settled into pacing or into "kept the current connection"; only obsolete work is silent. A typed cause is kept even if the feed ends first. A local cancellation is never charged as a remote failure.
- **D5.** Because the outgoing origin is the attempt's own and empty, a candidate announces nothing, and a generation started later is announced only by the connection it was started on [review, finding 4: with a shared origin both connections served the old generation before the caller had the result].

### 4.3 The loss step

Runs when the current connection's `closed` settles, when its feed ends or fails or its discovery is lost, or when its admission revision expires. It runs once per connection; a late close of a replaced connection is fenced. Synchronous, in this order, awaiting nothing:

1. Clear the current connection; close its lifetime (feed, input, output, transport).
2. `offline()` on every reader and on the self reader (§4.7).
3. Invalidate the gate (§2.3): the generation and its outputs end (M1).
4. Stop screen sharing (M4).
5. Record the cause; if no outage is open, open one at this instant (§4.8).
6. Report the state; ask the supervisor for a round.

### 4.4 Install, and the handoff from a healthy connection

**Install** of a usable attempt B, one synchronous step after D4's checks: fence the old feed if there is one; `offline()` the readers if there was a current connection; end the generation; make B current; reconcile every reader from B's collected set; report `connected`; then run the guard and the gate.

**Handoff** (Reconnect clicked while healthy, or a newer admission revision, §4.9). A stays untouched while B is dialed and becomes usable.

| Event | Result |
|---|---|
| B fails, is refused, or passes its limit | B is aborted. A, its readers, its generation and its screen share are untouched. State `connected` with the note "kept the current connection". |
| B usable, A still current | Install B as above, then close A. Until that step A alone serves the old epoch and B serves nothing; after it only B serves the new one. Screen sharing stops (M4). |
| A ends while B is pending | The loss step runs once for A. B continues as the outage's first round; no second round starts beside it. |

### 4.5 The self reader and the guard

- **V1.** One self policy and bridge per session, built at the first install, fed the own-label paths of every connection's feed. It keeps the greatest epoch of another instance it ever authenticated, the **mark**, for the session's life.
- **V2.** The page keeps the set of epochs it minted itself and filters them from the self reader's input. A new mint is compared with the greatest earlier one *before* it is recorded, failed starts included. `resumePublishing` (`C/reader-policy.ts:670–674`) only sets the policy's comparison epoch; it does not filter, and it is called before the path is exposed.
- **V3.** A minted epoch is published only if it is greater than every epoch this page minted before and greater than the mark, rechecked immediately before exposure. Otherwise nothing is announced: below its own last epoch is `publish_failed` (retried by the next start); below the mark the page stays watching, says "newer stream seen", offers "Publish here", and when that is blocked explains the two ways out: correct this device's clock, or join with another invite.
- **V4.** **A renewal checks first, for at most three seconds.** Before the gate starts any generation other than for Join or "Publish here" (so: after a redial, and after a handoff, including one started by the Reconnect button), the page looks at the usable connection's initial set. Own-label epochs that are not this page's and are greater than its last published epoch are probed by the self reader, greatest first, under **one total deadline of 3 s** that covers pending derivations, several paths and budget waits. If no working self reader exists it is restored first. Authenticated: this page is superseded and mints nothing. Unresolved at 3 s: the generation starts **[settled]**. The self reader keeps watching afterwards and the page yields at once to a supersession that authenticates later.
- **V5.** **What this does and does not promise.** After an unresolved guard the returning page may displace another device; the copy says so (§4.11). It cannot guarantee which device ends up publishing: a third mint can exceed the first device's epoch yet sort below a second mint from the other; a cached authentic path proves neither that the other device is present nor that its clock is later; two devices returning together may both publish for a while.
- **V6.** Supersession at any time ends the generation and is never answered by minting: no automatic start follows it, pending handoffs and failed "Publish here" attempts included. Only Join and "Publish here" mint without the guard; both are explicit, and "Publish here" obeys V3.

### 4.6 Media

§2.1, M1–M6. In the core, a video or audio slot has a *source* part under the session and an *output* part under the generation. A source that ends while offline (`onEnded`) is reported as today and is not re-acquired by a renewal.

### 4.7 Readers and the feed

**`offline()`** on the decrypting bridge. Synchronous and idempotent: mark every candidate unavailable; abort the live probe and its timer; end the accepted session exactly once; cancel retry work; detach an outstanding connector call and fence both its queued invocation and its completion, so that a stuck old call cannot block every later kick (`C/bridge.ts:797–807,933–945`); stop the 250 ms kick until the next reconcile. Epoch state, marks and budgets stay. Stated cost: a probe cut by a loss is charged as a timeout, so that epoch's next probe waits 3 s doubling to at most 60 s (`C/reader-policy.ts:385–393`), not always 3 s as r2 said.

**The feed** is collected per connection, independently of the readers:

- **F1.** A path counts only if it has exactly three segments, a label that passes the canonical label rule (`C/call/invite.ts:17`) and is not removed, the opaque segment derived for that label, and a valid epoch. There is no roster to match: a guest knows only its own label and the removals [RV F4]. While a label's opaque is being derived the latest availability is kept, withdrawals included, and the completion is fenced by feed identity; pending derivations are bounded and time out.
- **F2.** The collected set is authoritative for that connection. Readers are reconciled from the current full set, an empty one included, at install and on every change; no reader depends on an announcement being repeated.
- **F3.** The reader port returns what the bridge returns for `announce` and `reconcile` (discarded today at `C/page/ports.ts:275–277`). An incomplete result marks the label unreconciled.
- **F4.** A reader factory has a 10 s limit. A label that is still in the set and whose reader failed, timed out or is unreconciled gets one rebuild or reconcile after 10 s, with no further event needed. A second failure waits for the next install, except that a live policy left incomplete is offered again when capacity returns, without being rebuilt or losing its history (S:141).
- **F5.** A feed that ends, fails or never syncs is a loss of that connection (§4.3) or the failure of that candidate (D3). Recovery is the supervisor's next paced round, not a feed-only retry.

### 4.8 Pacing

One supervisor state: the outstanding round (at most one), one next-eligible time, the tier, the failure count, the outage start, and a floor per cause. A round is one pass over the configured relays in order. Time is a monotonic clock and jitter is a function, both injected.

| Trigger | Fast tier | Slow tier | After `busy` |
|---|---|---|---|
| Timer | `max(2 s since the last round started, j × min(15 s, 0.5 s × 2ⁿ))` after the round ended, `j` uniform in [½, 1] | `j × 60 s` after the round ended | not before 5 s |
| Hint: `online`, tab visible, admission changed | not before 5 s since the last round started | not before 30 s since the last round started | not before 5 s |
| Reconnect button | not before 2 s since the last round started | not before 10 s since the last round started | not before 5 s |

- **P1.** A hint or a click only moves the next-eligible time earlier, down to its floor. It never starts a second round, never lowers a floor, and never resets the tier or the failure count. The 5 s, 30 s and 10 s are floors, not jitter bases. The floor that applies is evaluated again when a timer fires, so a fast timer that fires after 120 s obeys the slow tier.
- **P2.** The slow tier begins 120 s into an outage, or at once when any relay in a round answered `refused` or `incompatible`; that result is kept for the round even if a later relay merely failed. It ends only with the outage. `busy` holds every trigger for 5 s from the reply.
- **P3.** An outage begins at the first loss, or at Join. It ends only when a connection has stayed installed for 30 s. **The failure count `n` starts at 0, and is incremented by every failed round and by every loss that comes before those 30 s.** After a stable connection is lost `n` is 0 again and the first round starts at once.
- **P4.** Bound, conditional on P3's progression. With every round failing at once, minimum jitter and the earliest hints, automatic rounds start at 0, 2, 4, 6, 8, 12, then every 5 s to 117 s (27), then every 30 s from 147 s to 1797 s (56): **83 per window** [RV's simulation agrees]. If `n` were left at 0 across install-and-drop flaps the same arithmetic gives 116, which is why P3 counts them. Rounds advanced by a click are counted separately. In transports this is a ceiling, not a measurement: four addresses and one hedge each allow up to 664 WebTransport starts for 83 full rounds [RV].
- **P5.** **The 30-minute stop.** Thirty minutes into an outage: no new retries, outstanding candidates of the outage cancelled, late installs rejected, hints ignored. A call that is installed at that instant is kept with its media even if not yet stable; if it then fails before stability the page pauses at once. While disconnected at the stop, sources and pending acquisitions are released (M6), choices and Leave stay, state `paused`. The cutoff is enforced before any work on a wake, even if its timer slept. `online` never restarts dialing. The Reconnect button or the tab becoming visible starts a new 30-minute window of dialing with the same admission; neither reacquires a device. This pause is shown differently from an admission expiry, and expiry or call end takes precedence in the text. *Amendment, 2026-12-26 (S1 review `c81dfbf3`, "Settle simultaneous stability and cutoff"; decided by the owner).* When the stop and the thirtieth second of an installed connection fall on the same millisecond, the stop is applied first: a candidate still outstanding in the window that ends is cancelled and its install rejected, the installed connection is kept, and the outage then ends as stable. One millisecond earlier the outage had already ended and that candidate is an ordinary handoff; one millisecond later the connection is kept by the rule above until it is stable.
- **P6.** `incompatible` belongs to the relay that said it. The page never declares itself incompatible from a relay's answer; it retries on the slow tier and says "this page may be out of date; reload to update".
- **P7.** `expired` for a revision stops every dial with that revision and cancels its pending ones (§4.9).
- **P8.** Wake and admission listeners are disposed when the session ends.
- **P9.** *Amendment, 2026-12-26 (S1 review `c81dfbf3`, "Carry a small automatic budget across outages"; adopted by the owner).* **A budget of automatic rounds, per call.**
  - *Rule.* One token bucket for the life of the call's pacing state: 24 tokens at the start, one more every 30 s, continuously, never more than 24. Every round that starts without a click spends one, automatic handoffs included (A4). Nothing but time refills it: not the end of an outage, not stability, not a new 30-minute window. With no token an automatic round waits for the next one in addition to its floor, which is at most 30 s. This qualifies "the first round starts at once" in P3 and "at once" in A4 by that much; a handoff that A4 wanted at once may then lose to the expiry of the active revision, which is an ordinary loss (A2).
  - *Clicks.* A round the Reconnect button advanced spends nothing and is not held by the budget. It keeps its own floors (2 s, 10 s) and the busy hold, and is counted separately, as in P4. A click therefore always works.
  - *P4 is unchanged.* Before the k-th round of P4's schedule, at time t, the bucket holds 24 + t / 30 s − (k − 1) tokens: never less than 1.9. The same 83 times.
  - *Bound.* In any half-open interval of L ms of one call, whatever ends, restarts or hands off inside it, at most 24 + ⌊(L − 1) / 30 000⌋ rounds start without a click: the bucket held at most 24 when the interval began, gained less than L / 30 000, and held at least one before the last of them. That is **83 in any 30 minutes and 2 903 in any 24 hours, for one tab**; with four addresses and one hedge each, a ceiling of 664 and 23 224 transport starts. The relay of the S1 notes' limit (a), which held every connection for 30 s and got 334 rounds in half an hour, gets 83, and exactly 2 903 in a day; a healthy call asked for a handoff every second, 360 by the hint floor alone, gets 83 **[run, `C/call/pacing.test.ts`, the tests named `budget:`]**. Rounds advanced by clicks are outside this bound: each needs a click of its own that no round was outstanding for, and no two rounds of any kind start within 2 s.
  - *What the page shows.* The countdown in `waiting` runs to the time the round will really start, the wait for a token included. When the budget is what holds the round, which the supervisor reads from the pacing view and does not work out itself, the retry line says so, in substance: "Many reconnect attempts: automatic retries are now 30 seconds apart. Retrying in N s." The Reconnect button stays enabled and does what the `waiting` row of §4.10 says. While `connected`, a handoff the budget holds back is not shown: the call is up. An empty budget is never shown as the pause, as an expiry or as an error, and it never stops dialing; only the stop of P5 does.

### 4.9 Admission

The core reads a provider-neutral snapshot; it knows nothing of who issued a token.

```ts
interface AdmissionSnapshot {
  callEndsAt: number | null;                                        // seconds, by the page clock
  active: { rev: number; expiresAt: number } | null;                // the grant the relay last admitted; kept across a loss
  candidate: { rev: number; token: string; expiresAt: number } | null;   // what the next dial presents; provisional until admitted
  unusable?: "expired" | "ended" | "none";                          // why there is no candidate
}
interface AdmissionSource { snapshot(nowSec: number): AdmissionSnapshot; onChange(fn: () => void): () => void }
```

- **A1.** The snapshot is read before a dial starts, at the token's point of use, on every wake, before the install step and after every await that enables media. The call's end and a revision's expiry are separate facts: `callEndsAt` ends the session; a revision's expiry ends the connection that presented it.
- **A2.** When the active revision expires, by the page clock or by the relay's `Expired`, the current connection goes through the loss step with cause `expired`, even if a newer revision was pasted. The newer revision is never rejected for it: an attempt is fenced on *its own* revision still being usable.
- **A3.** `active` is set by the supervisor from the grant of the installed connection, and only a successful admission promotes a candidate to it. A replacement is compared with that governing grant, not with an unadmitted candidate, so a pasted token the relay refuses cannot veto a valid one pasted after it [RV F9]. Competing pastes are fenced. Slice 1 keeps today's end rule: an ended call is not resurrected by a paste, and an unadmitted token extends nothing. The old deadline is checked before paste, Join, invite creation, wake and any mutation, and again after asynchronous work.
- **A4.** A new revision while disconnected is a hint. A new revision while healthy schedules a handoff (§4.4) 60 s before the active revision expires, or at once if less remains (R:249); once per pair of revisions, and any retry is paced. `Expired` is bound to the revision that was presented: a late close after a replacement cannot reject the winner.
- **A5.** With no candidate, or after `expired`, there are no automatic and no manual dials for that revision. The host can paste; a guest can leave and use the paste box on the first page (slice 3 improves this).

In slice 1 the call ends where it ends today: a guest's at the expiry of the first admission, the host's at the expiry of the latest accepted revision. Slice 2 replaces the host's end by the pause.

### 4.10 The Reconnect button, in every state

Camera and microphone choices can be changed in every in-call state, offline ones included (M3). Screen sharing is offered only while a publisher is ready. Leave is always present. Expiry and call end are resolved before the pause and before ordinary connection text.

| State shown | Automatic behaviour | What Reconnect does | Other controls |
|---|---|---|---|
| `connecting` (Join clicked, first round) | Round outstanding. | Nothing new; clicks fold into the round. Shows progress. | choices |
| `reconnecting` (round outstanding) | As above. | As above. Never a second dial beside it. | choices |
| `waiting` (next round scheduled; also after `busy`, `refused`, `incompatible`) | Timer per §4.8. | Moves the round to the earliest permitted time and shows when ("retrying in 4 s"). | choices |
| `checking` (guard, §4.5) | At most 3 s. | Nothing new. | choices |
| Generation starting | Gate attempt outstanding (≤ 10 s). | Nothing new; clicks fold into the attempt. | choices |
| `connected` | None. | Handoff (§4.4). On failure the current connection is kept and the page says so. | choices, screen |
| `connected`, handoff pending | B outstanding. | Nothing new. | choices, screen |
| `connected`, no usable replacement admission | None. | Disabled, with the reason; the current connection is kept. | choices, screen; host: paste box |
| `connected`, publishing failed or timed out | None. | Retries in place: starts the gate again on the current connection, no dial. If the connection has gone, dials first. | choices |
| `superseded`, connected | Never mints. | Handoff, for watching. Watching-only is sticky. | **Publish here** (explicit, V3; only while a connection is usable) |
| `superseded`, no connection | Redials for watching only. | As `waiting`. | Publish here is disabled until connected |
| Publish here pending | Gate attempt outstanding. | Nothing new. | — |
| Publish here failed or blocked (V3) | None. | As `connected`. | Publish here again; the blocked text of V3 |
| `paused` (30 minutes without a connection) | None. | Starts a new 30-minute window, first round now. Becoming visible does the same. Neither turns a device on. | **Turn camera and microphone back on** (explicit; restores the kept choices) |
| No usable admission, or `expired` | None. | Replaced by the paste box for the host; for a guest by the instruction to open a new invite. | — |
| Transport API missing | None. | Not shown. The page names the supported browsers. | — |
| Call ended | None. | Not shown. The role's recovery is rendered before cleanup is awaited: the host can start again, a guest gets the paste path. | — |
| Left | None. | Not shown. | Home |

A first join that fails is an outage that began at Join: `waiting`, with the same button and pacing. In automatic mode this replaces the special case of `mjolnir-hqdn`; manual mode keeps that fix as it lands (§3).

### 4.11 Choosing automatic mode: an opt-in control, never a URL

The call origin refuses every non-empty query (`lib/mjolnir/api/call_origin_plug.ex:113–119`), and `C/call/bootstrap.ts:49–56` replaces the URL and verifies that query and fragment are gone before `enterCall` [RV F10]. r3's `?reconnect=auto` is withdrawn. Ingress, fragment validation and scrubbing are unchanged. No URL, storage or diagnostics override exists.

**The control.** One checkbox, on the screen that carries the Join button, for host and guest alike. Unchecked on every load. Held in page memory only: not stored, reset when the call ends, gone on reload. Read once at Join and fixed for that call; the mode is chosen before the owner-ready and expired-guest screens are built, since both run before `enterCall`. Unchecked is today's core, untouched (`manual`); checked is the new core (`C/call/supervised.ts`) with the new ports. Imports of the new core have no effects.

**Exact copy.**

| Where | Text |
|---|---|
| Checkbox label | Try automatic reconnect |
| Under it | If your connection drops, this page will keep trying to reconnect for up to 30 minutes. Your camera and microphone stay on while it tries. Screen sharing stops and has to be started again. If you are in this call on another device with the same invite, this page may take over from it when it reconnects. This choice is not saved: it resets when the call ends or the page reloads. |
| In the call, while on | Automatic reconnect is on for this call. |
| `checking` | Checking whether another device is publishing for you… |
| After an unresolved check | Publishing from this device again. If you are using another device in this call, it may stop publishing. |
| `superseded` | A newer stream for this invite was seen from another device. This device is watching only. |
| Publish here blocked (V3) | This device cannot publish over the other one. Correct this device's clock, or join with another invite. |
| `paused` | Reconnecting stopped after 30 minutes. Your camera and microphone were turned off. |
| After a reconnect from `paused` | You are reconnected. Your camera and microphone are still off. |
| Button after `paused` | Turn camera and microphone back on |
| Reader limit, guest (§3) | This person cannot be followed any longer in this session. Open a fresh invite to rejoin. |
| Reader limit, host (§3) | This person cannot be followed any longer in this session. Leaving ends your copy of this call. |

The control stays until the evidence of S9 exists and has been reviewed. Changing the default (S10) changes the artifact's bytes and needs the owner's go-ahead.

### 4.12 What slice 1 guarantees, and what it does not

Guarantees in automatic mode, each with a test in §6: a lost connection is redialed without a click inside the bounds of §4.8; nothing captured while offline and nothing from a stopped or muted source is published under a later generation, including one that is still being built; a candidate announces nothing; a connection known to have ended is never installed; a stalled factory, feed or permission prompt cannot hold a redial; a renewal yields to another device that authenticates within 3 s; no camera or microphone is turned on without an explicit action; every control does something defined in every state.

Not guaranteed: continuity of playback across a reconnect (the other pages restart that person as for a late joiner); recovery after the admission expired (slices 2 and 3); recovery after a reload; which of two devices ends up publishing after an unresolved check (V5).

## 5. Every other finding of the round-2 review

| # | Finding | Change | Where |
|---|---|---|---|
| 4 P1 | A speculative handoff already serves the old generation. | Each dial has a private, empty outgoing origin; the generation is bound to the connection it starts on; A is kept until B is usable; the three handoff cases are specified. | §4.2 D1, D5; §4.4. Test A1d, T7 |
| 5 P1 | The self check can pick the wrong device or reset history. | One self policy and bridge for the session, `resumePublishing`, the page's own epochs filtered before a path is exposed, the mark kept, no publication below it, no automatic minting after supersession, priority only for an instance authenticated in a bounded guard, the timeout choice stated. This part of slice 5 is in slice 1. | §4.5 V1–V6. Tests T8, T9 |
| 6 P1 | A promise alone cannot prevent a dead or late install. | Synchronous `ended()` read in the install step; one outcome per attempt; five conditions checked together; one absolute limit, passed to the pin; candidate and usable are different stages; pacing resets only after 30 s of stability. Causes are matched on the error class first. | §4.2 D2–D4; §4.8 P3. Tests T1, T13, T14, A1a–c |
| 7 P1 | A quiet label or a broken feed is not recovered; `offline()` was underspecified. | Authoritative set per connection; all three segments validated; reader results propagated; one timed rebuild with no further event; factory limit; a failed feed is a loss. `offline()` is synchronous and idempotent and its cost is stated as up to 60 s. | §4.7. Tests T17 (no repeated announcement), T10, B1 |
| 8 P1 | Wake-ups defeat the slow tier; the button was unspecified. | One round, one next-eligible time, floors per trigger that nothing lowers, outage measured until 30 s stable, opens counted, no page-wide `incompatible`, no silent renewal on `online`, listeners disposed. Button table. | §4.8, §4.10. Tests T11, T12, T15, T22, T23 |
| 9 P1 | Admission and call end need separate authority. | Snapshot with call end, active and candidate revisions and a reason; checked at five points; A's expiry tears down A and never rejects B; shorter replacements refused; a handoff 60 s before expiry while healthy. | §4.9. Tests T12, T14, T24 |
| 10 P1 | The gates could pass while the claim was false. | Opens and charges counted separately; freshness per epoch with the player attached and repeats counted apart; relay-originated requests counted in a two-hop run with the known open case shown. | §6 |
| 11 P1 | Host-pause wording. | The reviewer's text, verbatim. Slice 2 is otherwise unchanged. | Appendix A, §8 |
| 12 P2 | Commit order and test dependencies. | Offline lands before renewal; every commit is additive; the old core and its tests are untouched; the opt-in control covers all of it. | §7 |
| — | E2's retire-first variant was flaky. | No test asks for cached frames. Tests assert each fresh marker exactly once and count old markers apart. With an output set per generation there is no cached group to re-send. | §6, B6 |
| — | Counters. | Every writer comes from `produce()`; no producer is rebuilt from an old epoch; one UUIDv7 implementation across the whole loaded graph, checked on a bundle of the new factory at S5 and on the final artifact; a mint that is not greater than the page's last is not published. | §4.5 V3; test A3 |
| — | Role context is lost at `endCall`; an expired invite shows only Leave. | A call that ends keeps the role's context; an expired invite gets the paste path. | §4.10 last rows; `C/page/app.ts:189,406–420`; test T23 |

## 6. Tests

The tests of r2 §9 stand except as changed here and by the gates of §7a, which add cases to the tests they name. Every test names what must make it fail. New test files are added to `C/scripts/test-manifest.json` in the commit that adds them.

**Core, deferred fakes (`C/call/supervised.test.ts`).**

| Id | Asserts | Must fail when |
|---|---|---|
| T1 (changed) | A transport whose `ended()` is already set when the dial resolves is not installed: no `connected`, one outcome, its input and output closed. The automatic next round is asserted in T11, not here. | the latch is a promise callback only |
| T5 (changed) | P3c–P3g on the real core: a factory that never settles gives `publish_failed` at 10 s; the next start calls the factory again; a late success after one and after two reconnects announces nothing and is released; duplicates fold; Leave settles. | no limit; fence at dequeue only |
| T6 (changed) | Across three renewals: sources acquired once each, outputs built once per generation, Hang broadcast paths all different, the bridge given its own generation's path and connection output. | outputs kept; path reused |
| T7 (changed) | The three rows of §4.4, including A ending while B is pending: one loss step, no second round. | B shares the output; loss step run twice |
| T8, T9 (changed) | V1–V6: one self policy across three renewals; `resumePublishing` before the announcement; a foreign greater epoch that authenticates → no mint; one that times out → mint after at most 3 s; a mint below the mark → nothing announced; supersession never followed by an automatic mint. | policy per publisher; mint on supersession |
| T11 (changed) | The table of §4.8 with injected clock and jitter, exact times: starts at 0, 2, 4, 6, 8, 12, 17 … 117, 147 … 1797 s. One hint per second for 30 minutes: at most 83 automatic rounds. Round ids, port calls per address and transport constructors are three separate counts; click-advanced rounds a fourth. A connection lost after 29 s increments the count and keeps the tier; after 31 s both reset. | a hint lowers a floor; the count stays 0 across flaps (116 rounds) |
| T15 (changed) | P5: at 30 minutes no timer, candidates cancelled, a late install rejected, `online` ignored, sources released, choices kept; an installed but unstable call is kept and pauses if it then fails; the cutoff is applied before work on a wake; a click and a visibility change each start a window and neither acquires a device. | restart on `online`; reacquire on visibility |
| T17 (changed) | A reader factory rejects and **no further announcement arrives**: the label is rebuilt after 10 s. A wrong opaque segment is not counted. A feed that ends is a loss. An incomplete reconcile is retried once. | retry driven by the next event |
| T20 (new) | `join()` settles watching-only when the page is superseded before the first generation, and never waits for a permission prompt. | join awaits media |
| T21 (new) | Choices made offline: microphone muted during the loss is not attached; camera turned on during the loss is attached; a screen acquisition pending at the loss is stopped on arrival and the choice is off. | intent read from the publisher |
| T22 (new) | One case per row of §4.10: state, click, resulting dial count and state, asserted on the rendered text and buttons, not on fallback strings. | any row missing |
| T23 (new) | Wake and admission listeners are disposed at Leave and at call end; role context survives the end; an expired invite offers the paste path. | — |
| T24 (new) | A expires with B pasted: loss with cause `expired`, then a dial presenting B. A shorter replacement is refused. An `expired` revision is not dialed by a click. Healthy with B pasted: a handoff 60 s before A's expiry. | fence on the active revision |
| T25 (new) | The `mjolnir-hqdn` case as a real page click, with the expectation of each mode (§3). Every state of the new core has text. The control of §4.11: unchecked on load, absent from every store, reset at call end. | — |

**Adapter, pinned.** A1a: each close code as a `Session` error maps to its cause; a stream error with the same number and a local abort map to `lost`. A1b: at 10 s the pin has closed what it opened and a late session is closed. A1c: a Lite-06 pair whose peer never answers is never usable; so is one whose feed is synced while SETUP is pending, and one whose discovery response is reset while SETUP is complete (RV's two experiments). A1d: with private outputs, A alone serves E1 while B is empty, then only B serves E2; also with B refused and with B late. A2: probes P1b and P4 as tests with the real Hang broadcast, including a stop before the announcement for each slot separately and a loss during each wait. A3: one UUIDv7 implementation across the loaded graph, on a bundle of the new factory and on the final artifact; a non-increasing mint is refused.

**Bridge, pinned, manual clock.**

| Id | Asserts |
|---|---|
| B1 (changed) | `offline()` twice equals once; it runs to completion in one step; a reconcile queued before it does nothing after it; the 250 ms kick is stopped until the next reconcile. |
| B2 (replaced) | Through `offline()`, not `withdraw`: connector calls, manifest opens, opens of each video name, and policy retry charges are four separate counters. After seven failures the expected values are those the review measured on the seven-failure cases of `C/session-close.pinned.test.ts`, early and late: video opens 8 and 8, manifest opens 9 and 8, **one** retry charge in the new window. Also six failures, and a loss repeated during the wait. The test never asserts that opens equal charges. |
| B3 (changed) | Handles issued before `offline()` are actually submitted after it and are refused with no state change. |
| B4 (changed) | Under one reader across an epoch switch: an equal group number continues; a duplicate is not delivered twice; a lower epoch offered afterwards delivers nothing; media not yet seen and inside the accepted epoch's authenticated window is delivered even when delayed (S:123–125). The assertion is not "no frame below the mark". |
| B5 | The capacity gate of §3. Lands with `mjolnir-rurh.9.2.8`, not with slice 1. |
| B6 (new, corrected) | Freshness. One path follower and one player stay attached across the switch. On acceptance of the greater epoch the old raw subscription ends by design (`track video closed without finish`, `C/bridge.ts:963–987,1020–1025` [RV]); the test observes the automatic track replacement and requires every video **and** audio marker of the new epoch exactly once on the new mirror. A raw subscription is held only across a same-epoch continuation. Markers of the old epoch, the offline gap, a stopped screen and a muted microphone are counted separately, and an old player draining is told apart from re-publication under the new epoch. As first written (one subscription never reacquired) the test could not pass. |
| B7 (restored) | r2's B5, lost when capacity took its number: with a seal pending at renewal, no ciphertext of the old generation is written after `retire()` returns; the outgoing origin announces exactly one own path; the two generations share no path. |

**Integrated, automatic mode, local relay, Firefox and Brave (S9).** C1–C10 of r2 stand, with these changes and the conditions of §7a, F6 and F11.

| Id | Change |
|---|---|
| C1 | Real captures and encoders; the gate on S5 in a local adapter harness, repeated on the integrated artifact at S9. Publication and playback are checked separately: the new epoch's manifests, decrypted samples and first encoded video chunk (a keyframe); then rendered counters and audible output. Pre-loss, offline and live intervals carry distinct watermarks; freshness is never inferred from timestamps, which the pin restamps. Cases, both directions: microphone on (the positive control), muted, camera off, a share pending and active, a source ending, a second loss mid-build, three renewals. A real-device pass in Firefox and Brave records track continuity, acquisition counts, prompts, a running audio graph and sustained decode; canvas and tone sources bypass permission and cannot stand in for it. |
| C2 | The run must show that A's subscription was still held when B's announcement arrived (A's close is delayed to force the overlap). |
| C4 | Two runs: an early `Expired` from the relay with the local countdown still running, and the local countdown with no relay close. |
| C5 | Two runs: a typed `Unauthorized` close, and a refusal with no code. |
| C6 | Timers throttled; times measured from the wake. |
| C7 | A reload during a live call, and the browser's session restoration: nothing is restored. |
| C11 (new) | **Back-fill requests, two hops** (page → Rust relay → page), a reconnect in each run: clean; reordered; first group lost; last group lost; quiet; timers suppressed. Three counts of actual wire sends by origin, never summed: sent by the reader, forwarded by the relay, originated by the relay. The pin does not log that split; it needs local instrumentation, checked against a known forwarded and a known relay-originated control. Limits declared before the run: clean 0, 0, 0; with injected loss the reader sends at most two per lost group; the relay originates at most one per out-of-order audio group and eight per run (eight was observed, not proved a ceiling); a walk, interleaved ones per track and gap included, fails the run. |
| C12 (new) | **The silent control, shown not hidden.** The original control (`C/c4-backfill.pinned.test.ts:1060–1077`: 71 s with no group on any track and bridge timers suppressed) is kept as it is; it walked 3,228 keys, 2,690 below the mark, in RV's rerun (2,658 and 2,215 earlier: samples, not constants). A 60 s run with a reconnect in it can reset the very subscription under test, so the same uninterrupted silent interval is also reproduced *after* a reconnect, with a verified lost tail, stalled bridge timers and a running transport clock. Counts above and below the mark are printed in every report. Only the known walk is an expected failure, under `mjolnir-rurh.9.2.6`, which remains the gate on wider release; a missing injection, a missing counter, any other failure or an unexpected pass needs review. |

## 7. Commits

Corrected after RV F12. Every commit adds only; shared changes are additive or are the named preconditions; the mode is selected before any mode-specific initialization. On each changed graph: `pinned-deps.sh verify`, the manifest count (`C/scripts/test-manifest.json`), the strict page typecheck with new adapter files added to its explicit roots until something imports them (`C/scripts/typecheck-page.sh:82–85`), the build, and the manual-mode regression. Nothing before S8 is reachable from the page. T-, A-, B- and C- numbers are r2 §9's unless §6 changes them.

| # | Content | Tests owned here | Needs |
|---|---|---|---|
| S1 | Pacing as a pure module, with injected monotonic time and jitter. | T11 and T15, the clock only | §7a F2 |
| S2 | `DecryptBridge.offline()`. | B1 (keeping r2's cases: the accepted session ended exactly, same-epoch mirror and mark, the live probe), B2 with separate counters for six and seven failures, both names and a repeated loss, B3, B4 on the real Lite pair with same-epoch continuation kept apart from the greater-epoch reset | `mjolnir-a8tt`, `mjolnir-rurh.9.2.8`, `mjolnir-3yr3` |
| S3 | Feed collector; reader results returned on the new port only; timed rebuild; fakes. | T17, with feed loss dispatched by a fake | — |
| S4 | Attempt-shaped dial in the adapter. | A1a–d; adapter disposal and deadline checks | — |
| S5 | Generation and output factories in the adapter (M2's order). | A2, A3, B6, B7; C1 standalone | S4 |
| S6 | The supervised core, part 1: attempts, usable, install, loss step, readers. Defines the admission snapshot interface and injects a fake. No generation assertions. | T1, T3, T10, T11 on the real supervisor, T13, T14 with the fake, the transport rows of T7, T16, T18, feed loss | S1–S4 |
| S7 | The supervised core, part 2: gate, generations, choices, self reader and guard, admission, handoff with a generation. | T2, T4, T5–T9, T12, T14–T16, T20, T21, T24 integrated. Includes r2's T5 retry with no redial. r2's T12 is replaced where it stopped on `incompatible` and retried a new revision at once (now P6 and the floors). T3 is given an old enough previous start. | S5, S6 |
| S8 | The page: the control of §4.11, the real snapshot, controls and wake, states and text, role context at the end. | T19, T22, T23, T25. Expectations of the old core's terminal states run in manual mode only; contracts common to both modes run twice. | S7, `mjolnir-hqdn` |
| S9 | Integrated evidence in automatic mode, only once the drivers and local counters exist: C1–C12, both engines, exceptions reviewed, artifact identity recorded. No code. | — | S8 |
| S10 | The control's default changes. Before it: S9 reviewed, and activation, media, leak and manual-rollback checks rerun on the changed artifact; the owner's go-ahead. | all, both modes | S9 |
| S11 | Removal of the manual path: a separate decision after one release. Legacy-only assertions go, equivalent recovery tests stay, the artifact is rebuilt; rollback then needs the previous artifact. | — | S10 |

`offline()` (S2) and its wiring (S6) land before any renewal (S7). The old core's tests that assume the old meaning of join and reconnect (`C/call/session.test.ts:444–461,568,725,846–877`) are not edited, and are never run as expectations of automatic mode.

## 7a. Implementation gates

From RV. A commit does not merge until its gate's condition is shown by the test named. F1, F10 and F12 are adopted in the text above and listed for completeness.

| Finding | Gates | Acceptance condition | Test |
|---|---|---|---|
| F1 stopped media during a rebuild | start (done), S5 | The bridge starts with the catalog only; every attachment is fenced on connection, generation, source identity, slot revision, live and wanted, at its start and after each wait (M2, M4). | P4 [run]; A2 at S5: stop before the announcement per slot, loss during each wait |
| F2 retry arithmetic and the stop race | S1 | The schedule is exactly P3–P5: the failure count grows on every failed round and every loss inside 30 s, floors are re-evaluated on firing, `busy` holds 5 s from the reply, and the 30-minute stop keeps an installed call, rejects late installs and is applied before work on a wake. | T11 (three separate counts, 83 not 116), T15 |
| F3 capacity gate; a stuck connector | S2 (the fix lands first) | The expanded gate of §3 passes, W1 changed. `offline()` detaches a pending connector call and fences its invocation and completion: a healthy new input is probed while the old promise is still pending. | B5, changed W1; B1 |
| F4 no positive roster | S3 | Labels are accepted by the canonical rule, not a list. Availability during derivation tracks the latest state; derivations are bounded; reconcile uses the full current set; an incomplete live policy is reoffered without a rebuild. | T17: late peers, quiet labels, a withdrawal during derivation, overflow clearing after the timed retry, a stalled label beside a healthy one |
| F5 synced is not usable | S4 | A candidate is usable only with SETUP complete, the initial set drained, discovery working, feed and session open, all rechecked in the install step; discovery loss is watched; discarded sessions are aborted; no local cancellation is charged. | A1c (both RV experiments), A1d (A serves E1, B empty, then only B serves E2; B refused; B late) |
| F6 publication and playback | S5 | Freshness is shown on publication and on playback separately, with live positive controls, and a real-device pass shows no second acquisition for a retained live track. | B6 as corrected, C1 |
| F7 gate exits | S7 | On the real core: one idempotent finish; a result after the deadline is refused even with the timer undispatched; a `start()` re-entered from a release during Leave calls nothing; a synchronous factory throw is a failure; a failed ready generation is retired before a retry; the bridge checks immediately before announcing; `join()` never reports a dead connection. | T5, T16 (replacement, supersession, Leave during release, late success after two losses), T2, T20 |
| F8 the three-second check | S7 | One total deadline; greatest first; watching continues and yields at once; no automatic start after supersession; a missing self reader is restored first; a mint is compared before it is recorded. | T8, T9: both orders, two returns, a dead higher path, exhausted budget, stale and late authentication, loss during the check |
| F9 admission races | S7 | `active` comes from the installed grant and survives a loss; a refused candidate never blocks a valid later one; nothing resurrects an ended call; `Expired` touches only its revision; the handoff is scheduled once per pair. | T24 with those races and the fixed guest end; T14 |
| F10 the control and the table | S8 | No URL, storage or diagnostics override; the control and copy of §4.11; every row of §4.10 present. | T22, T25 on rendered text and buttons |
| F11 integrated runs must discriminate | S9 | C2 proves overlap by session and subscription identity, then fresh media on the attached player. C3 counts zero probes only for the disconnected interval, then measures from restore through both directions, pre-spent backoff included. C4 records the typed early close before local teardown. C5 shows slow pacing at once for a typed refusal and the 120 s transition for an opaque loss. C6 checks expiry before any resumed work. C7 tests reload, restoration and Leave separately. C8 has the microphone-on control and a new screen gesture. C11 and C12 as in §6. | C1–C12 |
| F12 dependencies | start (done), S8 | §7 as corrected; `mjolnir-hqdn` fixed with its regression before S8. | the per-commit checks of §7 |

## 8. Later slices

Each is a paragraph. None is redesigned here.

**Slice 2, host pause.** At the governing expiry the host's page pauses for up to 30 minutes and resumes the same call on an explicit fresh admission. The wording is Appendix A, taken as given; r2 §6 items 4–6 stand, with item 5 compared against the governing grant. *Needs from slice 1:* the snapshot's active and candidate revisions (§4.9), the loss step with cause `expired`, release of sources with choices kept (M6), a resume that is one supervisor round with an explicit admission, and a fresh generation on success (§2.1, §4.5).

**Slice 3, a guest returns with a new invite.** An explicit new join, as r2 §7.2. It must validate root, key, key id, expiry and a changed label, fence a double paste, and carry the mute choices into the new join. From the first page the flow is "Use invite", then "Join"; it is one click only from inside the ended call. *Needs from slice 1:* role context kept at the end of a call and the paste path for an expired invite (§4.10), and choices held by the session rather than the publisher (M3).

**Slice 4, more than one relay.** *Needs from slice 1:* a round is already one ordered pass over the relays; causes are remembered per relay (P6); one round outstanding (P1).

**Slice 5, a second device.** The part that could not wait is in slice 1 (§4.5). What remains is the wording and placement of "Publish here" and telling the two devices apart. *Needs from slice 1:* the `superseded` state, V3 and V5's copy.

## 9. Not established

Each has a gate in §7a; none blocks S1.

- Real captures and encoders under a renewal: no retained audio, a first keyframe, no permission prompt (C1, S5). The probes used marker frames, and P1b does not exercise M1's delayed close.
- `mjolnir-a8tt` through `offline()` (B2, S2).
- The gate on the real core: P3c–P3g are a model and RV found two exits it does not cover (T5 and T16, S7).
- How many transports a round opens: 664 per window is a ceiling (T11, C3).
- A relay with two sessions for one label during a handoff (C2), and every two-hop count (C11, C12). Nothing here touched a relay or a browser.
- Only an authorized opt-in trial can show deployment-specific overlap, network detection times, the actual hedge frequency and hardware variation [RV].
- I did not run the full `C/scripts/test.sh` and built no artifact. The probes use the real bridges, policy, Hang broadcast and `CallSession` from `main` `ec874cb9`; no product code has changed on `main` since.

## 10. Decisions

Nothing is open for the owner. Recorded as settled (see the head of this file): the pause wording of Appendix A; publishing after three unresolved seconds, with the possible displacement said in the copy; release of camera and microphone at the 30-minute stop, choices kept, explicit action to reacquire; the opt-in control of §4.11 as the trial mechanism. One act remains the owner's: the go-ahead to change the default at S10.

## Appendix A. Host-pause wording for slice 2 (the reviewer's text, verbatim)

It replaces r2 §6 items 1–3 and the D3 insertion, and amends C3:15,171–176 and `design.md:71,76`. A replacement pasted before Join is provisional until Join. The bound is by the page clock, with disposal on the first runnable turn.

> For the owner only, the governing expiry E is the expiry of the initial accepted mint until the relay admits a session, then that of the last successfully admitted owner revision. A candidate paste does not replace it. Before Join and in call, at E by page clock or earlier relay Expired for that governing revision, the page SHALL pause locally. It SHALL close the session, retire publication, take readers offline, release all capture, clear invite output and retain the secret, issued labels and reader state only in page memory. It SHALL show the cutoff and preserve media choices. Guests' call ends do not change.
>
> The cutoff is E + 1800 seconds by page clock. Leave or call end discards the secret immediately. At or beyond cutoff the page SHALL end and discard before any further action, including the first runnable action after suspension. A wake, retry, repeated token or unsuccessful paste SHALL NOT move the cutoff.
>
> Only an explicit fresh same-root, same-label owner admission may start a bounded resume attempt during pause. Only that attempt may dial. No media may start before successful admission and a final cutoff check. On failure the original cutoff remains. Success before cutoff SHALL resume the same call with the same secret, a fresh producing generation and the last camera and microphone choices. Screen requires a new gesture. Before first Join, a paste SHALL NOT start capture or join without consent.
>
> For the owner, expiry begins this bounded pause. Successful resume continues the existing call. Leave, reload or an unresumed cutoff discards the owner copy. Guest deadlines remain fixed at first admission.

## Appendix B. Probes

All in `reviews/`, with one log, `2026-12-27-reconnect-r3-probes.log`. In-process only: no browser, codec, relay or network. RV reran the first three files: 12 pass and P2a fails, as logged.

| File | Tests | Result on `main` `ec874cb9` |
|---|---|---|
| `2026-12-27-reconnect-r3-probe-media.ts` | P1a reproduce; P1b design; P1c shared path | 3 pass (P1a passes by asserting the leak) |
| `2026-12-27-reconnect-r3-probe-reader-capacity.ts` | P2a gate; P2b boundary; P2c control | P2a **fails** (the defect); P2b, P2c pass |
| `2026-12-27-reconnect-r3-probe-publisher-start.ts` | P3a today's core; P3b real bridge; P3c–P3g gate model | 7 pass (P3a passes by asserting the stall) |
| `2026-12-27-reconnect-r3-probe-start-order.ts` (amendment) | P4a outputs before the bridge; P4b bridge first; P4c fenced attachment | 3 pass (P4a passes by asserting the leak) |

P2 and P3 run from `clients/call-crypto/` with the pinned dependencies. P1 and P4 also need Hang's `publish` sources from the same pin; the harness is in the file's header.

## S1 implementation notes

Added with commit S1 (`C/call/pacing.ts`), and revised on 2026-12-26 after its review (`reviews/2026-12-27-reconnect-s1-pacing-review.md`, commit `c81dfbf3`; every finding is answered here). Where §4.8 left a choice, the reading taken is the one under which F2's conditions hold. Nothing above is changed except the two amendments of that date, which are marked where they stand: the tie in P5, and P9.

1. **`n` and the delay after a short connection.** `n` is the number of earlier charges in the outage, so the first delay uses 0; P4's list fixes this. A charge is a round that failed with no connection current, or a connection lost before 30 s. After such a loss the timer runs from the loss, not from the end of the round that installed it. **A loss after the stop is a charge too** (P3 says every loss): it is counted, draws no jitter and schedules nothing, and the page pauses (P5). *Review P1; the count was left unchanged before.*
2. **Boundaries.** Slow from 120 000 ms into the outage inclusive, decided for the instant the round would start. Stable from 30 000 ms installed inclusive. The stop's window is half-open: an install at 1 799 999 ms is kept, at 1 800 000 ms refused. On the same millisecond the stop comes before stability (P5 as amended). Times are whole milliseconds, the clock rounded down and a jittered delay up, so every gap holds in clock ticks; in real time one can be short by less than 1 ms.
3. **"At once" still obeys the floors, and the budget.** The first round after a stable loss (P3) starts no sooner than 2 s after the last round started, and with no token waits for the next (P9). The first round of a new window (P5, §4.10 `paused`) waits for its trigger's floor: 10 s since the last start for a click, 30 s for visibility. P1 says nothing lowers a floor.
4. **A new window is the same outage.** Tier and failure count stay (P2: the slow tier ends only with the outage), so a window after the first has at most 60 automatic rounds. The budget stays too.
5. **A typed close.** A connection that ends with `refused` or `incompatible` puts the outage on the slow tier at once, and with `busy` holds the next round 5 s from that reply; a second `busy` during a hold moves it to 5 s from the later one. P2 names only relays in a round; C5 needs it for a close.
6. **A handoff's connection lost within 30 s** is a charge even when no outage was open. A handoff round that fails while a connection is current is not charged (§4.4).
7. **A round the owner cancels** (D4) is not charged. Whatever retry was pending is dropped and the next round is armed at the hint floor, 5 s or 30 s after the cancelled round started. That is never sooner than a hint would have made it; it can be sooner than a long timer, so "cancelling is never faster than failing" would be too broad a claim. A retry is pending at a cancellation only when the connection ended while the round was a handoff (§4.4: the round is then the outage's first round); the charge of that loss, a refusal and a busy hold all stay. *Review P1; the retry of the loss survived before, giving a slow-tier round after 2 s.*
8. **Hints by state.** While a round is outstanding a hint or a click is dropped, not remembered. With a connection, `online` and `visible` do nothing and `admission` asks for one handoff round at the hint floor. While paused only a click and `visible` act; a changed admission is ignored (P5: hints ignored). On a call the stop kept, no hint acts and a click starts a new window, which its handoff needs to be installable.
9. **A request queued on a connection that is not yet stable** may start at the earlier of two times: the one the open outage's floors give, or, from the instant the connection is stable and the outage over, the one the fast floors give, the busy hold and the budget applying to both. The second counts only if stability comes before the stop; otherwise the stop drops the request. The advertised time and wake follow this. *Review P1; a click could be accepted at an instant no wake had been given for.*
10. **Counts.** The module can refuse a port call (one per configured address per round, in order) but only counts transport constructors: more than two for one port call are counted as unaccounted, and one reported after Leave is still counted.
11. **Clock readings.** A reading that is not a number (a numeric string is not), goes backwards, or is above 2⁵³ − 1 − 1 800 000 is ignored and time stays where it was. Below that limit every time the module computes is an exact integer. *Review P2: at 2⁶⁶, where adding a floor changes nothing, 229 rounds could start at one instant.*

**The bound, as proved and tested.** *By the table, in one window of one outage:* the k-th round that starts without a click is never earlier than the k-th time of P4's schedule, for any order of failures, flaps under 30 s, cancellations, hints, clicks, wake-ups and any jitter. A gap before such a round is 5 s unless a charge shortens it; every charge has its own exponent, so the charges with exponents 0 to 4 shorten one gap each, by 3, 3, 3, 3 and 1 s, and no other shortens any; from 120 s every gap is 30 s. Hence 27 rounds before 120 s, 56 after: 83. Counting click-advanced rounds, at most 228. *By the budget, in any half-open half hour of the call:* 83 again, and 2 903 in any day (P9), with no condition on outages or windows. The two arguments are independent and each is tested with the other unable to help: the per-index schedule bound cannot come from the budget, which would allow 24 rounds at once, and the bound across outages cannot come from the table.

**The two limits of the first version of these notes.** (a) is closed by P9: the relay that holds each connection 30 s gets 83 rounds per half hour, not 334. (b) Requests for an automatic handoff while healthy now spend the budget as well, so they are within the same 83; "once per pair of revisions" (A4) is still the supervisor's to keep in S7, with the gate the review names (distinct pairs, a stale scheduled request, A expiring during B).

**What S6 and S7 get from the module beyond the first version.**

- *The pause step is owed, not merely shown.* Each time the stop leaves the page without a connection, `view().pauses` grows by one and `view().pauseUnhandled` is true, and `begin()` answers `pause_unhandled` until the owner calls `pauseHandled()`. This holds when the first call after a sleep is the click or the `visible` that starts the new window: the state is then `waiting` at once and no view ever shows `paused` (*review P1*). S7 does, in one place and after every call into the module and every wake: read the view; if `pauseUnhandled`, abort the work of the window that ended, release sources and pending acquisitions (M6), record the pause, then `pauseHandled()`. A call the stop kept owes nothing; if it is then lost before 30 s, the pause is owed from that loss.
- *Fence on `pauses`.* Anything S7 awaits across a possible wake (a permission prompt, an acquisition) records `pauses` when it starts and is stopped and dropped if the number has moved when it settles. T15's "a pending permission result" is this.
- *The budget in the view:* `budget.tokens`, `budget.nextTokenAt`, and `budget.limiting`, which is true exactly when a round is wanted and would start sooner, or in this window at all, with a token. S8's line for P9 keys on `limiting`; the countdown keys on `eligibleAt` as before.
- *The wake.* `wakeAt` is the stop only when the stop will be applied, that is when the outage does not end by stability first.

**Tests.** `C/call/pacing.test.ts` holds a directed test for each finding and each amendment; `C/call/pacing.mutants.test.mjs` names, for each, the change to the module under which it fails, the reviewer's three surviving changes among them. In `C/call/pacing.random.test.ts` the oracle no longer keeps the module's two fields for the count and the pending retry. It logs what happened in the outage and reads both off the log by P3 and P5, finds the earliest start by evaluating the table at each of its breakpoints, in every state, and keeps the budget as the time the bucket is full again. Half the clock moves are followed by no read of the view, so any call can be the first after a sleep. Two properties are asserted without the oracle's bookkeeping: a loss before 30 s raises the module's count by one, and a request pending on a connection has a wake by the first instant it could start.

**Not in S1.** T15's "sources released, choices kept" and "neither acquires a device" need the session and land with S7, on the interface above. `C/scripts/check-page.py` hashes every non-test file under `C/call/`, so each commit to the module moves `sources_sha256` although nothing imports it yet. No artifact was built.

## S2 implementation notes

Added with commit S2 (`DecryptBridge.offline()` in `C/bridge.ts`; tests in `C/offline.pinned.test.ts` and K6 of `C/probe-capacity.pinned.test.ts`). Nothing above is changed except the table of §3. Nothing calls `offline()` yet, and a reader on which it is never called behaves as before: the suites that existed pass unchanged, K6 apart. S2 depends on no later commit.

**The operation as built.** `offline(): void`. When it returns, in this order:

1. C1 has been told, in three calls and no more: `probeEnded` for the live probe if there is one, `endInstance` for the accepted instance if there is one, then `reconcile([])`. Handles first, while they are live; the empty set last, so the cut probe's epoch has its backoff before it becomes unavailable.
2. The bridge holds no probe, no session, no outstanding connector call and no timer: the probe's deadline, every retry timer of the session and the 250 ms kick are cleared.
3. Then, and only then, code that is not the bridge's runs: the probe's reader and the session's reader are closed, the connector's signal is aborted, and two existing reports are made, `probe_ended` then `instance_ended`, each at most once. There is no new report kind and no `probe_timeout`.

A second call before the next `reconcile` does nothing: no policy call, no report, no timer. A call on a closed bridge does nothing.

**What stays.** The accepted epoch's state with its mirrors and manifest gate; C1's marks, bars, backoffs, probe window and track budgets, with any retry still owed; the consuming generation of every reached epoch, the cut probe's included; the run of capacity refusals (`capacity`, `mjolnir-zyuz`). The epoch accepted before is accepted again under the generation it had, into the mirror a player already holds, above the marks it had.

**Readings taken where the text left a choice.**

1. **"A reconcile queued before it does nothing after it."** Read as the work a reconcile had queued: the probe it started and that probe's connector invocation, which runs in a later microtask. `offline()` in the same step ends the probe and the connector is never called. It is not read as "a `reconcile` call made later by a stale caller is ignored": the bridge cannot tell the old connection's feed from the new one's, and any `reconcile` it accepts brings it back. **Fencing the old feed before `offline()` is S3's and S6's** (§4.3, §4.4).
2. **The invocation is fenced by the slot, not by the signal.** The capacity review asked for "skip an aborted queued invocation". A probe whose deadline fires in the step that started it has an aborted signal too, and `C/c2-review.pinned.test.ts` W3 requires the connector to be called then, which is what keeps one call outstanding at a time. So the queued invocation is skipped exactly when `offline()` has detached the call. Without `offline()` nothing changes.
3. **The completion is fenced by the same fact.** A detached call that settles later frees no slot and asks for no probe, during the outage and beside its replacement alike. A remote it returns is closed, once.
4. **Detached calls are not counted.** `load.connecting` is the call that holds the slot, 0 or 1. Each `offline()` detaches at most one call, so a connector that never settles leaves one pending promise per loss. The bound "at most one outstanding connector call" becomes "at most one that the reader waits for". *Corrected 2026-12-27 (review of S2, `mjolnir-tpwg`): this sentence used to end "each holding nothing of the reader's", which is too strong. See "A detached call can retain the reader" below.*
5. **Only `reconcile` resumes.** `announce` and `withdraw` while offline are passed to C1 and recorded; nothing is probed and no timer is set. A `reconcile` that C1 refuses (it throws on a malformed set) leaves the reader offline. F2 already makes the full set the only input, so S3 should call nothing else.
6. **No tick while offline.** C1's clock does not move during the outage, so C1 forgets no candidate then; an epoch listed again by the next `reconcile` has the backoff it had. An epoch that is not listed again is forgotten at the next tick, as after any withdrawal. *Until 2026-12-27 this did not hold at a full candidate table: with 256 records, the `reconcile` after the loss admitted its new epochs first, and admitting into a full table forgot a record the same set listed again, with the count of its timeouts (its second miss cost 3 s, not 6 s). C1's `reconcile` now gives every record its place in the new set before it admits a new epoch (`mjolnir-nrtl`, `C/reader-policy.ts`); the boundary pair, 256 and 255 records, is in `C/offline.pinned.test.ts`.*
7. **A deadline already past.** If the probe's 1.5 s had run out and its timer had not yet been dispatched, C1 applies the timeout itself and answers `probeEnded` with false. The charge is the same and the report is still `probe_ended`.

**Costs, beyond the one §4.7 states.**

- The cut probe costs its epoch the timeout backoff (3 s, doubling to 60 s) and had already cost one of the twelve probes of the minute. Never a bar.
- **`endInstance` has C1's rapid-close rule** (`C/reader-policy.ts`, `rapidCloseMs`): an instance that ends within 10 s of its acceptance is a rapid close; the first allows an immediate return, each further consecutive one holds the mark epoch 3 s, doubling to 60 s. Two losses inside 10 s of acceptance therefore delay the reader's return to the same epoch by 3 s whatever S1's pacing allows. This is C1's existing rule, reached through `offline()` as it is through any end; an instance that lasted 10 s resets it.
- A loss during a track's retry wait does not lose the retry and does not charge a second one (B2).

**What `offline()` does not do, for S3 and S6.**

- **It must run in the step that closes the connection.** Closing the transport alone ends the accepted instance through its tracks, and the bridge then probes again on the dead connection, spending probes and backoff. B4's fixture closes the session and calls `offline()` before yielding; the loss step (§4.3) has to do the same for every reader.
- It does not fence a `reconcile` from the lost connection (reading 1).
- It does not stop C1 from accepting an authentication-failure report for the cut probe within C1's 60 s late-report window; that is C1's design. The bridge never submits one: every exit of a probe is fenced on the probe being done, as before S2. Shown since 2026-12-27 (`mjolnir-ujhd`): a probe cut while its manifest read is pending, the read then rejected with an authentication failure inside the minute; C1 is not called, no bar is set and nothing is reported.
- It does not release sources, mirrors or the reader. A greater epoch accepted afterwards replaces the lower one as it always did, and republishes that generation's groups into the mirror from its own numbering (B4, second case); what the publisher may reuse is M1–M6's.
- Called from inside the bridge's own reports or the connector's abort listener it is safe: tested from the acceptance report, from the abort listener at the handoff, and with `close()` and `reconcile` called back from inside `offline()` itself. The review of S2 found exits where this did not hold (`mjolnir-gerk`, `mjolnir-oqx9`); "Calling out" below is the rule that replaced the case-by-case order, and the cases it adds.

**Tests, by the names of §6 and §7a.** In `C/offline.pinned.test.ts` unless said.

- **B1.** With an accepted session (ended exactly once; twice equals once; ten minutes offline with no policy call, report, timer or connector call; a refused `reconcile`; a path announced meanwhile; then the same epoch under the same generation, mirror and mark). With a live probe that had reached its epoch (ended, not failed; 3 s; no bar; generation kept; no timeout later). With two eligible candidates (zero connector calls, where two withdrawals make one; and a probe started by a `reconcile` in the same step never reaches the connector). A detached call settling during the outage and beside its replacement. A deadline already past when the loss comes (reading 7). Two losses within 10 s of acceptance (the rapid-close cost). Reentrancy, six cases.
- **B2.** Four separate counters (connector calls, manifest opens, video opens, retries charged). Seven failures: video opens 8 with the loss early and 8 late, manifest opens 9 and 8, one retry charged. Six failures: the eighth open and no charge. A repeated loss during the wait. A greater epoch after the loss. Opens are never asserted equal to charges.
- **B3.** The handles C1 issued before `offline()`, submitted after it and again after the epoch is accepted anew: all refused, the policy unchanged, its clock included.
- **B4, on the pinned Lite pair, partly.** Same epoch across two real sessions: an equal group number continues, a frame delivered before the loss is not delivered twice, nothing is probed during the outage. Greater epoch: accepted with the old path still listed, the lower epoch delivers nothing afterwards and is not probed. **"Delayed in-window media is delivered" is shown across `offline()` since 2026-12-27** (`mjolnir-ujhd`; the earlier text said it could not be shown here, which was wrong). With the publisher keeping its groups 30 s (`maxAge` on its track; with the pin's default of zero a new subscription is offered the newest group only, which is what the earlier text described), one group's stream is held in transit on the first session and is still held when that session is lost. The second session's subscription is offered the publisher's cached groups: the held one is delivered once, below the mark and inside the window, into the mirror held since before the loss; the mark does not go back; the two groups already delivered are refused. The clause on one connection is M11 of `C/c4-backfill.pinned.test.ts`. r2's B4 repetitions that r3's row does not name (delayed START, a lost group, more than 30 s quiet, FETCH counts) are not built here; C11 and C12 at S9 are where they belong.
- **B5** (the capacity gate) is K1–K13 in `C/probe-capacity.pinned.test.ts`, landed before S2. Its case across `offline()` is here: 256 spent epochs above an accepted one, a refusal, a loss and a return; nothing is reset and the refusal run continues.
- **F3's condition** ("a healthy new input is probed while the old promise is still pending") is K6 as changed, and B1's detached-call case. **W1** is as the capacity fix changed it and passes unchanged.

Each condition fails under a named change to the bridge; the list of 29 and the test that fails under each is in `proposal-2026-12-26-subscription-fix.md` §13, and the list as rerun after the review of S2, with the changes that review added, in its §14.

### Amended after the review of S2 (2026-12-27)

Review: `reviews/2026-12-27-reconnect-s2-offline-review.md`. `offline()`'s contract above is unchanged. What changed is the order inside the bridge's other exits, one line of C1, and the tests. Detail, the table of every call-out and the mutation run: `proposal-2026-12-26-subscription-fix.md` §14.

**Calling out.** The bridge calls code that is not its own: the `report` callback, the connector and the listeners of its signal, the remote objects the connector returns (their `close`, `subscribe` and reads), the local origin, the timers and the clock. Any of it may call `offline()`, `close()`, `reconcile()` or `announce()` before it returns. Every transition that ends or replaces a probe or an instance is therefore made in one order, on every exit and not only in `offline()`:

1. **commit.** The C1 call, then the bridge's own state: the slot is given up or handed over, the session is marked ended, its timers are cleared. No foreign code runs in this step.
2. **release.** Readers are closed and the connector's signal aborted.
3. **report.** After 1 and 2, so a callback reads the state the report describes.
4. **continue.** Work that follows a report is done only if the session the report was for is still the live one. The next probe is asked for last.

What a caller can observe of this, and S3 and S6 may rely on:

- **A callback always finds finished state.** Inside any report, any abort listener and any `close` of a remote, the bridge holds no probe or session that is about to end, C1 has heard the outcome, and no timer of an ended session is pending.
- **A greater epoch's acceptance cannot undo `offline()` or `close()`** (`mjolnir-gerk`). The new instance is installed before the previous instance's reader is closed. A previous remote that calls `offline()` or `close()` from its `close` ends the new instance: its reader is closed, nothing reads on, no mark advances.
- **A report about a session that another call ended in the meantime is not made.** The instance's end is reported once, by whoever ended it. So an `instance_ended` can arrive for an epoch whose `accepted` was never reported: the previous remote took the reader offline during the handoff. A page must treat `instance_ended` as "no instance is live", not as the pair of an `accepted`.
- **`capacity_restored` is not reported when the `accepted` listener ended the instance.** The run of refusals is cleared before `accepted` is reported, so the `capacity` getter is right inside that listener and is the authority; the report is a notification and can be absent.
- **A probe's outcome and the end of an instance are each reported once**, also when the code released in step 2 took the reader offline.
- **What a `report` callback throws is discarded.** It no longer propagates into the bridge, and it cannot skip the abort of the connector's signal, which is also in a `finally`. A page that wants to see its own listener's errors must catch them itself.
- **One wake.** At most one 250 ms timer of the bridge is pending at any time, and none after `offline()`, also when a probe is refused in the step that starts it (`mjolnir-lbq6`).

**A detached call can retain the reader** (`mjolnir-tpwg`; the reviewer's three collection runs). The slot count of reading 4 is right; the memory claim was not. A connector promise that never settles keeps its reactions, and through them the bridge's continuation and the bridge. If the adapter holds that promise or its resolver (a pending dial, a table of waiters), each loss leaves one more reader reachable, a closed one included, until the promise settles. The bridge cannot cut this from its side without giving up the late-remote close of reading 3. So it is a requirement on the connector:

- **A page adapter MUST settle a connector call promptly once its signal aborts**, with any value or error, and must not keep the promise or its resolver afterwards. `followConnector` (`C/bridge.ts`) does this and is what `C/page/call-session.ts` passes today.
- **S4** (the attempt-shaped dial in the adapter) must keep it: an attempt that is discarded or times out aborts the signal of every connector call made on it and settles them; the adapter-disposal checks of S4 (A1a–d) are where this is tested, with a call left outstanding at disposal.
- **S6** (the supervisor) must not put anything between the bridge and the adapter that outlives the abort: no queue of connector calls per connection, no retry wrapper that holds the resolver. A new attempt's calls are independent of the old attempt's promises. S6's loss-step tests should assert that no connector call of the lost connection is pending when the step returns.
- A long-lived adapter that cannot settle on abort is not supported by this reader. If one is ever needed, the fix is in the bridge (a detachable reference cleared at loss) and is not built.

### Amended after the review of the call-out order (2026-12-27)

Review: `reviews/2026-12-27-reader-callout-order-review.md`; its findings are answered in `proposal-2026-12-26-subscription-fix.md` §15 (`cef9ecb8`). `offline()`'s contract is unchanged. Three things a caller of the reader can now rely on, and one it must know:

- **No close of the reader throws**, and a remote that throws from a close strands nothing: the handoff to a greater epoch continues and plays.
- **A `reconcile` overtaken from inside its own set applies nothing.** If the iterable given to `reconcile` calls `offline()`, `close()` or `reconcile()` while it is read, the outer call changes nothing in C1, does not bring the reader online, and answers `incomplete`. S3 passes ordinary arrays, which cannot do this; the answer `incomplete` is then only C1's.
- **A closed reader forwards nothing to its remote**, also when the pin calls `track()` and `subscribe()` after its own name lookup.
- **A loss delivered from inside the pin wins over the failure the pin is about to report.** A remote that takes the reader offline from the raw subscription's `close(error)` ends the probe as cut (3 s, no bar); the authentication failure is not charged for that probe. An adapter that wants the failure charged must not report a loss from inside that call. Decided and tested (W1), not changed.

## S3 implementation notes

Added with commit S3 (`8361b3c2`): `C/call/feed.ts`, with `C/call/feed.test.ts` (T17), `C/call/feed.mutants.test.mjs` and `C/feed-port.pinned.test.ts`. Nothing above is changed. Nothing imports the module: the supervised core of S6 will. S3 depends on S2 (`offline()`) and on no later commit.

**What S3 is.** Three classes and one function, driven only by calls and injected timers:

- `Opaques`: a label's opaque segment, derived once for the session.
- `Feed`: the announcement feed of one connection, collected independently of the readers. `collect(stream, feed)` pumps the adapter's existing `AnnouncementStream` into it.
- `Readers`: the one owner of the reader port. `install(feed)`, `cut()`, `close()`.

The new port is `FeedReader { reconcile(active: readonly string[]): "complete" | "incomplete"; offline(): void; release(): unknown }` and `BuildReader = (label, signal) => Promise<FeedReader>`. `DecryptBridge` satisfies `reconcile` and `offline` as they stand (a compile-time assignment in `C/feed-port.pinned.test.ts`). The page's existing `Reader` port (`C/call/session.ts`, `C/page/ports.ts`), which discards the results, is not changed: "reader results returned on the new port only".

**What S3 claims, by rule.** Each line is a test of T17 and at least one named change in the mutants file.

- **F1.** A path counts only with exactly three segments, a label passing `LABEL_RE` of `C/call/invite.ts` that `removed(label)` does not name, the segment derived for that label, and an epoch of C1's form. There is no roster and no list of labels anywhere in the module. A path under another segment is ignored, before and after the label's segment is known. While the segment is being derived the label's latest availability is kept as offered, withdrawals included, and applied when the derivation answers. A derivation's answer is not taken by a feed that is closed or over.
- **Bounds.** At most 8 derivations outstanding for the session; a slot is held until its call settles, so a crypto that never answers is asked 8 times and no more. Whoever waits is answered or given up after 10 s. A feed collects at most 256 labels and 512 active paths a label, letting the least epochs go (C1 offers the greatest 256), and counts what it did not keep. A session keeps at most 256 readers and counts the labels that got none.
- **F2.** `install` reconciles every reader there is from the new feed's full set, an empty set included, with no announcement needed; every change of the installed feed reconciles that label from its full set. The set is a new array made for the call. The module never calls `announce` or `withdraw`.
- **F3.** What `reconcile` answers is kept per label (`view().unreconciled`). A reader that throws from `reconcile` is treated as `incomplete`, and the readers after it are still served.
- **F4.** A factory has 10 s; at the limit its signal is aborted and a result that comes later is released and never used. A label still in the set whose reader failed or timed out is built once more 10 s later with no further event; a second failure waits for the next install, which allows one more. A reader that answered `incomplete` is never rebuilt: its full set is offered again every 10 s and at every change until it answers `complete`.
- **F5.** A feed that ends or fails reports it once to its owner (`onEnd`), takes nothing afterwards and cannot be installed; a feed that is not synced cannot be installed. What the owner does with the report (the loss step, or the failure of a candidate) is S6's.
- **The fence** (the S2 review's condition for S3). `cut()` and `install()` fence the old feed before any reader is called: no feed is current, its listener is removed, every timer a feed started is cleared. After that, and after a replacement is installed, none of these reaches a reader: a set that was delayed, a derivation's answer, the timed rebuild, the timed re-offer, a late factory result. The identity of the feed is also checked immediately before every `reconcile`.
- **The loss step's part** (§4.3, step 2). `cut()` fences, then calls `offline()` on every reader, in one synchronous step; a reader that throws from `offline()` does not keep the others online; twice is once. `install` over a current feed is the handoff of §4.4: fence, `offline()` each reader once, then reconcile from the new set, in that order.
- **Calls from inside a reader.** A call into `Readers` made from inside a reader's `reconcile` or `offline` (a report callback of the page) is queued and run when the step under way is over. A loss asked for from inside an install cuts every reader, after all of them were reconciled.
- **On the real reader** (`C/feed-port.pinned.test.ts`, the pinned pair). A set installed through `Readers` is accepted by a real `DecryptBridge` and plays; the loss step ends the instance; a set delayed from the old feed reaches nothing; the next feed's set is accepted on the same reader. A set of 257 epochs is answered `incomplete` by C1, offered again after 10 s, and `complete` once it fits. The module's epoch rule and C1's agree on a table of strings.

**Readings taken where the text left a choice.**

1. **"Offered again when capacity returns" is a poll.** C1's candidate table frees records as their waits run out and tells nobody; the generation cache's `capacity_restored` is a different capacity (the S2 review says to keep them apart). So an incomplete label is offered again every 10 s and at every change, on the same reader. The cost is one bounded `reconcile` a label every 10 s while a set does not fit.
2. **F4's "one rebuild or reconcile after 10 s" is one rebuild an install**, and a re-offer without limit. A rebuild repeated on a timer would spend a factory that fails for a reason of its own; an offer costs the reader nothing it does not already bound.
3. **A derivation that fails or times out sets no timer.** The label's availability is kept and its next announcement asks again. A label with nothing pending gives its place back. A segment that arrives after its waiters gave up is still recorded for the session.
4. **A build belongs to the session, not to the feed.** A factory under way at a `cut()` goes on, with its 10 s limit; if it is ready before the next install the reader waits, never reconciled, and is reconciled from the feed that is current then. Only `close()` (Leave) aborts a build.
5. **A reader that becomes ready with no feed installed is not taken offline**: it has never been reconciled, so it is not online.
6. **The own label.** `Readers` takes `skip(label)` and builds no reader for a skipped label; the feed still collects its paths. The self reader and its filter (V1, V2) are S7's.
7. **`removed` is read when a path is offered.** A label removed afterwards keeps what the feed already holds until its next announcement; ending a removed person's reader at once is the page's existing removal path and is not rebuilt here.
8. **`install` answers false and changes nothing** for a feed that is not synced, is closed, or is over. D3's other conditions and D4's recheck are the caller's.

**What cannot be shown by one change**, and is said in the mutants file: the guards that stand twice. A stale feed is kept from the readers by its listener's removal and its timers' clearing at the fence, and again by the identity check before each call; a derivation's answer by its request's withdrawal, and again by the check when it answers. Removing one of a pair changes nothing a test sees.

**Checks.** `C/call/feed.test.ts`: 20 tests, under node and bun. `C/call/feed.mutants.test.mjs`: 38 single-place changes to the module and a control, 39 of 39; the first run was 35 of 39, and four tests were strengthened for the four changes it did not catch (a wrong segment offered after the label's own is known; another segment's path during a derivation; the one timed rebuild under the next install; the count of timers left after `cut()`). `C/feed-port.pinned.test.ts`: 3. The per-commit checks of §7: the pinned tree verified (1,379 files), the manifest count (both runners), the strict typecheck of `./*.ts ./call/*.ts` (0), and `C/scripts/test.sh` `ALL OK` on `8361b3c2` (node 663 in 16 files, bun 809 in 27 files with one declared skip; the manual-mode suites unchanged in number and passing). No build: the artifact inputs are not on this machine.

**Not in S3.**

- No adapter, no dial, no self reader, no supervisor; nothing reachable from the page. D3's "discovery is working" and "SETUP complete" are S4's; the feed knows only `synced`, open, and not over.
- T17's "feed loss dispatched by a fake": the fake is the test's `onEnd` listener calling `cut()`. That the loss step runs once per connection, and what else it does, is S6's.
- r2's T17 cases not named in r3's row or F4's gate are not built.
- `C/scripts/check-page.py` hashes every non-test file under `C/call/`, so `sources_sha256` moved although nothing imports the module. No artifact was built, nothing was run in a browser or through a relay.

## S4 implementation notes

Added with commit S4: `C/call/dial.ts` (the port and the rule for "usable"), `C/page/dial.ts` (the adapter over the pinned `@moq/net`) and `C/dial.pinned.test.ts` (A1a–d and disposal). Nothing above is changed. Nothing on the page imports either module: today's page dials in `C/page/call-session.ts` as before. S4 depends on S3's `Feed` and on S1's `Cause`, and on no later commit.

**What S4 is.** `dialer()` returns the `dial` of §4.2 with that signature. It resolves to `{ ok: true, transport }` or `{ ok: false, cause }` and never rejects. The transport (`Line`) is the attempt's own, session, input and output together. `usable(transport, feed)` is D3's rule, read at the instant of the call.

The `Transport` of §4.2 has five more members, because D3 cannot be answered from `close`, `ended` and `closed`:

| Member | For |
|---|---|
| `setup()` | the peer's SETUP has been read (`peerImplementation` settled, its value ignored) |
| `discovering()` | the relay answers announce requests (`input.discovery` of the attempt's own input) |
| `onChange(fn)` | any of `ended`, `setup`, `discovering` may have changed: D3's "discovery is watched continuously" |
| `announcements()` | the feed, for S3's `collect` |
| `connector(pathFor)` (on `Line`) | what a `DecryptBridge` asks for a broadcast; ended with the line |

**What S4 claims, by rule.** Each line is a test.

- **D1.** The pin gets the signal and the limit of the attempt. At 9 999 ms the dial is pending; at 10 000 ms it has failed and what it had opened is closed. A limit already spent, or a signal already aborted, dials nothing. The pin reads a timeout of 0 as "wait for ever", so the adapter never passes one.
- **D2.** Twelve session codes, at a close and at a failed dial, give the causes of D2. The same numbers as stream errors, the pin's own `ProtocolViolation` with a session code, a timeout, a wrapped session error and our own abort, whatever its reason, are `lost`. What the adapter returns holds no reason, error or URL.
- **D3.** A peer that never answers is never usable. Neither of RV's two cases is: synced with SETUP pending, and synced with the discovery response reset; the second was not usable at any change either, nor in the step in which the stream says it is synced. Discovery lost on a usable line is told while the session stays open.
- **D4, the adapter's part.** A session that comes after the limit or after the abort is aborted and is no line, also when no timer was dispatched. A failed dial has closed its input and output. A session that is over before the dial resolves is a line whose `ended()` says so at once (T1's fixture). Nothing is ever drained.
- **D5.** A serves E1, read at its relay's end through a real `DecryptBridge`, while B is usable beside it and has announced nothing; after the swap only B serves E2, and A never announced E2 nor B E1. With B refused and with B late, A goes on serving E1.
- **Disposal** (the S2 review's condition for S4). `close()` is one synchronous step: the session is aborted, every connector call made on the line is over and settles with undefined, input and output are closed. A call also ends with its reader's own signal, alone. A broadcast found after its call was given up is closed and not handed over.

**Readings taken where the text left a choice.**

1. **The feed is opened on the line, not on the input.** An origin that no session feeds yet calls its empty set synced, and S3's `Feed` keeps "synced" once it has it. A feed opened before the dial resolved would have been drained of nothing.
2. **Who closes input and output.** §4.2 says they are closed when an attempt is not installed; the adapter does it, in a failed dial and in `close()`. The caller may close them again.
3. **`closed` is what the relay said, `ended()` may answer sooner.** After our own `close()`, `ended()` is `lost` in that step, and stays so unless the pin already knew better. The core knows that it closed the line and charges nothing for it (D3, D4).

**For S6.**

- **A typed cause can come after discovery is lost.** When a relay closes with a code, the streams can fail first; `discovering()` is then false while `ended()` is still undefined, and the code follows. Closing the line at that moment loses the code: a `refused` would be charged as `lost`, on the fast tier. D4 asks for the typed cause to be kept. S4 shows that the line keeps it while it is not closed; whether the loss step waits for it, and how long (the pin waits 100 ms for the same reason during SETUP), is S6's to decide and to test.
- **SETUP also settles when a session dies without one.** The pin then has `setup()` true an instant before `closed` settles. No notification in A1c was usable in that window, since the feed was not synced; a relay that syncs, breaks the protocol before its SETUP and is caught in that instant would be installed and lost in the next step, like any connection that dies just after its install.
- **The limit is the caller's too.** After the dial resolves, neither the signal nor the 10 s does anything here: a candidate that is not usable in time is closed by whoever holds it (D3, D4).

**Checks.** `C/dial.pinned.test.ts`: 17 tests under bun. 51 single-place changes to the two modules, one at a time in a scratch copy: 50 fail a named test. The one that does not is equivalent today: the change told when the session closes is told a second time by the pin's detach from the input. `C/page/dial.ts` is added to the explicit roots of both typechecks (`C/scripts/test.sh`, `C/scripts/typecheck-page.sh`).

**Not in S4.** No browser, relay or network: the pair is the pin's in-memory transport, so how a real browser orders a stream's failure and the close code is not shown (C4, C5). `C/scripts/typecheck-page.sh` was not run: the frozen moq workspace it needs is not on this machine; the package's own strict typecheck covers both modules. No page build and no artifact; `sources_sha256` moved, as with S3.

**S5 was not started.** Its gate (F6) needs real captures and encoders in two browsers and a real-device pass (C1 standalone), and its adapter needs the pinned Hang publish sources, which this machine's dependency tree does not hold.

**The three P2 of the call-out order review, before S6.** Read again in `cef9ecb8` and run on 2026-12-27: with `C/bridge.ts` and `C/owned-reader.ts` as they were before it, X1 to X4 (`mjolnir-rurh.9.2.9`), R1, R2, R3 and R5 (`.10`) and W2 (`.11`) fail; with today's sources they pass. W1 (`.11`) passes on both: it pins a decision, not a change.

## S6 implementation notes

Added with commit S6: `C/call/supervised.ts`, with `C/call/supervised.test.ts` (fakes), `C/call/supervised.mutants.test.mjs` and `C/supervised.pinned.test.ts` (the real adapter and the real reader). Nothing above is changed. Nothing imports the module and today's page is as it was; the import is S8's. S6 depends on S1–S4 and not on S5.

**What S6 is.** `SupervisedCore`: `join()`, `reconnect()`, `hint("online" | "visible")`, `leave()`, `view()`, and one listener that is told when the view changed. It owns the `Pacing`, the `Opaques` and the `Readers` of the session, at most one attempt, and at most one current connection. It is the only caller of the dial port. It publishes nothing: every place where S7 adds a step of §4.3 or §4.4 is marked `S7` in the text.

Every call, settled promise and timer is one synchronous step: the call is applied, everything is read again (the clocks, `ended()`, the feed, the admission), the page is told. A call from inside a step runs after it, in the same turn. There is one timer, set anew after each step.

**What S6 claims, by rule.** Each line is a test, and at least one named change in the mutants file.

- **D1, D3, D4.** An attempt has 10 s, compared on every step, so a timer that slept lets nothing late in. A candidate is installed at the change that completes D3's conditions, whichever comes last, and in the same step the end, the limit, its own revision, the call's end and the stop are read again. One outcome: installed, failed with one cause and charged once, or given up here and not charged. What arrives after the outcome is closed and nobody is told.
- **§4.3, steps 1, 2, 5 and 6.** A close, a feed that ends or fails, discovery that is lost and the expiry of the connection's own revision are each one loss. The readers go offline in the step in which the connection goes, once each, before the next dial. Steps 3 and 4 are S7's.
- **§4.4, the transport rows.** A handoff that fails, is refused, is answered `expired`, ends or passes its limit leaves A, its feed and its readers untouched, uncharged, with `kept` in the view. One that succeeds: readers offline, B current, readers reconciled from B's set, then A closed; A's late close is no loss. A ending while B is pending: one loss step, no second round, B installs as the outage's first.
- **§4.8 on the core.** P4's 83 times exactly, with rounds failing and with rounds that install and drop; the timer alone at maximum jitter; the four counts apart; 29 s and 31 s; the stop, also when its timer slept.
- **§4.9, with an injected source.** The candidate is read for each relay and never kept; the token is held by no field. The call's end stops everything, before any call is applied. `expired` from a relay rejects the revision presented and no other. With nothing to present no round starts, by time or by click.
- **Leave.** In one step every dial is aborted, every session, input, output and reader let go of, and no timer or listener is left; also from inside an install and from the page's own listener.
- **T18.** The view, the causes and the core itself hold no token, address or relay text, and nothing is printed.
- **On the real parts** (`C/supervised.pinned.test.ts`, the pinned Lite-06 pair and a real `DecryptBridge`). After a drop the core dials again by itself and the same reader accepts the same epoch and plays into the mirror a player already holds. A connector call that is out when discovery is lost has settled when the loss step returns (the condition the S2 review set). After a failed handoff the reader plays on; after a successful one it plays from the new line.

**The interface of the admission.** `AdmissionSnapshot` is §4.9's. `AdmissionSource` has one method more: `admitted(rev)`, called by the core in the install step and nowhere else. A3 says the supervisor sets `active`; with `snapshot` and `onChange` alone it had no way to.

**Readings taken where the text left a choice.**

1. **A loss waits up to 100 ms for its cause** (left open by the S4 notes). When the streams fail and `ended()` says nothing, the connection stops being current and its readers go offline at once; only the transport is held, up to 100 ms, to hear a code. *Amended after the review, below: the loss itself is given to the pacing at once, and only its cause then.* So a `refused` paces as one. Cost: a loss with no code is redialed at most 100 ms later. No round starts meanwhile, and a replacement that becomes usable meanwhile installs at once, which ends the wait. The same wait applies to a candidate whose feed ends.
2. **`expired` from another relay does not end a healthy connection.** If a handoff presents the revision A was admitted with and B's relay says `Expired`, the revision is not presented again and A is kept until its own close or its own expiry by the page clock. §4.4 says A is untouched; P7 speaks of dials.
3. **A candidate whose discovery is refused waits for the limit** and then fails as `lost`, as D3 says, if its session stays open. It is not failed sooner.
4. **A round is charged if a relay failed any attempt of it.** One that ended only because its revision expired or its candidate was withdrawn is abandoned: uncharged, next round at the hint floor.
5. **`join()` returns nothing here.** G5's promise depends on the gate and is S7's.
6. **A changed admission is a hint only if the candidate's revision changed**, and only with no connection.

**For S7.**

- The gate, generations, sources, choices, the self reader and the guard; steps 3 and 4 of the loss step; `join()`'s promise. The handoff scheduled 60 s before an expiry, once per pair (A4), and A3's comparison of a shorter replacement: here a paste while healthy asks for nothing.
- **The pause step.** The core acknowledges a pause as soon as it has let go of the attempt, since it holds nothing else. S7 must release the sources and pending acquisitions before that call (`#tick`, marked).
- `Readers` skips the own label; the feed collects its paths.
- T10's clause on the self reader and its deferred events, and the generation columns of T7 and T16, are not shown here.

**For S8.**

- The real `AdmissionSource` over `admission.ts`, the real reader port, the text of each state. `view().pacing.budget.limiting` is P9's line; `retryAt` is the countdown, on the monotonic clock.
- "Transport API missing" (§4.10) is not a state of this core yet.
- **Transport constructors are counted only if the adapter reports them.** `DialOptions` has a new optional `opened()`, which the core passes to the pacing; `C/page/dial.ts` does not call it, because the pin has no hook for it. T11 shows the count with a fake. A count of real constructors (S9's C3 and the four-address ceiling) needs its own instrumentation, and until then `counts.opens` is 0 on the page.

**What cannot be shown by one change** is listed in the mutants file: guards that stand twice.

**Not in S6.** No generation, output, source or page wiring. S5 was not started: its gate needs real captures and encoders in Firefox and Brave, a real-device pass and the pinned Hang publish sources. Nothing was run in a browser or through a relay process; how a real browser orders a stream's failure and the close code is still C4's and C5's to show. No page build, no artifact, no deploy; `sources_sha256` moved, as with S3 and S4.

### Amended after the review of S6 (2026-12-27)

The review accepted S6's scope, the 100 ms wait, reading 2 (`expired` from another relay leaves a healthy connection) and `admitted(rev)`. It sent back how the wait deferred the pacing. Three findings, all closed here; `C/call/pacing.ts`, `C/call/supervised.ts` and their tests changed, nothing else.

**P1, a dead connection gathered stability during the wait.** That a connection is gone and why it went are now two calls. `Pacing.lost(round)` is made in the step that finds the loss, before anything else in it. `Pacing.explain(round, cause)`, new, is made when the cause is known, in the same step or up to 100 ms later. It charges nothing and schedules nothing; it can only put the outage on the slow tier, or hold the next round 5 s from that reply. It is taken once, for that connection, and not after another was installed. Lost after 29 950 ms on the slow tier: two failures and slow. Installed at 1 770 000 ms and silent at 1 799 950: paused at 1 800 000, by the core's own timer, and no dial. The delay before a retry also runs from the loss now, not from the end of the wait.

**P1, a refused handoff lost its charge.** With the loss recorded at once, an outstanding B is the outage's round from that step (§4.4, third row), so its failure is a charge and its refusal is the outage's tier, whatever A's cause turns out to be. The test runs each of four causes of A against three answers of B twice, with A's cause known at once and heard 90 ms later, and requires the same state, count, tier and dial times. *The same hole by another way, found while closing it:* B's answer could be dispatched before the event of A's end, though `ended()` already said it; the step applied the answer first and dropped the charge. A connection that has ended is now found before the call of a step is applied.

**P2, the fake admission forgot the grant in flight.** It kept only the newest candidate, so `admitted(1)` after a paste of revision 2 left `active` null, and the test looked only at the call. The fake now keeps the expiry of every revision it offered. T14 asserts the revision and the expiry of `active`: pasted over while it was dialed, withdrawn while it was dialed, kept across a loss, not moved by a refused handoff. **For S7 and S8:** the real source has the same duty, and the text of `AdmissionSource.admitted` says so: `rev` need not be the candidate any more.

**What a caller sees that is new.** During the wait `view().cause` is undefined, also when an earlier handoff had failed with one; the failure of an attempt after the loss is the later news and is not replaced by A's late cause. `retryAt` during the wait is not before its end.

**Shown to fail before.** Against `supervised.ts` and `pacing.ts` of `af2830d5` seven tests of today's file fail: the typed close (its assertion that the loss was "not charged yet" was the defect), the three named "the loss is paced from the instant it occurs", the two named "§4.4", and the one on an earlier handoff's cause. With the old fake the new T14 test fails. Mutants: 63 of the core (8 new, one of them the deferral itself) and 77 of the pacing (5 new). The randomized oracle of the pacing issues losses without a cause and causes heard later. T7's row on `expired` now takes a further step before it says A was kept: without it the mutant for reading 2 survived.

**Second send-back, P1: a failed handoff dialed the next relay with a revision already known to be expired.** The three findings above were accepted. What was left: during the wait for A's cause, B's refusal was applied before the held connection was read again. With two relays and one revision, A silent at 42 000 ms and both B's refusal and A's `expired` there at 42 050, the core dialed the second relay with revision 1 and cancelled that dial in the same step: dials at 0, 40 000 and 42 050. P7 forbids the dial, not only its result. The adapter's `ended()` is a synchronous read and its notification comes later, so the order is real. The cause of a loss is now read where a connection's end is, before the call of a step is applied; `#tick` no longer reads it. The new P7 test runs both orders with no newer revision (dials at 0 and 40 000, none later), with one pasted before the handoff and with one pasted during it (both go on to the second relay with revision 2 at 42 050, and it installs). It fails on `5ee8335a`; the mutant that applies the call first is `handoff-advances-before-the-cause` (64 of the core now). One difference between the orders remains and is meant: when A's end is heard first, B is given up here, uncharged; when B's refusal is dispatched first, it was the relay's answer and is charged.
