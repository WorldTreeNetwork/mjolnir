# Carry design

Preparation. The fixture Book in the spikes is a test ledger. It is not this design. Production state lives in the relay process and the mint process, one fixed struct per owner, as ADR 0021.

## Book

Key: canonical 32-byte owner. Cap `MJOLNIR_RELAY_MAX_OWNERS` = 4096. No eviction. A full table refuses new owners and does not reset a live row. Idle retention is not a second quota. Restart zeroes rows and bumps the export generation. Reconnect does not.

Room breakout: at most 64 full roots per owner (`t/<owner>/<room>` and `t/<owner>/~open/<room>`). The root is stored for export. It has no separate byte or session budget. Quotas add across both kinds. Replacement and collapse follow parent `design.md`: an inactive room slot may be replaced; a root that does not fit increments the `rooms_collapsed` counter and still charges the owner totals. The counter is not a boolean.

Each owner row holds:

- session count, cap 64
- pull count, cap 48
- ingress and egress residue, rates 32_000_000 and 64_000_000 bit/s, burst 2000 ms (8_000_000 and 16_000_000 bytes)
- live permit table and parked-debt aggregates, bounded below
- mint success tokens and the separate failure-attempt budget (60/min, burst 10), plus in-flight sign work (4 per owner, 32 process-wide)
- mint success tokens and the separate failure-attempt budget (60/min, burst 10), plus in-flight sign work (4 per owner, 32 process-wide)

Lock order stays owner quota mutex, then model locks. Callbacks are synchronous, bounded, non-reentrant, and non-unwinding. They do not run under the session mutex or the model lock. Poison closes that session only.

## Conservation

Parent `design.md` payload contract, not a new one. For each reservation:

```text
reserved = settled + terminally_released + live_outstanding + parked_debt
```

`live_outstanding` is the byte sum of receipts still in that owner's live table. `parked_debt` is the aggregate of receipts folded out of that table without settle or terminal release. Session-slot release and pull-slot release change neither term. Releasing the slot is not terminating the reservation.

A late observation of a live receipt adds the observed bytes to the settled cumulative once, subtracts them from `live_outstanding`, and does not debit residue again and does not refund. A confirmed terminal remainder adds to `terminally_released`, credits residue once, and clamps residue at the current capacity after refill. Settled bytes are never released. FIN or drop is not a refund. A finished transfer of N bytes is N, not N+1.

A receipt id names one writer range and one `process_generation`. A stale generation, a reused id, or a different range is rejected. Rejection does not settle, refund, or change residue. Multiplexed streams cannot settle each other.

When the session slot is gone and the receipt is still live, a later observation of that same id remains valid. Folding the receipt into `parked_debt` is the only way it leaves the live table short of settle or terminal release. After that fold the id is stale: a later observation is rejected, and the bytes stay in `parked_debt` until process restart. They are not erased by a snapshot. Restart ends the generation. It does not settle or refund those bytes into the next book. A final snapshot is best effort. A hard kill can lose it, which loses the in-process counters. That is not a refund.

Checked addition only. A wrap is a refusal, not a stored total.

Live table, conservative caps. Tradeoff: a writer that needs more simultaneous ranges than this table is refused even if the byte bucket still has credit. The accepted writer proofs are not rerun. The product refuses instead of growing a receipt registry.

| Bound | Cap |
|---|---|
| Live receipts per owner | 128 (64 sessions, two directions) |
| Live receipt bytes per owner | 8_000_000 (one ingress burst) |
| Live receipts, process | 8_192 |
| Live receipt bytes, process | 67_108_864 |
| Parked folded receipts per owner | 128 |
| Parked bytes per owner | 8_000_000 |
| Parked folded receipts, process | 8_192 |
| Parked bytes, process | 268_435_456 |

A new reserve that would exceed a live cap fails closed for that owner. A fold that would exceed a parked cap does not drop the live receipt. New reserves for that owner fail closed. A global parked overflow fails closed for every new reserve. Other owners' existing receipts stay.

## Refill and residue

Refill is the parent formula: widening or checked `bps * elapsed_ms`, integer credit, fractional numerator kept, residue clamped at capacity. A rate change refills at the old rate up to the change, then clamps. Flag off keeps rows and residue and stops new enforcement. A missing or bad number with the flag exactly `true` refuses new work and does not revoke the host. `mint_iroh` does not switch on payload residue.

Zero residue blocks new reserve. It does not refund parked debt and it does not settle late acks early. A reserve that does not fit is not written, counts as dropped, and closes the session whose charge failed. Other sessions stay up.

