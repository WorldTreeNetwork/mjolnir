# C4 S0 finding: the backfill walk, counted against the pin

Date: 2026-12-26. Scope: slice S0 of `proposal-2026-12-26-c4-rekey.md`, the part that needs no browser and no relay. No product file, lockfile or script changed.

`cc/` is `clients/call-crypto/`. `pin/` is `js/` of moq at `4a6f522483168ace392718d68b58a402533c897d`. "Live edge" means `ranges: [{ start: { relative: 0n } }]`.

## Result

1. **The walk is real and reproduces in process.** One FETCH per key, newest first, every one refused `not found`, down to key 0.
2. **It is conditional, which the proposal does not say.** It happens only when the reader takes the first group before it has processed SUBSCRIBE_START. With START first, the product's 60 s subscription opens **0** FETCHes. "Any new subscription pays it" (proposal 2.3) is wrong at this pin.
3. **The live-edge start removes the join walk and the new-generation walk**, at every budget tried, 0 to 60 000 ms. The range does this. A shorter budget alone does not.
4. **The live-edge start does not remove every walk.** Two other triggers ask for the gap between two received groups: a track that was quiet for more than about 30 s, and a lost group. Of the settings tried, only a budget of 0 gave 0 FETCHes in every scenario.
5. Nothing here ties the walk to the long no-frame stretches or to the 4754 fetches of I6. Those need a browser and a relay.

## What was run

`cc/c4-backfill.pinned.test.ts`, 24 tests, three full runs, 24 pass each time:

```bash
cd clients/call-crypto && scripts/pinned-deps.sh && bun test c4-backfill.pinned.test.ts
```

The product `EncryptBridge` and `DecryptBridge` run over a real moq-lite-06 session on the pin's in-memory transport. Tests P1 to P7 use the pin alone with one millisecond track.

- A FETCH is counted where the publisher serves it (`Publisher.runFetch`). Its outcome is read from the pin's own `fetch error:` and `fetch done:` lines.
- The pin's `Manual` clock is installed. A group goes stale only when a test moves the clock, so counts do not depend on machine speed.
- "START late" holds the decoded SUBSCRIBE_START at the reader until the test releases it. START and the first group use different QUIC streams, which QUIC does not order. The in-memory transport always delivers START first, so without the hold the walk never appears.
- Each served FETCH costs one host task. Without that, a walk in memory is an unbroken microtask chain and no timer fires.
- Proposed settings are applied by substituting the constant `SUB` (`cc/bridge.ts:59`) as it reaches the pin's `subscribe`.

`scripts/test.sh` names its bun files one by one and does not name this one. Slice S1 should add it. The script does type-check it.

## Counts

First keys in the bridge scenarios: catalog 5000 (ms), video 5 000 000 (µs), audio 4 980 000 (µs). Every track except the manifest declares a 30 s max age, as Hang does.

### Joins and new generations (product bridges)

| Test | Scenario | Subscription | Catalog | Video | Audio | Manifest |
|---|---|---|---|---|---|---|
| J1 | Join, START first | 60 s (product) | 0 | 0 | 0 | 0 |
| J2 | Join, START late | 60 s (product) | **5000** (4999 to 0) | 7021 or more, cut off | 7019 or more, cut off | 0 |
| J3 | Join, START late | live edge; 0, 250, 2000 and 60 000 ms | 0 | 0 | 0 | 0 |
| G1 | New generation after the old is retired, START first | 60 s | 0 | 0 | 0 | 0 |
| G1 | The same, START late | 60 s | **5000** (4999 to 0) | 5001, cut off | 4997 or more, cut off | 0 |
| G1 | The same, START first and START late | live edge 250 ms | 0 | 0 | 0 | 0 |

"Cut off" means the test jumped the clock to end the walk. Those counts vary by run and are floors. The others were the same in all three runs. In G1 the retired generation cost 0 in every row.

J2 also asserts:

- The keys descend with none left out or repeated. Every refusal is `not found`. At most one FETCH per track, the one in flight at the jump, was aborted instead.
- START arriving later does not withdraw a walk already asked.
- The video walk starts before the catalog walk ends.
- A new video group is delivered while the walks run.

### Walks that start with START first

