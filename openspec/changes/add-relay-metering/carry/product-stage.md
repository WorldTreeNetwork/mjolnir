# Product stage: closure and owner-book core

Parent activation after review `7fb9b922` accepted artifact `7c5e6da2`. This is not a full gate. `mjolnir-rurh.4` stays open. Payload enforcement and export are not started. `mint_iroh` is unchanged.

## Closure

`native/mjolnir_relay/moq-carry.sh` checks the reviewed graph, then fetches public base `4a6f522483168ace392718d68b58a402533c897d` and applies `runtime.patch` SHA-256 `0c1ed479325379993540caed18ac1d5ef4a1d93d55b8595fc0fbbf5b73700070`. The materialized tree is `414417c3c6e3499ff972e57ca99579f5d074ba0a`. It lives at `native/.moq-carry`, outside the relay workspace, so package inheritance stays on the moq workspace. There is no fork URL.

The reviewed graph file stays the qualification record: moq tree `c107fb07d1067171991b71d53f2314f30e8e168c`, relay `51a6594330b1fbf7076765d48fa18217f3d53d8b`, vendor `3ec96c5de36872960ab1a8e8263a0d2cb631e83a`, lock `449efdac5ac45397673ec036ab21a30cd88d659f93306bcc3af21ecc580803bd`. The script matched 19 path packages, registry `iroh` 1.5.0, and `iroh-live` `747b1bd0567d2f6b019a89633c04e6561ccac460` before the build. `native/vendor/moq-webrtc` is still the only WebRTC path.

The relay `[patch."https://github.com/moq-dev/moq"]` table points at that tree. No scratch feature is default. The new `Cargo.lock` is byte-identical to `carry/consumer.lock`. Rollback copies of the previous manifest and lock are `native/mjolnir_relay/rollback/pin-4a6f52248/` (lock SHA-256 `1845e7c1c664f1055b3c05ac5bbbd7705e95b271bc315fd0923cd4f37ac82357`). `NOTICE` cites the public base and the patch hash.

Framework, one compile, existing `/tmp/moq-hook-target`, `CARGO_BUILD_JOBS=1`, `--offline`: `CARGO_STATUS=0` `2026-12-01T18:19:44Z`–`18:20:17Z`. An earlier 18:16:45Z attempt stopped before tests because the tree sat inside the relay workspace. Slot released `2026-12-01T18:20:26Z`.

Review `84d5c439` sent `e86c3007` back. The repair keeps the same patch and tree. `scripts/build-native.sh` runs `moq-carry.sh` before the relay `cargo build`, which is the staged `deploy.sh` path. No workflow builds the relay. The runbook cargo commands call the same helper first. `build.rs` is not used. The helper hashes `runtime.patch` and `Cargo.lock` on every run and refuses a mismatch without creating or editing the checkout. A cached checkout must pass `gate_moq_clean` and the accepted `verify-tree.py` on a copy of the working files (modes and symlink text included). A dirty, untracked, missing, or retargeted symlink is refused and not rewritten.

Framework slot claimed `2026-12-01T18:35:31Z`. Patch-hash and lock-hash probes exited 1 and left `native/.moq-carry` absent. Materialize reached tree `414417c3` at `18:39:18Z`. Unstaged, untracked, and deleted `rs/moq-net/src/lib.rs` each exited 1. The first consumed-file check rejected the checkout's `.git` directory; the helper now verifies a copy that omits that directory. After that fix, a clean run printed `MOQ_CARRY_TREE=414417c3c6e3499ff972e57ca99579f5d074ba0a` (`CLEAN_STATUS=0`, `18:41:33Z`). Replacing `.agents/skills` with a regular file exited 1 and the restored checkout exited 0. `cargo test --offline --locked --lib owner_book -- --test-threads=1` was `CARGO_STATUS=0` `18:39:18Z`–`18:40:11Z`, 13 passed, 0.63s, 59 filtered. `cargo metadata --locked --offline` first exited 101 because registry crate `gloo-timers` 0.4.1 was not cached. `cargo fetch --locked` downloaded that one crate (`FETCH_STATUS=0`, `18:41:48Z`) and the offline metadata retry was `META_STATUS=0` at `18:41:49Z`. Slot released `2026-12-01T18:43:50Z`. `/tmp/moq-hook-target` kept. Not a full gate.

