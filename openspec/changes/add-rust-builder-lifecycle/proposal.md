# add-rust-builder-lifecycle

> **ACTIVE BUILD**

Node `mjolnir-fj6y.1`, epic `mjolnir-fj6y` (rust-build-server). Rigor:
architecture. Decisions: [ADR 0022](../../../docs/decisions/0022-rust-builder-lifecycle.md).
Argument: [design.md](design.md).

## Why

A developer or agent wants to ask once for a private Linux build machine,
come back to it tomorrow, and find the same source checkout, Cargo registry
and `target/` directory. Mjolnir can spawn, exec and snapshot a VM, and the
deploy builder runs build steps, but nothing names "my builder", bounds it,
says who may build in it at one time, lets the owner release its memory
without losing the workspace, or says what disposal means. A plain
`mj spawn` VM gets close, and stops short in four places: there is no stable
name to find it by, `mj kill` is the only stop and it trashes the rootfs,
nothing serializes two builds writing one `target/`, and nothing bounds
memory or disk for a machine that lives for weeks.

## What

A new capability, `rust-build-server`. This change adds its lifecycle only.

- **Builder record.** An owner-scoped, named record (`owner_id` + `name`)
  bound to exactly one VM for its whole life. New store
  `Mjolnir.Builder.Store`, JSON per record plus ETS, the same shape as
  `Mjolnir.StateStore` and `Mjolnir.Forge.Store`.
- **Ensure is the request.** `PUT /api/builders/:name` creates the builder
  or returns the existing one, and starts it if it is stopped. It is safe to
  repeat.
- **Origin.** A builder is cloned from an OS base (alias resolved to a pin,
  pin recorded) or from a toolchain snapshot under `@snapshots/`. This
  change adds no `@base/` entry and no catalog name (ADR 0009 D1).
- **Auth.** Existing JWT scopes (`vms:spawn`, `vms:read`, `vms:stop`,
  `vms:exec`) and the existing owner comparison. No new scope, no new
  principal. Another owner's builder is `404`.
- **Bounds.** Host config sets default and maximum vCPUs and memory,
  builders per owner, running builders per host, a workspace disk budget and
  a host free-space floor.
- **Workspace persistence.** The workspace is the builder VM's rootfs
  subvolume `@vms/<vm_id>`. Source, caches and outputs all live there and
  share one retention rule: they live as long as the builder does.
- **Stop and start.** `stop` parks the builder: the VM's hypervisor is torn
  down, memory is released, the rootfs and the VM id stay. `start` resumes
  the same VM from that rootfs. Builders run with `restart_policy: :never`.
- **Build lease.** One build at a time per builder. A second request is
  refused with `409 builder_busy`, not queued. The same request id gets the
  same lease back. A deadline records durable fencing intent; a successor is barred until
  old execution is proven dead. Missing GenServer registration is not proof.
- **Disposal.** `DELETE /api/builders/:name` soft-deletes the rootfs to
  `@trash` under the standard retention (`:trash_retention_seconds`, 7
  days). `restore` brings back the same builder and VM id inside that
  window.
- **Explicit lifetime.** No automatic idle park. Direct sessions cannot be
  observed reliably. The CI lease does not apply to builders.
- **Derived state.** The builder's reported state is computed from the VM
  it is bound to, so `mj kill`, `mj trash restore` and `mj revive` on the
  builder's VM stay consistent with the builder routes.
- **CLI.** `mj builder up | ls | info | stop | start | rm | restore`.
  `mj connect <vm_id>` and `mj exec <vm_id>` are unchanged and are how an
  owner reconnects.
- **Off by default.** `MJOLNIR_BUILDER_ENABLED=true` turns the routes on.

## Impact

- Capabilities: ADDED `rust-build-server` (new spec directory). No living
  requirement is MODIFIED or REMOVED.
- ADRs: new `docs/decisions/0022-rust-builder-lifecycle.md`. ADR 0009 is
  cited and not amended. `docs/architecture.md` gains a builder paragraph at
  fold.
- Code, at act: new `lib/mjolnir/builder/` (store, lease, lifecycle,
  supervisor), routes in `Mjolnir.API.Router`, one new `Mjolnir.VM`
  function (`park/1`), a `metadata:` option on the stopped-record trash
  path, `mj builder` in `native/mjolnir_client`, config keys in
  `config/config.exs` and `config/runtime.exs`.
- Existing VM routes, `Mjolnir.Reconcile`, `Mjolnir.CILease`, the deploy
  builder and the base-image catalog keep their behavior.

## User journey & surfaces

No new UI because the surface is the `mj` CLI and the HTTP API, used by
developers and agents; the outcome reaches them through `mj builder` and
the existing `mj connect` / `mj exec`.

The journey on those surfaces:

