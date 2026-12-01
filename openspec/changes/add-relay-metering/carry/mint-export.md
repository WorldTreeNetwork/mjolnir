# Mint quota snapshot (activated by review 8631977f)

Spec "Export is a bounded snapshot": the relay **and the mint** each attempt a cumulative snapshot every 60 s and once on orderly shutdown. The relay side was accepted at `9a130124`. This is the mint side, `Mjolnir.Relay.Quota` plus `Mjolnir.Relay.QuotaExport`.

## Phases

Phase `owner_book` only, decided on each tick from the same `relay.env` the mint reads on each call, through `Quota.config/1`.
- **Flag off, `mint_iroh`, another phase, or an invalid configuration:** no snapshot, no generation-file access. The design defers the periodic snapshot for `mint_iroh`.
- **Quota outcomes:** unchanged. Gates, refunds, clamps, and the `mint_iroh` configuration are not touched.

## What is counted

**Per owner (added to the row, not changing any decision):**

| Counter | Meaning |
|---|---|
| `admitted` | gates that reserved |
| `ok` | successful completions |
| `failed` | failed completions |
| `cancelled` | cancelled completions |
| `refused_limited` | 429 `mint_limited` |
| `refused_attempt` | 429 `mint_attempt_limited` |
| `refused_busy` | 503 `mint_busy` |

At every instant `admitted = ok + failed + cancelled + inflight`.

**Process-wide:** `refused_owner_table_full`.

**Residue:** the success and attempt buckets as refilled to the copy instant, with their fractional numerators, but not stored back. A snapshot never changes a row.

## Copy and memory

- `Quota.export_copy/2` is one `GenServer.call`. Inside `Quota` it only refills (pure) and takes the fields above: at most 4096 small maps, no IO, so the quota process is never blocked on output.
- Encoding, batching, and writing happen in `QuotaExport`, a separate process.
- **Owner ids:** an owner key that is not a canonical 32-byte base58 id is counted in `owners_unexportable` and left out, so every emitted string is base58 and needs no escaping. A row is at most 512 encoded bytes, checked.
- **Lines:** at most 32 KiB, the relay's journald-safe batch size.
- **Snapshot size:** 4096 owners encode to about 2.5 MB, under a checked cap of 4 MiB per snapshot (the contract allows 16).
- **Memory:** at most one copy (at most 4096 rows) during encoding. Then at most two pending snapshots plus one transmitting, each a list of binaries under the 4 MiB cap, and one line in the writer.

## Output

- **Destination:** the node's stdout (the Mjolnir unit's journal), prefixed `mint_quota_export `, one `IO.binwrite` request per whole line to `:standard_io`. The `user` process serializes IO requests, so lines never interleave with Logger lines. Lines do not go through Logger, whose console backend truncates long messages.
- **Writer:** one long-lived writer process holds the device. `QuotaExport` hands it one line at a time and waits at most 2 s per line, never past a 5 s deadline per snapshot.
- **Timeouts and backpressure:** on timeout the snapshot fails and counts once. The writer keeps its line, and no new line is handed over until it answers, so there is never a second writer and never more than one line outstanding. While it is busy, completed snapshots wait (at most two, the oldest dropped and counted).
- **Failures:** each failed snapshot (copy, generation, id, encode, write, timeout, backpressure, shutdown discard) counts once in `export_failures`.
- **Shutdown:** `terminate/2` (exits trapped) sends what is pending and one final snapshot within 2 s, then returns. The child's shutdown timeout is 4 s.

## Identity

- **Generation:** a `Quota` incarnation (each `init`) is a new account space, so the export generation follows the incarnation. The first export of an incarnation takes `next = max(last + 1, wall-clock ms)` from `<state_dir>/quota-generation` (default `/var/lib/mjolnir/relay-mint`).
- **Record checks:** a regular file of this user, not group- or other-writable, strict digits.
- **Write:** written as a 0600 exclusive temp file, synced, then renamed.
- **Failures:** any read, parse, permission, exhaustion, or write error fails closed: no export for that incarnation, each attempt counted. OTP cannot fsync a directory, so the rename is not directory-synced. The wall-clock floor keeps a generation from repeating after a lost rename unless the clock also went back.
- **Process model:** one exporter per node, so starts are serialized by that process. Several BEAM nodes sharing one state dir is not a supported model.
- **Snapshot ids:** start at 1 per exporter and fail closed at exhaustion.

## Format

Every line:

```
{"format":1,"kind":"mint_quota","units":"mints","process_generation":G,"snapshot_id":S,"batch_index":I,"total_batches":N,
```

- **Row batches:** `"owners":[...]}`, rows in owner order, keys in a fixed order.
- **Last line:** `"complete":{owners, max_owners, owner_table_full, owners_unexportable, refused_owner_table_full, inflight_global, per_min, fail_per_min, fail_burst, inflight_cap, inflight_global_cap, export_failures}}`.
- **Excluded:** no token, key, `sub`, or room.

`QuotaExport.Assembler` is the reference consumer. It parses each line (≤ 32 KiB) as ordered objects and requires:
- the exact key lists, so duplicate, unknown, or missing keys are refused
- integer types and canonical owner ids
- one `(generation, id, total)`, batches in order, the marker last, and marker counts matching the rows

Anything else is rejected and the partial sequence discarded. No cryptographic integrity is claimed.

## R1 of review 0a36bf13: identity choice needed (proposal, not yet code)

The review requires that mint snapshot identity survive storage rollback and clock regression, fail closed, and make no probabilistic clock assumption.

A durable counter cannot meet the rollback part alone. If storage is restored to an earlier record (a lost rename, a VM or disk snapshot restore, a backup restore), the next allocation is that earlier record + 1, which repeats a generation already exported, however carefully every write is synced. The current `max(last + 1, now)` floor only hides this while the clock moves forward. So rollback-proof identity needs a component that does not come from the store or the clock. That changes the exported schema, which is a contract change.

| Option | What it does | Survives rollback / clock regression | Cost |
|---|---|---|---|
| **A (recommended)** | A 128-bit `process_nonce` from `:crypto.strong_rand_bytes(16)`, drawn once per `Quota` incarnation and written as 32 lowercase hex chars in every line. Identity is `(process_nonce, snapshot_id)`; the assembler keys sequences on it. `process_generation` stays the durable counter, reported as an ordering hint, not identity. | Yes, by construction: a repeat needs a 2^-128 collision of a CSPRNG draw. No clock involved. | New required field in the mint schema and consumer. The relay schema is unchanged. |
| B | Make `process_generation` itself a random u64. | Yes, at 2^-64 per pair. | No schema change, but loses ordering, and "generation" silently changes meaning. |
| C | Keep the counter, add directory sync, enforce one owner per state dir. | No: rollback still repeats. | No schema change; does not meet R1's rollback test. |

**Recommendation:** A. It needs parent approval because it changes the snapshot schema. Until then this stage makes only the contract-neutral part of R1:
- a generation failure is latched for the whole incarnation
- temp files have unique names, and other allocators' files are never deleted
- the directory is synced after rename (`sync DIR`, GNU coreutils; an error fails closed)
- the one-node-per-state-directory constraint is stated as an operator requirement, not claimed as enforced

**R1's rollback and clock-backwards tests** will come with the chosen design.
