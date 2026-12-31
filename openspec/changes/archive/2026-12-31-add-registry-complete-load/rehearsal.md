# Rehearsal of `add-registry-complete-load`

2026-12-31, 06:56 to 07:23 by the guest's clock (UTC), in the Mjolnir VM `W3VjvTTEWVYuyUiaNuHXVE` from the snapshot `gateway-restructure-test-vm-2026-12-30`: Ubuntu 24.04, systemd, 2 cores, 8 GB. Code under test: `a39be848`, which holds this change and `add-domain-edit-on-current-row`; both were rehearsed in one run, and [the other record](../2026-12-31-add-domain-edit-on-current-row/rehearsal.md) has that change's lines. No product code was changed. On the host only files under that VM's directory were written; production was no target of anything.

| Line | Result | In one line |
|---|---|---|
| RH0 | **PASS** | Release of `b66808ae` built, the registry directory copied, no `cert-requests.json`. A3 of `remove-elixir-gateway-parser` is not recorded yet, so production's commit was used |
| RH1 | **PASS** | `b66808ae` with a bad file: the `skipping` warning, no `load incomplete` line, the previous stand-in stopped |
| RH2 | **PASS** | `a39be848` with the same file: both lines, a finding of the base line check, no stop, `route: "pending"`; without the file no finding, and stopped |
| RH3 | **PASS** | The registry alone restarted: new epoch, the same stand-ins, the next redeploy stops |
| RH4 | **PASS** | `b66808ae` again, then forward again: starts, confirms, stops |
| RH5 | **PASS** | The driver stopped at the build unit, window proved, status passed, killed: four records, no activation, also after the build ended. Fresh record, journal selection and serving comparison as the plan says |

**The previous VM is a stand-in in every line**: this VM has no `/dev/kvm`. No defect of the change was found.

## Findings

| | Grade | Concerns | Finding |
|---|---|---|---|
| F1 | NOTE | the plan, registry precondition, item 2 | The earliest line of an invocation is 11 to 18 seconds later than `ExecMainStartTimestamp`; the check needs to say how far apart they may be |
| F2 | NOTE | the plan, the second read | From a slow link the time before the build unit is long, and nothing but the unit's name tells an operator when to stop the driver |
| F3 | NOTE | the plan and `release_control.py`, not this change | While a build runs, the staged tree holds a complete older release, the copy of the active one. An executable `bin/mjolnir` does not show that the build ended |
| F4 | NOTE | environment, known | `ExecStop` is refused at every activation, because the link moves first (`Invalid challenge reply`); finding F2 of the parser change's record |
| F5 | NOTE | environment | `Reconcile` retired 15 of the seeded VM records at the last controller restart, after RH1 to RH4 |

**F1.** `_SYSTEMD_INVOCATION_ID` selects what the unit's own processes wrote. The lines `Starting mjolnir.service` and `Started mjolnir.service` are systemd's and are not selected, and the release writes nothing while it boots:

| Start | `ExecMainStartTimestamp` | Earliest selected line | Apart |
|---|---|---|---|
| RH0 | 06:57:01 | 06:57:17 | 16 s |
| RH2, with the file | 06:58:55 | 06:59:08 | 13 s |
| RH2, without it | 06:59:45 | 06:59:58 | 13 s |
| RH4, back | 07:02:10 | 07:02:28 | 18 s |
| RH4, forward | 07:03:19 | 07:03:34 | 15 s |
| after the last activation | 07:07:10 | 07:07:21 | 11 s |

In every case the lines of the unit between the two times were systemd's alone (`Starting`, `Started`, and the `Stopped` of the run before). So an operator who expects the same second reads a finding that is none. A way to state it: between the start and the earliest selected line the unit has no line but systemd's. The seconds are those of this VM.

**F2.** `rsync` needed most of the 6 min 48 s between the start of the driver and its build unit here, through `mj proxy`; the first attempt of RH5 was given up in it (see RH5).

**F3.** `build-release.sh` removes the copied release (`:77`) only just before `mix release`. At 07:19:57, with the build of RH5 running, the staged tree had the new stamp in `priv/release_id` (`a39be84880fa-20261231T071034Z-47620`), and the release packaged in it had the stamp of the active one (`dr-new-a39be84880fa`). `activate` looks at its candidate for an executable `bin/mjolnir` and for `priv/release_id` (`release_control.py:279–281`); such a tree has both. From reading the code, not from a run: an activation by hand of that tree would restart the controller, and only the health check would refuse it. Whoever takes up a staged tree after an abort should first compare the stamp in `_build/prod/rel/mjolnir/lib/mjolnir-0.1.0/priv/release_id` with that of the tree. After the build ended both were equal.