| Test | Scenario | 60 s | Live 2000 | Live 250 | Live 0 |
|---|---|---|---|---|---|
| Q1 | Catalog groups 5000 and 6000, 39 s of quiet, then 45000 (product bridges) | 999 | 999 | 999 | 0 |
| P3 | Keys 1000 and 2000, quiet 29.5 s, next group | 0 | not run | 0 | 0 |
| P3 | The same, quiet 31.5 s | 999 | not run | 999 | 0 |
| P3 | The same, quiet 31.5 s, gaps declared with `skipGroups` | 0 | not run | 0 | 0 |
| P3 | The same, quiet 38 s, gaps declared with `skipGroups` | **999** | not run | **999** | 0 |
| P5 | One group every 2 s for 40 s, none lost | 0 | 0 | 0 | 0 |
| P5 | The same, one group lost | 1999 | 1999 | 1999 | 0 |
| P5 | The same, one group lost, gaps declared | 0 | 0 | 0 | 0 |

These counts are whole gaps, because the frozen clock lets each walk finish. A real walk also stops when its run goes stale. A one second gap on a microsecond track is about a million keys, so there staleness would be the limit.

### The rest

| Test | Question | Count |
|---|---|---|
| P1 | START late, first key 3000. Which part of the setting removes the walk? | Oldest start: 3000 at 60 s, 3000 at 250 ms, 0 at 0 ms. Live edge: 0 at all three. |
| P2 | What does a live-edge join receive from a track caching 1000, 2000 and 3000? | 3 groups at 2000 ms, 2 at 250 ms, 1 at 0 ms. |
| P4 | FETCHes served after a track ends in mid-walk | 0 for abort and 0 for finish, with the broadcast left open or closed. |
| G2 | The same with the product's `retire()` | 0 |
| P6 | Where does a walk end? | At min(budget, max age): at 10 s for 60 s with a 10 s max age, at 2 s for a 2 s budget. |
| P7 | Is a group produced after its successor delivered? | Yes at 60 s and 250 ms. **No at 0 ms.** |
| G3 | Video groups a new generation seals from 10 cached plaintext groups, with none produced since | 10 at 60 s, 1 at live edge 250 ms. |

## Why

- **The floor.** On lite-06 the pin asks for nothing below the start that SUBSCRIBE_START names (`pin/net/src/lite/version.ts:398`, `track.ts:2402-2408`). Until START is processed there is no start and so no floor. The first group received then makes every key below it a miss. The pin's publisher code notes this order can occur: "A group stream can beat the upstream START on its own stream" (`lite/publisher.ts:1779`).
- **The manifest.** The product creates it with no `maxAge` (`cc/bridge.ts`, `EncryptBridge.start`), which the pin reads as 0 (`track.ts:209`). The effective budget is min(60 s, 0) = 0 (`track.ts:2842`).
- **The quiet track.** A gap is judged stale by the age of the group above it. The pin's cache drops an idle group after 30 s (`cache.ts:18`). When the next group arrives it becomes the group above the old gap, and it is new, so the gap counts as fresh and is asked for. This window is separate from Hang's `maxAge`. Both happen to be 30 s.
- **Declared gaps.** On lite-06 a skip reaches the reader as a drop. The pin forgets a drop after the same idle window plus up to a quarter of it (`track.ts:1270`). R3 therefore cures the lost group and only postpones the quiet-track burst.

## The hypotheses

| # | Verdict | Basis |
|---|---|---|
| H1. The 4754 fetches are the new generation's join walk, mostly catalog | **Needs a browser and relay** | G1 shows a new generation can walk its catalog to key 0, but only with START late. The I6 log has no tracks or keys to match. |
| H2. The no-frame stretch is the reader waiting on missing groups | **Needs a browser** | In process, the bridge delivers new groups during a walk (J2), so the bridge read loop is not what waits. The player was not run. |
| H3. The stretch is CPU starvation from the FETCH storm | **Needs a browser** | Needs long tasks and FETCH rate on both pages. |
| H4. Unclosed old subscriptions are needed for the storm, and the product's close paths remove that part | **First half refuted in process.** The I6 share needs a browser | G1 storms with no old subscription open. A retired generation cost 0 in G1 and G2. P4 shows 0 after the track ends even with the reader's subscription still open. |
| H5. The relay forwards every FETCH and adds none | **Needs the relay** | No relay was run. |
| H6. Abort and finish leave readers owing different keys | **Refuted in process, on a direct session** | P4: 0 after either. A relay in between was not tested. |
| H7. A new generation re-seals cached plaintext | **Confirmed** | G3: 10 of 10 cached groups sealed with none newly produced. A live-edge pump seals 1. |
| H8. The media tracks walk too, queued behind the catalog | **First half confirmed, second half refuted in process** | J2: all three tracks walk, and at the same time. A START race decided separately for each subscription would explain why L5 shows one track. That is not shown. |

