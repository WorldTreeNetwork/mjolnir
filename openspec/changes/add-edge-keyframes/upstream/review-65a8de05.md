# Fresh narrow review of 65a8de05 / diagnostic 0011

Verdict: **accept the diagnostic artifact and the observed full-inventory pass, with an evidence qualification below. Exact prescribed Rust-lane equivalence is not established; full local CI remains open.** No reproduced product invariant requires a speculative root-cause fix. Clock 0009 acceptance at 7e9a11e9 is separate and unchanged.

Read repository/OpenSpec AGENTS, full `bd prime`, open mjolnir-rurh.12.1.1, prior diagnostic 79bda803, r5/r6 failure receipts, 0010/0011, the harness/relay-copy receipts and latest passthrough record. Read Framework sources and logs over SSH at 100.121.90.25; no remote writes, containers, builds or tests. The configured `framework` LAN alias did not respond, so the documented Tailscale address was used. Only this review and a bead comment are written. No closure or upstream publication.

## Finding: inventory equivalence is not environment equivalence

`sh/dispatch.sh:522` calls `just rs test-changed`; `rs/justfile:122` calls `sh/rs/select.sh test`. With `--all`, selection supplies `--workspace`, excludes moq-auth-fuzz, moq-mux-fuzz, moq-net-fuzz, moq-quic-fuzz, moq-rtmp-fuzz, moq-sock-fuzz, moq-uring-fuzz, qmux-fuzz, and passes this single features argument:

```
moq-video/capture moq-video/openh264 moq-audio/capture moq-audio/playback moq-cli/play moq-cli/openh264 moq-relay/test-support moq-boy/openh264 moq-uring/_probe
```

The captured SELECT_FLAGS and both probe scripts match that selection. However, `rs/justfile:375` additionally sets `KIO_DENY_HOST_TIMERS=1 CARGO_BUILD_WARNINGS=deny RUSTC_WORKSPACE_WRAPPER=<clippy-driver>` before invoking the nextest wrapper. The retained `/tmp/moq-nix-store/probe-0011-full.sh` instead directly invokes `bash sh/rs/nextest.sh cargo nextest run --locked --tests ...`. Neither this script nor the inspected nextest/local wrappers, flake environment, Cargo config or nextest profile supplies those three recipe settings. The logs do not establish that they were inherited. `rs/kio/src/clock/runtime.rs:235,263` confirms the first setting controls host-timer rejection; this is a meaningful qualification, not merely spelling of a command.

Thus the receipt's “full test rs” should be read as **the full selected inventory under nextest profile ci**, not proof of exact prescribed recipe execution. Bare `just rs test` also has recipe environment but only default-member selection (the earlier 13014/66); its result cannot substitute for this inventory either. The probe explicitly sets CI_STRICT=1 and NEXTEST_PROFILE=ci, unsets CHECK_JOBS, and does not set nextest threads. Profile ci retains retries=0 and 60s ×2 slow timeout. CHECK_JOBS controls dispatcher lanes, not nextest children. No full child-environment snapshot proves all inherited variables.

This qualification does not invalidate the observed exit 0 or require another test in this review. Before local full-CI acceptance, use the actual prescribed recipes on the reviewed assembled tree, preserving their environment and checks; keep U1/U2 and mjolnir-rurh.12.1.1 open until strict `just ci --all` succeeds. Do not waive checks, infer a root cause, or call this a flake fix.

## Integration semantics and task lifetime

The CLI half of 0011 applies with zero fuzz to the original `publish.rs` SHA-256 `23a85a573cbc6ec91147fe6e0519c4a54a8ef9ad78ed8bdc59a08e52b7b601da`. A disposable output exactly matches the instrumented SHA `c566dddd16a2dd2ea744a9aecea21cc6661d26f3c2b0391c9ee974a0481bfcc9`. The live r6 source has been restored to the original hash.

