# Automatic reconnect for the call page, round 3: the slice-1 specification

Status: design proposal, no product code. Replaces `proposal-2026-12-27-reconnect-r2.md` for slice 1. Answers `reviews/2026-12-27-reconnect-r2-review.md` (SEND BACK, narrowly; keep the fresh-generation design).

Evidence tags: **[run]** I ran it on 2026-12-26 and the output is in `reviews/2026-12-27-reconnect-r3-probes.log`; **[read]** I read the code, line numbers as at `main` `ec874cb9`; **[review]** established by the round-2 review; **[inferred]** reasoned, not observed. `C/` is `clients/call-crypto/`. `S:` is `specs/call-e2ee/spec.md`, `R:` is `openspec/specs/relay-room-auth/spec.md`.

Settled by the owner and not reopened here: the host is paused, not ended, for 30 minutes after expiry (slice 2, Appendix A); a reload is manual and nothing is stored; a guest returns by an explicit new join with a fresh invite; screen sharing stops on a drop and needs a click; a short playback restart on reconnect is acceptable provided nothing stopped or captured offline is in it.

## 1. What changed since round 2

1. A new generation no longer reuses the plaintext broadcast. Each generation gets its own Hang broadcast, local path and encoder outputs. Camera and microphone *sources* are kept; what they produced before the renewal cannot reach the new generation (§2.1).
2. A second reader defect is a precondition of slice 1, beside `mjolnir-a8tt`: `mjolnir-rurh.9.2.8` (§2.2, §3).
3. Starting a generation is a bounded, cancellable attempt. A factory that never settles fails after 10 s and holds nothing (§2.3).
4. Every dial has its own outgoing origin as well as its own input, so a connection that is only a candidate announces nothing (§4.2).
5. There is one self reader for the whole session. A renewal yields to another device that authenticates; it never mints in answer to supersession (§4.5).
6. A connection is installed only when it is *usable*, and its end is read synchronously in the step that installs it (§4.2).
7. Pacing has one next-eligible time and per-trigger floors that hints and clicks cannot lower (§4.8). The Reconnect button is specified in every state (§4.10).
8. Everything slice 1 adds sits behind one switch that is off by default, in a new core beside today's. The commit order is fixed (§7).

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
- **M2.** A generation is created only after a connection is installed and the guard has passed (§4.5). It attaches outputs only for sources that are live and whose choice is on *at that moment*.
- **M3.** A choice is recorded even when there is no publisher. Camera or microphone turned off while offline stops that source then; a renewal does not re-acquire it. Turned on while offline, the source is acquired then (the permission wait is outside every queue) and attached by the next generation.
- **M4.** Screen sharing: the loss step stops the source track, cancels a pending acquisition (a late result is stopped on arrival), sets the choice to off and clears the button. Only a click starts it again. No renewal ever attaches it.
- **M5.** The bridge is given the exact local path of its own generation. A local path is never shared by two generations.
- **M6.** At the 30-minute automatic stop (§4.8) the kept sources are released and the choices stay. A manual restart acquires them again.

**Proof [run, P1b].** Same real components, one Hang broadcast and path per generation, sources modelled as emitters that keep running:

```
gen2 (after a drop; screen stopped; frames emitted while offline):  manifest audio, catalog.json, video
     fresh reader received: g2-video, g2-audio          mirror serves no "screen" track
gen3 (after a second drop during which the microphone was muted):   manifest catalog.json, video
     fresh reader received: g3-video                    mirror serves no "audio" or "screen" track
sources acquired in total: 3 (camera, microphone, screen: once each)
```

**Why the path is per generation [run, P1c].** Today the previous Hang broadcast is closed only after its retirement settles. A bridge started in the factory's order on a path that the previous broadcast still holds bound the previous broadcast, and `start()` rejected with `broadcast is closed`. A unique path removes the case.

**Not shown by the probe.** Real captures and encoders. Three things rest on them and are the gate on the media commit (§7, S5; browser check C1): a closed audio encoder keeps no PCM for the next one [review cites `audio/encoder.ts:160–161,489–494`]; the first video frame of a new encoder is a keyframe [inferred]; building a new capture over a live track asks for no permission in Firefox and Brave [inferred].

### 2.2 A reader can refuse every new epoch for good (P0, `mjolnir-hfnd`)

**Reproduced against `main` [run, P2a].** Real `DecryptBridge`, manual clock, no reconnect code. 256 real epochs were offered one at a time; for each the connector returned no remote and the probe ended. Then a healthy publisher was offered:

