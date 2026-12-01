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
- **Memory: what is enforced, what is by construction, and the remaining gap.**
  - **Build (enforced).** Every build task runs with `max_heap_size` = 16 MiB (`build_heap_words`, 2 Mi words) and `include_shared_binaries: true`, so the copy as received, the row binaries, the lists, and the line binaries are all counted. The VM checks it at every GC. Past the cap the task is killed and the attempt is one counted failure; the exporter and the quota process are unaffected. The encoder turns the copy into row binaries, drops it, and collects before packing, so copied terms and output lines do not coexist.
  - **Measured headroom under that cap, by bisecting the enforced cap with 4096 owners.** Before the drop-and-collect change, ordinary counters needed 10–12 MiB and every counter at 2^64 − 2 (the widest row the schema allows) needed 12–14 MiB. After it, the widest case needs 10–12 MiB. These are bisection bounds at 2 MiB resolution, on OTP 27 / macOS arm64. Test: the worst build passes under the default cap; a 1 MiB cap fails it once and counts it.
  - **Exporter retained (by construction).** At most two pending snapshots and one being written, each checked ≤ 4 MiB of line bytes: ≤ 12 MiB of lines, plus one line held by the writer.
  - **Gap, flagged.** Two allocations are not under any enforced budget:
    - the quota process's transient copy while it answers `export_copy` (its refilled rows list next to its own state)
    - the exporter process's own heap overhead around the retained binaries
    - So there is no single proven bound on total BEAM memory for mint export, only the build cap plus the retained-line bound. Proposed bounded implementation, not done here:
      1. the quota process replies with compact tuples (`{owner, c1..c14}`) for canonical owners only, so a 4096-row reply has a computable word bound
      2. the exporter runs with its own `max_heap_size` backstop sized from 3 × 4 MiB plus that reply bound
      3. or drop to one pending snapshot to halve the retained bound
    - Each changes behavior the parent accepted (reply shape, a kill path for the exporter, queue depth), so each needs a decision.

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
- **Consumer rule for shared output.** `Assembler.feed/2` takes raw output lines:
  - A line that does not contain the prefix is someone else's (Logger) and is skipped.
  - A line with the prefix anywhere but at the start was spliced and rejects the sequence (`:spliced`).
  - A mint line with other output written into it, or cut short, no longer parses and rejects the sequence (`:schema`).
  - A batch that went missing rejects it at the next batch (`:incomplete`).
  - So interleaving or a partial write can lose a snapshot but never produce a wrong one. Tested with Logger lines between batches (accepted), mid-line splice, partial line plus remainder, prefix after other text, and a dropped batch.

## Identity (option A, chosen by the parent)

**Identity is `(process_nonce, snapshot_id)`**, both owned by the `Quota` process, next to the accounts they describe.
- **`process_nonce`.** 16 bytes from `:crypto.strong_rand_bytes/1`, drawn once in `Quota.init/1` and written as 32 lowercase hex characters on every line (batches and marker).
- **`snapshot_id`.** Taken from a per-incarnation counter in the same `export_copy` call that copies the rows. So the id and the counters it labels are atomic.
- **Lifetime, defined exactly.**
  - The nonce changes if and only if the `Quota` process restarts. That is the only event that resets the counters.
  - Within one nonce the counters are cumulative and the ids strictly increase, including across exporter crashes and restarts: the exporter holds neither.
  - A failed copy (deadline, encode error) still spends its id, so ids may have gaps but never repeat.
  - At 2^64 − 1 the copy is refused (`:id_exhausted`).
- **Draw failure fails closed.** If the draw raises, exits, or returns anything but 16 bytes, the nonce is latched `:failed` for that incarnation:
  - every `export_copy` is refused (`:nonce_unavailable`, counted by the exporter)
  - mint gates and decisions are untouched, since `Quota.init` never fails on it