Only test diagnostics change: four wall reads, retained relay task handle, returned-group summaries and richer failures. The length/suffix predicates, >10s jump, increasing starts, single preceding empty marker, whole-group rejection, later short-budget read, 10s WAIT, 30s live min/max and all three wire versions remain. The publication is still one identity. `_publisher`, `_subscriber`, `_decoder` retain their original scope. No barrier separates the second decode from finish, no timeout extension, no drain change, and no assertion relaxation occurs. Summaries and formatting execute on successful runs too, although printed only on failure: instrumentation can perturb scheduling and is not proof of identical timing.

Actual locked Tokio is **1.54.1**, inspected in the Framework Cargo registry. `src/runtime/task/join.rs:18` documents detach-on-drop; Drop at 357 releases the join handle, while abort is a separate operation. `is_finished` at 258 only loads task completion state. Retaining this ordinary JoinHandle does not abort or keep an otherwise stopped server running, and dropping the original handle did not cancel its future. It can retain completion-result bookkeeping; it is not a relay shutdown owner. Pinned `moq-relay/src/relay.rs:855` selects serving errors/drain and explicitly closes cluster/server; `drain` at 921 first waits for a trigger/signal. Test support disables signals and sets zero drain duration, which does not itself initiate shutdown. This patch never calls abort, awaits relay completion, or starts drain. `is_finished` alone cannot identify a serving error or shutdown cause.

0010 wake registration/recheck/release and 0011 proxy-hop additions live in test-only modules. Remote r6 publisher/test_transport hashes remain `a1f90bc56741f4e6380941b5cf905a2f0fc2584646d3491f1f837c49dfec688a` / `5d06f67209926c71c2e65e3cf53f832d414c56b4e7ddbb1dd724a880509430d7`; those probe additions were not part of the full integration run. They repair/extend the harness, not product delivery. The proxy fixture is not the real moq-relay QUIC path. Its relay tests release held groups before source finish, and its wall case permits an empty end list: do not generalize those observations into a proof of every end-overtakes-group schedule. The accepted integration diagnostic remains useful despite those bounded probe limits.

## Independently inspected receipts

Remote SHA-256 checks preserved:

- Old binary: `a70d2bc8d912d83d86446a685a53dbca4037ca14518302f99e426157046293c5`.
- r5 failure log: `174d869befe1d06301cdcb00e0dba9a1d8a0963d850581e201192c71259e5510`.
- r6 failure log: `8ed307fe8ad4dd8768c777aa08138a1050cb60c32b5850d899c5e654997e019a`.
- New diagnostic log: `00d60eb1773d71aa1fe872d1348c1725607d2c7f7d405a2fffc1e8f0f7851a3b`.
- New full log: `4b884f41b31584cbaee786113f3c2245082e4f739b824e8329397bdfca00e38b`.

All three `/nix/probe-target/debug/deps/moq-*` binary hashes were rechecked against the latest receipt: 433b3f7e0469d53c → dda2aa8e…, 9f9fef8658decc6a → b201c659…, 89932dd6c889f203 → f638fee2…. These are new probe binaries, not the preserved r6 executable. Targeted run 4aa914ff-10b1-4bea-9908-122e5771b0c8 passed in 0.502s, one selected test, 14317 skipped. ONE_META/FULL_META headings contain no metadata-file hashes; do not invent an archived nextest metadata bundle.

The append-only diagnostic log also preserves SELECT_STATUS 127 and a later list-parser failure: LIST_EXIT 0 but LIST_COUNTED 0, ending exit 3. The list is flat, actually 14147 lines; that script never reached its full run. The separate full script then records run **3fa83065-a343-44b6-ad96-ec012bf104c8**, start 04:36:55Z, end 04:41:53Z exit=0, **14147 passed / 82 binaries / 171 skipped**, summary 287.392s. The passthrough passes at index 1855 in **1.110s**. This matches r5/r6 selection shape; those earlier fail-fast runs were incomplete, not 14147 executed tests. No failure diagnostic was emitted in the passing run.

The result is a non-reproduction with useful provenance. Historical expiry, tail settlement, relay shutdown, contention and instrumentation effects remain unresolved. Full local CI on the reviewed combined artifact remains the acceptance gate; a guessed historical cause is not an additional gate. No heavy validation was performed for this review.
