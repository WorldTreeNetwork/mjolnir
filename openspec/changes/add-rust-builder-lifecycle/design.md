# Design — add-rust-builder-lifecycle

Draft for independent review. Decisions are numbered D1–D11 and are the
same numbers as in [ADR 0022](../../../docs/decisions/0022-rust-builder-lifecycle.md).
Fable 5.2 drafted this design; Sol reconciled it with orchestrator steer.
Decisions below incorporate root DECISION 2–4; none await reviewer product selection.

## What exists, and the gap

| Need | What the substrate has today | Gap |
|---|---|---|
| Owner binding | `owner_id` stamped at spawn from the JWT `sub` (or `X-Owner-Id` on the operator socket); `Mjolnir.Policy.VM` and `authorize_vm` / `authorize_record` deny with `404` | none |
| Find "my builder" | VM ids and opaque `metadata` labels | no stable name, no uniqueness |
| Workspace survives restart | rootfs subvolume `@vms/<id>` is preserved on every exit except a user stop; ADR 0014 reattaches a living guest after a BEAM restart | none |
| Release memory, keep files | `restart_policy: :never` finalizes a lost VM to intent `:stopped` with the rootfs kept; `VM.revive/1` authorizes one resume | no host-initiated park of a *healthy* VM. `VM.stop/1` on a running VM exits `:normal` and trashes the rootfs |
| One build at a time | nothing. Deploy builds are one ephemeral VM each | no lease |
| Size bounds | `deploy_build_*` clamps for deploy; spawn validates a range | no builder-specific caps, no per-owner count, no disk bound |
| Recoverable disposal | `@trash` with a metadata sidecar, 7-day retention, `POST /api/trash/:id/restore` | `VM.forget/1` (the stopped-record path) writes no sidecar, and restore always re-persists intent `:running` |
| No timer deletes a user workspace | `CILease` reclaims only records tagged `purpose=ci` and fails closed otherwise | must stay true for builders |

The design adds a thin record and three small substrate changes. It does not
add a second VM lifecycle.

## D1 — A builder is a record bound to one VM

`Mjolnir.Builder.Store` holds one JSON file per builder under
`<state_dir>/builders/`, mirrored in ETS, written atomically (write, fsync,
rename), unreadable files quarantined. The same shape as
`Mjolnir.StateStore`.

Record fields:

- `builder_id` — base58, generated like a VM id. The file name.
- `owner_id` — canonical owner, as stored on the VM.
- `original_name` — `[a-z0-9][a-z0-9-]{0,39}`, retained for id addressing.
- `name` — effective owner-scoped binding, unique when non-null; disposed
  or name-conflicted records hold no binding (D9).
- `vm_id` — generated when the record is created, before the VM exists.
  The VM is spawned with `Mjolnir.VM.spawn_with_id/1`.
- `origin` — `{kind: "base", alias, pin}` or
  `{kind: "snapshot", name}`. Written once.
- `vcpus`, `memory_mb`, `disk_budget_bytes` — written once.
- `lease` — the open lease or null (D7).
- `history` — the last 20 closed leases.
- `disposed_at` — null, or the time disposal was requested.
- `last_activity_at` — informational only; never drives an idle timer.
- `recovery` — null or durable `{reason, build_id, old_boot_at, phase}` fence.
  A non-null fence prevents successor admission through errors and restarts.
- `operation` — durable provisioning/disposal/restoring intent and reservation.
- `created_at`, `generation`.

### Authority inventory and quarantine (R2)

Startup admission remains globally closed until the entire builder directory
has been enumerated and every authoritative JSON validated and indexed.
Unreadable directory, malformed/unreadable file, duplicate identity/VM/name
binding or incomplete inventory marks the whole store `unavailable`. Quarantine
preserves original bytes plus path/reason, and a durable quarantine marker in
that authority directory; it does not remove the evidence that blocks startup.
The marker survives subsequent restarts, even if the original file was moved.
A failed quarantine/marker write itself leaves startup unavailable. Unknown
owner/name/lease cannot safely be reserved selectively, so every new builder
mutation, lease acquire/release and capacity/name reuse refuses retryably with
`builder_store_unavailable`. Read/list also reports unavailable rather than
empty/not-found. No VM is killed, trashed, resumed or recreated automatically
on the basis of unreadable builder authority. Existing guests may continue.

