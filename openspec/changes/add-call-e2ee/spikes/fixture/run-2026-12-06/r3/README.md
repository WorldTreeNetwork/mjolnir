# .9.10 send-back R1 (re-review f62f189a): cancellation during close — repair and proof, 2026-12-06

Fixture only. Product `bridge.ts`, `reader-policy.ts`, `owned-reader.ts` and C1 are unchanged. The
manifest `Reuse` fix, R2 (final-only aggregate RESULT) and the C5 rows are frozen and untouched. No
browser run, and the I2 avc1 record (15f4a0e9) is not re-run. Only `complete/scope.rs` changed.

## Finding (from the review)
`close()` marked a scope `closed` and moved its `JoinSet`s into the close future's locals. If that
future was cancelled (the parent's close aborting the reader task while the reader was inside
`read_scope.close`), the sets were dropped (abort, no join). The child's `Drop` returned early
because `closed` was true, the parent's close saw empty sets, and `live_tasks()` read 0 while
descendants could still be executing and unconsumed errors were lost.

## Repair (`complete/scope.rs`)
- **JoinSets never leave the shared state.** A drain reaps in place (`try_join_next` under a short
  lock). Nothing is ever moved into a future, so cancelling a close loses no task and no outcome.
  The next closer finds everything still owned: the parent's close, a concurrent close, or the
  owner's `Drop`.
- **`closed` ≠ `joined`.** `closed` means spawning stopped. `joined` means the subtree drained
  empty. `failures()` lists a closed-but-unjoined scope (`… closing, not joined`), so an unfinished
  drain never reads as clean. `live_tasks()` counts the shared sets, so it is complete during a
  close.
- **Several closers are safe.** Each closer only sweeps (close, abort, reap) in place; none awaits a
  `JoinSet` waker, which allows only one waiter. Repeating a close is idempotent.
- **`Drop` resumes an unfinished drain** (bounded, `block_in_place` on a multi-thread runtime). The
  outcome depends on how the owner got there:
  - **never closed** (a setup panic, a future dropped at a timeout): `owner dropped without close`
    is a failure, as before;
  - **closed** (by itself or an ancestor) **and the resumed drain joined:** nothing was lost, so it
    is *not* a failure. It is counted, visibly, as `drainsResumed` in `report()`;
  - **closed but the resumed drain could not join:** `INTERRUPTED … did not join` is a failure.

  The `on_unclosed_drop` callback runs **after** that drain, so the health it writes is complete.
- **Bound honesty.**
  - The deadline is wall-clock (`Instant`) and the drain re-checks after `yield_now`, not on a tokio
    timer. While testing, a worker blocked in a synchronous destructor stalled the runtime's timer
    (a main-thread 60 ms sleep fired after a 1.5 s destructor), so a timer-based bound would
    stretch in exactly the case it exists for.
  - Cancellation is still cooperative. A poll or destructor that blocks keeps running; the bound
    then reports `… did not stop within …` instead of claiming a join (tested).
  - Without a multi-thread runtime, `Drop` can only abort. The tasks then stay in the shared state
    for a parent's close.
- **No new cycles or reapers.** Handles stay `Weak`, with no detached or unbounded task. `child()`
  of an already-closed scope is born `joined` (empty, can never spawn).

## Tests (`native::scope::tests`, 10; 5 existing kept unchanged in intent)
| New test | Asserts |
|---|---|
| `parent_close_aborting_a_reader_mid_child_close_still_joins_and_keeps_outcomes` | **The cross shape** (setup and checks below) |
| `a_drain_that_cannot_finish_in_the_bound_is_an_explicit_failure` | The same overlap with a 1.5 s destructor and a 300 ms bound: close returns within the bound with `did not stop within`, `joined()` false. Then, still in the runtime, the destructor does finish |
| `concurrent_closes_are_idempotent` | Parent and child close at once, then a third: the same failures, each recorded once, all joined |
| `failure_callback_runs_after_the_resumed_drain_with_complete_health` | A close cancelled mid-drain (polled, then dropped) loses nothing: `live_tasks` is 1, and `closing, not joined` is listed. `Drop` resumes it; the callback sees live 0 and exactly the real fault |
| `an_interrupted_drain_that_cannot_join_in_drop_is_an_explicit_failure` | With the drop bound at 100 ms and an 800 ms destructor: an `INTERRUPTED` failure is delivered to the callback after the bounded drain |