**F5.** At each start `Reconcile` looks at every record of intent `running` before the stand-ins are up again, and counts a failure. The recorded run made ten starts, and at the tenth it retired the 15 records that had been there since the first: 5 stand-ins came up instead of 20. The lines RH1 to RH4 and the first three activations had all of them.

## The method

**What ran**

| Name | Build | SHA-256 |
|---|---|---|
| gateway | release, sources of `a39be848`; `native` and `systemd` are equal to `4d4d4068`, from which production's live gateway was built | `cc0707cc520cbe59bbe7d4a03dac090fb346c7ac6fe1ff651b1e8ebae90f9acd` |
| `dr-old` | `MIX_ENV=prod mix release`, `b66808ae` | |
| `dr-new` | the same, `a39be848` | |

- The controllers were built with the compile and release steps of `build-release.sh`, in separate trees; both took the compiled dependencies of an earlier rehearsal's release (same `mix.lock`) and compiled the application afresh. The gateway was built with `cargo build --release --locked`, one job.
- Both services ran as the repository's units. P1 and P2 of the serving contract held; all 26 routes of `config check` carried an endpoint, and no `untyped check` and no `veto kept` line was logged in the whole run.
- Postgres was off, `iptables` a stub, `mjolnir` had the VM's ids.

**Configuration.** Production's `gateway.toml` and drop-ins as copied for rehearsal R2a, ACME off, self-signed certificates made in the VM; 15 names of production's `apps.toml` and the test app `rehearsal` as rows of the registry: 16 rows, 17 with the app of the other change. `MJOLNIR_CERT_STORE_NAMES` and `MJOLNIR_GATEWAY_SERVING_QUERY` unset. The names of Let's Encrypt and of the Cloudflare API resolved to 127.0.0.1. During RH0 to RH4 and the readings beside the abort the VM had no way out; for the abort itself it had, because `ssh` reaches it through `mj proxy` and the build fetches packages.