Runtime write/fsync/read failures invalidate the coordinator's inventory and
close the same admission gate; uncertain durable success is never treated as
absence. Automatic recovery may not clear a quarantine marker. An operator
must recover every missing authority from validated original/backup data,
reconcile names/VM ids/reservations and positively settle possible outstanding
execution, then perform explicit store repair/reload. Only a complete validated
inventory with every quarantine marker explicitly resolved reopens admission.
Removing corrupt bytes alone is not recovery. Raw VM labels never repair
identity authority. Existing generic authorized VM operations keep working.

Why a separate store and not VM `metadata`: the VM record's `runtime` map
is rebuilt on every boot (`build_running_record/1`), so a lease kept there
is lost on resume. `metadata` is documented as opaque labels the caller
sets, so it cannot be the authority for identity. The StateStore record is
deleted on a user stop, and the builder must still be nameable while its
rootfs sits in `@trash`.

The builder's VM carries labels `purpose=builder` and
`builder=<builder_id>` for display in `mj list`. Nothing reads those labels
to grant anything. A caller who sets them on an ordinary spawn gets an
ordinary VM.

## D2 — State is derived from the VM

The record does not store "running" or "stopped". Status is computed on
read; a durable operation/recovery fence takes precedence as `recovering`:

| Observation of `vm_id` | Reported state |
|---|---|
| `disposed_at` set, rootfs in `@trash` | `disposed` (with `reaps_at`) |
| completed disposal, positively absent rootfs/trash/VM | record removed only after known reap; unknown lookup retains record |
| disposal/restoring intent still in flight | `recovering`; finish operation before ordinary derivation |
| VM GenServer registered, guest ready | `running` |
| VM GenServer registered, not ready | `starting` |
| StateStore intent `:running`, no GenServer | `starting` (Reconcile owns it) |
| StateStore intent `:stopped` | `stopped` |
| StateStore intent `:failed` | `failed` |
| No StateStore record, rootfs in `@trash`, `disposed_at` null | `disposed` (the owner used `mj kill`); `disposed_at` is set on this read |
| No StateStore record, no rootfs anywhere, `disposed_at` null, record younger than the boot timeout | `starting` (create in flight) |
| Same, older than the boot timeout | `unprovisioned`; the next ensure spawns `vm_id` again |

One fact has one owner. VM liveness and intent belong to `Mjolnir.VM`,
`Mjolnir.StateStore` and `Mjolnir.Reconcile`. Trash belongs to
`Mjolnir.BTRFS`. The builder record owns name, bounds, origin and lease.
That is why the generic VM routes need no builder-specific refusals.

## D3 — Origin: OS base or toolchain snapshot

Ensure takes `base` (a catalog alias or pin) or `toolchain` (a snapshot
name), not both. Neither given means the host's default base
(`ubuntu-24.04`). A base alias is resolved once and the pin is recorded on
the record. A snapshot is checked with the existing
`Mjolnir.Policy.Snapshot` read rule for the caller. A memory snapshot is
refused, as spawn refuses it today.

The origin is used once, to clone the rootfs. After that the builder has
its own subvolume and never follows the alias or the snapshot. Rebuilding a
base or replacing a toolchain snapshot does not change an existing builder.

ADR 0009 D1 holds: this change adds nothing under `@base/`. What a
toolchain snapshot contains, how it is built and whether an operator can
publish one that several owners may read are `mjolnir-fj6y.2`.

## D4 — Auth is the VM's auth

| Route | Scope | Owner rule |
|---|---|---|
| `PUT /api/builders/:name` | `vms:spawn` | name is looked up under the caller's owner id |
| `GET /api/builders`, `GET /api/builders/:name` | `vms:read` | list is the caller's own |
| `POST /api/builders/:name/stop` | `vms:stop` | owner |
| `POST /api/builders/:name/start` | `vms:spawn` | owner |
| `DELETE /api/builders/:name` | `vms:stop` | owner |
| `POST /api/builders/:name/restore` | `vms:spawn` | owner |

