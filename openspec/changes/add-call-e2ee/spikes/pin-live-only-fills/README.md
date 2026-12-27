# Spike: a subscription that asks no fills (mjolnir-rurh.9.2.6, option 3)

Status: measured in a scratch copy on 2026-12-27. **Not landed.** Nothing in
`clients/call-crypto/node_modules`, `scripts/pinned-deps.lock` or the page
artifact was changed. What is needed to land it is at the end.

## The two patches

Both are against `@moq/net/src/track.ts` at the moq pin
`4a6f522483168ace392718d68b58a402533c897d` (SHA-256 of the file starts
`d5343c05861a0312`). Both add `fills?: boolean` to `Subscription`, default
on. It is local to one reader: `combineSubscriptions` drops it unless every
reader of the track set it, and nothing on the wire changes.
`Subscriber.fetch` is not touched.

| Patch | `#askFills` (search through keys this reader never saw) | `#askHead` (a group held without its first frame) |
|---|---|---|
| `narrow.patch` | off when `fills: false` | unchanged |
| `none.patch` | off when `fills: false` | off when `fills: false` |

Apply to a copy of the package directory, never to the locked tree:
`patch -p1 < narrow.patch` from the directory that holds `node_modules`.

## What was run

A copy of `clients/call-crypto` with its own `node_modules`. In the copy,
`bridge.ts` line 59 became
`{ delay: { max: Duration.millis(60_000) }, fills: false }`.

1. The pin's own `track.test.ts` with `narrow.patch` and the option unset:
   251 of 251 pass, as without the patch.
2. `c4-backfill.pinned.test.ts` with the patch and the option unset: 69 of 69
   pass.
3. The same file with `fills: false`, once per patch.

## Result

With `fills: false`, under either patch:

- 57 of 69 pass. The 12 that fail are all controls that expect a walk:
  J2, G1, G2, Q1, L1, M1 (twice), M2, M3, M4 "known gap", M4 "no quiet
  rule, no loss rule", R1. Q1, L1 and the first M1 report 0 and fail on the
  count they expect. The other nine wait 30 s for a first FETCH and time out.
- Every scenario that reaches its report shows 0 FETCH. T6 product goes
  from 1 sent and 0 served with fills on to 0 sent.
- "M4 control, known gap" was run once more under `narrow.patch` with a
  fixed 5 s wait in place of its wait for a FETCH: 0 sent by the reader and
  0 served by the publisher after the 71 s jump (3431 and 3430 with fills
  on). The other eight that time out were not rerun that way.
- All product tests pass unchanged.

The two patches differ in one report line only. "S1 control: START after 151
audio groups, no pacing" ends with mark `4980000` with fills on and under
`narrow.patch`, and with no mark under `none.patch`. So every walk measured
here comes from `#askFills`, and `#askHead` accounts for none of them.

No fill is served in any scenario of the file, with fills on. Every answer
is "not found", an abort, or none. The in-process harness therefore cannot
show what a fill recovers.

## What this does not show

The bead requires, before implementing, a comparison of fills on and off on
the reviewer's sparse 55 s Brave loopback run, where a fill was once seen to
recover a group that had been reset. That run needs a relay, a browser and
the reviewer's fault injection, which is not in the repository. It was not
run.

One reading fits both observations and is not proven: the reviewer's
recovering request named the reset key first, which is what `#askHead` does
for a group the reader holds without its head; the single T6 request named
`5019999`, the first step of the `#askFills` search. If that is right,
`narrow.patch` keeps the request that recovered data and removes the search.

## To land it

1. The Brave and relay comparison above, per key, with fills on, with
   `narrow.patch` and with `none.patch`.
2. The choice between the two patches.
3. A patch step in `scripts/pinned-deps.sh`, a new `scripts/pinned-deps.lock`
   and a new `tree_sha256` in `scripts/producer-pins.json`. Every checkout
   then fails `pinned-deps.sh verify` until it reinstalls, and a reinstall
   needs the four npm packages in `BUN_CACHE`, which are not in the default
   cache on the development Mac.
4. The 12 controls rewritten: each keeps `fills` on to show the walk, or
   becomes a product test with 0 FETCH (the bead's acceptance for M4).
5. The page artifact rebuilt and accepted from the new tree.