## Corrections to the proposal

1. **Section 2.3, "Any new subscription pays it".** Only a subscription whose first group beats SUBSCRIBE_START pays it (J1 against J2).
2. **C1 and R2, the manifest.** Its budget is already 0 in effect. It cannot walk, and R2's 0 for that class changes nothing on the wire.
3. **R1, "It removes the walk below the first group".** Confirmed. It does not remove the gap walks of Q1 and P5.
4. **R1 and decision 2, "starts at the newest group", "gets no history".** On lite-06 the live-edge start is not on the wire, and cached groups inside the budget still arrive (P2). That holds exactly only at budget 0. The local pump has no wire and does honour the range (G3).
5. **R3's condition is met.** Fills for keys between two received groups do occur (Q1, P5). R3 is worth building for lost groups. It does not cure a quiet track.
6. **L5's two skipped keys.** They are 312 and 367, the two groups that log shows the publisher sealing before 374. The walk asked for exactly the keys the publisher never had.

U1 and U2 as written would pass today without any fix, because the in-memory transport delivers START first. They must hold START back, as J2 and G1 do.

## What the numbers imply for the design choice

- **Take the live-edge start.** It gave 0 FETCHes in every join and new-generation scenario. Keeping 60 seconds leaves a walk as long as the call is old, whenever START loses the race.
- **A shorter budget is not a substitute for the range.** Oldest start with 250 ms still asked for all 3000 keys on a frozen clock (P1). On a running clock the budget would cut that walk short.
- **The catalog should be considered for budget 0**, not the media budget. It is the track most likely to sit quiet and then change. The cost is P7: a catalog group that arrives after its successor is dropped. Whether every catalog group stands alone was not checked and decides this.
- **`reorderBudgetMs` for media is not settled.** 250 and 2000 ms gave the same counts on a frozen clock. A smaller value ends a gap walk sooner (P6), and 0 drops late groups (P7). 250 ms is the value to try first in the browser. No run here shows it is right for playback.

## What a browser run must record

Run it through the relay, with the product page and whole console lines.

1. For every subscription, in one ordered list: SUBSCRIBE_START processed, with its key, and first group accepted, with its key. **This is the missing fact.** It says how often the race is lost.
2. Every `fetch error` and `fetch done` line in full, tallied by broadcast, track and key. Compare the highest key with that subscription's first received key (H1).
3. FETCH streams opened by the reader page, received and opened by the relay, and served by the publisher page (H5). The race can also happen between the relay and the publisher. The Rust source at the pin treats an unknown start as 0 too (`rs/moq-net/src/model/track/miss.rs:999-1004`; read, not run). A reader-side fix would not reach a walk that starts there, so this decides whether R1 is enough.
4. Long tasks on both pages and the order of rendered frames against walk start and end. Repeat with 60 s, live edge at 60 s, and live edge at 250 ms. The live-edge 60 s run separates H3 from H2, because it removes the join walk and keeps the budget.
5. Scenario A on the product bridge: FETCHes for the retired broadcast before and after the reader's `instance_ended` (H4).
6. A call whose catalog stays quiet for more than 40 s and then changes, for example by a mute. Q1 predicts a burst on the catalog track.

## Existing suite

`scripts/test.sh`, before and after adding the file, ended `ALL OK` both times with the same numbers: events 11 pass, lifecycle 4 pass, node 294 pass, bun 379 pass, vectors 7 pass, `tsc` clean. Page-build had 1 pass and 15 skipped, because no finalized page build is present. Bun was 1.3.14 with the repository's `WritableStream` signal polyfill.

## Limits

- START was held by the test. That shows what the reader does when START is late. It does not show that START was late in `b-chromium.log` or in any call.
- The transport is in memory, with no loss, latency or stream limits.
- P5's lost group is one the publisher aborts before its first frame.
- An attempt to build the pinned relay locally, to look at H5, failed for lack of disk space. No relay result exists.
- No latency is stated.
