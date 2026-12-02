# Mint quota snapshot (activated by review 8631977f)

> **Lifecycle superseded.** The process and accounting model is now [mint-lifecycle-plan.md](mint-lifecycle-plan.md), as implemented after its acceptance at 398ff288. The superseded design is in "Lifecycle", the build in "Copy and memory", and M1 and M3 of "Review 687b83e8 repairs":
> - `QuotaExport.Slot`, its persistent writer, and its IO process
> - Quota registration and the open/settle casts
>
> Those paragraphs are history. `QuotaExport.Slot` no longer exists. Where they differ, the plan governs. Unchanged:
> - the policy capture, compact copy, and encoding
> - the snapshot bound
> - M2's capped reads
> - nonce/format 2
> - the assembler

Spec "Export is a bounded snapshot": the relay **and the mint** each attempt a cumulative snapshot every 60 s and once on orderly shutdown. The relay side was accepted at `9a130124`. This is the mint side, `Mjolnir.Relay.Quota` plus `Mjolnir.Relay.QuotaExport`.

## Phases

Phase `owner_book` only, decided on each attempt, inside the build, from the same `relay.env` the mint reads on each call, through `Quota.config/1`.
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

## Copy and memory (parent decision after 8cb1c4fc: options 1 and 2, gap not accepted)

The parent did not accept the memory gap. They chose:
- **1:** a compact quota reply
- **2:** a bounded exporter backstop, keeping the accepted two-snapshot pending queue (option 3 rejected)

The representation changed; no quota decision did.

- **Policy, captured once.** Each attempt's build reads `relay.env` once, inside the slot (see Lifecycle), and `QuotaExport.phase/1` gives phase `owner_book` with a valid `Quota.config/1`, or `off`. That one policy drives the copy and the marker.
- **The compact copy (`Quota.export_copy/3`).** One `GenServer.call`.
  - **Size first.** Before any copy work the quota process checks `map_size(owners) <= 4096` (else `:owner_table_overflow`). So the reply is at most 4096 × 144 = 589,824 bytes of rows, fixed before anything is built.
  - **Records.** Each canonical owner becomes one 144-byte record: its 32-byte id, then 14 big-endian u64 fields in `Quota.export_fields/0` order. Records are appended in place into one binary, and the reply carries an exact-size copy of it (`:binary.copy/1`).
  - **Per-row work.** The refilled and, when the captured policy differs from the adopted one, clamped values are computed as locals (`Quota.export_values/3`). No row map, list, or tuple is kept per row; the per-row garbage is O(1). A test checks them against the map-building path over 2,000 randomized rows, both with and without a policy change.
  - **Owner keys.** A key that is not a canonical base58 32-byte id is counted in `owners_unexportable` and skipped. Its length (32..44) is checked before it is decoded, so a 10 MiB key costs nothing.
  - **Overflow.** A counter outside u64 refuses the whole copy (`:counter_overflow`), never saturated alone. The same goes for `global` and `refused_owner_table_full`.
  - Rows are never stored back and no decision changes.
  - **Quota-side allocation, measured by tracing the quota process's own GC events during a worst-case copy** (4096 owners, counters at 2^64 − 2, with a policy change):
    - growth of 2,174,112 bytes over a 2,545,496-byte heap, the same whether or not a full GC ran first (it was +5.09 MB with per-row maps)
    - that is generational heap sizing around the state the quota process already holds, plus O(1) garbage per row; nothing per row is retained
    - plus the rows binary, at most about 2 × 589,824 bytes of append capacity, released when the exact copy replaces it
    - A test traces the GC and asserts growth ≤ 4 MiB.
    - The quota process has no heap cap, by the parent's rule that export must never kill it.
