# Tasks

Contract and feasibility only. Do not implement until a fresh review accepts this revision. Do not edit roster, page, or relay product while `fb9f7367` is in review. Do not fork moq from this node.

- [x] Read `mjolnir-rurh.4`, the mint, ADR 0019 full roots, and the live WHIP rail.
- [x] Spike the pin `4a6f522483168ace392718d68b58a402533c897d`. Private `Meter` / `Scope` / `Delivery` do not compile outside the crate. Public `Bill::default().deliver` counts nothing. Recorded in `spikes/stats-hooks.md`. Probe: `spikes/hook-probe`.
- [x] Parent trial numbers recorded, and left disabled: mint 120/min burst 120, sessions 64, pulls 48, ingress 32_000_000 bit/s, egress 64_000_000 bit/s, burst 2000 ms, room breakout 64.
- [x] Parent overrun choice recorded: close the session whose own reserve fails. Accepted overshoot is 0 only with reserve and egress release. `N` plus one is withdrawn.
- [x] Reconcile review `0f2cd346` (R1–R7) into the proposal, design, spec, and ADR 0021. Startup-only relay env. Bounded owner map with no eviction. Room collapse definition. Mint reserve and in-flight guard. Fetch is a pull. Datagram take is not an ack. Bounded snapshot export.
- [ ] Fresh review of this revision's exact hash.
- [ ] After accept: upstream observer on `Session::default` and `supervise` `on_end`, at a pinned moq rev. No `Registry`.
- [ ] After that pin: compile the two-track, two-broadcast, cancel, two-reader, fetch, datagram, and peer-close fixture against the real hook.
- [ ] Implement the mint bucket in `lib/mjolnir/relay/mint.ex` only, behind the flag.
- [ ] Implement relay session, pull, and payload buckets on the accepted hook.
- [ ] Fixture: `N` payload bytes, exact `N` ingress and `N` egress per reader, other tenant still joins, snapshot is the source.
- [ ] Fold only after that fixture is green. No deploy in this node.