Datagram size above `max_datagram_size` returns before reserve and is not a release. A transport `Ok` that drops an older datagram inside iroh is not a refund. The production path uses the real `Err` arm. It does not compile the labeled injection.

## Session enforcement

WebTransport: one admit on the shared `Admission` after the verified grant and before SETUP OK. `supervise` drops that guard. Iroh: the same `Admission` across setup and `run`. A pooled edge connection is one relay session. The edge must not count it again.

Pull: begin on the 0→1 edge of subscribe and fetch together. A datagram wire demand holds that edge. A passive local consumer does not. Terminal Unauthorized is per request, before new payload. No session-wide refusal generation.

Profile enforcement before listen belongs to phase `owner_book` only, after that phase is accepted. `mint_iroh` does not gain it. Supported bindings for that later phase are QUIC WebTransport and loopback Iroh at moq-lite-06. Loopback acceptance is not a public-network claim. WebSocket, IETF, and other lite versions stay out.

The u64 passed to `set_account_of` is an opaque handle for the full 32-byte owner. It is not a truncation of that owner.

## Snapshot

Normative export bounds are parent `design.md` lines 172–182. This section does not add a second export design. The summary here is subordinate to that section.

Construction accounting is 16 MiB, including copied fields and encoded JSON. The all-owner summary is reserved first, at most 4 MiB for 4096 bounded-width rows. Room detail is omitted before that budget overflows, and the omission is reported. Root strings are at most 4096 bytes and carry slot generations. The serialized whole snapshot is at most 16 MiB. Batches are at most 4 MiB including headers. At most two completed snapshots are pending, one is constructing, and one is transmitting. A snapshot carries `process_generation`, a monotonic `snapshot_id`, `batch_index`, `total_batches`, and a final completion marker. Consumers accept one complete snapshot. A partial batch sequence is discarded and is not merged with another snapshot. Backpressure drops the oldest pending snapshot. Each failed snapshot increments `export_failures` once and does not change account totals.

A snapshot is a copy. It does not erase counters, debt, or live receipts, and it does not free a receipt id. `process_generation` changes on restart, not on each snapshot. One generation contains many `snapshot_id` values.

## Stages

1. Docs amended for review `10c20c7d` (C1–C3). No pin change.
2. Fresh architecture accept of this directory.
3. Parent authorization to construct `carry/runtime.patch`. Still no product Cargo edit.
4. Clean-CI artifact gate in [`proposal.md`](proposal.md). Product `Cargo.toml` stays at `4a6f52248` until that record is accepted.
5. Product wiring acceptance, including phase `owner_book`, behind the flag. `mint_iroh` stays as it is. Default features unchanged.
6. Publication of a fork is not a stage. Deploy is not a stage.

## Acceptance tests that already exist

Recompile the retained fixtures only as scratch, feature opt-in. Do not add them to the default test graph.

- Account: full 32-byte owner, protected/open/wide share one id, malformed root allocates nothing (`review8390c00d`).
- Profile: lite-06 known-N on WebTransport and Iroh; lite-05 fails before SETUP (`review098d0365`).
- Admission: same owner blocked across both transports; supervise owns the guard (`review75c807d8` and the setup-ownership accept).
- Pull gate and held query: `reviewca725278`, `review01bb4b09`.
- Datagram demand, scale-less delivery, pending queue, replace-once: `review8da8b6b2`, `reviewfb1ce987`, `review7d5ec93e`, `reviewaeb28012`.
- Scripted datagram `Err` releases once: `c6cc42da`. Injected composition stays the labeled seam in `review02c7682f` and `reviewcf83d67b`, not a new adapter-Err test.
- Writer remainder, canon conflict, post-reserve abort, partial FETCH: `review4e68b6f3`, `review7b15454a`, `reviewed6638ea`.
- Weak abort: WebTransport and Iroh reader `Cancel`, other owner receives the payload (`reviewe1fee97a`, `review8e1c1600`).
- New product tests, not new wire: flag off is today's relay; flag on with a missing number refuses new work; owner 4096 accepts and 4097 refuses; snapshot generation bumps on restart only; unaffected owner counters stay put when one session closes.

## Consolidated artifact

`carry/runtime.patch`, `carry/test-overlay.patch`, and `carry/repair-test-overlay.patch` are the constructed artifact in [`artifact.md`](artifact.md). The repair sits on the historical postimage. It does not replace the 31-overlay bytes. [`apply-evidence.sh`](apply-evidence.sh) still only checks the 31 evidence overlays. It is not the shipping artifact and not the artifact gate. The gate is a review of that record, then the clean-CI closure in [`proposal.md`](proposal.md), before any production Cargo change.