## Owner book

`OwnerBook` is a fixed 4096-row table, default off. `Limits` still treats phase `owner_book` as fail-closed, so `mint_iroh` does not call it. The same Framework run passed 10 `owner_book` tests in 0.20s (59 filtered): caps 1 and 4096 with no eviction, account ids that are not owner prefixes, fractional refill, backward clock, old-rate transition and clamp, reserve/release/settle conservation, session close leaving the reservation, late observation without refund, stale generation, live and parked saturation, byte caps, checked overflow, and two-owner concurrency.

Review `54230d16` accepts R1–R4 of `7567f925` and sends back root accounting. Each receipt now stores the capturing root generation or an explicit collapsed disposition. Settle, release, and park update the owner and that root when the generation still matches. After replacement, a late receipt updates the owner and one retained aggregate, not the new root. `open_root` returns a process-generation lease. Close consumes that lease once. A repeated close does not decrement another live open. A stale handle does not close a replacement. Framework `cargo test --offline --locked --lib owner_book -- --test-threads=1` was `CARGO_STATUS=0` `2026-12-01T18:55:12Z`–`18:55:53Z`, 14 passed, 0.97s, 59 filtered. Carry tree stayed `414417c3`. Slot claimed `18:53:02Z` and released `18:56:08Z`. Not a full gate.

The send-back repair adds a settled prefix on each live receipt. Reserve 100, settle 40, and release the remaining 60 once. A repeated settled prefix is a no-op while the receipt is live. An overlap that is not that prefix is `Range`. The receipt stays until outstanding is 0, and a second release is `Stale`. Checked adds, the range end, and the next receipt id are computed before any bucket or counter write. Roots use 64 slots of at most 4096 bytes, with generations. A full breakout of active roots counts `rooms_collapsed` and does not change owner byte totals. Replacing an inactive root counts the same way. Snapshot export is not in this stage. The repair run passed those cases with the original 10.

## Enforcement stage (phase `owner_book`)

Opus took over Grok's uncommitted partial (Grok stopped on API 402). Not a full gate. Export is not started. No deploy, no operator enable. `mint_iroh` and flag-off behaviour are unchanged.

Wiring. `Enforcement::from_limits` is `Baseline` (off, `mint_iroh`, other phases), `Closed` (`owner_book` named but invalid, or the book cannot start: both transports refuse), or `Book`. `main` sets `set_lite06_only` and `install_runtime` (observer + verified-root map) before `Relay::load`, then the cluster setup hold. Iroh `with_enforcer`: ALPN and server version pinned to moq-lite-06 before SETUP; the book's stats session goes on the handshake and both origin scopes; `SessionGate` held for `run`; the hold drops after `run`. The mint (`Mjolnir.Relay.Quota`) accepts `owner_book` with the relay's exact refusals (sessions 1..64, breakout 64, every number and burst within u64).

Bridge (`enforce.rs`). The session account is opaque: high half the book account of the full 32-byte owner, low half a serial for the verified root in a per-owner table of at most 64 SHA-256 digests. Idle names are replaced; serials are never reused; a full table of live names gives serial 0 (owner + retained). Receipts map through a fixed 8192-row table (13-bit slot, epoch, issuer, handle, generation, range, len, flow checked). The row is claimed before the book reserves. Settles advance a front cursor, releases pull the end back, park takes exactly the span between.

Core change, not yet accepted: `OwnerBook::release_tail`. `Writer::drop` releases bytes the stream never took and then parks the written remainder; the accepted book could only release the whole outstanding span. `release_tail` releases the last `len` bytes and shrinks the receipt, checked before any write. Tests: out-of-order tail before prefix and park, repeated tails, overlap, stale generation, foreign account, overflow preflight with state unchanged, and owner = roots + retained = process aggregates.

Framework `dorje@100.121.90.25`, slot claimed `2026-12-01T19:39:02Z`, released `19:52:24Z`. Staged at `/tmp/mj-rurh4-enforce`; `moq-carry.sh` `MOQ_CARRY_TREE=414417c3…` `STATUS=0`. Toolchain `/tmp/rust-1.98.1-root` (the shared `/tmp/moq-hook-target` was built with it), `--locked --offline`, lock `449efdac…`, `CARGO_BUILD_JOBS=4`.