- **Working.** `mj builder up desktop --toolchain rust-tauri` prints the
  builder name, VM id, origin pin, size and state `running`. The same
  command a day later prints the same VM id. `mj builder stop desktop`
  prints `stopped` and the memory released. `mj builder up desktop` resumes
  it; files written before the stop are there.
- **Empty.** `mj builder ls` with no builders prints an empty list and the
  `mj builder up <name>` hint.
- **Busy.** A second build while one holds the lease is refused with the
  holder's build id and start time. `mj builder stop` and `mj builder rm`
  refuse while a lease is held unless `--force`, which records the build as
  `interrupted`.
- **Failed.** Over a bound, the request is refused and the response names
  the bound and its value. A builder whose VM failed to resume reports
  `failed` and names `mj revive <vm_id>`.
- **Disposed.** `mj builder rm desktop` prints the time the workspace will
  be reaped and the `mj builder restore desktop --builder-id <disposed-id>` command.
- **Off.** With the feature disabled every `/api/builders` route answers
  `404 builders_disabled` and `mj builder` says the host has not enabled
  builders.
- **Unauthorized.** Another owner's builder name answers `404`, the same as
  a name that does not exist.

## Out of scope

- Source sync, build execution, log streaming, cancel, artifact download:
  `mjolnir-fj6y.3` (`add-rust-builder-workspace-flow`). This change gives
  it the lease and the running builder; it does not expose a lease route.
- Rust, Bun and Tauri packages, toolchain pins, the toolchain snapshot
  recipe and who may read it: `mjolnir-fj6y.2`
  (`add-rust-tauri-builder-profile`).
- End-to-end proof on identikey-desktop and the long Cargo build:
  `mjolnir-fj6y.4`.
- Apple targets. `mjolnir-fj6y.5` is complete (`aaea7914`, `96cfa387`):
  native macOS link, sign, package and hardware tests stay local. This
  change promises no distributed Apple build.
- Shared or cross-owner caches, mutable deploy caches (`mjolnir-nxtw`),
  deploy artifacts (`mjolnir-h4sy`). Not used, not forked.
- A build queue, public CI, Windows, automatic deployment.
- Resizing a builder after creation. Tracked as a follow-up bead at fold if
  wanted.
- Off-box backup of `@vms/` (`mjolnir-qwp`). A builder survives restarts,
  not the loss of the disk.
- MCP tools for builders. Follow-up after the HTTP contract is accepted.
- Root cause of the idle build-VM wedge (`mjolnir-mne7`). This change bounds
  it with the lease deadline; it does not fix it.

## Preparation note (2026-12-10)

- Inputs read: `mjolnir-fj6y` and `.1`–`.5`; ADR 0009 and ADR 0014; living
  specs `guest-lifetime`, `deploy-build`, `base-images`, `vm-freeze`; code
  anchors `lib/mjolnir/vm.ex` (`terminate_owned`, `preserve_rootfs?`,
  `retire`/`revive`/`forget`, `spawn_with_id`, `build_running_record`),
  `lib/mjolnir/reconcile.ex`, `lib/mjolnir/ci_lease.ex`,
  `lib/mjolnir/storage.ex` (`restore_from_trash`),
  `lib/mjolnir/policy/vm.ex`, `lib/mjolnir/api/router.ex`.
- Dependencies: initially none inbound; root DECISION 5 subsequently added
  `.6` isolated fixture before spikes/act. `.5` landed and fixes the non-goal.
- Outcome: new contract (first draft; nothing earlier to reconcile).
- Authority: root bead GRANT 2026-12-10 (orchestrate, goals and non-goals
  of the intention) plus the user's authorization of this Fable retry. The conductor activates this dependency-ready node under that grant;
  independent review and isolated Linux spikes remain gates before act.
- HEAD at draft: `96cfa387`.

## Reconciliation (2026-12-10, Sol conductor)

Fable 5.2 authored the initial draft. Sol amended it against orchestrator
DECISION 2–4 on root and `steer.md`, preserving its record/VM architecture.
Inputs: root/node notes reread; START `7748f64d98dd49b2ac001b4fcc468c1271411251`;
Mac lane `96cfa387`; current VM reboot/forget/restore and VmmScope source.
Outcome: revised. No inbound dependencies. Activated through change under
root GRANT. Removed idle park; global atomic admission, stale measurement
refusal, durable fencing, explicit stopped restore, and name-reuse targeting
are now mandatory. Feature remains off pending validation. No shared
production crash experiment is authorized. Fresh advise owed before act.

## Review disposition

Astra round 2 accepts (`reviews/2026-12-10-astra-2-advise.md`). Its editorial
notes were applied without changing the accepted gates: effective versus
original names, authority/inventory order, capacity-free stop/dispose, generic
VM cap exception, fixture dependency, H1–H4 and id-selected recovery commands.
No new architecture decision or fresh review required for this residue.
All implementation/spike boxes remain owed. Fixture `.6` is still open.
