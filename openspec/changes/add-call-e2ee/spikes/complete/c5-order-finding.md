# C5 order and epoch rows on the actual pinned adapter (2026-12-06)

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

## GAP for a parent decision (characterised, not changed)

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
| `scripts/test.sh` 07:50Z (`logs/c5-order-scripts-test-0750Z.log`) | events 11/11, lifecycle OK, node 126/126, bun 204 pass / 1 fail (failing name not captured by the entry point's filter), vectors 7/182 |
| Earlier full-suite loop (`logs/c5-order-flake.log`) | 5 runs 205/205. Run 3 of 8: existing W1 (`c2-review.pinned.test.ts:438`) stalled 196 s, then a cascade including T1 (`c5-tamper`). Not caused by `c5-order` |
| `scripts/test.sh` 09:42Z (`logs/c5-order-scripts-test-stalled.log`) | **Environment-invalid.** The Mac was on battery in maintenance sleep with load average 45–95 (macOS daemons); V8 took 750 s and W5 883 s; bun 48/10 fail, 1648 s. A rerun was killed at its time limit with no result and is not kept |

The full-suite stalls are reported as an unexplained environment stall, not a pass.

## Not claimed

C5 completion; Rust vector repeat; through-relay browser/native interop; any change of
the 120 ms media window.
