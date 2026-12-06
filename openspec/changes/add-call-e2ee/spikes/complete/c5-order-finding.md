# C5 order and epoch rows on the actual pinned adapter (2026-12-06)

> **Correction (review d19a4cd4, `reviews/2026-12-06-c5-order-review.md`).** The "GAP" below was
> wrong as a universal claim. It is kept, marked superseded, as history. The ten original rows
> are accepted for what they actually assert, and full C5 is not accepted. The repair round (R2,
> further down) adds the coverage the review asked for.

## Corrected freshness finding (R1)

Live subscriptions are **not** forward-only at the pin. A superseded group reaches an existing
subscriber only when **both** of these hold:
- the track keeps it fresh: publisher `Info.maxAge` above 0;
- the subscriber's `delay.max` covers it, both in presentation time and in wall-clock lateness
  after its successor arrived.

The moq-net default `maxAge` is 0 (`track.ts:194-213`). The fixtures created source tracks with
only a timescale. The bridge carries the authenticated manifest `maxAgeMs` into the mirror
(`bridge.ts:102,294,970`), so O2 observed the zero-`maxAge` configuration and nothing more.

**Probes** (`clients/call-crypto/c5/mirror-late*.probe.test.ts`, `logs/c5-order-r2-probes.log`):

| Probe | Result |
|---|---|
| Plain track, `maxAge` 0 | No late group, whatever the subscriber's `delay.max` (0, 100 ms or 60 s), for an origin hop, a direct `producer.subscribe`, a jitter buffer (`delay.min`) or the ordered cursor. A fresh subscriber opened afterwards doesn't see it either: the group isn't kept |
| Plain track, `maxAge` null or 500 ms, subscriber `delay.max` 60 s | The same subscriber receives the late group |
| `maxAge` 500 ms, `delay.max` 120 ms | Groups 1 ms and 100 ms behind that arrive ~40 ms late are delivered; one arriving ~200 ms late is not |
| `maxAge` 0, default `delay` | Latest group only |
| Two late groups released together | Only the lowest-keyed one was delivered (3 of 3 runs, both creation orders). Not explained; recorded as an open detail, not a claim |
| Actual adapter, held/released by the relay model | With `maxAge` 30 s on the publisher, the live mirror subscriber received outside (empty), boundary, inside and top; C1 refused outside. With `maxAge` 0, top only |
| Publisher writing an older group after a newer one | `EncryptBridge` drops it silently (`bridge.ts:343`, `start <= newest`); accepted C2 behaviour. An honest publisher writes in order, so lateness comes from the network |

**Actual product configuration (pinned source, read only):**
- `@moq/hang` media tracks declare `maxAge` = `Container.MAX_AGE`, 30 s, at timescale µs
  (`js/hang/src/container/track.ts:22-35`; `js/publish/src/broadcast.ts:513,562`).
- Hang Watch subscribes with `delay = { min: playout delay, max: sync maxDelay }`. Here
  `maxDelay` is the resolved delay plus lookahead. "auto" adapts, up to 10 s (`DELAY_MAX`), and
  audio raises it further (`js/watch/src/sync.ts`, `video/decoder.ts:651`, `audio/decoder.ts:210`).

So with real Hang metadata, the mirror keeps late groups fresh for 30 s. Whether a given late
group plays depends on Watch's adaptive `delay.max` at that moment. No new mirror buffer is
needed or designed. The 120 ms C1 window and the precedence of authenticated metadata are
unchanged. No playback or impairment acceptance is claimed.

This is not the whole C5 gate. The product bridge, C1, the owned reader, the manifest
module and the pins are unchanged. No product bug was found, so no product behaviour
changed. Test: `clients/call-crypto/c5-order.pinned.test.ts` (10 tests), added to the
standard entry point `clients/call-crypto/scripts/test.sh`.

## Audit: what was already credited and not duplicated

| Already credited | Where |
|---|---|
| Frame-index tamper, resumed indices, renumber fails authentication | `c2-index-tap.ts`, `logs/c2-index-tap.log`; bridge B-rows |
| Wrong kid (natural and relay-aliased), high unauthenticated media/manifest group | `c5-narrow-rows.md` T1–T4 |
| Budget exhaustion, duplicate names (lowered constants) | `c5/budget.lowered.test.ts`, `logs/c5-lowered-budget*.log` |
| Equal-group resume above the saved index, mirror kept across resubscription (B05, B09) | `bridge.pinned.test.ts` |
| Browser shared vectors | f1998b83 |

