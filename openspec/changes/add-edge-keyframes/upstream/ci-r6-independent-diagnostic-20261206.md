# r6 independent source diagnostic — 2026-12-06

Diagnostic research for `mjolnir-rurh.12.1.1`, not an acceptance verdict. U1/U2 remain open. No product/test patch, build, container, full CI, serial test rerun, or heavy-slot claim was made. Parent owns implementation and subsequent fresh review. Existing Grok patch files and failure logs were not changed.

## Evidence and source provenance

Read AGENTS.md, full `bd prime`, OpenSpec instructions, r5/r6 receipts, r5 resource diagnosis, and `6e67e64c` with its probe scripts. The authoritative source for this note was copied read-only over SSH from Framework `/tmp/moq-nix-store/allshare-full-r6-src`, whose HEAD is `7bdae500f1eb97c392d0e56d9cc895c59fc0b6c5`. This is the staged r6 tree described by the receipt, not upstream main today. An older local `/tmp/moq-r4-src` has different APIs; its conclusions were superseded by this pinned read. No web API documentation substitutes for these sources.

Source SHA-256:

- `rs/moq-cli/src/publish.rs`: `23a85a573cbc6ec91147fe6e0519c4a54a8ef9ad78ed8bdc59a08e52b7b601da`
- `js/clock/src/host.ts`: `d952ecd458d99972d72e8a142a7eddfc428f534639a912bd8d505c4b3def3ba2`
- `js/clock/src/guard.test.ts`: `432d1e1618c4e521898c4140a69c0b8f7d1a9f4a9f0b1e2e16e632dc029228e6`

Local read-only snapshot: `/tmp/mjolnir-r6-diagnostic-source.tar`, extracted under `/tmp/mjolnir-r6-diagnostic-source`. Pinned upstream AGENTS was also read; `quest` was not available on the host PATH. No upstream write/build was attempted.

r5 failed the length assertion in 1.982s; r6 failed it in 0.629s with CHECK_JOBS=1. r6 nextest run is `0490b443-e33e-466e-92e6-adb0cb4442f3`, 1799 passed/1 failed before cancellation, not a completed inventory. The retained r6 binary SHA `a70d2bc8d912d83d86446a685a53dbca4037ca14518302f99e426157046293c5` passed alone in 0.49s with KIO_DENY_HOST_TIMERS=1 and both MOQ environment selectors unset. That is evidence of schedule sensitivity, not proof of a particular cause. r5's earlier binary is different.

References: [r5 result](ci-allshare-full-r5-20261206.md), [r5 resource probe](ci-r5-resource-20261206.md), [r6 result](ci-allshare-full-r6-20261206.md), [r6 cause probes](ci-r6-cause-20261206.md). Failure-log hashes remain respectively `174d869befe1d06301cdcb00e0dba9a1d8a0963d850581e201192c71259e5510` and `8ed307fe8ad4dd8768c777aa08138a1050cb60c32b5850d899c5e654997e019a` per those receipts; this read did not rehash the remote logs.

## Rust: what the failing assertion actually establishes

Pinned `publish.rs:1914` onward constructs one publication and one decoder. Its lead concatenates KYRION and a +4s unflagged copy; its second chunk is a +24s flagged copy. These are successive media segments in the same publication, not two publishers or a route-replacement experiment. The discontinuity must remain within that identity, with increasing group starts; creating a second publication would destroy the scenario.

After catalog discovery, `start` subscribes and receives the first group before decoding the jump. The requested range at lines 2064–2070 is `Start::Live { min: Some(30s), max: Some(30s) }`. `read` spawns a reader; the caller synchronously decodes the entire second chunk and calls `decoder.finish()`. Thus the task need not have read the first group's frames before the burst and finish become visible. The source explicitly intends the track to end while the relay still pulls older groups.

The separate `WAIT` is 10 seconds, including the recording task timeout. The 30 seconds is a live range/age budget, **not** a 30-second recording wall timeout. A subsecond failure excludes waiting out either of those full durations in that execution, but does not alone exclude presentation-time expiry or a narrower effective budget at a hop.

The failed line 2094 proves only `output.len() <= KYRION.len()`. Every *returned* group's frames passed `frames.expect` at line 2086; any returned group's frame error, which this revision catches as `Err(_)`, would fail there first. A whole group skipped before `recv_group` yields it is invisible to this check. The reader reached `Ok(None)` rather than its timeout or a track error. No length, starts, per-group frame count, payload hash, or EOF state was logged. Even an empty recording is not excluded by this assertion alone. Suffix identity, jump presence, increasing starts, marker placement, and late-join behavior occur afterward and did not run for lite-06. The later 10-second *age* test must not be conflated with the earlier recording.

### Lifecycle paths that deserve an instrumented discriminator

All paths below refer to the pinned snapshot:

