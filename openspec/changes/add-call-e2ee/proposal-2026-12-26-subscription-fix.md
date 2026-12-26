# Subscription fix: no backward FETCH walk from the call page's reader

Date: 2026-12-26. Bead `mjolnir-rurh.9.2`. Status: implemented in `clients/call-crypto`, for independent review.
Measured background: [`c4-s0-backfill-finding.md`](spikes/complete/c4-s0-backfill-finding.md) and [`c4-sm-prep.md`](spikes/complete/c4-sm-prep.md).
The moq library is pinned at `4a6f522483168ace392718d68b58a402533c897d` ("the pin"). Its file `js/net/src/track.ts` is cited below as `track.ts`.

## 1. The fault

The page subscribes to every protected track with the oldest start and a 60 s delay budget (`SUB` in `bridge.ts`). On moq-lite-06 the pin's reader fills any group it believes is missing with one FETCH per group key. Three situations make it believe that thousands of keys are missing. Every one of those FETCHes is refused, and the relay forwards each one to the publisher.

| | Situation | Why the pin asks | Measured before this change |
|---|---|---|---|
| A | **Join.** The first group is handled before `SUBSCRIBE_START`. They travel on separate QUIC streams, so the order is not fixed. | Fills are floored at the start that START names (`#fillFloor`, `track.ts:2402`). Until START is processed there is no floor, and every key below the first group is asked. | Catalog 5000 FETCHes (to key 0). Video and audio over 7000 each, cut off by the test. Over the relay: see §5. |
| B | **Quiet track.** A track says nothing for more than 30 s and then speaks. | A gap between two old groups was once judged stale, by the age of the group above it. The pin's cache drops that group after 30 s idle. The gap is then judged again against the new, fresh group, and asked. | Catalog 999 FETCHes for a gap of 999 keys. |
| C | **Lost group.** One group fails in transit while the feed goes on. | The same re-judgement, 30 s after the loss, for the gap on each side of the failed group. | Catalog 3998 FETCHes. Video over 4500, cut off by the test. |

A happens on a new subscription of any kind: a join, a new key generation, and a resubscription after a failure.

## 2. The change

Two changes in the reader, both in our bridge. The pin is not patched. The subscription sent to the relay is unchanged (oldest start, 60 s).

**2.1 START gate** (`OwnedTrack.recvGroup`, `owned-reader.ts`). The first receive on a subscription waits for `raw.info()` and then `raw.start()`. `start()` is the pin's public promise that resolves once `SUBSCRIBE_START` has been processed, or the track has closed (`track.ts:4201`). No read happens before that, so the pin never computes fills without the floor.

- `info()` must come first. `start()` resolves at once on a subscription that is not registered yet. The pin resolves `info()` and registers the subscription in the same synchronous step (`lite/subscriber.ts:1597` to `1610`), so after `info()` the next `start()` is the real one.
- A track with no wire subscription (a local one) resolves both at once.
- If the track closes while waiting, the read that follows reports how it ended, as before.

**2.2 Authenticated read floor** (`OwnedTrack.floor`, called from `DecryptBridge`). After each frame that passed authentication and the C1 order check, the bridge sets the lowest group the subscription reads to `frame.group − window`. On a resubscription that keeps its mark, the same floor is set from the mark before the first read. `floor` calls the pin's `withRange`, which is a local read filter: nothing is sent, and the pin withdraws fills for keys that are no longer read (`track.ts:4342`). The floor is never lowered.

- `window` is the C1 reorder window (`windowFor`, `manifest.ts`): 0 for the catalog, 120 ms of group keys for media.
- C1 already refuses every frame of a group below `mark.group − window` as `too_old` (`reader-policy.ts`). The floor stops the transport from reading exactly those groups, and no others.
- The floor is applied to the catalog and media tracks. The manifest track showed no FETCH in any scenario and is left alone, apart from the gate.

Size: 33 lines added and 1 changed in `owned-reader.ts`, 10 added and 2 changed in `bridge.ts`.

## 3. Why each phenomenon goes

- **A.** Nothing is read until START is processed. From then on the pin's own floor holds. This covers join, new generation, resubscription and the manifest, because the gate is in `OwnedTrack`, which every network read goes through.
- **B and C.** The pin asks for an old gap only after its 30 s wait for the live feed. By then the authenticated mark is far above the gap, so the gap is below the floor and is not read.