The name is resolved inside the caller's owner namespace, so another
owner's name is simply not found: `404`, no existence leak. The operator
principal (`localhost`, the Unix socket) must send `X-Owner-Id`, as
`POST /api/vms` requires today, and then acts in that owner's namespace. A
`sites_token:` principal is refused, as `Policy.VM` refuses it. Biscuit
capability tokens are not accepted on builder routes in this change.

## D5 — Bounds

Host config, all under `:mjolnir`:

| Key | Default | Meaning |
|---|---|---|
| `builder_enabled` | `false` | routes on |
| `builder_default_vcpus` / `builder_max_vcpus` | 4 / 6 | per builder |
| `builder_default_memory_mb` / `builder_max_memory_mb` | 8192 / 16384 | per builder |
| `builder_max_per_owner` | 2 | records not disposed |
| `builder_max_running` | 2 | host-wide, counts `running` and `starting` |
| `builder_disk_budget_bytes` | 64 GiB | exclusive bytes of the rootfs |
| `builder_host_free_floor_bytes` | 20 GiB | free space on `btrfs_root` |
| `builder_max_build_seconds` | 14400 | lease deadline ceiling |
| `builder_disk_measurement_max_age_seconds` | 300 | stale/unknown measurements refuse admission |

A size above the maximum is refused with `422` and names the maximum. It is
not clamped: a builder is a durable object whose size is written once, and
ensure has no progress stream in which to report a clamp (the deploy
builder clamps because it has one). `builder_max_per_owner` and
`builder_max_running` refuse with `409` and name the bound.
`builder_max_running` refuses create and start; it never stops a running
builder.

A builder is spawned with no `extra_mounts`, no published ports and
`restart_policy: :never`. Those are not request fields.

Disk is not enforced by BTRFS quota groups. Qgroups are not enabled on this
filesystem and their accounting cost grows with snapshot count, which this
host has a lot of. The budget is checked, not capped: a periodic
`BTRFS.du_usage/1` of the rootfs records `disk_used_bytes` and
`disk_measured_at` on the builder, and a new lease is refused when the last
measurement is over the budget or host free space is under the floor.
Unknown or older-than-300-second rootfs measurements or host free-space
measurements fail closed as `builder_disk_measurement_unavailable`, trigger
an asynchronous bounded refresh, and return a retryable refusal. Measurement
failures never become zero bytes. Status exposes age and error. No request
waits on an unbounded scan. Measurements have a configurable deadline;
expiry leaves admission refused until a fresh successful observation.
Nothing is deleted to make room. This is admission only, not an ENOSPC
prevention guarantee. See H2.

A single host-local Builder coordinator serializes all record transitions,
including different names/owners, with count checks and durable reservation
in the same critical section. Starting/unprovisioned reservations consume
capacity until failure is positively resolved; unknown state counts against
limits. A per-name request-process Registry lock alone is insufficient.
VM work runs outside this coordinator; its durable reservation remains until
settlement. Disk refresh is also asynchronous, with generation checks.
Generic VM routes remain available; these bounds govern builder admission,
not a new cap on generic VM operations. Configured values are initial
unverified defaults; the feature is disabled until validation.

## D6 — Stop is a park; start is the existing resume

`Mjolnir.VM.park/1`, new, for a running Linux VM:

1. Write the StateStore record with intent `:stopped`.
2. Ask the guest agent to `sync` and power off, with a short deadline.
3. Stop the VM's scope (the existing teardown), keeping the rootfs.

Step 1 first is what makes it crash-safe. If the BEAM dies after step 1,
`guest-lifetime` already says what happens: intent `:stopped` with a live
scope means stop the scope and do not boot ("Interrupted stop finishes").
Park completion must confirm owned scope death and full teardown before
returning stopped; errors retain stopped intent and the builder fence.
The VM process must exit on a reason that `preserve_rootfs?/2` keeps, and
`terminate_owned/2` must not delete the `:stopped` record.

Start is `Mjolnir.VM.revive/1` unchanged: it stamps the one-shot revive
token and flips intent to `:running`, and Reconcile resumes the VM from its
rootfs. No second boot path.