Missing before this unit: an **epoch** tamper on the adapter, a **replay of real older
ciphertext** (rather than a forged high group), duplicate groups, and the 120 ms media
window and zero manifest/catalog window tested against **real reordered authentic
groups** through the adapter (C1 had only tested them as pure rules).

## Rows

| Row | What it shows |
|---|---|
| E1 control / tamper | Same secret, two real epochs. The older epoch's video ciphertext is served under the newer epoch's name. Tamper: `track_failed` with `Failure:authentication`, no plaintext, no mark, resubscriptions inside the budget (1..6; each resubscription is served foreign ciphertext again). The control with matching names delivers. |
| E2 | Manifest epoch tamper: the newer epoch's probe fails on the older epoch's snapshot (`probe_failed`) and is barred. No `accepted`, no `manifest_applied`, no mirror. |
| O0 | Pin property: the pinned source track refuses an older group start carrying a newer timestamp (`TimestampMismatch`, code 57). Reorder tests must keep timestamps increasing with the group key. |
| O1 | Replay of real older media ciphertext beyond the window: refused (`too_old`, or `mirror_group` when the mirror already holds that start), the start never reappears in the mirror, the mark moves only with real groups, 0 resubscriptions charged. |
| O2 ×2 | Timescale 1000 and 90000, held/released through a relay model. Only the group one tick outside the window (`mark − window − 1`) is `too_old`; the in-window groups are admitted (`remembered ≥ 3`); the mark stays at the top. |
| O3 | `catalog.json` has window 0: one tick below the mark is `too_old`; the same reorder on media is admitted; `remembered` is 1. |
| O4 | Replay of a real older manifest snapshot (refresh 60 s, later snapshots added audio, data and an extra track): one `too_old` on `bridge.tracks`, the track list is unchanged (no rollback), not charged, a later snapshot still applies. |
| O5 | The same group (same start and ciphertext) twice in one subscription: 3 `mirror_group` refusals, 0 `duplicate`, plaintext once, the later group delivers, 0 resubscriptions. The mirror's reused-start refusal fires before the C1 gate. |

## Mutants (`logs/c5-order-mutants.log`, scratch copies, tree clean after)