- **The build (now the named build worker; heap backstop enabled only after the Quota reply, see mint-lifecycle-plan.md).** Copy, generation, and encode run in one build process spawned by the slot.
  - **Inputs, all bounded:**
    - the reply: a small map, plus one shared binary of at most 589,824 bytes
    - the sort keys: 4096 `{owner text ≤ 44 bytes, index}` pairs
    - the lines
  - **Encoding, in two passes:**
    - The first pass builds each row only to measure it (and checks ≤ 512 bytes), which fixes the batch boundaries.
    - The second appends rows straight into each line binary and keeps an exact copy.
    - So no list of row binaries is ever held next to the lines.
  - **Snapshot bound, derived and checked on every encode.** A snapshot is at most `snapshot_bound/0` = 4096 × 513 + 68 × 256 + 1024 = 2,119,424 bytes, well inside the 4 MiB contract.
    - The 68 comes from 66 batches at 63 rows of ≤ 513 bytes per `32 KiB − 256`, plus a margin.
    - The worst real snapshot (every counter at 2^64 − 1) is 2,029,511 bytes in 64 lines.
  - **Backstop.** `max_heap_size` is 8 MiB with `include_shared_binaries`. It is a GC-checked backstop, not an instant peak guarantee: the bound comes from the bounded inputs above.
    - The worst build needs between 4 and 6 MiB, found by bisecting the enforced cap with the worst case. It was 10–12 MiB before the compact copy.
    - Past the backstop the build dies and the attempt counts once (tested with a 1 MiB cap).
- **The exporter (backstop, option 2).** At most four snapshots are ever referenced, each ≤ `snapshot_bound`:
  - two pending
  - one transmitting
  - one arriving from the build before the oldest pending one is dropped

  That is ≤ 8.5 MB of line binaries, plus one line (≤ 32 KiB) held by the writer.
  - **Collection.** When a snapshot leaves (sent, failed, or dropped) the exporter collects in `handle_continue`, after the callback has returned. A collection inside the callback cannot free it: `gen_server` still holds the previous state. Without this the test measured four snapshots still referenced where three were live.
  - **Backstop.** The exporter runs with `max_heap_size` 16 MiB (`exporter_heap_words/0`), shared binaries included. Past it only the exporter is killed: the quota process and the slot live on, the linked writer dies, and the supervisor restarts the exporter. Tested: a 2 MiB backstop kills a blocked-writer exporter on its second worst-case snapshot. With the default backstop, a blocked writer holding one snapshot plus two pending keeps the exporter alive, and it holds ≤ 3 × `snapshot_bound` (measured).
  - **Mailbox, bounded by construction:**
    - `tick/1` is a call, so a caller cannot queue ticks faster than they are handled
    - one periodic timer
    - one build result or `DOWN`
    - one build-timeout message
    - one writer answer
    - one line timer, cancelled when the line is written
    - A test with the quota process suspended and 50 ticks sees a queue of ≤ 3 and no process growth.

## Lifecycle (Slot design: superseded, see mint-lifecycle-plan.md)

- **Event-driven.** A tick asks `QuotaExport.Slot` for the build, under one whole-snapshot deadline (5 s) that covers copy, generation, and encoding. A tick during our own build is skipped (not counted). A tick while the slot is held by an abandoned build fails and is counted. The exporter keeps answering calls and handles shutdown while a build waits on a blocked quota process.
- **The slot: at most one build and one IO process, across exporter restarts.** `Slot` is a sibling of the exporter under the application supervisor, so an exporter crash or restart does not reset it.
  - **Build process.** Unlinked, under the build backstop. The exporter abandons it at a deadline by `kill` plus `demonitor`, never waiting.
  - **IO process.** All generation file IO runs in a separate process the slot spawns and **never kills**. Measured on OTP 27: killing a process blocked in a dirty IO call delivers its `DOWN` at once, but the dirty IO scheduler thread stays blocked until the syscall returns. A slot that tracked only the killed process would free itself while the thread is still held, so each tick could take another of the VM's few dirty IO threads. The never-killed IO process's `DOWN` means the syscall really returned.
  - The slot refuses (`:busy`) while either process lives. So a hung fsync holds one process and one dirty IO thread, never more.
  - **Raw file calls.** Every file call in that IO process is raw: `:file.read_link_info/2`, `:file.read_file/2`, `:file.write_file_info/2`, and `:file.delete/2` with `[:raw]`, raw `open`/`write`/`sync`, and `:prim_file.rename/2`. None goes through the node's `file_server`, which serializes every named file call in the node. Found while testing: a non-raw call blocked on a FIFO froze the file server, and with it `System.cmd/3` and every other non-raw file user. The `relay.env` read is raw too.
  - **Test.** It opens a FIFO with no writer: a real, unkillable dirty IO block.
    - 20 more ticks all fail at once, with the same IO process and no process growth.
    - Shutdown takes under 700 ms.
    - The IO process stays alive until a writer opens the FIFO. Then the slot frees, and a new exporter exports.
