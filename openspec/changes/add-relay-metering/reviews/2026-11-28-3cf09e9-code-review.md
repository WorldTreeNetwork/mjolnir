# Independent narrow code re-review

**ACCEPT exact `3cf09e91171880528a06fd3836a34c7b67bd509c` for partial `mint_iroh` only. No blocking findings in this re-review.** Both P1 findings from `ca066923` reviewing `407d810` are repaired. `mjolnir-rurh.4` remains open. This does not accept WebTransport admission, payload/pull metering, snapshots/export, deployment, closure or fold.

Read AGENTS, OpenSpec instructions, bd prime and .4 history, prior code review, accepted contract, current quota/mint/application wiring, admission/installed Iroh handler/main, and focused tests. In-scope product files matched the exact hash. No child agents, product edits, remote builds, Framework load or deployment. Other lanes' dirty files preserved.

## Findings resolved

- **Clock:** `last: nil` accepts the first real negative BEAM monotonic sample. Subsequent gate/settle/DOWN stamps serialize and never decrease. Fresh independent server probe observed first stamp `-576460751176` within its surrounding real-clock samples, exhausted the attempt bucket, traversed off/invalid configuration, waited 650 ms and successfully checked out again. This is a positive regression check, not the old assertion that the clock remains zero. Fractional numerators, row timestamp nondecrease, current-policy settlement, capacity clamps, once-only tickets and caller-death cleanup remain intact.
- **Owner bound:** installed `Limits::from_env` fails closed for missing, zero, 4097, noninteger, negative, empty and whitespace-padded MAX_OWNERS; 1 and 4096 work. Source-linked fresh probe sequentially filled each configured cap, dropped/drained guards, refused an unseen owner, and re-admitted a retained owner. Open/protected roots share one owner/session budget. No eviction or release-time row reset occurs. Main installs these startup limits on IrohSessions.
- **Clock seam:** `clear_clock` clears injection and serialized stamp only; no production caller exists. It does not reset accounts or rebase existing row timestamps. Arbitrary test clock-domain switches therefore require fresh owners/server for refill assertions. It is not an operator recovery mechanism. Production off/invalid calls do not invoke it or reset quota state.
- **Pending lifecycle:** reran the real-library harness: actual TokenPolicy authorizes, its first return is held, peer shuts down, authorization resumes into setup/handshake failure, and the same owner connects under a one-session cap. Source reserves the guard before scope setup/handshake.ok and cancels on failure/timeout; drop is the fallback. Successful admission transfers that guard into run. Expiry/shutdown abort plus bounded driver close and drain/drop remain coherent; no quota lock spans await.

## Fresh validation

- `TMPDIR=/tmp mix test test/mjolnir/relay/{quota_test,quota_repair_test,mint_test}.exs`: **30 passed**, seed 540248.
- `MIX_ENV=test TMPDIR=/tmp mix run --no-start openspec/changes/add-relay-metering/reviews/2026-11-28-3cf09e9-mint-probes.exs`: **5 passed**, seed 791905. Includes real signing/failure cleanup, concurrency and the positive real-clock regression. Log `/tmp/mj-3cf-mint.log`.
- `CARGO_BUILD_JOBS=1 cargo test --offline --manifest-path native/mjolnir_relay/Cargo.toml --lib admission::`: **5 passed**.
- Same manifest, `--test iroh_session_cap -- --nocapture`: **1 passed**, 9.23 s.
- Fresh `2026-11-28-3cf09e9-iroh-probes.rs`, standalone manifest `/tmp/mj-3cf-review/Cargo.toml`, reused `native/mjolnir_relay/target`, one build job, offline, `--test review -- --test-threads=1 --nocapture`: **7 passed**, 6.31 s, including the pending-peer case, new positive owner-bound regression and five source admission tests. Log `/tmp/mj-3cf-iroh.log`. Historical defect probes were left unchanged and were not run as positive evidence.

## Evidence still owed

The pending test covers a peer closed while authorization is held, then setup failure and same-owner recovery. It does not independently instrument the private pending count or force cancellation at every point inside handshake.ok. Unit tests and source inspection cover expiry/drain release; controlled live expiry, router-shutdown and mid-handshake cancellation timing remain useful follow-up evidence, not claimed as executed here. Full .4 acceptance still requires the hook feasibility/carry decision, WebTransport/payload/pull integration and bounded snapshot fixture. Existing task gates remain unchanged; partial acceptance must not close the node.