Why `restart_policy: :never`: a builder with no client holds up to 16 GB.
After a host reboot or a hypervisor crash any build in flight is dead
already, and the next ensure resumes the builder in a few seconds. With
`:always` the host would bring every builder back up after a reboot and
hold their memory with nobody asking. A BEAM restart alone does not stop a
builder either way (ADR 0014 reattaches the living scope).

`:never` also means a builder never goes dormant
(`Admit.dormancy_reason/1`). That is wanted: dormancy moves the state into
`@snapshots/dormant-*` and trashes the rootfs, which is a second place for
a workspace to live.

Freeze (`mj freeze`) is not used. It writes guest RAM to disk, up to 16 GB
per park, to preserve processes a builder does not need to keep.

## D7 — The build lease

`Mjolnir.Builder.Lease` is an Elixir API, consumed by `mjolnir-fj6y.3`.
This change exposes no HTTP route that takes a lease, so a client cannot
hold one with no build behind it. The lease is visible in builder status.

Lease fields: `build_id` (server-generated), `request_id` (caller's
idempotency key, required), `holder` (the authenticated principal),
`acquired_at`, `deadline_at`, `boot_at` (the VM record's `last_boot_at`
when the lease was taken).

- **Acquire** needs state `running`, no open lease, the disk checks of D5.
  It returns the lease.
- **Same `request_id` again** while that lease is open returns the same
  lease and `build_id`. A reconnecting client learns its build is still
  running and starts nothing. If that `request_id` is in `history`, acquire
  returns the closed lease and its outcome and opens nothing.
- **Different `request_id`** while a lease is open is `builder_busy` with
  the open `build_id` and `acquired_at`. There is no queue.
- **Release** records an outcome: `succeeded`, `failed`, `cancelled`,
  `timed_out`. Only the execution layer releases, by `build_id`.
- **Interrupted.** Observe the VM record and VmmScope, not just the
  GenServer. A scope observation `unknown`/`foreign` or missing registration
  with a potentially live scope fences admission. A boot-id change proves
  old execution dead only after the previous owned scope is confirmed gone;
  host boot-id change also proves old host processes gone. Terminal settlement
  needs confirmed owned scope death, or execution-layer process-tree death
  proof on ordinary release. Never infer death from stopped intent alone.
- **Deadline.** First persist `recovery` with reason `timed_out`, old boot
  identity and build id, retaining the lease as fenced. Stop the owned VM
  scope through the existing out-of-mailbox VmmScope mechanism, with intent
  `:stopped` persisted first. Confirm scope inactive/gone and all owned
  processes dead before archiving the lease as `timed_out` and clearing the
  fence. On any error keep the fence and retry recovery on startup/tick.
  Restart is an explicit revive after proven termination; failures may leave
  it stopped. No reliance on guest response. A crash at any step repeats
  this recovery idempotently; it never opens a lease merely because the
  deadline outcome was recorded. This bounds admission even when a wedged
  guest cannot be killed promptly; it does not promise a hard kill time.

The lease serializes execution-layer builds, not owner shell access.
The owner may still `mj connect` and `mj exec`. Stop/dispose refuse an open
lease without force. Force first persists an `interrupted` recovery fence;
only proven scope death permits closing it and subsequent admission.
Release requires the downstream execution layer to have waited for the
entire build process tree to exit; a cancellation/timeout request alone
cannot release a lease. All lease decisions run in the coordinator.

## D8 — Retention: one unit, the builder's life

Source roots, Cargo registry and git caches, `target/`, Bun caches and
build outputs all live in the builder's rootfs subvolume. They are one
retention unit:

- kept while the builder exists, across stop, start, BEAM restart and host
  reboot;
- never pruned by a timer in this change;
- on disposal, kept in `@trash` for `:trash_retention_seconds` (7 days),
  then gone;
- not copied off the host (`mjolnir-qwp` is open). Durable across
  restarts, not across loss of the disk.

An output that must outlive the builder is downloaded (`mjolnir-fj6y.3`).
The directory layout inside the rootfs is `mjolnir-fj6y.3` and `.2`; this
change only fixes that it is inside the rootfs and nowhere else. An owner
may still take an ordinary `mj snapshot create` of the builder's VM; that
snapshot is theirs under the existing snapshot rules and is not part of the
builder.

