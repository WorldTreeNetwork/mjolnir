# Tasks

Contract only. Do not start these until the contract is accepted. Do not edit roster files while `56ded759` is in review.

- [x] Read `mjolnir-rurh.4`, the mint, ADR 0019 full roots, and the live WHIP rail.
- [x] Spike the pin `4a6f52248` byte hooks. `Limit` has no total. `Registry` is per broadcast. Recorded in `spikes/stats-hooks.md`.
- [ ] Parent: set the seven numbers, or confirm fail-closed when the flag is on and a number is missing.
- [ ] Parent: confirm overrun closes the session that crossed, or switch the spec to refuse-only-new-work.
- [ ] Implement the mint bucket in `lib/mjolnir/relay/mint.ex` only, behind the flag.
- [ ] Implement relay session, pull, and payload buckets without `stats::Registry`.
- [ ] Fixture: `N` payload bytes land within one frame, and the other tenant still joins.
- [ ] Fold only after that fixture is green. No deploy in this node.