**The stand-in** is the one of [the parser change's rehearsal](../2026-12-31-remove-elixir-gateway-parser/rehearsal.md): a process in `Mjolnir.VMRegistry` that answers the state read, with a `StateStore` record `running`; a normal stop ends it and removes the record. A redeploy is `Mjolnir.Deploy.Runtime.start/4` in the running release with `spawn`, `get_ticket` and `exec` replaced. "Stopped" and "kept" are read from the process itself and its record. After every start of the controller the stand-ins were started and registered again; after RH3's restart of the registry they were not.

**The certificate-store precondition** was read before each of the nine controller restarts, those of the activations among them. Before the first start no controller ran, so it was read just after. Every time: `value: :dormant, state: :dormant, requested: [], claimed: [], allow_list: [], durability: :ok`, no allow-list line in `env`, no requests file.

**The base line check** is `baseline` in `lib.sh`: the four records of the plan, the matching lines with the plan's expression, and item 4 by `Registry.list/0` in the running release against the directory.

A dry run of all scripts came first, with the gateway from before the parser change, to find faults of the scripts. It is no evidence and its logs are apart (`rec/smoke`). The fixtures of the snapshot were put back before the recorded run.

## RH0. PASS

`/srv/dr/save/rh0`: a release built from `b66808ae` (`controller-release.txt`: `/opt/mjolnir-releases/dr-old b66808ae612f`), the registry directory (16 files, `diff -r` equal), the state store. `ls /etc/mjolnir/cert-requests.json`: no such file. Started, the base line check had no finding.

## RH1. PASS

The controller stopped, `dr-spare-fixture.json` with `{"note":"rehearsal fixture, no valid record"}` put into the registry directory, `b66808ae` started:

```
06:58:27.066 [warning] Deploy.Registry skipping /var/lib/mjolnir/deploy/registry/dr-spare-fixture.json: invalid_record
load incomplete lines: 0
```

The routed redeploy of `rehearsal`:

```
generation/1 for the previous VM before the redeploy: {:ok, %{count: 0, epoch: …}}
publication 1798700321179393395410 confirmed by socket at generation 3
result ok, no route field
previous Nv7oqvyByu7NdZghkTMkJg -> Tj7oFeSuLmU1nYu11DLRwa: STOPPED (process gone), record :not_found
```

## RH2. PASS

**The fixture still there**, release `a39be848`. The journal of the invocation:

```
06:59:10.436 [warning] Deploy.Registry skipping /var/lib/mjolnir/deploy/registry/dr-spare-fixture.json: invalid_record
06:59:10.440 [error] Deploy.Registry: load incomplete (1 skipped); a routed deploy that has not yet read its write count keeps its previous VM, until the registry starts with a complete load
```

The base line check of the plan:

```
1. invocation id: not empty
2. read rc=0, nothing on stderr, 41 lines, earliest 2026-12-31T06:59:08+00:00, ExecMainStartTimestamp 06:58:55 UTC
3. matching lines: 2        id read again: the same
4. files 18, rows 17
   FINDING every file decodes to a record with an app name: ["dr-spare-fixture.json"]; its app and VM are not known
   ok      names all different and equal to the rows'
   ok      each file is the path a write of its app replaces
   ok      no two names give one path
BASE LINE CHECK: FINDING
```

The routed redeploy:

```
generation/1 for the previous VM before the redeploy: {:error, :incomplete_load}
publication 1798700373209766562203 confirmed by socket at generation 4
06:59:34.862 [warning] Deploy.Runtime: rehearsal the route is not confirmed; previous VM Tj7oFeSuLmU1nYu11DLRwa may still be running. …
result ok: route: "pending", route_detail: "the route is not confirmed; previous VM Tj7oFeSuLmU1nYu11DLRwa may still be running. Check that no route or app still uses it before mj kill Tj7oFeSuLmU1nYu11DLRwa. Until then both versions can run, including scheduled jobs against a shared database."
previous Tj7oFeSuLmU1nYu11DLRwa -> MwGyWedoX58f63nt5Az6F3: KEPT (the same process runs), record :running, state-store record unchanged: true
```

The journal has no `veto kept` and no `untyped check` line for it, so neither the veto nor an untyped gateway kept it. That no stop was sent is read from the process: it is the same pid, and a normal stop ends a stand-in.

**The fixture out**, moved to `/srv/dr/save` with the controller stopped. Started again on the same release: matching lines 0, files 17, rows 17, all four checks ok, **no finding**. The next redeploy:

```
generation/1 for the previous VM before the redeploy: {:ok, %{count: 0, epoch: …}}
publication 1798700421745223055747 confirmed by socket at generation 5
previous MwGyWedoX58f63nt5Az6F3 -> Cg1LFdXQXLpu2ASJWHmhv5: STOPPED (process gone), record :not_found
```

`Tj7oFeSuLmU1nYu11DLRwa`, kept before, still runs: no earlier keep is looked at again, as D1 says.

## RH3. PASS

By `rpc`, `Process.exit/2` on `Mjolnir.Deploy.Registry` alone, every file good:

```
registry process new: true, epoch new: true, rows 17, reconciler the same: true, stand-ins the same processes: true (18)
matching lines in the invocation: 0
publication 1798700433095674347779 confirmed by socket at generation 6
previous Cg1LFdXQXLpu2ASJWHmhv5 -> BCEmSGQzqL5hFqf3RGQmej: STOPPED (process gone), record :not_found
```

## RH4. PASS

Back to `b66808ae`, over the registry as `a39be848` left it:

```
controller up: "dr-old-b66808ae612f"          base line check: files 17, rows 17, no finding
publication 1798700551085011754034 confirmed by unchanged at generation 13
redeploy: publication 1798700573373844676931 confirmed by socket at generation 14
previous BCEmSGQzqL5hFqf3RGQmej -> 6bTJdLpxcfVkEZnRFtfBMG: STOPPED (process gone), record :not_found
```

Forward again to `a39be848`: base line check without a finding, first publication `unchanged` at generation 16, and a redeploy confirmed by `socket` at generation 17 whose previous stand-in `6bTJdLpxcfVkEZnRFtfBMG` is STOPPED.

This was made against `b66808ae`. It is owed again when R0 saves another release.

## RH5. PASS

### How the VM met what `deploy.sh` needs

| Needed | In the VM | Arranged |
|---|---|---|
| A host reached by `ssh` with `BatchMode` (`deploy.sh:8`) | no `sshd` | `openssh-server` installed, listening on 127.0.0.1 only, one key made for the rehearsal. The Mac reaches it with `ProxyCommand mj proxy W3VjvTTEWVYuyUiaNuHXVE`. No networking or firewall rule of the host was touched |
| The driver aimed at the VM and nowhere else | | A first `ssh` in the driver's `PATH` that runs `/usr/bin/ssh -F <config>`; that configuration knows the one name `dr-test-vm` and refuses every other host |
| The versioned-release link (`:68`) | made for RH0 | `/opt/mjolnir -> /opt/mjolnir-releases/dr-new` |
| `rsync` (`:78–82`) | absent | installed |
| `mise trust` (`:87`) and the build's `mise exec` | `/usr/local/bin/mise` | nothing. `mise trust` and `mise exec -- elixir --version` work in a staged tree under `/opt/mjolnir-releases`; the shims were not needed |
| A way out for `mix local.hex` and `deps.get` | closed for RH0 to RH4 | opened again for this line, with ACME still off |

`--app-only`, with no `MJOLNIR_CALL_*`: the VM has no call artifact.

Before the run the script printed its target and compared it with the VM:

```
target: root@dr-test-vm
target is the test VM: boot id over this ssh equals the one mj exec gives
production by this ssh: refused
```

### The abort

One attempt before this one was given up during `rsync`: a time limit of the rehearsal's own ended the watching script, so the driver was suspended by hand and killed. It had reached no build unit and no activation, and its staged tree was removed. The attempt below is a new run from the start.

```
HEAD a39be84880fa67e621bfacc0ce7850efc5c92815; status before: 0 lines
07:10:32 ./scripts/deploy.sh root@dr-test-vm --app-only
07:17:20 driver child names the build unit; release a39be84880fa-20261231T071034Z-47620
07:17:27 unit mjolnir-build-a39be84880fa-20261231T071034Z-47620 active on the VM
07:17:27 SIGSTOP; driver state read back: T
07:17:27 look 1: children 1, pid 98208, program /usr/bin/ssh, --unit='mjolnir-build-a39be84880fa-20261231T071034Z-47620'
         status: value dormant, claimed []; no allow-list line; no requests file
07:17:34 status read, rc=0, 7s of 30
07:17:34 look 2: children 1, pid 98208, program /usr/bin/ssh, --unit='mjolnir-build-a39be84880fa-20261231T071034Z-47620'
same child, same command line at both looks, and it names the build unit: WINDOW PROVED
build unit at that moment: active
07:17:38 SIGKILL; driver gone; its ssh child runs on (parent 1)
status after: 0 lines; staged .source-revision a39be84880fa, HEAD a39be84880fa
```

So the stopped driver has exactly one child, one `ssh`, whose command line names the unit. The status passed, and by the plan such a driver is continued; it was killed because this line rehearses the abort.

**The clean worktree.** `git worktree add --detach` at `a39be848`; `git status --porcelain` empty before and after; the staged `.source-revision` is the first twelve characters of that commit.

### The four records

| | At 07:17:46, the build running | At 07:22:53, the build ended |
|---|---|---|
| 1. The build | unit `active/running` | unit `inactive/dead`, its journal ends 07:22:08 with `Deactivated successfully`; the packaged release has the stamp of the tree |
| 2. The staged tree | `/opt/mjolnir-releases/a39be84880fa-20261231T071034Z-47620` | the same |
| 3. Activation records | the list of directories as before the command; none names the release; unit `mjolnir-release-…` `not-found`, no journal line | the same |
| 4. The live release | link, health answer (`dr-new-a39be84880fa`), main pid and invocation id as before | the same |

**The abort is proved** by "How an abort ends": the window was proved, no activation record names the release and no `mjolnir-release-` unit exists or has run, and the live release is the one of before.

### A fresh activation record, found from a saved list

Four activations by the repository's `scripts/cutover-release.sh`, each in a unit `mjolnir-release-…` with `--wait --pipe --collect` as `deploy.sh` starts it, between `dr-new` and `dr-old`. `psql` and `pg_isready` were stubs, since Postgres is off; there were no guests to compare. Everything else of `release_control.py` is real, the restart and the check of the running release's packages among it. The third:

```
record (in the saved list) candidate=dr-old previous=dr-new phase=verified => passed over, names the same candidate
record (in the saved list) candidate=dr-new previous=dr-old phase=verified
   … four more in the saved list, two of them naming the same candidate …
record (new directory)     candidate=dr-old previous=dr-new phase=verified => FRESH
live: link dr-old, health "dr-old-b66808ae612f"
```

In each of the four, one record was fresh and its phase `verified`, and the older `verified` records of the same candidate and the same previous release were passed over. Only the saved list tells them apart. (Four of the older ones are of the dry run.) A record with the phase `rolled_back` was not produced.

### The journal selection

`journalctl -u mjolnir _SYSTEMD_INVOCATION_ID=<id>`, for each invocation since the recorded run began, with the plan's expression:

```
invocation 1: earliest 06:57:17, matching 0
invocation 2: earliest 06:58:25, matching 1      b66808ae with the bad file
invocation 3: earliest 06:59:08, matching 2      a39be848 with the bad file
invocation 4: earliest 06:59:58, matching 0
invocation 5: earliest 07:02:28, matching 0
invocation 6: earliest 07:03:34, matching 0      running
the unit without the selection: 3 matching
```

The selection gives the lines of the present run and none of the runs before it. The id was read again after item 3 and was the same each time. On the earliest line see F1.

### Two serving answers

`mjolnir-gateway serving` as root; the pid on its error stream was equal to `MainPID` in all six readings. Compared: the entries of `.applied.hosts[]` with `serving == true`, by name, kind and backend.

| Between the readings | Entries, serving | The comparison |
|---|---|---|
| nothing | 28, 27 | equal, the raw answers too |
| a redeploy of `rehearsal` | 28, 27 | that name alone, with its old and new address |
| a drop-in that declares the same name with another backend, sorted before `apps.toml` | 29, 27 | that name alone. Both declarations are in the answer; the drop-in's has `serving: true`, that of `apps.toml` now `false` |
| an alias in place of that drop-in | 29, 28 | one line more: kind `alias`, with its node |
| the drop-in removed | 28, 27 | equal to the reading before it |

The third shows what the restriction to serving entries is for: the declaration of `apps.toml` is still in the table, unchanged, and serves no more. The one entry that does not serve otherwise is the alias `zine.identikey.io`, whose name a route has. The fields are those the plan names: `tcp` with address and port, `unix` with a path; the node of an alias is in `backend`.

## What was not rehearsed

- A real guest: its boot, its ticket, its unit, the end of a hypervisor, and re-attachment at an activation. "Stopped" is `Mjolnir.VM.stop_if/2` ending a process.
- The schedule of D2, a restart of the registry between the matching count and the stop; the tests have it. A failed listing in a running release; the fixture is one file that is no valid record.
- A deploy through the API and `mj`.
- Of the plan: a driver continued after a passed second read; a window that is not proved; a status that fails or runs into the limit; a `rolled_back` record; the call page. The deploy command ran without its three `MJOLNIR_CALL_*` variables.
- The rollback against another release than `b66808ae`.

## What is left in the VM

One run for both changes, one state. The VM runs; `mjolnir` and `mjolnir-gateway` are stopped, and the gateway's unit is disabled as before. `/opt/mjolnir` does not exist, as before.

- `/srv/dr`, 105 MB: `bin` (scripts), `rec/run` (the logs of the recorded run), `rec/smoke` (the dry run), `rec/journal.gz`, `rec/restore.log`, `logs` (builds), `orig` (what was there before), `last` (`/etc/mjolnir`, `/var/lib/mjolnir` and `/var/lib/mjolnir-gateway` at the end, the activation records among them), `save` (`rh0`, the spare fixture, the gateway of `a39be848`, the earlier gateway build `ab803327`).
- `/opt/mjolnir-releases/dr-old` (189 MB), `dr-new` (190 MB) and the staged tree of the aborted deploy, `a39be84880fa-20261231T071034Z-47620` (231 MB, its build complete, never activated).
- `/srv/mj/native/target/release/mjolnir-gateway` is now the build `cc0707cc…`; the one it replaced is in `/srv/dr/save`.
- Packages `openssh-server` and `rsync` installed and `openssh-client` upgraded with them; `ssh.service` and `ssh.socket` are stopped and disabled. `hex` under mise's Elixir, mise's trust of the staged tree, `/var/cache/mjolnir`, and `/tmp/mjolnir`, empty.

Put back and compared equal by `restore.sh`: `/etc/mjolnir`, `/var/lib/mjolnir`, `/var/lib/mjolnir-gateway`, `/usr/local/bin/mjolnir-gateway` and `/etc/hosts`; put back as well: the gateway's unit file and `/root/.ssh/authorized_keys`. Removed: `mjolnir.service`, `dr-issuer.service`, the stubs `iptables`, `psql` and `pg_isready`, the routes, the `sshd` drop-in, the issuer's key and the tokens. The VM has its way out. On the Mac the worktree of RH5 was removed with `git worktree remove`, and the temporary key deleted.