Exit test: the owner leaves with their data by downloading outputs; the
source of record is their own checkout; no key lives only in the builder.

## D9 — Disposal and restore

Dispose is the existing recoverable path, with one repair.

- Running builder: park and confirm death first, then forget with sidecar.
  Generic `VM.stop/1` remains available; its existing recoverable sidecar is
  observed by the builder on the next settlement.
- Stopped or failed builder: `Mjolnir.VM.forget/1`, which today trashes
  with no sidecar. It gains a `metadata:` option so the sidecar is written
  here too.

The retention is `:trash_retention_seconds`. `:ci_trash_retention_seconds`
(24 h) must not apply: the builder VM's `purpose` label is `builder`, never
`ci`.

Restore, inside the window: `Mjolnir.Storage.restore_from_trash/1` moves
the subvolume back to `@vms/<vm_id>` and re-persists the record. It writes
intent `:running` today. Add a backwards-compatible `intent: :stopped`
option to Storage restore, applied before reconciliation is kicked, so the
builder route never depends on a later correction to prevent boot. Remove
stale revive tokens in this mode. The builder route clears `disposed_at`
only after restore succeeds and reports `stopped`. Restore is refused with `409 builder_name_taken` if the owner
has since created a live builder with that name, and counts against
`builder_max_per_owner`. Live names win normal lookup. Disposed records
retain builder_id and remain visible in list output; restoring one requires
`builder_id` in the restore body (CLI `--builder-id`). The owner and original
name must match that id. New ensure may reuse a disposed name, allocating a
new builder/VM id; restore of the old id refuses while the newer name is live.
The old record is never overwritten. Reaping removes only positively absent
trash/rootfs records after a completed disposal, never on lookup errors.

### Generic restore and name conflict (R1)

The coordinator performs a full known-record VM/trash observation before every
name/capacity admission, not just a lookup of the requested name. Observations
and name-index/capacity settlement are serialized with ensure reservations.
A generic restore/revive is allowed without a builder-specific gate and is
settled when observed; its caller must not assume builder state changed until
settlement. No generic-operation cap is introduced.

If a disposed VM's rootfs has returned to `@vms`, that original builder_id and
VM id remain paired. Clear its disposal marker only on positive evidence of
successful restore; preserve/settle any old lease by D7 death-proof rules.
If no newer live reservation holds its original name, atomically reacquire the
name and account it as an ordinary restored builder. If another live builder
holds the name, the restored old record becomes `name_conflict`: preserve its
`original_name`, set effective name binding to null, and return its builder_id,
vm_id, conflict holder and observed VM state in owner-scoped list/info.
It counts as non-disposed against per-owner capacity; any live/starting/unknown
scope counts against running capacity. It never shares the newer builder's
name binding and never grants a build lease while conflicted. If generic
operations already exceed a limit, refuse further builder admissions and leave
both workspaces alone. No automatic disposal, rename or overwrite occurs.

The owner addresses the conflict by its builder_id using `--builder-id` on
info/stop/rm (API optional `builder_id` selector with matching owner and original
name). This selector cannot grant a lease/start/ensure on a conflicting record.
Generic VM access remains available. Once the newer name holder is explicitly
disposed, the next serialized inventory settlement may reacquire the original
name for the restored record; no new VM is allocated. Concurrent ensure either
reserves the newer name first (old record becomes conflict) or observes and
reuses the restored old record; it cannot publish two effective bindings.
If two restored conflicts compete for a free name, lowest `(created_at,
builder_id)` wins deterministically; the rest stay explicitly addressable.
This conflict state is a reconciliation outcome, not a rename feature.

After the trash is reaped the record is deleted on the next read or sweep.
The lease history goes with it.

## D10 — Explicit stop only

No automatic idle park in v1. Direct sessions cannot reliably be observed.
No activity hooks or timer enter Health.Monitor or existing VM routes.
CILease remains fail-closed for non-CI VMs; builder purpose is never `ci`.

## D11 — One order, every route

Every builder route runs these steps in this order:

