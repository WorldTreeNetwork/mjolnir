# Export output and log isolation (review abc9f89d of 5d82195d)

R2 (`mjolnir-rurh.4.5`): the export writer held `LOG_LOCK` across a blocking `write(2)`. Every ordinary `tracing` event takes that lock, so a blocked journal pipe stalled relay workers. R4 (`mjolnir-rurh.4.7`): the assembler parsed a batch before checking its budget.

## Options considered for R2

1. **Nonblocking `write(2)` on fd 1 (`O_NONBLOCK`).** The flag belongs to the open file description, so every other writer of fd 1 sees `EAGAIN` too. Ordinary logs would be dropped silently by `tracing-subscriber`. A partial line cannot be finished without blocking. Rejected.
2. **Export on a second descriptor (stderr), logs on stdout, no shared lock.** Under systemd both may be the same journal stream connection. Without a lock, lines from two writers can interleave inside a line. Rejected.
3. **One writer thread for logs and export, with a bounded nonblocking handoff (chosen).** This is the shape the parent named.
   - Every write to fd 1 is done by one OS thread (`relay-out`) that owns the sink.
   - Callers never take a lock that the writer holds across a syscall. They hand off whole lines and return.
   - The writer writes each entry completely before the next, so lines (log or export) never interleave, and each export batch stays one line.

## Policy (option 3)

- **Ordinary logs.**
  - A `tracing` event is formatted into its own buffer (at most 16 KiB; a longer event is cut and newline-terminated) and offered to the writer without blocking.
  - The log queue holds at most 1 MiB of log lines and at most 4096 entries in all.
  - When either limit is reached, or the writer is broken, the event is **dropped and counted**.
  - Before its next log line, the writer writes `mjolnir-relay: <N> log lines dropped (log queue full)`.
  - Logging never blocks a caller, whatever state fd 1 is in.
- **Export.**
  - At most one export line is queued or being written at a time.
  - A batch waits for that slot and for its write within its own deadline, as an async wait that holds no lock and no thread.
  - On timeout the snapshot fails and is counted once. The written line, if any, still completes whole; the next export line waits behind it.
  - A write error marks the output broken: later export lines fail at once, and later log lines are dropped and counted.
- **Memory.** About 1 MiB of log lines plus one export line (≤ 32 KiB + 19 bytes) plus channel control. The writer is the only thread.
- **Exit.** `main` calls `flush(deadline)` before returning. It waits for queued lines up to the deadline (2 s) and then returns anyway. A blocked writer never holds the exit, and lines still queued then are lost, as with any process exit. The writer is a plain OS thread, which process exit ends.
- **Startup line.** `iroh endpoint: <id>` keeps its exact text. It goes through the same writer instead of `println!`, so it cannot interleave either.

## R4 (superseded by Repair 3 below)

Before parsing a line, the assembler requires `retained + PARSE_HEADROOM ≤ 16 MiB`. `PARSE_HEADROOM` is 256 KiB, a measured upper bound for decoding any line of at most 32 KiB: row vectors with their growth slack, strings, escape scratch, and error values. A counting-allocator test checks it against worst-case shapes.

Parsed row vectors are kept as they are, one per batch, in an outer vector reserved exactly once from `total_batches`, so accepting a batch never reallocates or copies retained rows. The completed snapshot exposes rows through iterators over those batches.

## Repair 3 (review 6be7255b of c3917748)

**Formatting bound.** `log_subscriber` is the relay's subscriber:
- default format, no ANSI, `RUST_LOG` filter (default `info`), installed with `try_init` so the `log` crate is still bridged
- `BoundedFormat` and `BoundedFields` hand the inner formatter a writer that stops at `LOG_LINE_MAX`, so tracing-subscriber's thread-local formatting buffer and stored span fields never grow past 16 KiB, whatever a field holds
- a cut line ends with a newline
- the policy applies with export off too: ordinary logging is best-effort and bounded, not synchronous

**Export slot.** The slot holds an owner id, taken by `compare_exchange` and released by an RAII guard on drop (cancellation, timeout, panic), unless the line was queued. In that case the writer releases it after the write, only for that owner id.

**Loss accounting.** Each log line ends in exactly one counter, all saturating:
- `written`
- `dropped_at_offer` (queue capacity or entries full, or output broken)
- `lost_after_accept` (write failed or output broken)

Byte reservations count buffer capacity and are taken and released by compare-and-swap, so a refused line never releases bytes it did not take.

**R4.** The reference assembler reads only the encoder's canonical form: fixed key order, no whitespace, no unknown, duplicate, or null fields, no sequence-form rows.
- A first pass validates and measures without allocating, so every malformed line is rejected with nothing allocated.
- The batch's exact storage is computed from that pass and checked against 16 MiB together with what is retained. Only then is it allocated and decoded on a second pass.
- `PARSE_HEADROOM` is gone: the peak of a push is the retained storage plus exactly what that push keeps.