- **What is claimed.** Probabilistic collision resistance, not absolute rollback-proofness.
  - Two incarnations share an identity only if two independent 128-bit CSPRNG draws are equal: about 2^-128 per pair, or about n²/2^129 for n restarts.
  - No clock and no stored record is involved, so a storage rollback, a restored disk, or a clock step back cannot cause a repeat.
  - It does rest on the platform CSPRNG (OpenSSL through `:crypto`) being properly seeded; a draw error fails closed.
- **`process_generation` is an ordering hint only.**
  - It is allocated from `<state_dir>/quota-generation` as `max(last + 1, wall-clock ms)` when the exporter first exports a nonce, and latched per `(exporter, nonce)`.
  - The record must be a regular file of this user, not group- or other-writable, holding strict digits. It is written through a uniquely named exclusive 0600 temp file, synced, and renamed, and then the directory is synced.
  - A failure is latched for that nonce in that exporter (no export).
  - A restarted exporter allocates a new, normally higher, hint under the same nonce.
  - A rollback or clock step can repeat it. The test models exactly the review's probe (record 100 s ahead, restored after use): both exports have generation G + 1 and snapshot id 1, and their nonces differ.
- **Directory sync** is native: `:file.open(dir, [:read, :raw, :directory])` plus `:file.sync/1`, which is fsync on the directory descriptor (`F_FULLFSYNC` on macOS). Each of open, sync, and close has its return checked. It replaces `sync DIR`, which BSD/macOS `sync` would have accepted while ignoring the argument.
  - It is verified on this platform: `:ok` on a directory, `{:error, {:sync_dir, :open, :enoent}}` for a missing one, and an injected `:eio` fails the allocation and latches.
  - **Time bound.** The fsync runs on a dirty IO scheduler and cannot be interrupted, so it is bounded by the build deadline: the exporter abandons the task (kill plus demonitor, never `Task.shutdown`, which waits without limit for the task to die). A test injects a sync that never returns. The tick fails at its 200 ms deadline, and shutdown with the same hang in the final build takes under 700 ms.
- **Operator requirement:** one node per state directory (required, not enforced). With option A this affects only the ordering hint, not identity. Other nodes' temp files are never deleted.

## Format

Every line:

```
{"format":2,"kind":"mint_quota","units":"mints","process_nonce":"<32 hex>","process_generation":G,"snapshot_id":S,"batch_index":I,"total_batches":N,
```

- **Row batches:** `"owners":[...]}`, rows in owner order, keys in a fixed order.
- **Last line:** `"complete":{owners, max_owners, owner_table_full, owners_unexportable, refused_owner_table_full, inflight_global, per_min, fail_per_min, fail_burst, inflight_cap, inflight_global_cap, export_failures}}`.
- **Excluded:** no token, key, `sub`, or room.

`QuotaExport.Assembler` is the reference consumer. It parses each line (≤ 32 KiB) as ordered objects and requires:
- the exact key lists, so duplicate, unknown, or missing keys are refused
- integer types and canonical owner ids
- `"format":2` exactly. Format 1 lines (no nonce) are refused (`:header`), never merged with format 2.
- `process_nonce` present (else `:schema`), exactly 32 lowercase hex characters (else `:nonce`)
- one `(nonce, generation, id, total)` per sequence: a line with another nonce or generation is `:mixed`
- batches in order, the marker last, and marker counts matching the rows
- the whole sequence at most 4 MiB (the encoder's cap), checked before each line is parsed
- owner ids strictly increasing across the whole sequence, so a repeated owner is refused

Anything else is rejected and the partial sequence discarded. No cryptographic integrity is claimed.

Memory, stated honestly: each line is capped at 32 KiB before Jason runs, but Jason builds the decoded objects before shapes, integer ranges, and row counts are checked. The fixed line, row, and sequence limits bound what is retained. They do not prove a zero-allocation rejection path the way the relay's canonical reader does.

## R1 of review 0a36bf13: decided

The parent chose option A (a per-incarnation 128-bit nonce, format 2) over B (random u64 generation) and C (counter only, which cannot survive rollback). It is implemented as described in "Identity" above. The relay format is unchanged.