1. Authenticate, check scope and D1 full-authority availability. Resolve
   owner-scoped selectors only after D9 inventory settlement, never using
   a stale effective name binding.
2. Enter the single Builder coordinator: claim the builder and atomically
   reserve global/owner capacity for create/start/ensure/restore/acquire only.
   Read/stop/dispose by id never fail just because capacity is exceeded.
   Conflicting transition refuses with
   `409 builder_transition_in_progress`; unrelated admissions serialize.
3. Observe VM/owned scope and settle according to D7 death proof; retain
   uncertain fences. Finish interrupted provisioning/disposal/restore.
4. Check the route's precondition (bounds, lease, `force`).
5. Write the builder record.
6. Call the one existing VM function for this route.
7. Reply with the derived state.

The record is written before the VM call, so a crash between 5 and 6
leaves a record that says what was intended, and step 3 of the next request
or the startup sweep finishes it forward.

| Route | 5: record write | 6: VM call | Lease after | Rootfs after | Crash between 5 and 6 |
|---|---|---|---|---|---|
| ensure, new | create with `vm_id` | `spawn_with_id` from origin | none | new clone at `@vms/<vm_id>` | `unprovisioned`; next ensure spawns the same id |
| ensure, exists and running | `last_activity_at` | none | unchanged | unchanged | nothing to finish |
| ensure, exists and stopped | `last_activity_at` | `revive` | none | unchanged | still `stopped`; repeat |
| ensure, only disposed exists | create distinct record/reservation | spawn new VM id | none | old rootfs stays in trash | old record retained by builder_id |
| start | `last_activity_at` | `revive` | none | unchanged | still `stopped`; repeat |
| stop | stopped operation; recovery fence if force | park and confirm scope death | fenced until proof | unchanged | finish stopped operation |
| dispose | disposing operation, fence if force | park/prove dead then trash with sidecar | fenced until proof | in `@trash` | step 3 completes disposal |
| restore | restoring intent, keep disposal marker | restore with stopped intent; then clear marker | none | back at `@vms/<vm_id>` | persisted restoring intent finishes forward |
| lease acquire | `lease` | none | open | unchanged | — |
| lease release | `lease` → `history` | none | none | unchanged | — |
| deadline / forced stop | durable recovery fence; retain lease | park/terminate owned scope and prove death, then archive lease | fenced until proof | unchanged | recovery retries; successor refused |

Events with no builder route, which D2 absorbs:

| Event | Lease after | Rootfs after | Reported |
|---|---|---|---|
| BEAM restart, scope alive | unchanged (same `last_boot_at`) | unchanged | `running` |
| Host reboot or hypervisor crash | `interrupted` | unchanged | `stopped` |
| `mj kill <vm_id>` by the owner | `interrupted` | in `@trash` | `disposed` |
| `mj trash restore <vm_id>` | D7 death-proof settlement | back | observed VM state or `name_conflict`; serialized identity/accounting settlement |
| `mj revive <vm_id>` | none | unchanged | `starting` |
| Reconcile retires the VM | `interrupted` | unchanged | `failed` |

On the ensure-versus-existing mismatch: ensure on an existing builder with
a different origin or size is `409 builder_exists_different` and returns
the stored values. Ensure never mutates an existing builder's origin or
size.

## Unverified hypotheses

- **H1 `builder-park-resume`** — A healthy running Linux VM with
  `restart_policy: :never` can be parked by writing intent `:stopped`,
  powering the guest off and stopping its scope, and then resumed by
  `VM.revive/1` with the same VM id, the same rootfs and files written just
  before the park intact. Confidence: medium. Finalize-to-`:stopped` and
  revive are built and used; a host-initiated park of a healthy guest is
  new, and `terminate_owned/2` has to leave the `:stopped` record alone.
  Verification: on a dedicated isolated Linux KVM/BTRFS test instance with no unrelated workloads, spawn a `:never`
  VM, write a file, park, restart `mjolnir`, confirm no boot, revive,
  confirm the file and the id. Also kill the BEAM between step 1 and step 3
  once. Synthesis: `openspec/changes/add-rust-builder-lifecycle/spikes/park-resume.md`.