- `moq-relay/src/test_support.rs:27`: drain_timeout ZERO, ephemeral loopback listeners, signals disabled. `relay.rs:861` selects serving errors or explicit drain, then closes cluster/server. ZERO bounds a drain once invoked; it does not start a drain on media EOF. The test never calls the shutdown trigger. Dropping the ordinary Tokio JoinHandle returned by spawn detaches the relay task; it is not an abort handle. Retain that handle in a probe and report its result/trigger state before attributing the truncation to shutdown. Do not “fix” this by increasing drain_timeout.
- `moq-mux/src/container/ts/passthrough.rs:394`: finish flushes the queued objects, calls `media.end_with(None)`, and returns a `Finished` holder. The catalog stays listed while this holder lives. `_decoder` is a named binding retained through the assertions and late read, as are `_publisher` and `_subscriber`; changing it to `_` or dropping session handles early would manufacture a different failure. At lines 666–715, the jump becomes an empty discontinuity marker and a later media group, with increasing starts. Capture emitted keys/timestamps to verify the exact source sequence rather than infer it from input bytes.
- `moq-net/src/lite/publisher.rs:6944`: TrackRun polls existing group machines, handles an opening waiting for transport credit, then chooses another group. Older lite wires are descending (`lite/subscribe.rs:34`, `decode_order`), so a newly available jump group can be sent before older pending groups. Admission/reranking and range accounting are part of delivery, not just throughput.
- `publisher.rs:5272`: `poll_recv_next` distinguishes a declared boundary from all groups finished. Lines 7163 onward send SUBSCRIBE_END before outstanding groups necessarily arrive; Finished waits for children/opening and unresolved upstream demand. `SubscribeServe::Drain` at 2415/2759 explicitly retains `_track` while child streams drain. The obvious “finish immediately drops all demand” bug is already guarded against in this source; a new claim must identify the path bypassing that protection.
- `publisher.rs:8304`: `poll_given_up` can stop a blocked stream on expiry or failed content; a clean group finish alone does not justify cancellation. `model/track.rs:3175` judges both arrival-clock age and media drift. At 2728 the effective bound includes publisher metadata/local cache ceiling; `GroupExpiry::is_expired` around 9815 also uses subscription/route budgets. Instrument the actual budget, timescale, reach, edge and verdict, not just the requested 30 seconds.
- `lite/subscriber.rs:15821`: SUBSCRIBE_END declares an exclusive boundary while lower group streams can still be in flight. Around 15985/16106, the tail waits for owed spans to be accounted for, or its grace, with active readers retained. `tail.rs:272` can settle immediately when active==0 and the completion predicate is true. `ledger.rs:19` has a 1s fallback grace; nonzero max delay is used instead by `grace`. The 0.629s run does not support a claim that a newly started 1s or 30s grace elapsed. A wrongly complete owed/covered set could settle without waiting at all; that remains a hypothesis.
- `model/track.rs:13450–13570`: arrival reads may skip stale groups and report EOF when nothing remains in range. The API expressly permits a clean EOF after skips. A recording of whole returned groups therefore cannot distinguish missing groups due to accounting, missing-head refusal, expiry, or premature end.

**Working hypothesis, not established cause:** the burst/jump/finish ordering lets the lite-06 path settle or exclude older groups before the recording observes them, through range placement/skip accounting or an effective expiry bound. A relay-wide shutdown is a separate lower-priority hypothesis requiring an actual trigger or serving error. Source contains safeguards against both premature producer-demand drop and FIN overtaking group arrival; their presence is counterevidence to simplistic lifecycle explanations, not proof that all schedules are correct.

### Minimal deterministic Rust probe proposal

Do not begin with another full CI or repeated serial CLI run. Extend the existing in-crate scripted transport fixtures (`lite/test_transport.rs`; `publisher.rs` RelayRun and `lite07_end_precedes_blocked_streams_and_reports_expiry`) to cover **lite-06**, preserving the 30s live range and one publication. Use explicit poll/credit gates and the existing simulated clock. A lite-07-only test cannot establish lite-06 FIN behavior.

1. Publish small identifiable pre-jump groups, an empty break marker, and post-jump groups spanning about 24s but less than 30s total drift. Record their source keys, exact payloads, timestamps and final exclusive boundary. Receive the first group as the CLI test does. Keep publisher, route, sessions and finished producer alive.
2. Gate an older group's uni-stream delivery **before its header reaches the receiving hop**. Allow the later group and SUBSCRIBE_END/FIN to arrive. Hold simulated wall time fixed. Poll to quiescence and assert that the recording remains pending while that in-budget group is owed. Release the gate and require its exact bytes once, then a clean EOF. Also run the gate after header arrival: an active stream must prevent tail settlement independently of missing-header accounting. Apply these two schedules separately to publisher→relay and relay→subscriber; stop at the first failing boundary.
3. Emit a bounded event vector, not timing-heavy per-packet logs: hop, publication identity, subscription ID, requested/resolved range and effective age; each group selected/opened/header received/whole/skip/drop; end declaration; `opening`/children count; owed spans, covered spans, active count, grace deadline/current driver time; reason `Settle` became ready; reason model EOF became ready. Capture relay task completion and explicit drain state separately. Assert the held key stays owed until delivery or a recorded lawful exclusion.
4. If this schedule stays pending correctly, force only the budget discriminant: keep the same gates, advance **media** timestamps beyond 30s with wall time fixed, then separately advance simulated wall age. Require a recorded expiry/skip in these negative controls. This validates the instrumentation and distinguishes “a group expired” from “a group was omitted.” Do not change the failing integration test's actual jump or budget.

