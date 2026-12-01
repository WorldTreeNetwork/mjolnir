# Runtime artifact re-review

> **Verdict:** not ready (send-back, two narrow remaining gates)
> **Reader:** gpt-6-astra, fresh user-designated review sub-agent
> **Target:** de383dba5cd30078b3fe03e449ab101612421e14, including recipe cf829259b87a1083273ed855b346e0bff2b620ad
> **Prior:** e9e177bc / reviewb11231f4-artifact-advise.md, R1–R4

R1 is resolved. R3 is resolved at the recorded opt-in loopback scope. R2 now reproduces the correct graph and lock independently, but does not enforce the recorded consumer inputs/lock in its executable gate. R4 has substantial new coverage but still omits the previously requested writer/setup-lifetime checks and retained WebTransport fixture compile. Keep mjolnir-rurh.4 open. This review does not activate owner_book, authorize a pin change, accept production wiring, close the product gate, publish, or deploy. After the two remaining gates, parent activation of the full owner book is the next decision.

## Independently checked

Fetched public base 4a6f522483168ace392718d68b58a402533c897d into a fresh temporary repository using reproduce.sh, without author object alternates. For the historical and repaired variants, cloned that newly fetched public-base repository with --no-local; its uncommitted runtime application is not copied by Git. All three script invocations passed their full tree checks. Symlinks and file modes were preserved.

| Artifact | SHA-256 | Constructed Git tree |
|---|---|---|
| runtime.patch | 0c1ed479325379993540caed18ac1d5ef4a1d93d55b8595fc0fbbf5b73700070 | 414417c3c6e3499ff972e57ca99579f5d074ba0a |
| test-overlay.patch | cba5611f192402eb8a8c94ceb4b17e2244c8e9b3a85659b8f97cdf2f80df569d | 4f290268c7f6b3405433c903f3527d592759582b |
| repair-test-overlay.patch | 8fbd662588522c2cc0681ed467f6dc3c04d4ab84853c5ae14951f63dfcdb26d9 | c107fb07d1067171991b71d53f2314f30e8e168c |

Dirty tracked input, untracked input, wrong HEAD, and a tampered runtime patch each returned 1 without changing the tested input's HEAD or tracked diff. Shell syntax checks passed.

Archived exact target relay/vendor inputs, avoiding working-tree build leftovers. Relay source tree: 51a6594330b1fbf7076765d48fa18217f3d53d8b. Vendor tree: 3ec96c5de36872960ab1a8e8263a0d2cb631e83a. Production relay lock input SHA-256: 1845e7c1c664f1055b3c05ac5bbbd7705e95b271bc315fd0923cd4f37ac82357.

Executed consumer-graph.sh locally with CARGO_NET_OFFLINE=true against both runtime and repaired trees. Both returned 0. Runtime graph JSON exactly matches the committed consumer-graph.json. Each resolves all 19 moq packages to its one constructed tree, one vendored moq-webrtc, six iroh-live packages at 747b1bd0567d2f6b019a89633c04e6561ccac460, and registry iroh 1.5.0. Both generated locks have SHA-256 449efdac5ac45397673ec036ab21a30cd88d659f93306bcc3af21ecc580803bd, matching artifact.md. This is metadata resolution, not a compile or behavioral run.

The named test-consumer.patch hashes to 3ce7069d03da2ad0303fdecf9d4ab028ab0141adbae9eac8c8735f5949474c03 and applies with --batch --fuzz=0 to an exact archived target relay. It contains the Guard/AdmitError/owner_of_root exports, account_session/with_stats adapter, SessionGate hold and required-features test target. No extra pub use edit was necessary.

## R1 — resolved

The constructed runtime has no route-note/watch maps or argument allocations, metadata gate, mutable deadline setter, report hook/held state, LAST_ACCOUNT, scratch slots/environment variable, or pull_gate_probes. demand_watch contains only the fixed two-second pending_deadline function. Observer installation, verified-root account mapping, lite-06 selection and admission hold remain functional production seams. The new runtime_default_seams modules and scripted fault support are cfg(test); scratch Cargo features are absent. The overlay restores the historical proof tree exactly. No runtime patch edits rs/moq-webrtc, and no production native files changed between the prior and current review targets.