**What remains.** On a media track, gaps inside the 120 ms window below the mark stay readable, because C1 would still accept a late group there. When such a track resumes after 30 s or more of silence, the pin asks for those gaps from the moment the resuming group arrives until its first frame is authenticated and the floor moves. In the test (six audio groups 20 ms apart, 40 s of silence, one group) that is **5 FETCHes, one per gap, all withdrawn**, against more than 1600 before. The catalog has no window, so it has no remainder.

This is above the ceiling of 2 per media resumption that [`proposal-2026-12-26-c4-rekey-r2.md`](proposal-2026-12-26-c4-rekey-r2.md) §8.1 sets for its own design. See open question 1.

## 4. What the user loses

- **No media.** Every group C1 would deliver is still read. Groups cached before the join are still offered: the start is still the oldest. A late group inside the 120 ms window is still delivered (test P8). An interrupted group is still resumed at its next frame after a resubscription (test R1).
- **A wait for START.** The first frame of a subscription is not shown until START has been processed. START is the publisher's first answer on the subscribe stream, so this is the order the pin itself assumes. In the relay runs of §5 the wait was 4 ms at the median and 16 ms at most, on loopback.
- **Liveness now depends on START.** A relay that sends groups and never sends START used to give media and a walk. It now gives no media on that track, and no FETCH. Closing the track ends the wait.
- **Fewer `too_old` reports.** A group below the floor is no longer handed to the bridge, so the bridge no longer reports `frame_refused: too_old` for it. The frame was refused before and is not read now.

Seen in the relay runs of §5: when the newest cached group reaches the reader first, C1 marks it and refuses the older cached group as `too_old`. That is the same before and after. With the gate, both groups have sometimes arrived by the time reading starts, and the pin then hands them over in order, so the older one is delivered. In the 10 natural Brave joins the oldest cached group was delivered on catalog, video and audio in 2, 1 and 0 joins before, and in 1, 4 and 2 after. With START held it was 0, 1 and 0 of 3 before, and 3, 3 and 3 of 3 after.

## 5. What was checked

