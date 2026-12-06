# .9.10 send-back R1/R2 (review f1998b83) — fix and proof, 2026-12-06

This is the **fix and proof** commit only. The instrumented I2 attempt and its results are in a
separate, later commit (`../diag/`). The diagnostic *capture* source is in this commit: `progress.rs`,
`diag.mjs`, `diag-smoke.mjs`, and the progress hooks in `read_and_play_with`. It shares functions with
the R1 fix, so it cannot be split out cleanly.

## R1 — ownership of every required task (fixture only; product and C1 unchanged)

`complete/scope.rs` (new, included from `native.rs`) is the ownership model.

- **Owner and handle.** `TaskScope` is the only strong owner. Tasks hold a `ScopeHandle`, which
  is a `Weak`, so a descendant can never keep its owner alive (test `handles_never_keep_the_owner_alive`).
- **Nesting.** `child()` registers a child with its parent. `close(bound)` marks the whole tree closed,
  aborts it, and joins all of it within one bound. Errors and panics anywhere are failures;
  cancellation is not.
- **Drop guard.** An owner dropped without `close` (a setup panic after creation, a future dropped at a
  timeout) closes itself in `Drop`: abort plus a bounded join through `block_in_place` on a multi-thread
  runtime. It records `owner dropped without close` and hands every failure to `on_unclosed_drop`.

**Reader** (`native.rs`). The catalog, decrypt, per-track and per-group tasks spawn **only** through the
caller's handle (no `tokio::spawn` is left in the file).
- The catalog answer comes over a oneshot. A catalog error stays result data (`codecError`).
- Required failures end the task with `Err` and are recorded in progress: manifest subscribe, group or
  parse; track info, mirror or subscribe; group receive.
- Per-group frame errors are tolerated and recorded, as before.
- `read_and_play` owns and closes its own scope, and fails on any task failure.

**`complete_cross`.**
- The read runs in `reader.child()`. That child is closed (bounded abort and join) right after the
  read returns **or** its 60 s timeout drops it. Its failures go into `readerTaskFailures` and fail
  the reader task, so they reach `readerFailures` and the test.
- Drop guards on the publisher and reader owners write a final `ok:false` `publisher.json` if anything
  panics after the publisher exists.

**`complete_native.rs`** called `publish_native` with 3 arguments after 29b50bab added `fault`. That
target did not compile (only `complete_cross` was built in 9.10). This commit fixes the caller
(`None`) and builds both targets.

## R2 — no early success receipt

- **`drive.mjs` (i2native)** prints only `DRIVER_OBSERVATION` (`provisional:true`, `finalSuccess`
  not claimed) and writes `driver-observation.json` with the exact publication path and epoch.
- **`i2-cross.sh`** takes cross's real exit status (`stop_owned_rc`, still bounded), then
  `final-result.mjs` prints the **only** `RESULT` (`mode:"i2native-final"`).
- **`events.mjs` `finalI2Result`.** Final ok requires all of:
  - cross exit 0;
  - this run's **final**, clean `publisher.json`, with empty `readerFailures`;
  - an observation that is this run's, provisional, ok, with no error and no key leak;
  - a native result bound to run, path and epoch, with ≥10 decoded frames, an authenticated codec,
    and no reader task failures.

  No existing predicate was weakened.
- **No deadlock.** The driver ends on its own bound, `stop` is then touched, and cross is bounded at 60 s.

## Proof

| Gate | Result |
|---|---|
| Build `--test complete_cross --test complete_native --no-run` (`build-diag.log`) | attempt 1 refused (`TaskScope` not `Sync` across an await; `build-diag.attempt1-not-send.log`). Fixed (callback behind a `Mutex`). rc=0, 9 s. `complete_cross` `2aecfac6…`, `complete_native` `1d41ec34…` (`bin-diag/SHA256`) |
| `native::` standalone (`tests-diag.log`) | **17/17**: 4 codec (catalog settle now through the owned scope), 7 publisher, 1 progress, and 5 new scope tests: nested grandchild fault reaches root with nothing left; outer timeout then close cancels and joins descendants and keeps their fault; setup panic after creation closes, joins and records the fault plus `owner dropped without close`; handles never keep the owner alive; bounded close refuses later spawns |
| Real cross controls on the new binary (`ctl-diag.log`) | injected panic: rc 101, `ok:false` (early and final). Clean: rc 0, `ok:true`, `readerFailures:[]` |
| `runner.test.sh` (real runner and driver, mocked boundaries; `runner-test-local.log`) | **19/19**, including a late fault after a valid native result (exit 101, and file-only), a late reader failure, no final file, an early-only file, and **exactly one RESULT, printed after the cross exit**. In the late-fault run the provisional observation was ok and the final RESULT is `ok:false` |
| `events.test.mjs` | 11/11 (`finalI2Result` late-fault and predicate tests) |
| `scripts/test.sh` (Mac), `lifecycle.test.py` | pass (126/195/7, tsc 0); 4/4 |

I2 attempt 5 remains **FAILED** (`../README.md` §5). Its logs are unchanged.