- `cargo test --locked --offline --no-fail-fast -- --test-threads=1` `STATUS=0` `19:47:55Z`–`19:49:39Z`: lib 89 passed; edge_tls 1, iroh_expiry 1, iroh_session_cap 1, locator_lifecycle 1 (+1 ignored), mixed_admission 1, owner_book_closed 1, owner_book_enforce 5, roster_bounds 3, roster_http 3, webtransport 2, roster_browse 0 (+1 ignored).
- `owner_book_enforce` repeated three more times, 5/5 each. Pull refusal surfaced both as a failed SUBSCRIBE and as a local handle ending `Stream(Unauthorized)`.
- Pinned `rustup run 1.95.0 cargo check --locked --offline --all-targets` `STATUS=0` `19:51:09Z`–`19:52:17Z` (separate target, removed).

Failed runs kept as failed: `norun` (lifetime in Grok's test helper), `unit` (Option unwrap in a new test), `live` (three wrong test expectations), `live2`/`live3` (stale binary: rsync kept Mac mtimes; the runner now touches sources), `full` (pull-cap surface race in the test). Logs under `/tmp/mj-rurh4-enforce/logs/`.

Live cancellation, barrier not sleep: abort only after the book shows the egress receipt live and unsettled. Four runs, egress settled at abort 114 484–1 109 532 of 6 000 000; each final egress was exactly 6 000 000 = settled + released (4.31–5.70 MB) + parked (0.12–0.80 MB), live 0. Ingress is reserved per received chunk and stops when the relay drops the upstream, so it is below 6 MB and all settled. The released/parked split depends on QUIC progress at the reset and is printed, not asserted.

Limitations. Per-owner pulls count reader sessions holding at least one pull (the runtime calls `begin_pull` on the session 0→1 edge). WebRTC ingest is unchanged and not metered. Datagram flows share the buckets (unit level only here). No snapshot export, restart generation, or process-wide soak.

## Send-back repair for review a13543dc (R1, R2)

R1 (`mjolnir-rurh.4.1`). The session handle no longer names a table serial. It is `account << 51 | tag`, where the tag is 51 bits of the SHA-256 of the verified root. Resolving a handle admits the owner and changes no name state, so nothing can evict, pin, or leak a pending setup between the stats account and the setup hold. On either transport, an abandoned setup leaves nothing behind. Per owner, a name entry exists only while a setup hold on that root is live. `open` creates it and the last hold's drop removes it, so the table is bounded by the session cap (at most 64) and has no eviction. At reserve, exactly one live root with the tag charges its lease. No live match (a retired room) charges owner + retained. So do two distinct live roots with one tag (a collision, about 64²/2^52 per owner, detected and never credited to either room). Receipts keep their captured book root generation as before.

Tests: the reviewer's interleaving (64 idle roots, resolve root 0, competing resolve of root 64 abandoned, open root 0, commit 10 → root 0 ingress 10, retained 0; the abandoned handle charges retained only). 64 held setups at the cap with 1 000 further resolves (no growth, no eviction, a 65th open refused without an entry). 200-room churn through freed slots (book replacement, `rooms_collapsed > 0`) leaves held rooms charged. 1 000 reconnects of one room leave no entry. Same-owner late callbacks: a retired room's handle goes to retained while the sibling is live; a receipt reserved while live keeps its room; reopening routes the handle back. Forced tag collision (test-only mask) → retained, unique again after one room closes.

R2 (`mjolnir-rurh.4.2`). `MJOLNIR_RELAY_MAX_PULLS` for `owner_book` is `1..=u32::MAX` (`admission::MAX_PULLS`) in `Limits::owner_book_from` and in `Quota.parse_owner_book`. 4294967295 parses and `Enforcer::start` succeeds; 4294967296 and u64::MAX are refused by both. `mint_iroh` still accepts 4294967296 (it does not read the pull cap), and default off is unchanged.

`release_tail` is unchanged (accepted probes; not redesigned).

Evidence. Elixir `mix test test/mjolnir/relay/` 57 passed. Framework slot claimed `2026-12-01T20:06:34Z`, released `20:13:41Z`. Same staging, carry `414417c3`, lock `449efdac…`, rust 1.98.1, shared target. The runner now logs a SHA-256 manifest of every relay `src`/`tests` file before each build. Current manifest `124aa7109151f56fa0111ac37bfc0b01023571ffe08bfd1396a2f9b4624d6945` equals the local tree.

- `r1r2-lib` `cargo test --lib` STATUS=0: 92 passed (old 89, one serial test replaced, four R1 tests; R2 boundary in the admission test).
- `r1r2-live` (--no-fail-fast): owner_book_enforce 5/5, owner_book_closed 1, mixed_admission 1, webtransport 2, iroh_expiry 1 passed; iroh_session_cap failed once (STATUS=101 recorded).
- iroh_session_cap is intermittent on unchanged code. Current tree: 4 of 7 isolated runs passed (r1r2-cap1..7). The a13543dc tree in the same dir and target (manifest `919e4c81…`): 5 of 7 passed (base-a135-cap1..7). The test dials through the public n0 preset, not loopback with relays disabled. Filed as its own bug; not counted as a pass.

## Setup-owned observer account (review 172ad773 R1)

Design and boundary diagram: [`setup-account.md`](setup-account.md), committed before the code as `26cc6b37`. The hash/tag handle of `172ad773` is gone.

**Runtime.** The hold owns its session's observer account:
- `SetupHold::account` is a new provided method.
- `connection::start` rebuilds stats from it right after `admit_root`, before SETUP OK.
- `account_of` is the verified-owner gate only. Its value has epoch 0 and names no context.

**Product.**
- Account layout is `book account << 51 | slot << 45 | epoch`.
- Each owner has at most `max_sessions` context slots. `open` claims one and stores the book's own `RootOpen` (full root slot generation, or collapsed); the hold's drop clears it.
- A reserve charges that `RootOpen` only while the slot is live at that epoch; otherwise it charges owner + retained.
- Epochs never wrap: an exhausted slot is retired for good.
- Iroh now opens the hold first and builds stats from its account.

**Carry successor.** Not declared unchanged. The accepted `runtime.patch` (`0c1ed479…`, tree `414417c3`) stays the byte-identical base. The successor delta `runtime-setup-account.patch` (SHA-256 `2551387c…`, +36 lines in `moq-relay` `setup_hold`/`observe`/`connection`, no `moq-net` change) gives tree `205fc771098e7e2a73aac400d9466a9f7c6adf61`. `moq-carry.sh` checks the accepted tree, then the delta hash and the successor tree. NOTICE, `Cargo.toml`, `NOTICE-moq.md`, and `artifact.md` cite both.

**Tests.** Kept, rewritten to use hold accounts:
- the a4df047f interleaving
- held setups at the cap with 1 000 gate lookups, a refused 65th open claiming nothing, 200-room churn, 1 000 reconnects within 64 slots
- same-owner late callbacks

New:
- the three ecd6e4ab probes: a closed room's account while the next room holds its slot; a closed sibling's account while the survivor is live; a stale account after slot replacement and reopen
- same-root reopen without replacement
- epoch exhaustion retiring slots and failing closed

The forced-collision test is removed: no hash, nothing to collide.

**Framework.** Slot `2026-12-01T20:26:15Z`–`20:31:12Z`; rust 1.98.1, shared target, lock `449efdac…`.
- `carry-discover` ran a bare `cargo` (wrong step name); not a materialization.
- First `carry` run reached `414417c3` then the successor `205fc771`, refused against the placeholder (STATUS=1).
- Pinned: fresh run STATUS=0, cached checkout STATUS=0 (`MOQ_CARRY_TREE=205fc771…`).
- Source manifest `dcdcd8743e618510ce829a4b784bc4be875fae4697ed8e63050e5959c247e5d0` equals local.
- `sa-lib`: lib 95 passed.
- `sa-full` (`--no-fail-fast`) STATUS=0: lib 95, edge_tls 1, iroh_expiry 1, iroh_session_cap 1 (the .4.3 flake passed this run), locator_lifecycle 1, mixed_admission 1, owner_book_closed 1, owner_book_enforce 5, roster_bounds 3, roster_http 3, webtransport 2.
- `known_n_on_webtransport_and_iroh` asserts WebTransport bytes on the root with retained at zero, which needs the runtime rebuild of stats from the hold's account.
- Pinned 1.95.0 `check --all-targets` STATUS=0 on carry `205fc771`.

## Export stage (activated by review 51fa5b66)

Implements parent `design.md` "Export" and spec "Export is a bounded snapshot" / "Whole export snapshots are bounded and identifiable" for the relay's owner book, in `native/mjolnir_relay/src/export.rs`. Phase `owner_book` only: default off, no operator enable. Not the fixture Book. The accepted core and enforcement are reused: one additive read-only `OwnerBook::copy_rows` and `Enforcer::{book, start_with_generation}`.

**Destination.** The design gives no external sink, so the existing one is used: the relay's stdout, which `systemd/mjolnir-relay.service` sends to the journal (`StandardOutput=journal`, `SyslogIdentifier=mjolnir-relay`). Each batch is one line prefixed `owner_book_export `, written directly to stdout, not through `tracing`, so a log filter cannot drop it and no backend queue holds copies. The design caps a batch at 4 MiB. The implementation uses 32 KiB because journald's default `LineMax` (48 KiB) would split larger lines across entries. A worst-case escaped 4096-byte root (about 25 KiB) still fits one batch. Log acceptance is not delivery.

**Construction.**
- The book is copied under its mutex; the mutex is dropped; then the copy is encoded on a blocking thread. Owner, room, and retained totals come from one instant.
- One 16 MiB budget counts copy plus encoded JSON. The owner section is reserved first at 1 KiB per possible owner (4 MiB for 4096, checked at maximum field width). Room detail is admitted per root at a worst-case cost (copy + 6× escape + fields).
- Rooms past the budget are never copied; the completion marker counts them in `rooms_omitted` / `room_bytes_omitted`.
- Room detail covers occupied slots, inactive included, with slot generation, sessions, and per-direction settled/released/parked.
- The owner summary carries reserved, settled, released, live (and receipt count), parked (and count), residues, `rooms_collapsed`, retained per direction, sessions, and rooms.
- The marker carries `owner_table_full`, process live/parked aggregates, and `export_failures`.
- No token, query, or payload is in a snapshot.

**Identity.**
- Every line has `format`, `units`, `process_generation`, `snapshot_id`, `batch_index`, and `total_batches`; the last line is the `complete` marker.
- `snapshot_id` starts at 1 and is checked. At `u64::MAX` the next build fails closed and counts a failure.
- `process_generation` comes from `next_process_generation(state_dir)`: max(last + 1, wall-clock ms), recorded atomically. A bad or `u64::MAX` record falls back to the clock. Only phase `owner_book` reads or writes it.

**Runtime.**
- `Exporter`: one constructing (the periodic task builds sequentially), at most two completed pending, one transmitting.
- A third completed snapshot drops the oldest pending one: one failure.
- Each batch write runs on a blocking thread under a 2 s timeout. An error or timeout drops the rest of that snapshot: one failure.
- A write that never returns is kept as the single stuck handle, and no later snapshot starts writing until it returns.
- Construction or encode failure: one failure. Book counters, debt, and live receipts are never changed.
- Cadence 60 s. On orderly shutdown (after `relay.run()` returns), pending snapshots then one final snapshot are sent within 5 s total; anything unsent counts and the exit is not held.
- `Assembler` is the consumer-side reference. It accepts one `(generation, id, total)`, every batch once, a final marker, and marker counts matching the items. It rejects mixed, duplicate, out-of-range, missing, unmarked, tampered, and oversized sequences, never merging them. Memory is bounded by 16 MiB.

**Tests.** 10 in `export.rs`, plus the live known-N test reading its totals back from an assembled snapshot:
- owner summary at maximum width ≤ its reserve
- 4096 owners × 64 roots of control characters
- escaped and UTF-8 roots, including a 4096-byte all-control root, round-trip exactly with generation
- owner = rooms + retained, a live reservation reported, export changes nothing and the live receipt still settles
- assembler rejections
- restart generation and bad records
- failing and slow writers, including a stuck write blocking the next snapshot
- backpressure keeps the two newest and counts three drops
- snapshot id exhaustion
- periodic plus final exports complete, and a hung final returns at its deadline

Saturation run: 284 lines, encoded 8 967 514 B, accounted 11 450 290 B, 6 063 rooms included and 256 081 omitted, built in about 200 ms.

**Framework.** Slot `2026-12-01T20:45:42Z`–`20:50:41Z`, carry `205fc771` (cached, STATUS=0), lock `449efdac…`, rust 1.98.1 shared target.
- `ex-lib`, manifest `f7c61320…`: 105 passed.
- `ex-full`, manifest `5dfb1c46…` (equal to local), `--no-fail-fast`, STATUS=0: lib 105, edge_tls 1, iroh_expiry 1, iroh_session_cap 1, locator_lifecycle 1, mixed_admission 1, owner_book_closed 1, owner_book_enforce 5, roster_bounds 3, roster_http 3, webtransport 2.
- Pinned 1.95.0 `check --all-targets` STATUS=0.

**Limitations.**
- The mint's own snapshot (spec: "the relay and the mint SHALL each attempt") is not in this stage.
- The unit's `TimeoutStopSec=45` already sits below drain (30 s) plus the relay drain timeout; the 5 s final export adds to that existing margin, and a systemd kill past it loses the final snapshot, as the design allows.
- Stdout is shared with `tracing` output at line granularity.

## Export send-back repair (review 2e3b44de of 28bd2d0d: R1–R5)

**R1, real heap (`.4.4`).**
- `copy_rows` makes a counting pass, then fills exact-capacity owner and room vectors plus one root arena (`try_reserve_exact`). Room detail is the longest admitted prefix.
- Encoding builds no `serde_json::Value`:
  - pass 1 measures every row and plans batches (plan capacity `MAX_BATCHES`)
  - pass 2 measures the whole output exactly
  - the buffer is allocated once at that length
  - pass 3 writes into it through a writer that refuses growth, and capacity is checked unchanged
- Peak = copy capacities + encoded length + plan + offsets + a 64 KiB scratch reserve, checked against 16 MiB before the buffer is allocated. The copy is freed before return; a completed snapshot is one buffer plus offsets.
- Measured with a counting global allocator (`tests/export_alloc.rs`, its own binary) at 4096 owners × 64 control-character roots:

  | Roots | Live peak | Kept | Accounted | Leaked |
  |---|---|---|---|---|
  | 200-byte | 11 481 342 | 9 065 734 | 11 546 878 | 0 |
  | 4096-byte | 14 089 065 | 11 647 089 | 14 154 601 | 0 |

  The budget is 16 777 216.

**R2, output ownership (`.4.5`).**
- One OS thread (`owner-book-export`, not a tokio blocking task) owns the sink for the exporter's life. Handoff is a one-slot channel behind an async turn lock, so there is never a second writer.
- A timed-out line leaves the writer busy. Later lines wait for idle within their own bound, and the sender does not dequeue while the writer is busy, so backpressure keeps pending at two.
- Production writes raw fd 1 with `write(2)` under `LOG_LOCK`, which the relay's `tracing` writer (`LogWriter`) also takes, so export and log lines never interleave. A write error, partial or not, marks the output broken.
- A `Snapshot` armed at build counts once on drop unless fully written. That covers backpressure, failure, timeout, cancellation, an aborted build, and shutdown.
- `Exporter::shutdown(deadline)` closes the pipeline (late enqueues are dropped and counted), cancels and joins the tasks (aborting at the deadline), sends pending plus one final snapshot, and closes the channel. `main` logs nothing after it.
- Evidence:
  - real OS pipe nobody reads: the first snapshot fails at its bound, the second fails without a second writer (221 ms total), draining completes the blocked line whole, and runtime drop takes < 500 ms
  - four log threads with 6 KB lines plus five snapshots through one real pipe: every line whole
  - child process (`tests/export_exit.rs`) with stdout as an unread pipe: shutdown returned, runtime dropped in 67 ms, the process exited
  - shutdown with builds and writes in flight: issued = sent + failures (10 = 6 + 4; 7 = 0 + 7)

**R3, generation (`.4.6`).**
- `next_process_generation` takes an exclusive `flock`.
- The record must be a regular file, not a symlink, owned by the effective user, and not group- or other-writable. Anything else is refused.
- Strict digits; corrupt or exhausted is refused. The first record starts from wall-clock ms; there is no fallback after that.
- Write: temp file `O_EXCL|O_NOFOLLOW` 0600, fsync, rename, directory fsync, and only then return.
- On any error `main` keeps enforcement and does not start export. Default off never touches the file.
- Tests:
  - in process: sequential; corrupt, empty, signed, whitespace, and overlong values refused and unchanged; `u64::MAX-1` and `u64::MAX` exhausted; the reviewer's directory-at-temp-path refused twice with the record unchanged and then recovering to +1; a symlink refused; 0660 refused; a read-only dir refused; 32 concurrent threads give 7..38 with no repeats
  - across processes: 16 concurrent processes give 16 consecutive values; a process that aborts after taking one does not let the next repeat it

**R4/R5, assembler (`.4.7`, `.4.8`).**
- Typed `BatchIn`, `OwnerRow`, `RoomRow`, and `Complete`, all `deny_unknown_fields`: unknown, duplicate, missing, and mistyped fields are refused.
- `format` must be 1 and `units` must be "bytes". Batches must be in order.
- A non-final batch needs both arrays, at least one row, and no owner rows after room rows. The final batch carries only `complete`.
- Owner ids must be canonical; roots non-empty and ≤ 4096 bytes.
- Lines over 32 KiB are refused before parsing. Decoded rows are reserved exactly and capped at 16 MiB.
- The reviewer's 2 MB million-entry line is refused with nothing retained. A maximal snapshot retains 2 582 699 bytes.
- No cryptographic integrity is claimed.

Unchanged: the accepted book, enforcement, `release_tail`, and the R2 pull bound. There is no mint snapshot yet.

**Framework.** Slot `2026-12-01T21:12:15Z`–`21:20:59Z`, carry `205fc771`, lock `449efdac…`, rust 1.98.1 shared target.
- `x2-focus`, manifest `94238fa0…`: lib 110, export_alloc 1, export_exit 2.
- `x2-full`, same manifest: STATUS=101. Only export_alloc failed: libtest's output capture allocated between baseline and leak check (160 B). The test now reads before printing.
- `x3-alloc` with and without capture: passed.
- `x3-full`, manifest `1ae66fcd…` (equal to local), STATUS=0: lib 110, edge_tls 1, export_alloc 1, export_exit 2, iroh_expiry 1, iroh_session_cap 1, locator_lifecycle 1, mixed_admission 1, owner_book_closed 1, owner_book_enforce 5, roster_bounds 3, roster_http 3, webtransport 2.
- Lib export tests repeated three more times, 15/15 each. The `export` name filter excluded the `export_exit` binary from those repeats, so it ran twice in total.
- Pinned 1.95.0 `check --all-targets` STATUS=0.

## Export send-back repair 2 (review abc9f89d of 5d82195d: R2, R4)

Design first: [`export-output.md`](export-output.md) (`77b95130`), with the options for R2 and the chosen policy. R1, R3, and R5 are unchanged from `5d82195d`, as accepted.

**R2 (`.4.5`).** `LOG_LOCK` is gone. `LineOut` owns stdout on one OS thread (`relay-out`) for ordinary logs and export batches alike, and writes whole lines one at a time.
- The `tracing` writer (`LogWriter`) formats each event into its own buffer (≤ 16 KiB, cut and newline-terminated if longer) and offers it without blocking.
- The log queue is at most 1 MiB and 4096 entries. When full, or when the output is broken, a line is dropped and counted, and the writer reports `mjolnir-relay: N log lines dropped (log queue full)` before its next log line.
- Export keeps one line queued or in a write and waits async with no lock.
- `iroh endpoint: <id>` keeps its exact text, now through the writer.
- `main` flushes queued lines within 2 s before returning. The locator warning after export shutdown can no longer block.

Evidence:

| Test | Result |
|---|---|
| `blocked_export_never_stalls_logging_or_async_workers` (one-worker runtime, real unread pipe) | 55 heartbeats; slowest of 12 000 `tracing` events 88 µs; 7 905 dropped and reported in-band; second export failed in 100 ms; shutdown 126 ms; a `warn!` after shutdown returned; exactly one writer thread spawned; drained output only whole log, export, and note lines |
| Child process (stdout an unread pipe) | 114 heartbeats; 6 000 logs, slowest 57 µs; post-shutdown `warn!` 81 µs; flush gave up at its 300 ms bound; runtime drop 0.2 ms; exit about 1.1 s |
| No-interleave | logs + dropped = 200; in-band note count = dropped |

**R4 (`.4.7`).**
- A line is parsed only while `retained + PARSE_HEADROOM (256 KiB) ≤ 16 MiB`.
- Parsed row vectors are retained as they are, in outer vectors reserved exactly from `total_batches`, so accepting a batch never reallocates retained rows.
- `Assembled` exposes `owners()` and `rooms()` iterators and counts.

Counting allocator (`tests/export_alloc.rs`):

| Case | Peak |
|---|---|
| One line ≤ 32 KiB: minimal rooms | 49 589 |
| minimal owners | 25 336 |
| u64::MAX-wide owners | 12 860 |
| escaped roots | 7 253 |
| 4096-byte roots | 29 541 |
| multibyte roots | 28 869 |
| error at the end | 49 533 |
| Review's sequence (seven 4096-byte roots, total 1001): refused before batch 561 at 16 523 848 retained | 16 523 853 live, leaked 0 |
| Accepted maximal real snapshot | 2 757 344 |

The headroom is 262 144; the budget is 16 777 216.

**Framework.** Slot `2026-12-01T21:35:34Z`–`21:47:45Z`, carry `205fc771`, lock `449efdac…`, rust 1.98.1 shared target, manifest `0a17e4d7…` (equal to local).
- `y1-focus`: lib 111, export_alloc 2, export_exit 2, STATUS=0.
- `y1-full` (`--no-fail-fast`) STATUS=101: only `iroh_session_cap` failed (`.4.3`, public n0 path, a `mint_iroh` test with no exporter). Every other binary passed: lib 111, edge_tls 1, export_alloc 2, export_exit 2, iroh_expiry 1, locator_lifecycle 1, mixed_admission 1, owner_book_closed 1, owner_book_enforce 5, roster_bounds 3, roster_http 3, webtransport 2.
- `y1-cap1`/`y1-cap2`: iroh_session_cap passed twice (119 s and 9 s).
- Pinned 1.95.0 `check --all-targets` STATUS=0.

## Export send-back repair 3 (review 6be7255b of c3917748: R2, R4)

Policy and mechanism: [`export-output.md`](export-output.md) "Repair 3". R1, R3, and R5 are unchanged, as are the accepted heartbeat, flush, and permanent-failure behaviour.

Counting-allocator and pipe evidence:

| Case | Result |
|---|---|
| 8 MiB `info!`, 8 MiB `?` field, 1 MiB span field recorded 8× (real subscriber) | 103 172 bytes peak (review probe: 16 793 568); every line ≤ 16 KiB, cut lines exactly 16 KiB |
| All 13 malformed lines (sequence-form rows then a DEL wrong-type value at 257/513/600/1025 rows, DEL/NEL/RLO/ASCII unknown keys and wrong numbers, canonical rows then a bad account) | 0 bytes allocated, `Schema` |
| Accepted worst-shape lines | peak = kept exactly (32 688, 22 200, 6 544, 28 768) |
| Near the cap: 571 legal batches, then the review's 513-row DEL line | peak 16 762 732 ≤ 16 777 216; the malformed line added 0 bytes; leaked 0 |
| Cancel before enqueue (4096 slots full of logs, export cancelled while waiting) | slot freed; after the drain a new export is written and the cancelled line never is; one writer |
| Cancel in flight | writer keeps ownership; a newer request is `Late`, then written after the old line; order `in flight`, `newer` |
| Loss accounting | 5 accepted = 1 written + 4 lost after accept; bytes back to 0; a refused line after the break reserves nothing; saturates at `u64::MAX`; capacity, not length, is reserved |

Framework slots `2026-12-01T22:03:55Z`–`22:09:49Z` and `22:10:11Z`–`22:14:20Z`, carry `205fc771`, lock `449efdac…`.

- `z1-focus`, manifest `bd2979b0…`: lib 114, export_alloc 3, export_exit 2.
- `z1-full`: STATUS=0, every binary including iroh_session_cap.
- `z1-rep1..3` (`--test-threads=2`): STATUS=101. The heartbeat test's writer count was a process-global counter, and a concurrent test's own writer was counted (left 2, right 1). The counter is now thread-local; product code is unchanged.
- `z2-rep` at 2, 2, 4, 4, and 1 threads, manifest `37e83b6c…`: 19/19 each.
- `z2-full`, same manifest (equal to local): STATUS=101, only iroh_session_cap (`.4.3`, not an export test). Lib 114, export_alloc 3, export_exit 2, and every other binary passed.
- Pinned 1.95.0 `check --all-targets` STATUS=0 on `37e83b6c…`.