| Mutant | Killed by |
|---|---|
| M1 catalog window like media (`manifest.ts`) | O3 |
| M2 `MEDIA_WINDOW_MS = 0n` | O2 ×2, O3 |
| M3 boundary `<` → `<=` (`reader-policy.ts`) | O2 ×2 |
| M4 manifest path ignores C1 `too_old` (`bridge.ts`) | O4 |
| M5 media path writes `too_old` frames (`bridge.ts`) | O2 ×2 (O1 stays green: the mirror's reuse refusal precedes the gate) |

**Defence in depth seen under M4:** with C1's manifest check removed, the snapshot gate
still refuses the older snapshot (`not_newer`) and the track list is unchanged. O4 fails
on the missing C1 refusal, not on a rollback.

## ~~GAP for a parent decision~~ (SUPERSEDED by the correction above; history)

On this pin a live subscription only moves forward: a group created or arriving after a
newer one is never delivered to an existing subscriber. This holds for the plain local
track, the relay and the mirror. Through a reordering relay, C1 admits in-window older
groups (remembered, no refusal) and the bridge writes them to late mirror groups, but a
live mirror subscriber receives only the newest group (O2 asserts mirror keys `[top]`).
So the 120 ms window spends authenticated frames that no live reader gets. Nothing leaks
and nothing rolls back. Whether the window should stay, become zero, or the mirror
should deliver late groups is a design question for the parent; I8's userspace shaper
did not model forward-only delivery.

## Gates

| Gate | Result |
|---|---|
| `c5-order` (`logs/c5-order-green.log`, 10:55Z) | bun 10/10; strict tsc 6.0.3 over `./*.ts` with the `scripts/test.sh` flags, rc 0 |
| Repeat (`logs/c5-order-repeat.log`) | 10/10 |
| `scripts/test.sh` 07:50Z (`logs/c5-order-scripts-test-0750Z.log`) | events 11/11, lifecycle OK, node 126/126, bun 204 pass / 1 **unidentified** fail (the filter dropped its name). ~~vectors 7/182~~: that receipt does not show vector or tsc completion (corrected in R2) |
| Earlier full-suite loop (`logs/c5-order-flake.log`) | Run 3 of 8: existing W1 (`c2-review.pinned.test.ts:438`) stalled 196 s, then a cascade including T1 (`c5-tamper`). ~~5 runs 205/205; not caused by `c5-order`~~: neither is proven by the retained excerpt (R2) |
| `scripts/test.sh` 09:42Z (`logs/c5-order-scripts-test-stalled.log`) | **Environment-invalid.** The Mac was on battery in maintenance sleep with load average 45–95 (macOS daemons); V8 took 750 s and W5 883 s; bun 48/10 fail, 1648 s. A rerun was killed at its time limit with no result and is not kept |

The full-suite stalls are reported as an unexplained environment stall, not a pass.

## Not claimed

C5 completion; Rust vector repeat; through-relay browser/native interop; any change of
the 120 ms media window.

## Repair round R2 (review d19a4cd4)

**Tests.** `c5-order.pinned.test.ts` now runs **16** tests: E1 ×2, E2, O0, O1, O2 ×6, O3, O4, O5,
O6 and O7. Only O2 changed among the original rows, and its C1 assertions are unchanged.

| Row | What it shows |
|---|---|
| O2 ×6 | Timescales 1000 and 90000 × fixture metadata `maxAge` 0, null and 30 s, all explicit. C1 is identical in every variant: only outside is `too_old`, `remembered ≥ 3`, mark at top. With null or 30 s, the **same live** mirror subscriber receives boundary (1 frame) and inside (2 frames) plaintext. With 0 (the freshness control), only top carries frames. An outside group may appear in the mirror **empty**, because `#mirrorGroup` allocates before the gate; it never carries a frame, so it is not a payload leak |
| O6 | Malicious relay: an older media start (outside the window by one tick, with no mirror key yet) is held and released after the newest. Ciphertext, start and index are preserved; timestamps are rewritten to `ms(30000+index)`, at or after the newest. Result: `too_old` on both frames, no authentication failure (the timestamp is not in the AEAD: AES-GCM with no additional data, `e2ee/src/key.ts:64`), mark unchanged, no plaintext, 0 resubscriptions; a later genuine frame delivers. Track `maxAge` null, so freshness cannot mask the gate |
| O7 | The same on the manifest: a held older snapshot (adds audio) is retimestamped and released after a newer one (adds data). Result: `too_old`, the applied snapshot stays the newer one, data stays admitted, no manifest `track_failed`; a later genuine snapshot applies. ~~Rewritten to `ms(30000+index)` and called "current"~~: manifest timestamps are epoch milliseconds (`bridge.ts:413-421`), so that value was decades old (review 60290aaa / `reviews/2026-12-06-c5-order-r2-review.md`). **Fixed:** the relay now rewrites to `Date.now()+index`, and the test asserts it is at or after the newer applied snapshot's own relay-seen timestamp (`logs/c5-order-o7-current.log`: O7 green, M4 kills O7, file 16/16, strict tsc rc 0, `bridge.ts` restored byte-exact `60324284…3deebb`) |

O1 and O4 replay **raw, unchanged** frames, timestamps included. The earlier "current timestamps"
wording for them is withdrawn. O0's comment now claims checked-source ordering only. The test
header no longer claims "nothing is charged" for every row.

**Mutants** (`logs/c5-order-mutants-r2.log`; real product expressions, product tree clean after):

| Mutant | Killed by |
|---|---|
| M2 media window 0 | O1, O2 ×6, O3 |
| M4 manifest ignores C1 `too_old` | O4, O7 |
| M5 media writes `too_old` frames | O2 ×6, O3, **O6** (O6 is the unmasked media gate the review asked for) |
| M6 mirror ignores metadata `maxAge` (forces 0) | O2 null and 30 s ×2 |
| M7 mirror overrides zero metadata (forces null) | O2 zero control ×2 |

M6 and M7 pin the precedence of authenticated metadata both ways: the mirror honours the
manifest's `maxAge` and doesn't silently replace a zero.

**Runner.** The 07:50Z receipt is **204 pass / 1 unidentified fail**, not green. It does not show
vector or tsc completion, and the loop logs don't prove a cause. The previous table overstated
it. ce1ab060 makes the entry point keep every step's raw log, its rc and every failure line.
One fresh run of the whole maintained script (`logs/c5-order-r2-fullrun/`, 16:28:44–16:29:51Z,
Mac awake on battery, load ~4): pinned deps verified, events 11/11, lifecycle OK, node 126/126,
**bun 211/211** across 12 files, vectors 7/7, strict tsc rc 0, script rc 0 ("ALL OK"). Afterwards
only the test header comment changed; `c5-order` reran 16/16 (`logs/c5-order-r2-probes.log`).

**Rust shared vectors.** 51 unit cases, credited in review 21341c49; not reopened.