```
misses: probe_ended ×256; generations held: 256; connector calls: 256
healthy publisher: now → probe_refused, +61 s → probe_refused, +1 h 1 min → probe_refused; connector calls still 256
after 255 misses instead [P2b]: accepted; generations held after: 0
```

**It is a defect in today's reader, independent of reconnect and of `mjolnir-a8tt`.** The bridge binds a consuming generation before it asks for a remote (`C/bridge.ts:823–840,874–887`), keeps it for the life of the policy, and refuses before any transport once 256 are held. Today a relay that announces paths it never serves reaches it. Slice 1 makes it reachable without a hostile relay, because every reconnect of a publisher is a new epoch. So it is a precondition, not a design change: §3.

What the design does on its own side: readers do not probe while the page has no connection (§4.7), and a page mints an epoch only on a usable connection (§4.5), so a page's outage causes no probing by that page, and a page adds at most one epoch for each connection it actually installed.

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
- **G2.** Timeout, loss, replacement, supersession and Leave act in one synchronous step: the queue is freed first, the timer cleared, the attempt's authority closed (which runs the releases the adapter registered, so `bridge.retire()` runs now), the state reported. Nothing is awaited.
- **G3.** A late result is fenced twice. The adapter checks authority after every await and before the announcement, and registers each resource with the attempt the moment it exists (today's contract, `C/page/ports.ts:317–351`). The core installs a result only if the attempt is still the pending one and its authority is open, checked in the step that installs it.
- **G4.** Media permission is never inside the gate. `join()` and `resume()` settle on the gate's outcome; camera and microphone start separately and report per slot.
- **G5.** `join()` settles `{connected: true, publishing: boolean}` once a connection is installed and the first attempt has an outcome (`ready`; or `failed`, `cancelled`, superseded: watching only), and `false` on Leave, call end or a missing API.
- **G6.** Cleanup promises are dropped from the settling list as they settle. Leave aborts every outstanding dial synchronously.

**Proof [run, P3c–P3g]**, a 60-line model of G1–G3 in the probe file: a factory that never settles ends `failed` at exactly 10 s and the next `start()` calls the factory again; its result arriving after the second attempt is live announces nothing and is released at once; a loss during a start settles it `cancelled` in the same step; a success arriving two reconnects late is disposed; three duplicate starts make one factory call; Leave settles a pending start and later starts call nothing.

## 3. Preconditions

Both are reader fixes that ship on their own, not behind the switch.

| Bead | State | Property | Gate before the first slice-1 commit that depends on it |
|---|---|---|---|
| `mjolnir-a8tt` | landed (`0e24a286`) | A retry owed by an ended instance no longer silences the reader. | Its use through `offline()` is still untested [review]. Test B2 (§6) runs it through `offline()` and lands with S2. |
| `mjolnir-rurh.9.2.8` (new; reported as `mjolnir-hfnd`) | open | Nothing is bound or counted for an epoch until the connector returns a remote. A generation cancelled before any open may be reclaimed. A generation that opened a remote is never reclaimed above the mark. Budgets, backoff, bars, the accepted generation and marks are unchanged. The limit is a distinct reader fact. | P2a green: 257 successive misses, then a working stream, with one previously charged epoch also offered. P2b unchanged. The fail-closed test for spent entries stays green (`C/c2-review.pinned.test.ts:365–391,433–450`). |

If a reader still reports the limit after the fix, the page shows that person as "cannot be followed in this session" and the recovery is an explicit new join, which builds a new reader.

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
- **D3.** A resolved dial is a **candidate**. Its announcement feed is opened at once and collected (§4.7). It becomes **usable** when the feed has delivered its whole initial set (`synced()`), which also shows that the peer answered [inferred for Lite-06; test A1c]. A candidate that is not usable when the limit passes is aborted with cause `lost`.
- **D4.** An attempt has exactly one outcome: installed, failed with a cause, or abandoned. It is installed only if, in one synchronous step: it is the current attempt, the session is open, `ended()` is `undefined`, its admission revision is still usable, the call has not ended, and the limit has not passed. Otherwise its transport, input and output are closed and nothing is reported.
- **D5.** Because the outgoing origin is the attempt's own and empty, a candidate announces nothing, and a generation started later is announced only by the connection it was started on [review, finding 4: with a shared origin both connections served the old generation before the caller had the result].

### 4.3 The loss step

Runs when the current connection's `closed` settles, when its feed ends or fails, or when its admission revision expires. Synchronous, in this order, awaiting nothing:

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
| B fails, or passes its limit | B is aborted. A, its readers and its generation are untouched. State `connected` with the note "kept the current connection". |
| B usable, A still current | Install B as above, then close A. The other pages see one new epoch. |
| A ends while B is pending | The loss step runs once for A. B continues as the outage's first round; no second round starts beside it. |

### 4.5 The self reader and the guard

- **V1.** One self policy and bridge per session, built at the first install, fed the own-label paths of every connection's feed. It keeps the greatest epoch of another instance it ever authenticated, the **mark**, for the session's life.
- **V2.** The page keeps the set of epochs it minted itself. Before a new epoch is exposed, it is added to that set and given to the policy with `resumePublishing` (`C/reader-policy.ts:670–674`), so the page never probes its own path.
- **V3.** A minted epoch is published only if it is greater than every epoch this page minted before and greater than the mark. Otherwise nothing is announced: below its own last epoch is `publish_failed` (retried by the next start); below the mark is `superseded` with the text "another device with a later clock is publishing".
- **V4.** **A renewal yields.** Before the gate starts any generation other than for Join or "Publish here" (so: after a redial, and after a handoff, including one started by the Reconnect button), the page looks at the usable connection's initial set. If it holds an own-label epoch that is not this page's and is greater than this page's last published epoch, the self reader probes it, for at most 3 s. Authenticated: this page is superseded and mints nothing. Failed or timed out: the generation starts. Stated consequence of the timeout: the returning page then publishes the greater epoch and the other device is superseded; that device shows "Publish here". Priority is promised only to an instance authenticated inside the 3 s.
- **V5.** Supersession at any time ends the generation and is never answered by minting. Only Join and "Publish here" mint without the guard; both are explicit. "Publish here" obeys V3.

### 4.6 Media

§2.1, M1–M6. In the core, a video or audio slot has a *source* part under the session and an *output* part under the generation. A source that ends while offline (`onEnded`) is reported as today and is not re-acquired by a renewal.

### 4.7 Readers and the feed

**`offline()`** on the decrypting bridge. Synchronous and idempotent: mark every candidate unavailable; abort the live probe and its timer; end the accepted session exactly once; cancel retry work; fence queued continuations, including the kick queued behind an outstanding connector call (`C/bridge.ts:933–944`); stop the 250 ms kick until the next reconcile. Epoch state, marks and budgets stay. Stated cost: a probe cut by a loss is charged as a timeout, so that epoch's next probe waits 3 s doubling to at most 60 s (`C/reader-policy.ts:385–393`), not always 3 s as r2 said.

**The feed** is collected per connection, independently of the readers:

- **F1.** A path counts only if it has exactly three segments, a label on the roster and not removed, the opaque segment derived for that label, and a valid epoch. A path whose label's opaque is still being derived is held, not dropped.
- **F2.** The collected set is authoritative for that connection. Readers are reconciled from it at install and on every change; no reader depends on an announcement being repeated.
- **F3.** The reader port returns what the bridge returns for `announce` and `reconcile` (discarded today at `C/page/ports.ts:275–277`). An incomplete result marks the label unreconciled.
- **F4.** A reader factory has a 10 s limit. A label that is still in the set and whose reader failed, timed out or is unreconciled gets one rebuild or reconcile after 10 s, with no further event needed. A second failure waits for the next install.
- **F5.** A feed that ends, fails or never syncs is a loss of that connection (§4.3) or the failure of that candidate (D3). Recovery is the supervisor's next paced round, not a feed-only retry.

### 4.8 Pacing

One supervisor state: the outstanding round (at most one), one next-eligible time, the tier, the failure count, the outage start, and a floor per cause. A round is one pass over the configured relays in order. Time is a monotonic clock and jitter is a function, both injected.

| Trigger | Fast tier | Slow tier | After `busy` |
|---|---|---|---|
| Timer | `max(2 s since the last round started, j × min(15 s, 0.5 s × 2ⁿ))` after the round ended, `j` uniform in [½, 1] | `j × 60 s` after the round ended | not before 5 s |
| Hint: `online`, tab visible, admission changed | not before 5 s since the last round started | not before 30 s since the last round started | not before 5 s |
| Reconnect button | not before 2 s since the last round started | not before 10 s since the last round started | not before 5 s |

- **P1.** A hint or a click only moves the next-eligible time earlier, down to its floor. It never starts a second round, never lowers a floor, and never resets the tier or the failure count. The 5 s, 30 s and 10 s are floors, not jitter bases.
- **P2.** The slow tier begins 120 s into an outage, or at once when a round's cause was `refused` or `incompatible`. It ends only with the outage.
- **P3.** An outage begins at the first loss, or at Join. It ends only when a connection has stayed installed for 30 s. Until then the failure count, the tier and the outage start are kept, so a connection that flaps does not restart the fast tier.
- **P4.** Bound that follows: at most 27 automatic round starts in the first 120 s and 56 in the next 28 minutes, 83 per outage window, whatever the hints. Tests count transport opens at the port, not rounds (§6, T11).
- **P5.** Thirty minutes into an outage the supervisor stops: no timer, hints ignored, sources released (M6), state `paused`. It never restarts on `online`. The Reconnect button or the tab becoming visible starts a new 30-minute window with the same admission. The button stays available on a page that is visible throughout.
- **P6.** `incompatible` belongs to the relay that said it. The page never declares itself incompatible from a relay's answer; it retries on the slow tier and says "this page may be out of date; reload to update".
- **P7.** `expired` for a revision stops every dial with that revision (§4.9).
- **P8.** Wake and admission listeners are disposed when the session ends.

### 4.9 Admission

The core reads a provider-neutral snapshot; it knows nothing of who issued a token.

```ts
interface AdmissionSnapshot {
  callEndsAt: number | null;                                        // seconds, by the page clock
  active: { rev: number; expiresAt: number } | null;                // what the current connection presented
  candidate: { rev: number; token: string; expiresAt: number } | null;   // what the next dial presents
  unusable?: "expired" | "ended" | "none";                          // why there is no candidate
}
interface AdmissionSource { snapshot(nowSec: number): AdmissionSnapshot; onChange(fn: () => void): () => void }
```

- **A1.** The snapshot is read before a dial starts, at the token's point of use, on every wake, before the install step and after every await that enables media. The call's end and a revision's expiry are separate facts: `callEndsAt` ends the session; a revision's expiry ends the connection that presented it.
- **A2.** When the active revision expires, by the page clock or by the relay's `Expired`, the current connection goes through the loss step with cause `expired`, even if a newer revision was pasted. The newer revision is never rejected for it: an attempt is fenced on *its own* revision still being usable.
- **A3.** A replacement that expires earlier than the current candidate is refused at the paste, with its own text.
- **A4.** A new revision while disconnected is a hint. A new revision while healthy schedules a handoff (§4.4) 60 s before the active revision expires, or at once if less remains (R:249).
- **A5.** With no candidate, or after `expired`, there are no automatic and no manual dials for that revision. The host can paste; a guest can leave and use the paste box on the first page (slice 3 improves this).

In slice 1 the call ends where it ends today: a guest's at the expiry of the first admission, the host's at the expiry of the latest accepted revision. Slice 2 replaces the host's end by the pause.

### 4.10 The Reconnect button, in every state

| State shown | Automatic behaviour | What Reconnect does | Other controls |
|---|---|---|---|
| `connecting` (Join clicked, first round) | Round outstanding. | Nothing new; clicks fold into the round. Shows progress. | Leave |
| `reconnecting` (round outstanding) | As above. | As above. Never a second dial beside it. | Leave |
| `waiting` (next round scheduled; also after `busy`, `refused`, `incompatible`) | Timer per §4.8. | Moves the round to the earliest permitted time and shows when ("retrying in 4 s"). | Leave |
| `checking` (guard, §4.5) | At most 3 s. | Nothing new. | Leave |
| `connected` | None. | Handoff (§4.4). On failure the current connection is kept and the page says so. | Leave, media |
| `connected`, handoff pending | B outstanding. | Nothing new. | Leave, media |
| `connected`, publishing failed or timed out | None. | Starts the gate again on the current connection; no dial. If the connection has gone, dials first. | Leave |
| `superseded` | Redials for watching only; never mints. | As in the row for its transport state, for watching. | **Publish here** (explicit, V3), Leave |
| `paused` (30 minutes without a connection) | None. | Starts a new 30-minute window, first round now. Becoming visible does the same. | Leave |
| No usable admission, or `expired` | None. | Replaced by the paste box for the host; for a guest by Leave and the instruction to open a new invite. | Leave |
| Transport API missing | None. | Not shown. The page names the supported browsers. | Leave |
| Call ended | None. | Not shown. The page keeps the role's context: the host can start again, a guest gets the paste path. | — |
| Left | None. | Not shown. | Home |

A first join that fails is an outage that began at Join: `waiting`, with the same button and pacing. That replaces the special case added for `mjolnir-hqdn` (Reconnect retries the join before the first success). The `mjolnir-hqdn` change stays as the behaviour with the switch off; its regression test (a click after a failed first join opens a second transport) is run in both modes and must pass in both.

### 4.11 The switch

`reconnect: "manual" | "auto"`, default `"manual"`. The page reads it once in `enterCall`.

- `manual`: today's `CallSession`, today's ports and today's tests, untouched by slice 1 apart from the two precondition fixes and `mjolnir-hqdn`.
- `auto`: the new core (`C/call/supervised.ts`) with the new ports. Everything in §2 and §4 lives there or in additions that `manual` never calls (`offline()`, the attempt-shaped dial, the per-generation factory).

The switch stays until the evidence in §6 exists for the integrated page, and for one release after the default changes, so that a rollback is a one-line change. How `auto` is selected before the default changes is the one decision in §10.

### 4.12 What slice 1 guarantees, and what it does not

Guarantees, each with a test in §6: a lost connection is redialed without a click inside the bounds of §4.8; nothing captured while offline and nothing from a stopped or muted source is published under a later generation; a candidate announces nothing; a connection known to have ended is never installed; a stalled factory, feed or permission prompt cannot hold a redial; a renewal does not take publication from a device that authenticates within 3 s; the button does something defined in every state.

Not guaranteed: continuity of playback across a reconnect (the other pages restart that person as for a late joiner); recovery after the admission expired (slices 2 and 3); recovery after a reload; that a device which could not be authenticated within 3 s keeps publication (V4).

## 5. Every other finding of the review

| # | Finding | Change | Where |
|---|---|---|---|
| 4 P1 | A speculative handoff already serves the old generation. | Each dial has a private, empty outgoing origin; the generation is bound to the connection it starts on; A is kept until B is usable; the three handoff cases are specified. | §4.2 D1, D5; §4.4. Test A1d, T7 |
| 5 P1 | The self check can pick the wrong device or reset history. | One self policy and bridge for the session, `resumePublishing`, the page's own epochs filtered before a path is exposed, the mark kept, no publication below it, no automatic minting after supersession, priority only for an instance authenticated in a bounded guard, the timeout choice stated. This part of slice 5 is in slice 1. | §4.5 V1–V5. Tests T8, T9 |
| 6 P1 | A promise alone cannot prevent a dead or late install. | Synchronous `ended()` read in the install step; one outcome per attempt; five conditions checked together; one absolute limit, passed to the pin; candidate and usable are different stages; pacing resets only after 30 s of stability. Causes are matched on the error class first. | §4.2 D2–D4; §4.8 P3. Tests T1, T13, T14, A1a–c |
| 7 P1 | A quiet label or a broken feed is not recovered; `offline()` was underspecified. | Authoritative set per connection; all three segments validated; reader results propagated; one timed rebuild with no further event; factory limit; a failed feed is a loss. `offline()` is synchronous and idempotent and its cost is stated as up to 60 s. | §4.7. Tests T17 (no repeated announcement), T10, B1 |
| 8 P1 | Wake-ups defeat the slow tier; the button was unspecified. | One round, one next-eligible time, floors per trigger that nothing lowers, outage measured until 30 s stable, opens counted, no page-wide `incompatible`, no silent renewal on `online`, listeners disposed. Button table. | §4.8, §4.10. Tests T11, T12, T15, T22, T23 |
| 9 P1 | Admission and call end need separate authority. | Snapshot with call end, active and candidate revisions and a reason; checked at five points; A's expiry tears down A and never rejects B; shorter replacements refused; a handoff 60 s before expiry while healthy. | §4.9. Tests T12, T14, T24 |
| 10 P1 | The gates could pass while the claim was false. | Opens and charges counted separately; freshness per epoch with the player attached and repeats counted apart; relay-originated requests counted in a two-hop run with the known open case shown. | §6 |
| 11 P1 | Host-pause wording. | The reviewer's text, verbatim. Slice 2 is otherwise unchanged. | Appendix A, §8 |
| 12 P2 | Commit order and test dependencies. | Offline lands before renewal; every commit is additive; the old core and its tests are untouched; the switch covers all of it and outlives the default change. | §7 |
| — | E2's retire-first variant was flaky. | No test asks for cached frames. Tests assert each fresh marker exactly once and count old markers apart. With an output set per generation there is no cached group to re-send. | §6, B6 |
| — | Counters. | Every writer comes from `produce()`; no producer is rebuilt from an old epoch; the single-module check is repeated per built chunk at S5; a mint that is not greater than the page's last is not published. | §4.5 V3; test A3 |
| — | Role context is lost at `endCall`; an expired invite shows only Leave. | A call that ends keeps the role's context; an expired invite gets the paste path. | §4.10 last rows; `C/page/app.ts:189,406–420`; test T23 |

## 6. Tests

The tests of r2 §9 stand except as changed here. Every test names what must make it fail. New test files are added to `C/scripts/test-manifest.json` in the commit that adds them.

**Core, deferred fakes (`C/call/supervised.test.ts`).**

| Id | Asserts | Must fail when |
|---|---|---|
| T1 (changed) | A transport whose `ended()` is already set when the dial resolves is not installed: no `connected`, one outcome, its input and output closed. The automatic next round is asserted in T11, not here. | the latch is a promise callback only |
| T5 (changed) | P3c–P3g on the real core: a factory that never settles gives `publish_failed` at 10 s; the next start calls the factory again; a late success after one and after two reconnects announces nothing and is released; duplicates fold; Leave settles. | no limit; fence at dequeue only |
| T6 (changed) | Across three renewals: sources acquired once each, outputs built once per generation, Hang broadcast paths all different, the bridge given its own generation's path and connection output. | outputs kept; path reused |
| T7 (changed) | The three rows of §4.4, including A ending while B is pending: one loss step, no second round. | B shares the output; loss step run twice |
| T8, T9 (changed) | V1–V5: one self policy across three renewals; `resumePublishing` before the announcement; a foreign greater epoch that authenticates → no mint; one that times out → mint after at most 3 s; a mint below the mark → nothing announced; supersession never followed by an automatic mint. | policy per publisher; mint on supersession |
| T11 (changed) | The table of §4.8 with injected clock and jitter, exact times. One hint per second for 30 minutes: at most 83 round starts, counted as transport opens at the port. A connection lost after 29 s keeps tier and count; after 31 s it does not. | a hint lowers a floor; reset on every install |
| T15 (changed) | At 30 minutes: no timer, `online` ignored, sources released, choices kept; a click and a visibility change each start a window. | restart on `online` |
| T17 (changed) | A reader factory rejects and **no further announcement arrives**: the label is rebuilt after 10 s. A wrong opaque segment is not counted. A feed that ends is a loss. An incomplete reconcile is retried once. | retry driven by the next event |
| T20 (new) | `join()` settles watching-only when the page is superseded before the first generation, and never waits for a permission prompt. | join awaits media |
| T21 (new) | Choices made offline: microphone muted during the loss is not attached; camera turned on during the loss is attached; a screen acquisition pending at the loss is stopped on arrival and the choice is off. | intent read from the publisher |
| T22 (new) | One case per row of §4.10: state, click, resulting dial count and state. | any row missing |
| T23 (new) | Wake and admission listeners are disposed at Leave and at call end; role context survives the end; an expired invite offers the paste path. | — |
| T24 (new) | A expires with B pasted: loss with cause `expired`, then a dial presenting B. A shorter replacement is refused. An `expired` revision is not dialed by a click. Healthy with B pasted: a handoff 60 s before A's expiry. | fence on the active revision |
| T25 (new) | The `mjolnir-hqdn` regression in both modes. Every state of the new core has text. | — |

**Adapter, pinned.** A1a: each close code as a `Session` error maps to its cause; a stream error with the same number and a local abort map to `lost`. A1b: at 10 s the pin has closed what it opened and a late session is closed. A1c: a Lite-06 pair whose `connect` resolves before the peer's SETUP and whose peer never answers is never usable and is aborted. A1d: two attempts with private outputs; before the caller holds B's result neither announces a generation; a generation started on B is announced by B only (the review's experiment for finding 4, inverted). A2: probe P1b as a test with the real Hang broadcast. A3: one UUIDv7 module per built chunk, and a non-increasing mint is refused.

**Bridge, pinned, manual clock.**

| Id | Asserts |
|---|---|
| B1 (changed) | `offline()` twice equals once; it runs to completion in one step; a reconcile queued before it does nothing after it; the 250 ms kick is stopped until the next reconcile. |
| B2 (replaced) | Through `offline()`, not `withdraw`: connector calls, manifest opens, opens of each video name, and policy retry charges are four separate counters. After seven failures the expected values are those the review measured on the seven-failure cases of `C/session-close.pinned.test.ts`, early and late: video opens 8 and 8, manifest opens 9 and 8, **one** retry charge in the new window. Also six failures, and a loss repeated during the wait. The test never asserts that opens equal charges. |
| B3 (changed) | Handles issued before `offline()` are actually submitted after it and are refused with no state change. |
| B4 (changed) | Under one reader across an epoch switch: an equal group number continues; a duplicate is not delivered twice; a lower epoch offered afterwards delivers nothing; media not yet seen and inside the accepted epoch's authenticated window is delivered even when delayed (S:123–125). The assertion is not "no frame below the mark". |
| B5 | The precondition gate of §3 (P2a, P2b, spent entries). |
| B6 (new) | Freshness: one subscription on the mirror, held open across the switch and never closed or reacquired. After the switch every video **and** audio marker of the new epoch arrives exactly once; markers of the old epoch, of the offline gap, of a stopped screen and of a muted microphone are counted separately and the count is 0. |

**Integrated, `auto` mode, local relay, Firefox and Brave (S8).** C1–C10 of r2 stand, with these changes.

| Id | Change |
|---|---|
| C1 | Real captures and encoders. The source is a canvas that draws a counter and a tone whose pitch steps each second. Ten seconds of outage with the screen shared, the microphone muted during the outage. On the other page, measured on what is **played**: counters only from after the renewal; no screen; no audio; first video frame a keyframe; no permission prompt. Both directions, three renewals in a row. This is the gate on S5. |
| C2 | The run must show that A's subscription was still held when B's announcement arrived (A's close is delayed to force the overlap). |
| C4 | Two runs: an early `Expired` from the relay with the local countdown still running, and the local countdown with no relay close. |
| C5 | Two runs: a typed `Unauthorized` close, and a refusal with no code. |
| C6 | Timers throttled; times measured from the wake. |
| C7 | A reload during a live call, and the browser's session restoration: nothing is restored. |
| C11 (new) | **Back-fill requests, two hops** (page → Rust relay → page), 60 s per run, a reconnect in each: clean; reordered; first group lost; last group lost; quiet; timers suppressed. Three counters, never summed: requests the reader sent, requests the relay forwarded, requests the relay originated (`fill.is_fetch()` separates them [relay-fetch findings]; the relay logs them at debug). Limits declared before the run: clean runs 0, 0, 0; with injected loss the reader sends at most two per lost group; the relay originates at most one per out-of-order audio group and eight per run; any sustained walk (16 consecutive group keys requested) fails the run. |
| C12 (new) | **The throttled silent control, shown not hidden.** The run of the review (M4: throttled, no manifest) is part of C11's matrix with the same limits. It is expected to fail them today (2,658 requests, 2,215 below the mark [review]) and is reported as *known open, `mjolnir-rurh.9.2.6`* with its three counts printed in every report. Slice 1's back-fill claim is scoped to exclude it until that bead closes; the case turning green must be noticed, so it is an expected-failure entry, not a skip. |

## 7. Commits

Each is green on `C/scripts/test.sh`, `typecheck-page.sh` and `pinned-deps.sh verify`, adds only, and leaves the `manual` path and its tests as they are. Nothing before S7 is reachable from the page.

| # | Content | Tests | Needs |
|---|---|---|---|
| P-a | `mjolnir-a8tt` | landed | — |
| P-b | `mjolnir-rurh.9.2.8` | B5 | — |
| S1 | Pacing as a pure module: tiers, floors, outage and window, with injected monotonic time and jitter. | T11, T15 (schedule part) | — |
| S2 | `DecryptBridge.offline()`. | B1, B2, B3, B4 | P-a |
| S3 | Feed collector, path validation, reader results returned, timed rebuild; its fakes. | T17 | — |
| S4 | Attempt-shaped dial in the adapter: private output, limit and signal to the pin, typed causes, `ended()`. | A1a–d, T1, T13 | — |
| S5 | Generation factory and output factory in the adapter: Hang broadcast, path and bridge per generation; sources apart from outputs. | A2, A3, B6; **C1 run locally before merge** | S4 |
| S6 | The supervised core, part 1: attempts, usable, install, loss step, readers offline and reconciled. No publishing. | T1, T7 (transport rows), T10, T14, T16, T18 | S1–S4 |
| S7 | The supervised core, part 2: gate, generations, media choices, self reader and guard, admission snapshot, handoff with a generation. | T5, T6, T7–T9, T12, T20, T21, T24 | S5, S6, P-b |
| S8 | The page: the switch, states and text, the button table, the wake port, role context at the end. `manual` is still the default. | T19, T22, T23, T25; the page's existing tests in both modes | S7 |
| S9 | Integrated evidence in `auto`: C1–C12, recorded under `reviews/`. No code. | — | S8 |
| S10 | The default becomes `auto`. The `manual` path, its tests and the switch stay. Gated on S9 being reviewed. | all, both modes | S9 |
| S11 | Remove the `manual` path, the old core and its tests. A separate decision, not before one release on `auto`. | — | S10 |

Why this order answers the review: `offline()` (S2) and its wiring (S6) land before any renewal (S7), so no commit can renew a generation while readers still hold a dead session. The existing tests that assume the old meaning of join and reconnect (`C/call/session.test.ts:444–461,568,725,846–877`) are not edited, because the old core is not edited; the new core has its own, with the failed-join case in T22 and T25. S9 and S10 are gated together; S10 keeps the switch.

## 8. Later slices

Each is a paragraph. None is redesigned here.

**Slice 2, host pause.** At the governing expiry the host's page pauses for up to 30 minutes and resumes the same call on an explicit fresh admission. The wording is Appendix A, taken as given; r2 §6 items 4–6 stand, with item 5 compared against the governing grant. *Needs from slice 1:* the snapshot's active and candidate revisions (§4.9), the loss step with cause `expired`, release of sources with choices kept (M6), a resume that is one supervisor round with an explicit admission, and a fresh generation on success (§2.1, §4.5).

**Slice 3, a guest returns with a new invite.** An explicit new join, as r2 §7.2. It must validate root, key, key id, expiry and a changed label, fence a double paste, and carry the mute choices into the new join. From the first page the flow is "Use invite", then "Join"; it is one click only from inside the ended call. *Needs from slice 1:* role context kept at the end of a call and the paste path for an expired invite (§4.10), and choices held by the session rather than the publisher (M3).

**Slice 4, more than one relay.** *Needs from slice 1:* a round is already one ordered pass over the relays; causes are remembered per relay (P6); one round outstanding (P1).

**Slice 5, a second device.** The part that could not wait is in slice 1 (§4.5). What remains is the wording and placement of "Publish here" and telling the two devices apart. *Needs from slice 1:* the `superseded` state and V3.

## 9. Not established

- Real captures and encoders under a renewal: no retained audio, a first keyframe, no permission prompt (C1). The probe used marker frames.
- `mjolnir-a8tt` through `offline()` (B2). The offline operation does not exist yet.
- That a synced feed is a sufficient sign of a usable Lite-06 connection (A1c) [inferred].
- How many transports one dial opens. The bound in P4 is in rounds; T11 and C3 count opens.
- The production relay with two sessions for one label during a handoff (C2), and every two-hop request count (C11, C12). Nothing here touched a relay.
- P3c–P3g prove the gate's rules on a model, not on a core that does not exist yet (T5 repeats them there).
- I did not run the full `C/scripts/test.sh`. The probes use the real bridges, policy, Hang broadcast and `CallSession` from `main` `ec874cb9`; they were first run at `870ca435` and rerun unchanged in result after two reader fixes landed (`2bfffb91`, `ec874cb9`).

## 10. Decisions for the owner

One, and it is new.

**How `auto` is selected before it is the default.** S9 needs the integrated page in `auto` against a real relay, and the production page must keep `manual`. Two ways:

- (a) *Recommended.* The page honours `?reconnect=auto` on its URL while the default is `manual`. One artifact; evidence can be gathered on the deployed page by whoever opens that URL; everyone else is unaffected. The parameter selects a code path and carries no secret. It is removed in S11.
- (b) A build flag only. No URL surface, but the evidence then comes from a second artifact that is not the one deployed.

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

All in `reviews/`, with one log, `2026-12-27-reconnect-r3-probes.log`. In-process only: no browser, codec, relay or network.

| File | Tests | Result on `main` `ec874cb9` |
|---|---|---|
| `2026-12-27-reconnect-r3-probe-media.ts` | P1a reproduce; P1b design; P1c shared path | 3 pass (P1a passes by asserting the leak) |
| `2026-12-27-reconnect-r3-probe-reader-capacity.ts` | P2a gate; P2b boundary; P2c control | P2a **fails** (the defect); P2b, P2c pass |
| `2026-12-27-reconnect-r3-probe-publisher-start.ts` | P3a today's core; P3b real bridge; P3c–P3g gate model | 7 pass (P3a passes by asserting the stall) |

P2 and P3 run from `clients/call-crypto/` with the pinned dependencies. P1 also needs Hang's `publish` sources from the same pin; the harness is in the file's header.
