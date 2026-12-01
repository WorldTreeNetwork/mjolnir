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

- **Policy, captured once.** Each attempt reads `relay.env` once (`QuotaExport.capture/1`): phase `owner_book` and a valid `Quota.config/1`, or nothing. That one policy drives the copy and the marker.
- **The copy.** `Quota.export_copy(server, cfg, timeout)` is one `GenServer.call`. When `cfg` differs from the policy the quota last adopted, each row is refilled at its old rates to now and then clamped to `cfg`, which is exactly what `adopt/3` would do at the next mint. This is done on the copy only: no row is stored back and no decision changes, so the marker's policy and the rows' capacities always agree.
- **Owner ids:** an owner key that is not a canonical 32-byte base58 id is counted in `owners_unexportable` and left out, so every emitted string needs no escaping. Rows are at most 512 encoded bytes, checked.
- **Counter overflow:** counters are BEAM integers. A value at or above 2^64 cannot be expressed in the u64 schema, so the whole snapshot fails (`:counter_overflow`, counted once). It is checked before any field is turned into text. A counter is never saturated alone, which would break `admitted = ok + failed + cancelled + inflight`.
- **Size:** lines are at most 32 KiB and a snapshot at most 4 MiB, both checked. 4096 owners encode to about 1.1 MB.
- **Memory, stated as measured rather than as a proof.** A build holds the quota's temporary copy and its message copy, the row binaries, sort and pack lists, and the final line binaries at once. For 4096 owners the review measured 1.47 MB of copied rows plus 1.10 MB encoded. After that, at most two pending snapshots and one being written, each under 4 MiB, and one line held by the writer. This is headroom at the 4096-owner ceiling, not a universal 16 MiB proof of BEAM peak.

## Lifecycle

- **Event-driven.** A tick builds in a supervised task under one whole-snapshot deadline (5 s) that covers copy, generation, and encoding. A tick during a build is skipped, so there is at most one build. The exporter keeps answering calls and handles shutdown while a build waits on a blocked quota process.
- **Writing.** Lines go to the writer one at a time. Each line has a timeout message (2 s, never past the snapshot deadline). A timed-out line fails its snapshot once; the writer keeps that line, and nothing new is handed over until it answers. While it is busy, completed snapshots wait (at most two, the oldest dropped and counted).
- **Shutdown, one absolute deadline (2 s).** `terminate/2`:
  1. kills an in-flight build (counted)
  2. finishes the current transmission and the pending ones
  3. builds and sends one final snapshot, the build itself bounded by what is left
  4. counts anything unsent

  Every wait, including the quota copy call, uses the remaining time. The child's shutdown timeout is 4 s.
- **Writer lifetime.** On every stop the writer is reaped: an idle writer is told to stop, a writer blocked in an IO request is killed, and any writer still alive at the deadline is killed. A killed writer's request, at most one line, may still be written later by the group leader; nothing else of it remains. A hundred start/stop cycles leave no processes behind.

## Output (narrowed claim)

Lines go to `:standard_io` with `IO.binwrite`, one request per whole line, prefixed `mint_quota_export `. They do not go through Logger, whose console backend truncates.

- **What is claimed.** The exporter has at most one outstanding request to that IO server at a time. Within that IO server, each request is written whole.
- **What is not claimed.** The exporter does not own stdout: Logger and other clients share the same group leader, and nothing here bounds their requests, the group leader's queue, or OS buffering. A stalled stdout stalls those clients too, as before this change. This stage only guarantees that the exporter itself, the quota process, and shutdown stay bounded.

## Identity

`process_generation` comes from `<state_dir>/quota-generation`. The first export of each `Quota` incarnation allocates it as `max(last + 1, wall-clock ms)`:
- the record must be a regular file of this user, not group- or other-writable, holding strict digits
- it is written through a uniquely named exclusive 0600 temp file, synced, renamed, and then the directory is synced (`sync DIR`)

**Failures:** any failure is latched for that incarnation (no export until the quota restarts), and each attempt is counted.

**Operator requirements:** one node per state directory (required, not enforced). Other nodes' temp files are never deleted.

**Not rollback-proof:** a storage rollback to an earlier record can repeat a generation. The rollback-proof choice (a per-incarnation process nonce) is pending a parent decision (section "R1 of review 0a36bf13" below), so this stage does not claim rollback safety.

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
- the whole sequence at most 4 MiB (the encoder's cap), checked before each line is parsed
- owner ids strictly increasing across the whole sequence, so a repeated owner is refused

Anything else is rejected and the partial sequence discarded. No cryptographic integrity is claimed.

Memory, stated honestly: each line is capped at 32 KiB before Jason runs, but Jason builds the decoded objects before shapes, integer ranges, and row counts are checked. The fixed line, row, and sequence limits bound what is retained. They do not prove a zero-allocation rejection path the way the relay's canonical reader does.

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
