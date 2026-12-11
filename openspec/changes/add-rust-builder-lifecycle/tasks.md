# Tasks

Nothing here starts before the banner is ACTIVE BUILD. The independent
architecture review (Astra, per the node) accepts or sends back this
contract first; that review is the conductor's step and is not a box here.

Dependency gate: root DECISION 5 adds fj6y.6 isolated fixture; no spike/act until its evidence returns.

## Spikes (before act; `design.md` § Unverified hypotheses)

- [ ] H1 `builder-park-resume`: park and revive a healthy `:never` VM on the dedicated isolated Linux test instance, including a BEAM kill between the intent write and the scope stop. Write `spikes/park-resume.md`.
- [ ] H2 `builder-du-cost`: time `BTRFS.du_usage/1` on a warm Rust workspace rootfs. Write `spikes/du-cost.md` with the cadence it supports.
- [ ] H3 `builder-trash-roundtrip`: forget a stopped `:never` record with a sidecar, restore it, confirm it ends `stopped` and is not booted. Write `spikes/trash-roundtrip.md`.

- [ ] H4 `builder-fencing`: isolated crash-gap and timeout death-proof experiment; `spikes/fencing.md`.

## Substrate

- [ ] `Mjolnir.VM.park/1`: durable `:stopped` intent, guest sync and poweroff with a deadline, scope stop, rootfs and record kept. Refuses unikernel and bun-microkernel guests.
- [ ] `Mjolnir.VM.forget/2` accepts `metadata:` and writes the trash sidecar; the existing one-argument behavior is unchanged.
- [ ] Tests: park then orchestrator restart does not boot; park then revive keeps the id and the files; forget with sidecar then restore yields a record.

## Builder record and lifecycle

- [ ] `Mjolnir.Builder.Store`: JSON per record plus ETS, atomic write, quarantine of unreadable files, generation counter, lookup by `{owner, name}` and by `vm_id`.
- [ ] `Mjolnir.Builder` derived state (`design.md` D2 table), including the read that marks an owner's direct `mj kill` as disposed and the removal of a record whose trash entry was reaped.
- [ ] Single coordinator, atomic cross-builder count/reservation and per-builder transition claim; concurrent admission tests.
- [ ] Ensure: create with a pre-generated VM id through `spawn_with_id`, origin resolution (base alias to pin, snapshot read check, memory snapshot refused), `builder_exists_different`, resume when stopped.
- [ ] Bounds: size defaults and maxima (`422`), `builder_max_per_owner`, `builder_max_running`; fixed spawn options (no extra mounts, no published ports, `:never`, labels).
- [ ] Stop, start, dispose, restore in D11 order; stopped-intent Storage restore before reconcile, durable restoring intent; disposed builder-id targeting and name reuse tests.
- [ ] Startup: complete fail-closed inventory before admission; resume known provisioning/disposal/restore/recovery intents only after authority validates. Corrupt/quarantine persistence and explicit repair/reload tests.
- [ ] Supervisor under `Mjolnir.Supervisor`, started only when `builder_enabled`.
- [ ] Config keys in `config/config.exs` and env overrides in `config/runtime.exs` (`MJOLNIR_BUILDER_ENABLED` and the bounds).

## Lease

- [ ] `Mjolnir.Builder.Lease`: acquire, release, settle. Idempotent on `request_id` for open and closed leases. History of 20.
- [ ] Settle on `Mjolnir.EventBus` VM events and before every lease decision: prove old execution dead before closing as `interrupted`; missing registration alone fences.
- [ ] Deadline/force: persist recovery fence before scope termination; retain lease until proven owned process death. Restart/crash/unknown scope tests must refuse successors; recovery retries idempotently.
- [ ] Disk: bounded off-request-path measurement; unknown, failed or stale measurements refuse admission; budget/host floor checked atomically with lease.
- [ ] Tests for every lease scenario in the delta, with an injected clock.

## API and CLI

- [ ] Routes under `/api/builders` with the scopes of `design.md` D4; `builders_disabled` when off; operator needs `X-Owner-Id`; `sites_token:` refused.
- [ ] Views: status with state, VM id, origin, size, disk use and age, lease, history, last activity, reap time.
- [ ] Route tests: cross-owner `404` identical to not-found; missing scope `403`; every refusal names its bound.
- [ ] `mj builder up | ls | info | stop | start | rm | restore` with `--json`, `--base`, `--toolchain`, `--vcpus`, `--memory`, `--force`.
- [ ] CI lease test: a builder VM idle past `ci_lease_seconds` is not reclaimed.

## Proof and documents

- [ ] Integration run on the dedicated isolated Linux test instance (not production): request, reconnect, stop, start, orchestrator restart, dispose, restore, cross-owner denial. Record the output under `evidence/`.
- [ ] Runbook `docs/runbooks/rust-builder.md`: enable flag, bounds, what stop and rm do, no automatic idle park, that `@vms/` has no off-box backup.

## Handoffs (not owed by this change)

- `mjolnir-fj6y.3` consumes `Mjolnir.Builder.Lease` and owns every build route, the workspace layout, logs, cancel and artifacts.
- `mjolnir-fj6y.2` owns the toolchain snapshot and whether an operator-published snapshot is readable by several owners.
- Resize, MCP tools and off-box backup are follow-up beads to file at fold if still wanted.
- Production enablement on `45.76.77.97` is a separate, step outside this lane after `mjolnir-fj6y.4`.

- [x] Fresh advise after preparation — accepted by astra-arch-review in `reviews/2026-12-10-astra-2-advise.md`; fixture and H1–H4 gates remain open.

## Owed from fresh Astra advise (2026-12-10)

- [x] R1: Define settlement of a disposed builder restored/revived through generic VM routes after its owner/name was reused, including name-index ownership, addressing, capacity accounting and lease settlement under concurrent ensure. Preserve both workspaces and authorized generic operations; add a distinguishing contract scenario. See `reviews/2026-12-10-astra-1-advise.md`.
- [x] R2: Define fail-closed startup/admission for unreadable or quarantined builder authority and incomplete inventory, including undecodable owner/name and outstanding leases/reservations; quarantine must not imply absence or authorize recreation/destruction. State the recovery condition and add a restart/corrupt-record scenario. See `reviews/2026-12-10-astra-1-advise.md`.

- [ ] Tests: generic restore/name reuse and ensure race settle conflicts by id; corrupted authority survives restart and globally refuses admission until explicit complete repair.