- **Writing.** Lines go to the writer one at a time. Each line has a timeout message (2 s, never past the snapshot deadline). A timed-out line fails its snapshot once; the writer keeps that line, and nothing new is handed over until it answers. While it is busy, completed snapshots wait (at most two, the oldest dropped and counted).
- **Shutdown, one absolute deadline (2 s).** `terminate/2`:
  1. kills an in-flight build (counted)
  2. finishes the current transmission and the pending ones
  3. builds and sends one final snapshot, the build itself bounded by what is left
  4. counts anything unsent

  Every wait, including the quota copy call, uses the remaining time. The child's shutdown timeout is 4 s.
- **Writer lifetime.** On every stop the writer is reaped: an idle writer is told to stop, a writer blocked in an IO request is killed, and any writer still alive at the deadline is killed. A killed writer's request, at most one line, may still be written later by the group leader; nothing else of it remains. A hundred start/stop cycles leave no processes behind.

- **The export-side `relay.env` read is bounded (parent decision).** The exporter does no file IO of its own. Each attempt's build first reads `relay.env` (raw) in the slot's never-killed IO process, captures the phase and policy once, and only then copies and encodes under that one policy. So the copy and the marker always agree.
  - **Counting.** Every requested attempt is counted once in `issued`, also at shutdown, and settles as exactly one of `sent`, a failure, or `off`. A tick during our own build is skipped and is not an attempt.
  - **Outcomes of the read:**
    - **Successful:** a missing or unreadable file, another phase, or an invalid configuration is `off`. Nothing else happens: no copy, no generation access.
    - **Does not return by the deadline:** the attempt fails (`{:config, :io_timeout}`). The slot stays held by the IO process until the read really returns, so later attempts, after an exporter restart too, fail at once and are counted. The process count does not grow, and the 2 s shutdown is not delayed.
  - **Results are tagged** `{exporter incarnation, attempt}`. Only the attempt in flight is applied. A stale result after a restart, or of an abandoned build, is applied nowhere, so a new policy is never paired with an old copy.
  - **Test.** `relay.env` is a FIFO with no writer, a real stalled read.
    - 50 ticks: every attempt fails and is counted; there is one IO process, no process growth, and a mailbox of ≤ 3.
    - Node file IO and `System.cmd` still complete.
    - After an exporter kill and restart, attempts fail and are counted, and shutdown takes under 700 ms.
    - **Recovery** (the read returns, then a real file): the slot frees. The first snapshot has id 1 and `export_failures` 0, and there is exactly one generation record and no temp file.
  - **Off read from a real file:** the state directory stays empty.
  - **Out of scope:** the mint's own per-request read of `relay.env` (`Mjolnir.Relay.Mint`) is unchanged. This does not fix a filesystem stall on the mint request path.

## Review 687b83e8 repairs (M1–M3)

**M1 (superseded: casts replaced by published counters, see mint-lifecycle-plan.md): `export_failures` belongs to the quota incarnation.** The nonce, snapshot ids, and now the exported failure count all live in `Quota`. An exporter restart cannot lower it.
- **Protocol** (casts only; the exporter never waits on the quota process):
  1. The exporter registers once and is monitored.
  2. Each requested attempt `{exporter id, n}` is opened when requested.
  3. It is settled exactly once as `:sent`, `:off`, or `:failed`.
- **Exactly once.** Only an open attempt can settle. A repeated or late settlement finds nothing and counts nothing (tested). Casts from one exporter arrive in order, and its `DOWN` arrives after all of them. When an exporter dies, every attempt it still had open (building, pending, transmitting) becomes a failure, once.
- **Bounded.** The open set is capped at 64; past that the oldest is settled as failed.
- The marker's `export_failures` is the quota's value at copy time. Exporter-local `stats().failures` stays as an operational count, with `last_failure` holding the latest reason.
- **Tests:**
  - **The review's probe:** fail, succeed, kill, restart, succeed. The two markers read 1 and 1, not 1 and 0.
  - **Restart cycles:** 20 more restarts with mixed outcomes and kills keep the markers non-decreasing, under one nonce, with ids increasing.
  - **Killed with open attempts:** an exporter killed while holding one transmitting and two pending snapshots transfers exactly 3 failures, and stale settlements after that change nothing.
  - **Stall recovery:** the stall test's recovery snapshot now carries the cumulative count instead of 0. The earlier assertion of 0 accepted the counter loss.