- **H2 `builder-du-cost`** — `BTRFS.du_usage/1` on a rootfs holding a warm
  Rust workspace (20 GB or more, 500 000 files or more, many reflinked from
  the origin) finishes fast enough to run off the request path on a
  five-minute cadence without starving host I/O. Confidence: low to medium.
  Verification: measure on that dedicated test instance against a real identikey-desktop
  `target/`. If it is too slow: measure less often and stamp the age, or
  measure only at lease release. The contract already only promises a
  check against the last measurement. Synthesis:
  `openspec/changes/add-rust-builder-lifecycle/spikes/du-cost.md`.
- **H3 `builder-trash-roundtrip`** — A stopped builder disposed through
  `VM.forget/1` with the new sidecar and then restored comes back with a
  StateStore record, ends `stopped` and is not booted without a revive.
  Confidence: medium. `restore_from_trash/1` writes intent `:running` and
  kicks Reconcile, and the claim rests on Reconcile finalizing a `:never`
  record that has no revive token. Verification: integration test on the
  dedicated test instance; require stopped intent before any reconcile kick,
  not a race to correct running intent afterwards. Synthesis:
  `openspec/changes/add-rust-builder-lifecycle/spikes/trash-roundtrip.md`.

## Alternatives not taken

- **Plain `mj spawn` plus labels, no record.** No uniqueness, no lease that
  survives a boot, no name while the VM is in trash.
- **Dormancy as the stop.** Guest-initiated, needs an attestation to wake,
  and moves the workspace into a dormant snapshot.
- **Freeze as the stop.** Writes the guest's RAM to disk every time.
- **Reuse the deploy builder's layer chain.** Content-addressed snapshots
  per step are the opposite of one mutable `target/` that stays warm, and
  `mjolnir-nxtw` is unfinished.
- **A lease with a renewal heartbeat, as CI has.** A heartbeat that expires
  means a network partition ends a build that is running fine. The lease is
  bound to the VM boot and a deadline instead.
- **A queue behind a busy builder.** A queued build against a workspace the
  owner is about to re-sync builds the wrong tree. Refuse and let the
  client decide.

## Settled direction and constraints

See `steer.md` and root DECISION 2–4. Restart never; refuse busy/oversize;
no idle park; admission-only disk budget; force recovery fenced until death;
generic VM operations supported; defaults unverified and feature off.

Additional state: `name_conflict` as D9; startup `builder_store_unavailable` is
a global authority gate, not a per-VM disappearance. D9 name conflicts
supplement the D2 state table and never imply a missing workspace.

Prospective act write constraints (exact files or new module directories):
- `openspec/changes/add-rust-builder-lifecycle/`
- `docs/decisions/0022-rust-builder-lifecycle.md`
- `lib/mjolnir/builder.ex`, `lib/mjolnir/builder/`
- `lib/mjolnir/vm.ex`, `lib/mjolnir/storage.ex`, `lib/mjolnir/application.ex`
- `lib/mjolnir/api/router.ex`, `lib/mjolnir/api/builder.ex`
- `config/config.exs`, `config/runtime.exs`
- `native/mjolnir_client/src/main.rs`, `native/mjolnir_client/src/builder.rs`
- `test/mjolnir/builder/`, `test/mjolnir/builder_test.exs`,
  `test/mjolnir/builder_api_test.exs`, `test/mjolnir/builder_substrate_test.exs`
- `docs/runbooks/rust-builder.md`

No living specs, README, LEARNINGS or agent instructions. No production
mutations. The isolated infrastructure prerequisite is a spike gate;
macOS mocks cannot establish KVM/BTRFS/crash behavior.

## Preparation after Astra round 1 (2026-12-10)

Root/node notes reread. R1 settles generic restored identity/name/capacity
without destructive repair or changing generic VM authorization. R2 closes all
builder admission until complete authority inventory and explicit quarantine
repair; uncertain authority never grants permission. This changes gates and
needs a fresh Astra recheck; Fable draft authorship remains, Sol owns amendments.
Root DECISION 5 / fj6y.6 fixture is now a dependency for spikes/act. No old
Framework SSH retries or shared production mutation. Wait for fixture evidence.