**In process** (`c4-backfill.pinned.test.ts`, the pin's in-memory transport and manual clock). Each *product* test runs the bridges as shipped and asserts a hard bound. Each has a *control*: the same scenario with the two changes switched off, which must show the walk.

| Test | Scenario | Before (control) | After | Bound | Why this bound |
|---|---|---|---|---|---|
| J2 | Join, START late on all four subscriptions | catalog 5000, video 7031+, audio 7029+ | 0 | 0 | Nothing is read before START |
| G1 | New generation, START late | catalog 5000, video 5016+, audio 5013+ | 0 | 0 | As J2 |
| R1 | Resubscription after an authentication failure, START late, newer group cached | video 1078+ | 0, and the equal group resumes | 0 | As J2 |
| Q1 | Catalog quiet 39 s, then one change | 999 | 0 | 0 | The gap is below the floor |
| L1 | One group lost in transit on catalog and on video, 44 s feed | catalog 3998, video 4521+ | 0 | 0 | As Q1 |
| M1 | Audio every 20 ms, 40 s quiet, one group | 1610+ | 5 | 80 | 5 gaps in the window × 16. The number asked per gap depends on host scheduling, so it is bounded loosely. Each FETCH must also lie inside the window, which is asserted |

"+" means the walk was still running when the test stopped it. With the product files reverted, six of the seven product tests fail (J2, G1 START late, R1, Q1, L1, M1). The seventh, G1 with START first, is 0 before and after by design.

**Through the relay** (the harness of `c4-sm-prep.md`, rebuilt after `cargo fetch --locked`, loopback, moq-lite-06, WebSocket off). Unlike that document's runs, these use the product `EncryptBridge` and `DecryptBridge`. One page, built twice: from `HEAD` (before) and from the working tree (after). Each join has a new relay process, so each is cold. The publisher writes one group per second on catalog (ms keys 300, 1300, ...), video and audio (the same instants in µs). The reader joins after two groups and is observed for 6 s. FETCHes are counted at the reader, in the relay log at both hops, and at the publisher.

| Browser | START order | Build | Joins | Joins with any FETCH | FETCHes sent by the reader | Relay received | Relay opened upstream | Publisher received | Joins where a first group was handled before its START |
|---|---|---|---|---|---|---|---|---|---|
| Brave 158 | natural | before | 10 | 7 | 19665 | 19665 | 19665 | 19665 | not observable in this build |
| Brave 158 | natural | after | 10 | 0 | 0 | 0 | 0 | 0 | 8 |
| Firefox 161 | natural | before | 10 | 0 | 0 | 0 | 0 | 0 | not observable in this build |
| Firefox 161 | natural | after | 10 | 0 | 0 | 0 | 0 | 0 | 0 |
| Brave 158 | START held | before | 3 | 3 | 14955 | 14955 | 14955 | 14955 | 3, by construction |
| Brave 158 | START held | after | 3 | 0 | 0 | 0 | 0 | 0 | 3 |
| Firefox 161 | START held | before | 3 | 3 | 13146 | 13146 | 13146 | 13146 | 3, by construction |
| Firefox 161 | START held | after | 3 | 0 | 0 | 0 | 0 | 0 | 3 |

- These are counts over the joins that were run, not rates. The four builds and browsers were run in turn, join by join.
- **Brave, before, per join:** 0, 0, 0, 1299, 1299, 2551, 2825, 3294, 3366, 5031. A catalog walk was complete at 300 or 1299 FETCHes. A media walk was still running when the 6 s ended, so the media share is what was sent in 6 s. In two longer runs a media walk ran for 30 s and sent about 12000.
- **Firefox never raced by itself** in 20 joins. The held runs are there so that the fix is exercised in Firefox at all: every `SUBSCRIBE_START` is kept back at the reader until a group of its subscription has arrived, and released by that arrival.
- **The gate's wait:** on the 80 subscriptions of the 20 natural after-joins, from the call of `start()` to its answer: median 4 ms, largest 16 ms.
- **B was not reproduced through this relay.** With a 38 s silence (two plans, 6 runs on the unchanged build, 4 on the fixed one) no FETCH followed the resumption in any run. These runs therefore say nothing about B. The evidence for B and C is the in-process tests.
- No join failed, and no page reported an error.

Fixture and raw results: [`spikes/complete/subscription-fix-hop/`](spikes/complete/subscription-fix-hop/).

**Not checked.** A lost group through the relay (it needs a fault injected between relay and reader). The media remainder of §3 through the relay. Safari. A real network path with loss or delay. The product page with real media.

## 6. Rejected

| Alternative | Why not |
|---|---|
| Live-edge start (`{start: {relative: 0}}`) | 0 at join, measured. But the floor is the first group that happens to arrive, which nothing has authenticated; on a resubscription a newer group handled first hides the group that should resume; and B and C stay (999 and 1999 measured). |
| Budget 0 | Removes all three, and drops every group that arrives after its successor (test P7). |
| Floor from the key of a group as it is received, before authentication | 0 everywhere, measured. An unauthenticated key would decide what is read: one forged high group would hide all real media below it. |
| Publisher declares its gaps (`appendGroup` in `EncryptBridge`) | A publisher change, so old publishers keep the fault. It removes C and only postpones B (test P3). |
| Named time start, or subscribe at 0 and widen by `SUBSCRIBE_UPDATE` | More wire traffic and new timing, unmeasured. |
| A timer that raises the floor to the mark when a track goes quiet | Would remove the remainder of §3. Adds a timer and a clock rule to the bridge. |
| Patch the pin, or the vendored relay | Not needed for the reader. A separate decision (§7). |

## 7. Outside this change

The relay has the same START dependency on its own upstream side: `rs/moq-net/src/model/track/miss.rs:999` treats an unknown start as 0. A reader-side change cannot reach it. No walk of the relay's own was seen: the relay never opened more upstream FETCHes than it received. In 61 of the 62 runs the two counts were equal; in one it received 13311 and opened 13310. Closing that case needs a patch to the pinned library or the carried relay, which is a separate decision and is not proposed here.

## 8. Open questions

1. **The media remainder.** 5 FETCHes per resumption in the test (one for each gap inside the 120 ms window) against the ceiling of 2 in the r2 proposal. One further rule removes it: when a group more than a window above the mark is handed over, raise the floor to the mark itself. The floor still never passes an authenticated group. Tried once: M1 gave 0 and the other product tests stayed at 0. It lets an unauthenticated key close the 120 ms window below the mark, which a relay can do anyway by withholding those groups. Not shipped, because it is a rule about unauthenticated input and should be reviewed as such.
2. **The page artifact.** This edits page source. The accepted artifact (source digest `6fcc0d65…d018`) no longer matches; the new digest is `674f24e3325c0e38f0e6272859c56730b7de882abf195839ede8510b73ba3733`. It was not rebuilt or re-accepted.