**M2: file inputs are capped before anything is kept.** `QuotaExport.read_capped/2` reads through a raw descriptor in 4 KiB chunks and never asks for more than `max + 1` bytes in all. The excess byte refuses the read (`:too_large`) before anything is parsed. A stat check would not do: a FIFO has no size and a file can grow.
- **Caps:**
  - `relay.env` is capped at 64 KiB (`config_max/0`); past it the attempt fails, `{:config, :config_too_large}`, counted.
  - The generation record is capped at 32 bytes (`generation_max/0`); a 1 MiB record is refused as `{:read, :too_large}`.
- The same function and constants serve production and tests. The IO process stays never-killed and uncapped by design (killing it would bring back the dirty-thread problem); its input is what is bounded.
- **Measured through the production slot path, with a 24 MiB config file:** the IO process held ≤ 2 × 64 KiB + 8 KiB of binaries and ≤ 1 MiB of memory (asserted), against the review's 25,165,832 bytes before. The slot process stayed ≤ 256 KiB.
- An endless FIFO stream (`yes`) is refused at the cap in under 2 s.
- The slot process holds no results: build and IO results go straight to their requesters.

**M3 (superseded: slot writer replaced by name-holding output workers, see mint-lifecycle-plan.md): one exporter-origin output request, across exporter restarts.** The writer belongs to the slot (linked to it, never killed by an exporter), so ownership of the one line it holds survives exporter restarts.
- `Slot.write/4` hands it a line only when it holds none, whoever sent the last one. Nothing is ever queued behind a hung request, and a refused line fails its snapshot, counted.
- **How a held request ends:**
  - the IO server answers, or
  - the IO server dies (`IO.binwrite` returns an error)
- **A function sink that raises or exits** is that write's own error. The writer is free again, which is distinct from a request still queued.
- An exporter stop never waits on the writer: the 2 s shutdown and the other node IO are unchanged.
- **Tests:**
  - **100 restarts against a blocked IO server:** each exporter ticks and stops. The server's queue never exceeds 1 (the review measured 1, 2, 3, 4 before). Every later attempt fails and is counted.
  - **Recovery:** after release, the held line completes, the same writer carries one whole new snapshot, and the server received exactly 1 + 2 lines.
  - **Error paths:** IO-server death and a raising sink each free the writer.
- **Residual, stated:** if the slot process itself dies, its linked writer dies and a request it held stays at the IO server. That is the slot's lifetime, not an exporter's.

**Full-suite timing note.** Under a loaded full `mix test`, an attempt in "4096 owners" timed out against the test helper's 1 s deadline. No build heap kill was logged then: only the two intended 1 MiB kills appear in every run. The helper now uses the production 5 s deadline. Separately, one worst-case-test failure with a 10 s deadline happened before build-kill logging was on and was not reproduced in 6 later full runs or 400 repetitions under CPU load. Its cause is unidentified; the build backstop now logs its kills (`error_logger: true`), so a recurrence will show whether it was the cap.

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
- **Generation file IO** runs in the slot's never-killed IO process with raw file calls (see Lifecycle). Our uid is taken from the temp file we just created (raw `read_link_info`), with no `/proc` or probe file.
- **Directory sync** is native: `:file.open(dir, [:read, :raw, :directory])` plus `:file.sync/1`, which is fsync on the directory descriptor (`F_FULLFSYNC` on macOS). Each of open, sync, and close has its return checked. It replaces `sync DIR`, which BSD/macOS `sync` would have accepted while ignoring the argument.
  - It is verified on this platform: `:ok` on a directory, `{:error, {:sync_dir, :open, :enoent}}` for a missing one, and an injected `:eio` fails the allocation and latches.
  - **Time bound.** The fsync runs on a dirty IO scheduler and cannot be interrupted. It runs in the slot's IO process, which the build waits for only until the snapshot deadline (`:io_timeout`, latched for that nonce). The exporter abandons the build at the deadline by `kill` plus `demonitor`, never `Task.shutdown`, which waits without limit. Tests: a sync that never returns fails the tick at 200 ms, and shutdown takes under 700 ms. A real blocked dirty IO call is covered by the FIFO test under Lifecycle.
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