**The cross-shape test in detail:**
- **Setup.** The reader task owns the child scope and is inside `child.close()`. One descendant
  destructor and one descendant poll are still executing, and an `Err` has been produced. Then the
  parent's close aborts the reader task.
- **Checked before that close returns:**
  - both sentinels are destroyed (live goes from 2 to 0);
  - the reader really was aborted mid-close;
  - failures are exactly `["group 10: frame: auth failed"]`;
  - `drainsResumed` is 1;
  - the close returned within its bound;
  - `live_tasks` is 0 and the tree is joined.

Test coordination uses explicit flags, not timers. The descendants are spawned from the test thread:
a blocking poll in the reader worker's non-stealable LIFO slot starves the reader. That is a tokio
scheduling fact, not something under test.

## Proof
| Gate | Result |
|---|---|
| Mutation check (`mutation-1dd7e54e-local.log`, `mutation-shim.rs`; macOS, tokio 1.54.1) | The repaired tests run against the **1dd7e54e** `scope.rs` implementation, with a shim that adds only missing names. **4 of 10 fail.** The cross-shape test fails with `left: 2, right: 0`: two descendants were still executing after the parent's close returned. This is the review's finding, now reproduced by a test (the review was source-level) |
| Local repeat (`local-repeat.log`) | Repaired `scope.rs` `d14cdca6…`: 60/60 runs of all 10 |
| Framework build (`build-r3.log`) | rc 0 (07:25:18Z → 07:25:34Z). Binaries `bin-r3/SHA256`: `complete_cross` `1efc2091…`, `complete_native` `2bcce299…` |
| `native::` (`tests-r3.log`) | **22/22**: 4 codec, 7 publisher, 1 progress, 10 scope |
| Scope repeat on the host (`tests-r3-repeat.log`) | 20/20 |
| Real cross controls (`ctl-r3.log`) | injected panic: rc 101, `ok:false` early and final, `readerFailures:[]`. Clean: rc 0, `ok:true`, `readerFailures:[]` |
| JS gates (`js-gates-local.log`, no JS changed) | `events.test.mjs` 11/11, `runner.test.sh` 19/19 |

**Attempt 1 is kept** (`*.attempt1.log`, `bin-r3.attempt1/`, `pre-r3/consumed.attempt1.sha256`;
`scope.rs` `488bd757…`).
- **What passed:** native 21/21 and the scope repeat 20/20.
- **What failed:** the **clean control, rc 101**, with `readerFailures:["owner dropped while its close
  was still draining"]`.
- **Why:** with no browser, the reader task is still waiting for an announce at stop. The parent's
  close then marks the child closed and aborts the reader. The child's drop resumed and **joined**
  the drain, but attempt 1 still called that a failure.
- **What changed:** that case is now `drainsResumed`. A drain that cannot join is still a failure.
- **Order:** this was found on the host first, then tested and repeated locally before the second
  build. Both builds ran under the same slot.

## Provenance (corrected)
- **`../r1r2/pre-diag/synced.sha256` is kept as it was.** It records `scope.rs` `9879223b…`, the
  version **before** the callback-`Mutex` fix. Only 13 of its 14 entries match 1dd7e54e, so the
  claim that every hash matched was wrong (`../diag/README.md` is corrected).
- **The `scope.rs` actually consumed by build `2aecfac6`** (`bin-diag`) was `61383fa5…`. Evidence:
  - The session log shows the host's own `sha256sum` printing `61383fa5…` at 06:49:56Z, right after
    the fix was synced and before the build started at 06:51:51Z. That is a session-log receipt, not
    a committed file.
  - `pre-r3/replaced.sha256` is the host's `scope.rs` at the start of this job (07:19:22Z):
    `61383fa5…`.
- **This repair recorded the consumed hashes on the host BEFORE each build:**
  - `pre-r3/consumed.attempt1.sha256` at 07:19:22Z;
  - `pre-r3/consumed.sha256` at 07:25:18Z.

  They cover `scope.rs`, `native.rs`, `progress.rs`, `common.rs`, `complete_cross.rs`,
  `complete_native.rs`, `Cargo.toml` and `Cargo.lock`. Each one equals the commit.

## Slot
Claimed 07:19:22Z after a live free check (no cargo, rustc, browser, runner or vite; load 0.11;
82 GB free). Released 07:26:45Z with no owned processes. It covered one job (two builds, tests,
controls), and no browser was used.

## Not claimed
Full C2 acceptance; closure of .9.10; I2 beyond the separate 15f4a0e9 record; the native hop's
`tls.insecure`. Cancellation remains cooperative, as stated above.
