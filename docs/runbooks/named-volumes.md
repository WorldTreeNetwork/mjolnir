# Persistent volumes for Linux VMs

A named volume belongs to an account on one Mjolnir host. It survives killing
a VM, replacing a release and deleting VM snapshots. Create the volume before
spawning or deploying. A missing name fails the request.

## Quick start

Use the same profile and host for every command. The examples use the `mj`
alias for the `mjolnir` executable.

```sh
mj volume create study --quota-gib 16
mj spawn --workspace study
# Save a notebook under /workspace and flush outstanding writes.
mj volume snapshot study baseline
mj volume fork baseline experiment
mj volume list
mj spawn --workspace baseline --workspace-mode ro
mj spawn --workspace experiment --scratch-gib 8
```

Stop the original writer before attaching `study` writable from another VM.
The experiment can run alongside it. Snapshot and fork take source first,
destination second. Both operate on the host's current filesystem view.
Save and quiesce the application first for application-consistent snapshots.
Each snapshot is a read-only Btrfs subvolume. A fork from a live volume or
snapshot is a writable copy-on-write subvolume with its own lock and quota.

Names match `[a-z0-9][a-z0-9_-]{0,62}`. Names are unique within the owner's
namespace. The operator socket requires `--owner <canonical-base58-XID>`.
Authenticated HTTP requests use the signed-in account.

## Research layout

| Guest path | Lifetime and contents |
| --- | --- |
| `/app` and release root | Disposable build output and installed runtime |
| `/workspace` | Named volume for notebooks, code, notes, small outputs and references to dataset versions |
| `/data` | Optional separate named volume, always exported read-only to the consumer |
| `/scratch` | Private Btrfs subvolume per VM, reused on cold resume and discarded on normal removal or replacement |

A data steward can create `raw` with repeatable `--reader <researcher-XID>`
flags, then use `mj spawn --workspace raw` under the steward's account for
the single ingestion writer. A researcher runs the following under their own
account.

```sh
mj spawn --workspace study --data raw --data-owner "$STEWARD_XID"
```

The reader grant only authorizes a read-only data attachment. It conveys no
right to snapshot, fork or attach the steward's raw volume as a workspace.
Keep the raw bytes in that volume and record immutable version identifiers in
the notebook. A workspace snapshot never follows the separate mount or pins
the raw extents. Files explicitly copied into the workspace become part of it.
Live readers can see data change. A workspace fork does not freeze the feed.

## Deploy

Add a top-level table to `mjolnir.toml` after the ordinary Linux build and
service settings. The deploy owner must own the workspace. Omit `data_owner`
for a dataset owned by the same account. Omit both data settings when unused.

```toml
steps = ["./build.sh"]
start_command = "./serve.sh /workspace"
port = 8080

[volumes]
workspace = "study"
mode = "rw"
scratch_gib = 4
data = "raw"
data_owner = "REPLACE_WITH_STEWARD_XID"
```

Only the service receives these mounts. The build VM and release snapshot
stay independent. The boot agent mounts and verifies each source, filesystem
type and mode. The systemd service repeats the checks before every start.
Deploy also waits up to 20 seconds for the configured TCP port on loopback.

The unit sets TMPDIR, XDG_CACHE_HOME, UV_CACHE_DIR, PIP_CACHE_DIR,
PYTHONPYCACHEPREFIX and UV_PROJECT_ENVIRONMENT under `/scratch`. Direct
downloads to `/scratch/downloads`, create other virtualenvs under
`/scratch/venvs`, and set DuckDB's `temp_directory` to `/scratch/duckdb`
on each connection. These are application settings. Mjolnir cannot redirect
arbitrary writes made inside `/workspace`. Plain interactive spawns get the
mounts and can set their own environment.

Replacing a service using the same writable workspace incurs downtime.
After the build, Mjolnir checks for other registrations, stops the old unit,
syncs the guest and parks the old VM with its root and state record intact.
A successful cutover retires that root. A failed boot, unit start, readiness
check or registry update tears down the candidate and resumes the previous
VM. An unconfirmed custom-domain route also triggers a conditional registry
restore. **Rollback restores the service, not the contents of the volume.**
Take a named snapshot before migrations.

If the host or deploy process dies during handoff, inspect the app registry,
VM records and live scopes before intervening. A parked VM has stopped intent.
Stop any abandoned candidate, then revive the previous VM by ID if it is still
the registered release. Check the route and service before retrying. A failed
recovery can require operator intervention. Never replace or unlink a live
volume's metadata file to clear a lock.

## HTTP API

`GET /api/volumes` requires `vms:read` and returns the owner's metadata list
under `result`. `POST /api/volumes` requires `vms:spawn` and returns the
created metadata under `result`. Use one of these JSON bodies.

```json
{"action":"create","name":"study","quota_gib":16,"readers":[]}
```
```json
{"action":"snapshot","source":"study","name":"baseline"}
```
```json
{"action":"fork","source":"baseline","name":"experiment"}
```

The `action` defaults to `create`. Derived volumes inherit the source quota
unless given a larger limit. Reader grants are per volume. Use `X-Owner-Id`
on the operator socket. Add the following object to `POST /api/vms` for a
regular Linux guest. VM info exposes the logical names under `config.volumes`.

```json
{"volumes":{"workspace":"study","mode":"rw","scratch_gib":4,"data":"raw"}}
```

Only `workspace` is required. Mode defaults to `rw`. Attach snapshots with
`ro`. An active writer normally returns HTTP 409 with `volume_busy`.
A racing launch can instead fail during scope startup. A host flock held
by the VM scope excludes a second writer even when the orchestrator restarts.
The host exports read-only shares from a private read-only bind mount.
Changing guest mount flags cannot make that export writable.

## Host requirements and limits

Use the root-run Linux service with Cloud Hypervisor, virtiofsd, util-linux
(including flock, unshare and mount), btrfs-progs and full Btrfs quota
accounting enabled on the configured Btrfs root. Guest images need the
Mjolnir agent, virtiofs, mount, mountpoint, flock and findmnt. Deploy also
uses systemd, bash and timeout. Keep host mount allowlists disjoint from
managed storage.

Volumes live at `@volumes/<SHA256-of-owner>/<name>/tree` with host-only
metadata beside the tree. Scratch lives under `@volumes/.scratch`. The
referenced-byte qgroup limits default to 16 GiB per volume (1–4096) and
4 GiB per scratch (1–128). Creation and attachment require successful quota
setup. Shared extents count toward each referencing volume. These limits do
not reserve space or cap an account's aggregate usage. Monitor free space
and qgroup consistency. Automatic pruning and API deletion of named volumes
are unavailable. Inspect abandoned staging and scratch directories after
unclean host failures.

This feature supports regular Linux guests. Memory freeze, microkernels,
unikernels and CLI dev targets are outside this interface. Backups and
cross-host replication are separate work. No blob door participates in the
write path.

## Verification

Run `mix test test/mjolnir/volumes_test.exs` for portable tests. On an isolated
Linux test host with a provisioned test base, KVM, quota-enabled Btrfs and at
least 3 GiB free, run the real guest test below. It fills two 1 GiB quotas,
attempts guest-side read-write remounts and checks replacement and fork isolation.

```sh
mix test --include integration --include needs_btrfs test/mjolnir/volume_linux_test.exs
```