## R2 — remaining executable identity enforcement

consumer-graph.sh:63–68 runs cargo metadata without --locked, then writes only selected normalized package rows (158–165) and deletes raw metadata. It neither checks the supplied moq/relay source tree identities nor verifies the generated lock hash. iroh-loopback.sh likewise checks the adapter patch hash but does not enforce its consumer source/lock identities before cargo test. The recorded lock is reproducible today, as independently established above; it is not an enforced gate. A changed transitive registry resolution outside the selected rows can still pass those graph assertions.

Minimum repair: check the declared source inputs, verify/preserve the generated scratch lock against the recorded identity, and use that verified lock with --locked for qualification. Preserve the full resolved identities (or a normalized complete graph) alongside the source/tree/lock identity. No dependency upgrade or repeat behavioral matrix is requested. The clean acquisition, patch hashing, tree verification, 19-package closure and vendor preservation portions of R2 pass.

## R3 — resolved within the stated scope

proposal.md and runtime-vs-fixture.md now explicitly retain the existing registry iroh 1.5.0 resolution; 1.4.1 remains the manifest caret, not a claimed resolved version. The named adapter includes account_session and with_stats on handshake/publish/serving, and holds SessionGate across run. The fixture asserts a nonzero mapped owner before payload; its ingress/egress reserve, commit, release and slot assertions remain intact.

The construction record reports LOOP_STATUS=0 on c107fb07 at 2026-12-01T16:59:22Z–17:00:54Z, one test in 11.70s. This reviewer did not rerun it. The failed omitted-adapter run is retained as LOOP_STATUS=101 with untracked account-0 rows; it is not misrepresented as an Iroh regression. Both checked-in loopback log files currently contain that failed run; the successful run is recorded in prose and names its remote log. Preserve the successful raw log when completing the evidence bundle.

This is an opt-in test adapter on loopback with labeled pre-send injection, not production Iroh wiring, a real Iroh send Err, or a public-network proof. The upstream dialer remains untracked. None of those boundaries is inflated by this review.

## R4 — remaining focused coverage

Recorded results, distinguished from this reviewer's lightweight checks:

| Tree | Command/features | Recorded result |
|---|---|---|
| 414417c3 | moq-net lib check, async only | CHECK_STATUS=0, 10:23:12Z–10:23:20Z |
| 414417c3 | runtime_default_seams, async only | SEAM_STATUS=0, five passed, 10:17:09Z–10:18:23Z |
| 414417c3 consumer | mjolnir-relay lib check | RELAY_CHECK=0, 10:23:25Z–10:23:54Z |
| 4f290268 | moq-net tests/bins, hook-spike | OPTIN_STATUS=0, 10:27:08Z–10:27:47Z |
| 4f290268 | moq-net tests/lib, async,spike-fixture | FIXTURE_STATUS=101, missing helper handoff |
| c107fb07 | moq-net tests/lib, async,spike-fixture | FIXTURE_STATUS=0, 16:39:30Z–16:41:13Z |
| c107fb07 + named consumer | datagram_compose_iroh, spike-fixture | LOOP_STATUS=0, 16:59:22Z–17:00:54Z |

All timestamps are 2026-12-01 UTC. The five runtime tests cover actual scripted send Err release, fixed deadline, expired pending body, route replacement, and pull-drop conservation. They do not exercise writer debt/settlement or moq-relay setup hold through end report after removing the report hook. The async,spike-fixture check targets moq-net; it does not compile the retained moq-relay WebTransport fixture. artifact.md explicitly says that fixture was not recompiled. Iroh's adapter run does not cover the WebTransport supervise lifetime.

Minimum repair: run focused existing/adapted writer-conservation and setup-hold-lifetime cases with proof controls absent on the stripped runtime, and compile the retained WebTransport fixture in its opt-in repaired consumer. Record exact trees/features/lock and results. Do not repeat the accepted behavioral matrix or expand into product-owner-book acceptance.

Review changes are documentation and an additive bead comment only. No heavy build, remote command, behavioral matrix, source/pin change, closure or deployment was performed. Other worktree files and existing stashes were preserved.
