# Independent review of 88f213f3

Verdict: ACCEPT the narrow scratch ownership implementation and explicit mixed cap-refusal observations; SEND BACK only the deterministic lease-end regression proof (P2 test gap). This is not a remaining code-ownership defect or a full-meter acceptance.

Reviewed exact `88f213f3c2bfd2b1025d34d4670e4dd9e1ae42a7`, including `spikes/mixed-supervise.md`, `.rs`, admission-guard and admission-observe patches, and prior review committed at `9c2d5b1f`. Read repository/OpenSpec instructions, bd prime, and open `mjolnir-rurh.4`. The failed earlier review's tentative concern was independently checked, not adopted as a verdict. Review documentation/bead only; no source edits, tests/builds, Framework access, deployment, closure, or subagents.

## Accepted source result

The successor reserves through one callback cloned out of the RwLock after verified admission and before SETUP OK. `guard.setup()` leaves a pending reservation; `admitted()` promotes only after successful `request.ok`. The returned Box moves into `supervise`, survives transport closure and `reported.await`, and is explicitly dropped afterward. Setup error/cancellation owns its local guard. The decider in this fixture grants a lease without a second reservation; Iroh uses the same Arc<Admission>. The old slots map remains defined but is not reserved on this path. This addresses prior R1's ownership defect in the scratch composition; product main wiring and pin remain unchanged.

The observation patch increments `full_refusals` exclusively on the SessionsFull return. Fixture lines 266–283 and 312–322 assert counter increments for both directions, unchanged pending/session counts, and stop the denied Iroh node before freeing WT capacity. In this serialized fixture these are specific cap-refusal observations, not merely unsuccessful dials. Prior R2 is addressed for this narrow row. Pre-OK coverage is accurately limited to the held setup deadline/error path, not a newly proven client-close OkErr branch.

## R1 — P2: synchronous end-report sampling does not force the old waiter to run

`mixed-supervise.rs:254–260` installs a synchronous Fn callback. The successor calls it immediately after `reported.await` and before `drop(hold)`. The callback checks the tracked drop flag and session count, then returns. Revocation at lines 286–290 is followed only by polling for this callback and eventual zero sessions (292–305). There is no asynchronous pause at the close/report boundary and no acknowledgement that a lease-close waiter has completed.

Consequently, a detached waiter can be woken by lease close yet remain unpolled while supervision finishes transport/report work and invokes the callback. An await that is already ready need not yield. The callback can see the old guard still alive; afterward the waiter can drop it and satisfy the eventual-zero assertion. The default current-thread Tokio test makes this scheduling distinction particularly relevant. The callback does catch a direct early synchronous drop, and may catch a detached early drop under some schedules; it does not deterministically distinguish the original defect. This is a source-level counterexample to the test guarantee, not a claim that a mutation was executed or that the current implementation releases early.

Smallest repair: add a scratch-only asynchronous reached/release barrier at the supervision close/report boundary, after lease closure and before guard release (prefer before awaiting the report to exercise an actually unfinished reporting lifetime). While held, acknowledge completion of a probe using the same Producer::poll_closed path as the former waiter. For an old-behavior negative control, acknowledge only after that waiter drops its guard. Assert the real Admission session remains one and the tracked guard is unreleased while the barrier remains closed; release it and assert zero/re-admission. Require the early-detached-release negative control to fail those held assertions. Bound acknowledgement waits; do not substitute a sleep or yield count for the acknowledgement. No observer book, Writer/Terminal settlement, or production wiring is needed for this repair.

## Provenance and runtime limits

Independently extracted upstream base `4a6f522483168ace392718d68b58a402533c897d` from local git objects into a new temporary directory. Applied all eight exact-88f213 patches in the recorded order using `patch --batch --fuzz=0` (hook -p1, remaining -p0): all succeeded without offsets or fuzz. Existing scratch trees and shared untracked files were preserved. The three fixture/recipe/observation working files were byte-equal to their exact commit blobs. Hashes below are independently computed from those git blobs; application is source reproduction, not runtime verification.

| Artifact (ordered upstream patches first) | SHA-256 |
| --- | --- |
| moq-4a6f52248-hook.patch | `2ab51db523f33dcbdc801c804ef3a272c79dc6f52eef2c9b8ef0d3fb2fe9e852` |
| moq-4a6f52248-wt-setup.patch | `fe2153490aefe42f2b24e6ed6c16acbf531fd129a291a26c509c2a93bd151c1e` |
| moq-4a6f52248-fanout.patch | `f8bcd9873461ecf7984b5985940a07af88b7f4fa8e12af0a58112d9629cc9873` |
| moq-4a6f52248-refusal.patch | `f3032ea53b1cd0b1a316c859813f4ddd33b305c25e898c182bb6530d44806c81` |
| moq-4a6f52248-datagram-send.patch | `c6cc42dae3e937dbe9ec48a693ff1c44d72c00993c245dffa265b27b12cc30c6` |
| moq-4a6f52248-chunk-remainder.patch | `a385d6570cd3a74b5aac3a6e59e3561fa3ed45f85f9321d61ad37fc0b77c520d` |
| moq-4a6f52248-canon-scatter.patch | `892a88ce8d7f5e503a2d5205c7d1fb33c135eaebd46e419f3646834588463458` |
| moq-4a6f52248-admission-guard.patch | `a344f99c582556adef04d70b823890ec4aefed428c2fbecfa92b298225d68fa2` |
| mixed-supervise.rs | `17cd5eb3b20257235f818603e351b98ccf9501fa485c05766ed17d5e3caf60f3` |
| mixed-supervise.md | `731504b78d2adaa6ab7eeb6ab6b09f4bc6ccc547277a4e4b2a781cf0ead2435f` |
| mjolnir-admission-observe.patch | `9e4026776283cbba155ef604bfa473ed85c75ac0b4cdec7443c742d0f31c765e` |

Runtime is **builder-reported only**: mixed-supervise.md records Framework Rust 1.98.1, offline one-job cargo test, 2026-11-29 23:09:33Z–23:10:59Z, CARGO_STATUS=0, one pass in 1.24s, binary mixed_supervise-a044b6a98b03a869. The recipe records path patches and earlier failed attempts. I did not rerun the fixture, retrieve remote logs, or authenticate that binary's inputs. Its pass supports the observed run, not the missing deterministic scheduling guarantee.

Keep mjolnir-rurh.4 open. Previously accepted finite permit/fetch/datagram/Writer/canonicalization rows stay accepted. Observer integration and late Writer/Terminal settlement remain separate existing work; this verdict adds no scope to them.