For the first integration-level instrument, add only failure diagnostics (output/source lengths and group tuples, session/relay result) and event hooks at the listed transitions; no sleeps. A one-shot event barrier proving pre-jump bytes crossed before decode of the second chunk is a useful causal control, **not** a final repair: it removes the intended finish-while-pulling scenario. If a barrier makes it pass, retain the gated adversarial regression before fixing the smallest demonstrated lifecycle/range defect. Do not weaken the length/suffix/marker assertions or convert the main recording to unlimited history merely to turn it green.

Nextest context: `.config/nextest.toml` gives ci retries=0 and slow-timeout 60s ×2, no test-thread override. `sh/rs/nextest.sh` wraps the command, with optional fail-fast handling and memlock setup. CHECK_JOBS serializes dispatcher lanes, not nextest child processes. The cancellation count of three is not evidence of three tests sharing this process. Exact libtest and nextest differ in runner environment/process setup and concurrent host work; record NEXTEST/RUST_TEST variables, command, binary hash, cwd, negotiated version, and cgroup clock/resource data for a later focused comparison. Do not run all 300 binary tests as a substitute for a causal gate.

## Clock: deterministic fixture repair while preserving the contract

Pinned `timer.ts:55` reads `clock.now()` to calculate a deadline; `host.ts:25` reads again synchronously in `arm`'s initial check. When already due, it calls ready without assigning a native timer. Only a subsequent native callback with a timer assigned, the same guard owner, and no hostTime opt-out throws. Date.now supplies wall(), not this deadline calculation; changing Date alone does not control this path.

`preload.ts` sets a new guard owner in beforeEach and clears it in afterEach. `guard.test.ts` writes a scratch bunfig with that real preload, runs a child `bun test` with junit output, then classifies testcase tags. The failure at line 54 is the parent's expected-map comparison. The earlier controlled +20ms second performance read reproduced the 5ms pass/50ms fail pair on Bun 1.4.4 (`38afee6c8`). It proves that schedule is sufficient; CI did not record its two clock reads. The isolated continuation/afterEach ordering does not prove an ownership race.

Minimal proposed test-only helper **inside the child fixture** (import `host` from the same absolute host.ts used by preload):

```ts
function armedSleep(duration: Duration): Promise<void> {
  const realNow = host.now;
  const at = realNow();
  host.now = () => at;
  try {
    return sleep(duration);
  } finally {
    host.now = realNow;
  }
}
```

Use `armedSleep(ms(50))` and `Promise.race([new Promise(() => {}), armedSleep(ms(5))])` for the two expected failures. The two synchronous reads now agree, so positive duration necessarily creates a **real native timer**. Restoration occurs before the callback or await, and the callback uses the real monotonic clock. Even a pause during arm cannot turn the initial check into already-due. No larger wait, global fake timers, Manual backend, swallowed exception, or production change is involved. Consider renaming the cases to say they wait for an armed host timer. This is a patch proposal; it was not executed in this diagnostic turn.

Keep `sleep(Duration.ZERO)` unmodified and expected to pass. Add an explicit positive-duration already-due control using a two-read host.now stub returning base then base+20ms for `sleep(ms(5))`, restored in finally before await; expect pass. This protects the branch the failing fixture accidentally exercised. Apply the synchronous arm helper to the watchdog opt-out/leak fixtures only if their purpose requires proving an armed timer; do not let passing cases pass merely because no timer was armed. In particular, a leak fixture needs an event-controlled cross-test firing probe if claiming it proves ownership isolation; its existing 5ms/20ms timing is not deterministic proof.

Validation for the implementer: run just this parent test on the pinned Bun with the real child preload. Require the full named result map, child nonzero exit, no signal/timeout, both expected failures containing the guard error, and the zero/already-due/opt-out/watchdog controls passing. A missing report or child startup error is a failure, not an empty successful result. The current regex equates a non-self-closing testcase with failure; inspect the actual `<failure>` element rather than accepting arbitrary nonempty cases (e.g. system-out) if altering reporting. Resolve the child via the pinned runtime (`process.execPath` where appropriate) or verify its version; the current `"bun"` command is PATH-dependent. Do not infer a particular case's error solely from one aggregate stderr substring, since the 50ms failure can satisfy it while the race passes.

No U1/U2 acceptance, cause certification, or upstream publication follows from this note. The next authorized implementation should be the deterministic clock fixture repair and the smallest Rust gate/instrument that can discriminate these paths, followed by independent review.
