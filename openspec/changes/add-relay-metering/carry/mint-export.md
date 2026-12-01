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
