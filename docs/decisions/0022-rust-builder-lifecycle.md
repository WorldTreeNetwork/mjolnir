# ADR 0022 — Rust builder lifecycle

**Status:** Accepted architecture (Astra round 2, 2026-12-10). Activated under root grant; implementation remains gated by isolated fixture and H1–H4 spikes. Nothing here is built.
**Date:** 2026-12-10
**Change:** [`add-rust-builder-lifecycle`](../../openspec/changes/add-rust-builder-lifecycle/proposal.md)
**Node:** `mjolnir-fj6y.1` (epic `mjolnir-fj6y`, rust-build-server)
**Builds on:** [ADR 0009](0009-base-image-catalog.md) (no toolchain as base), [ADR 0014](0014-guest-outlives-orchestrator.md) (a guest outlives the orchestrator).

Full argument:
[`openspec/changes/add-rust-builder-lifecycle/design.md`](../../openspec/changes/add-rust-builder-lifecycle/design.md).

## Context

The intention is a reusable private build machine: ask once, sync source,
build, download, come back later to a warm workspace. The first customer is
identikey-desktop on Linux x86_64. Mjolnir already owns VMs per owner,
keeps a rootfs across restarts, finalizes a `restart_policy: :never` VM to
`:stopped` with its rootfs, and soft-deletes to `@trash`. It has no name
for a builder, no host-initiated stop that keeps the rootfs, no rule for
two builds in one workspace, and no bounds for a VM that lives for weeks.

## Decision

1. **A builder is a record bound to one VM.** `Mjolnir.Builder.Store`
   keeps `{owner, name}` → one VM id, with origin, size, disk budget, lease
   and lease history. The VM id is chosen when the record is written and
   the VM is spawned with that id. VM labels are for display and grant
   nothing.
2. **State is derived from the VM.** The record does not store running or
   stopped. Liveness and intent stay with `Mjolnir.VM`, the StateStore and
   Reconcile; trash stays with `Mjolnir.BTRFS`. The existing VM routes keep
   working on a builder's VM and the builder routes report what they did.
3. **OS bases and toolchain snapshots stay separate.** A builder is cloned
   once from a declared OS base (pin recorded) or from a filesystem
   snapshot under `@snapshots/`. No `@base/` entry is added for a
   toolchain. A builder never follows its origin afterwards.
4. **Auth is VM ownership.** Existing `vms:*` scopes and the existing owner
   comparison. Names resolve inside the caller's owner namespace, so a
   foreign builder is `404`. No new scope or principal.
5. **Bounds are host config and refuse, they do not clamp.** Default and
   maximum vCPUs and memory, builders per owner, running builders per host.
   Disk is a checked budget on measured exclusive bytes plus a host
   free-space floor; it refuses the next build and deletes nothing. No
   qgroups. A builder has no extra host mounts and no published ports.
6. **Stop is a park.** A new `VM.park/1` writes intent `:stopped`, then
   powers the guest off and stops the scope, keeping the rootfs. Start is
   the existing `VM.revive/1`. Builders run `restart_policy: :never`: a
   host reboot leaves them stopped until the owner asks. Dormancy and
   freeze are not used.
7. **One build lease per builder.** Refuse when busy, no queue. Idempotent
   on the caller's request id, for open and for closed leases. Bound to
   the VM boot it was taken on: a boot or a stop closes it as
   `interrupted`. A deadline persists a recovery fence, terminates the owned VM scope and
   proves old process death before archiving it as `timed_out`;
   which holds even when the guest is wedged. No renewal heartbeat. The
   lease is an Elixir API for the execution change; this change exposes no
   route that takes one.
8. **One retention unit.** Source, caches and outputs all live in the
   builder's rootfs and live as long as the builder. No timer prunes them.
   Durable across restarts, not across loss of the disk.
9. **Disposal is the existing recoverable path.** Soft-delete to `@trash`
   with the record sidecar, standard retention, restore to the same VM id.
   The stopped-record path gains the sidecar it lacks today.
10. **Explicit lifetime.** No automatic idle park because direct sessions
    cannot be observed reliably. The CI lease never applies to builders.
11. **One order for every route.** Authorize, claim the builder, settle the
    lease against the VM, check, write the record, call one existing VM
    function, reply. The record is written before the VM call and an
    interrupted step is finished forward.

## Consequences

- One new substrate primitive (`VM.park/1`) and one option on
  `VM.forget`. No change to Reconcile, CILease, the deploy builder or the
  catalog.
- Two stores name the same VM. The derived-state rule is what keeps them
  from disagreeing: the builder record never asserts VM state.
- A build can exceed the disk budget while it runs; the bound bites on the
  next one. The host free-space floor is the guard for everyone else.
- Deadline enforcement is a VM reboot. It is blunt on purpose. The
  execution change may cancel gently first.
- Builder-route admissions use atomic cross-builder running/count reservations.
  Authorized generic VM operations can exceed those builder limits; observed
  excess refuses new builder admission without evicting existing workloads.
- The exit test holds: outputs are downloaded, the source of record is the
  owner's own checkout, no key lives only in a builder. Leaving loses the
  warm cache and the hosted machine, which is what the service is.
- Apple targets are not promised. `mjolnir-fj6y.5` kept native macOS link,
  sign, package and hardware tests local.

## Not decided here

- Source sync, build routes, logs, cancel, artifacts: `mjolnir-fj6y.3`.
- Toolchain snapshot content, pins and shared readability: `mjolnir-fj6y.2`.
- Product defaults are settled in `steer.md` under root DECISION 2–4.
  Fable authored this ADR; Sol reconciled fencing, atomic admission, explicit
  stopped restore and name reuse. Independent Astra accepted in round 2; fixture and spikes remain owed.
- Four unverified hypotheses (`builder-park-resume`, `builder-du-cost`,
  `builder-trash-roundtrip`, `builder-fencing`) that are spiked before implementation.

## Reconciliation constraints

Disk is admission only: stale/unknown/failed measurements refuse, never become
zero. No host-wide qgroups or deletion. Timeout/forced interruption persists
fencing until old scope/process death is confirmed, surviving service crashes.
Missing GenServer is not proof. Restore writes stopped intent before reconcile.
Cross-builder count/reservation and lease decisions use one coordinator.
The feature is initially off and defaults are not capacity claims. Destructive
spikes require isolated Linux KVM/BTRFS infrastructure with no unrelated work.

## Astra round 1 reconciliation

Generic restore after name reuse preserves both identities/workspaces. The
newer live record keeps the name; the old restored record is `name_conflict`,
counts resources and is inspectable/stoppable/disposable by builder_id. It
cannot lease until its name is reacquired through serialized settlement.
Unknown builder authority globally closes admission and lease mutations;
quarantine persists a blocking marker across restart. Explicit operator repair
must restore a complete validated inventory before reopening. No authority is
reconstructed from labels or deleted simply because unreadable. Sol amended
these gates following Astra's first send-back; fresh Astra round-2 recheck accepted.
Fixture dependency fj6y.6 must land before Linux crash spikes or act.
