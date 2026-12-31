# Rehearsal of `add-serialised-vm-stop`

2026-12-31, 08:38 to 08:56 by the guest's clock (UTC), in the Mjolnir VM `W3VjvTTEWVYuyUiaNuHXVE` from the snapshot `gateway-restructure-test-vm-2026-12-30`: Ubuntu 24.04, systemd, OTP 27, 2 cores, 8 GB. Code under test: `4b91a66f`. Base of RH0: `a39be848`, which holds `add-registry-complete-load` and `add-domain-edit-on-current-row`. No product code was changed. On the host only files under that VM's directory were written; no deploy driver was run.

| Line | Result | In one line |
|---|---|---|
| RH0 | **PASS** | Controller `a39be848`, gateway, units, configuration and registry saved; no `cert-requests.json`. The base is what production will run, not what it runs today (F1) |
| RH1 | **PASS** | On `a39be848` a redeploy stops its previous stand-in |
| RH4 | **PASS** | On `4b91a66f` the same, by one request; the journal has the `stopped` line at info |
| RH5 | **PASS** | `kept`, `points`, S2 and the three fields; no request sent, the same process runs. Drop-in out: stopped |
| RH6 | **PASS** | `kept`, `base`; no request sent. After the edit ended the next redeploy stops |
| RH7 | **PASS** | Blocked: `unknown`, `no_answer`, after 3.0 s; released, it refuses the request and runs on. Lock held: `kept`, `deadline`, by the worker's `DOWN` at 29.0 s; the lock is free after the holder lets go |
| RH8 | **PASS** | Gateway of `54f9c0b1` alone: `kept`, `untyped`, S2. Gateway of RH0 again: stopped |
| RH10 | **PASS** | Bad file: `load incomplete`, then `kept`, `registry`, S2 and the three fields. File out: stopped |
| RH9 | **PASS** | `a39be848` again: starts, confirms, stops. `4b91a66f` again: starts, confirms, stops |

**The previous VM is a stand-in in every line**: this VM has no `/dev/kvm`. No defect that breaks one of the four promises was seen.

## Findings

| | Grade | Concerns | Finding |
|---|---|---|---|
| F1 | NOTE | RH0 | The base is `a39be848`; production still runs `b66808ae`. If the release live before this change's deploy is another one, RH0, RH1 and RH9 are owed again |
| F2 | NOTE | this change, the should-fix of code review 2 | The controller's start waits for a base-file edit when edit and start both find no counter. Reproduced, forced. An edit that has merely begun before the start does not hold it up |
| F3 | NOTE | how RH7 is read | Neither deploy of RH7 needed its wake-up: one returned on the worker's report, one on its `DOWN`. The wake-up itself was made to act in an extra run |
| F4 | NOTE | environment | A deploy called by `rpc` writes its log lines to the caller, not to the journal, unless it is given the node's own group leader |
| F5 | NOTE | environment, known | `Health.Monitor` calls the stand-ins dead; `Reconcile` retired the 15 seeded records during the extra starts, after RH9 |

**What was to be watched**, over all decisions of this release: 15 decisions of `4b91a66f`, the two extra ones included: 8 `stopped`, 5 `kept`, 2 `unknown`.

- *A deploy that returned after its cutoff:* one, by 0.3 ms, in the extra to RH7, where the wake-up set for the cutoff is what ended the wait. All others returned before it.
- *`unknown` where the tables say `kept` or `stopped`:* none. The two are row 21 of T4 (`no_answer`) and row 4 of T3 (`unproven`).
- *A stop request to a stand-in reported `kept`:* none, by the trace, by the stand-in's own notes and by its queue.
- *Crash lines of `Mjolnir.Deploy.Stop`, its worker, keeper or log writer:* none in the journal of the whole run. By the trace every log writer ended `:normal`, and so did every worker and keeper but those of the two decisions that ran to their end (`:end_of_decision`, `:killed`).

**F2.** Not a line of the tasks. The edit is `BaseFile.transact/1` around a wait, started from a hidden node while the unit boots, before the application starts.

| | Edit begun, application not started | What the start did |
|---|---|---|
| as it falls | 08:51:16.550, the counter exists at once | the API answered at 08:51:18.5 with the edit still held (`began 1, finished 0`), first publication confirmed at 08:51:19 |
| forced | `:global_name_server` suspended until both the edit and `count_edits/0` waited, the counter absent; then resumed | three seconds after the resumption `began 1, finished 0`, and the starter still inside `count_edits/0`; no answer of the API from 08:51:54 until the edit was let go at 08:55:00.7; then the API at 08:55:04.0 and the first publication confirmed at 08:55:04.8, without a restart of the unit |

In the forced run the counter existed as soon as the edit had the lock, and the start still stood in `count_edits/0`: it tries for the lock and does not look for the counter again. systemd showed the unit as started all the while (`Type=exec`). The forced start was watched for about three minutes, longer than the two that were meant: each question to the API took longer than the script allowed for. The window is the time between the edit's look for the counter and its creation of it, under the lock; at a controller start only an edit by `rpc` can be there. An activation that met it would fail its health check and go back.

**F3.** See RH7 and its extra.

**F4.** Elixir's Logger sends an event to the node of the group leader. The first, discarded attempt had the deploy's lines on the terminal of `rpc`. For the recorded run the deploying process has the group leader `:user` of the node while `Runtime.start/4` runs, so the decision lines below are from the journal of `mjolnir.service`.

## The method

**What ran**

| Name | Build | SHA-256 |
|---|---|---|
| gateway of RH0 | release, sources of `a39be848`; `native`, `systemd`, `config`, `priv` and `mix.lock` are the same at `4b91a66f` | `cc0707cc520cbe59bbe7d4a03dac090fb346c7ac6fe1ff651b1e8ebae90f9acd` |
| gateway without typed endpoints (RH8) | release, `54f9c0b1`, the binary of the [parser change's rehearsal](../archive/2026-12-31-remove-elixir-gateway-parser/rehearsal.md) | `ab8033275c7348127c4b00fe4982c4cb9242b9d5451790dd16a6a175cabc8210` |
| `dr-new` | `MIX_ENV=prod mix release`, `a39be848`, from the [last rehearsal](../archive/2026-12-31-add-registry-complete-load/rehearsal.md) | |
| `ss-new` | the same, `4b91a66f` | |

- `ss-new` was built with the compile and release steps of `build-release.sh`, with the compiled dependencies of `dr-new` (same `mix.lock`) and the application compiled afresh. Not run of that script: `mix hex.audit`, the QUIC helper, the call page.
- Both services ran as the repository's units. P1 and P2 of the serving contract held at the start. Postgres was off, `iptables` a stub.
- Configuration, rows (15 names of production and the test app `rehearsal`) and the closed way out are those of the last rehearsal: ACME off, self-signed certificates, the names of Let's Encrypt and of the Cloudflare API at 127.0.0.1. `MJOLNIR_CERT_STORE_NAMES` and `MJOLNIR_GATEWAY_SERVING_QUERY` unset. The settings of D5 at their defaults.

**The stand-in** is a process in `Mjolnir.VMRegistry` that answers the state read, with a `StateStore` record `running`. New here: it hands `{:stop_by, expiry}` to the release's own `Mjolnir.VM.handle_call/3` with a VM state, and stops when that says stop; it notes each request that reaches it; and it can be told to block after the state read *of the worker* until it is released. A redeploy is `Mjolnir.Deploy.Runtime.start/4` in the running release with `spawn`, `get_ticket` and `exec` replaced. None of the seams of D11 was used.

**The trace.** Each redeploy ran under a trace of its own process and its children: `Stop.times/2`, `decide/1`, `lost/1`, `look/1`, `previous/1`, every `:gen_server.send_request/2`, and the start and end of keeper, worker and log writer, with the node's monotonic time. Times below are milliseconds after *t0*. "No request sent" is read there and at the stand-in: neither its notes nor its message queue has one.

**The certificate-store precondition** was read before every controller restart, RH9 in both directions and the extra starts included, and once just after the first start, before which no controller ran. Every time: `value: :dormant, state: :dormant, requested: [], claimed: [], allow_list: [], durability: :ok`, no allow-list line in `env`, no requests file. After each start the stand-ins were started and registered again, and the base line check of the plan was made: no finding, but for RH10's.

Dry runs came first, to find faults of the scripts; their logs are apart (`rec/smoke`), and the fixtures were put back before the recorded run.

## RH0. PASS

In `/srv/ss/save/rh0`: `controller-release.txt` (`/opt/mjolnir-releases/dr-new a39be84880fa`), the gateway binary (`cc0707cc…`) and its unit (`902fa348…`), `mjolnir.service` (`8ec7a98a…`), `/etc/mjolnir`, the registry directory (`diff -r` equal, 16 files) and the state store. `ls /etc/mjolnir/cert-requests.json`: no such file.

## RH1. PASS

```
result ok, no route field
publication 1798706324379226053187 confirmed by socket at generation 1
previous Nv7oqvyByu7NdZghkTMkJg -> Y3AisgRA6jqEcBC2MbUyjw: STOPPED (process gone), record :not_found
```

Extra, for comparison with RH5: the same drop-in on this release keeps `Y3AisgRA6jqEcBC2MbUyjw` with `route: "pending"` and "the route is not confirmed; …", no `previous_vm` field, and no line of the veto or of the check.

## RH4. PASS

```
result ok, no route field, none of the three fields
     9.0 worker sends {:stop_by, t0+2008} to the stand-in
    12.0 worker decided :stopped      12.1 deploy has :stopped
requests sent: 1, reached the stand-in: 1
previous LaqcMNHwauQjETi3JecfXr -> GpEkRUMrpU7kEGj6snWMik: STOPPED (process gone), record :not_found
08:40:05.513 [info] Gateway.Routes: publication 1798706403850855856827 confirmed by socket at generation 5
08:40:05.531 [info] Deploy.Runtime: rehearsal previous VM LaqcMNHwauQjETi3JecfXr stopped
```

## RH5. PASS

`gateway.d/hand.toml` routes `other.vm.worldtree.network` to `10.240.159.67:9`, the address of `GpEkRUMrpU7kEGj6snWMik`; the gateway reloaded, and its live table had the route.

```
route: "pending", previous_vm: "kept", previous_vm_id: "GpEkRUMrpU7kEGj6snWMik", previous_vm_reason: "points"
route_detail: "the route is confirmed; previous VM GpEkRUMrpU7kEGj6snWMik was not stopped (points) and may still be running. Check that no route or app still uses it before mj kill GpEkRUMrpU7kEGj6snWMik. Until then both versions can run, including scheduled jobs against a shared database."
     4.0 worker decided {:kept, "points"}      requests sent: 0, reached: 0
the same process runs, record :running and unchanged
08:40:21.705 [info] Gateway.Routes: publication 1798706420089432994322 confirmed by socket at generation 7
08:40:21.715 [warning] Deploy.Runtime: rehearsal previous VM GpEkRUMrpU7kEGj6snWMik kept (points)
```

The check of step 3 kept it, so the veto was not asked and has no line, as on `a39be848` (RH1). The decision line stands where that release wrote "the route is not confirmed". The drop-in removed and the gateway reloaded, the name is neither live nor on disk; the next redeploy stopped `Vko6nuYqFRdekMKLRokt63`.

## RH6. PASS

`BaseFile.transact/1` held by a process in the release from before the deploy until after it: `began 1 finished 0`.

```
previous_vm: "kept", previous_vm_id: "CHoVtp71Z9dnagvsoSuosV", previous_vm_reason: "base"; route "pending", route_detail S2 with (base)
    23.1 worker decided {:kept, "base"}      requests sent: 0, reached: 0
the same process runs, record :running and unchanged; the holder was alive until released
08:40:50.357 [warning] Deploy.Runtime: rehearsal previous VM CHoVtp71Z9dnagvsoSuosV kept (base)
```

After the holder ended, `began 1 finished 1`, and the next redeploy stopped its previous stand-in `UNCUyhWwfi28isAicZQaRp`.

## RH7. PASS

**A stand-in that blocks after its state read**, `4q2AmWCTkbrKLdNDNkD97i`:

```
     9.0 worker sends {:stop_by, t0+2009}
  3010.3 worker decided {:unknown, "no_answer"}      3010.4 deploy has it      (cutoff 30000)
previous_vm: "unknown", previous_vm_id: "4q2AmWCTkbrKLdNDNkD97i", previous_vm_reason: "no_answer", route: "pending"
route_detail: "the route is confirmed; a stop may have been sent to previous VM 4q2AmWCTkbrKLdNDNkD97i, and it was not seen to end cleanly (no_answer). It may have ended, may be ending or may still be running: see mj info 4q2AmWCTkbrKLdNDNkD97i. Check that no route or app still uses it before mj kill 4q2AmWCTkbrKLdNDNkD97i."
08:41:21.957 [warning] Deploy.Runtime: rehearsal previous VM 4q2AmWCTkbrKLdNDNkD97i unknown (no_answer)
```

After the deploy the one request was still in the stand-in's queue, and its lock was free. Released 13 s after the expiry, it took the request, answered `{:refused, :expired}`, and is the same process, registered, record `:running`, also three seconds later. One request in all.

**The lock held past the end.** The row now names `58TzngChC6F1ApHwFWrBaL`; its lock was held by a process in the release.

```
 29000.3 keeper ended :end_of_decision      29000.4 worker ended :end_of_decision
 29000.4 deploy takes the worker's DOWN without a report      29000.5 deploy has {:kept, "deadline"}      (cutoff 30000)
previous_vm: "kept", previous_vm_id: "58TzngChC6F1ApHwFWrBaL", previous_vm_reason: "deadline"; route "pending", route_detail S2 with (deadline)
requests sent: 0, reached: 0; the same process runs, record :running and unchanged
08:42:19.843 [warning] Deploy.Runtime: rehearsal previous VM 58TzngChC6F1ApHwFWrBaL kept (deadline)
lock: held; the holder lets go; lock: free
```

That is the first outcome of TB4's first line. The next redeploy stopped its previous stand-in.

**Extra: the return at the wake-up.** The lock of `HoqW61D8PAnYmT5ysupUHU` held as before, and the keeper of the decision suspended by `:erlang.suspend_process/1`, so that at the cutoff there is neither a report nor a `DOWN`:

```
 30000.3 deploy handles its wake-up      30000.3 deploy has {:unknown, "unproven"}      30000.4 worker ended :killed
previous_vm: "unknown", previous_vm_reason: "unproven", route_detail S3 with (unproven)
requests sent: 0, reached: 0; the same process runs, record :running and unchanged
08:56:02.347 [warning] Deploy.Runtime: rehearsal previous VM HoqW61D8PAnYmT5ysupUHU unknown (unproven)
```

Row 4 of T3. The deploy killed the worker and did not wait for its end. The lock was free after its holder let go, the keeper was gone once resumed, and the next redeploy stopped its previous stand-in.

## RH8. PASS

The controller ran throughout (the same main pid). Gateway `ab803327…`: 27 entries of `config check`, none with an endpoint.

```
previous_vm: "kept", previous_vm_id: "H2jL36V7fMT2CqG5qkygoi", previous_vm_reason: "untyped"; route "pending", route_detail S2 with (untyped)
     7.1 worker decided {:kept, "untyped"}      requests sent: 0, reached: 0; the same process runs
08:42:57.530 [warning] Gateway.Routes: untyped check: /usr/local/bin/mjolnir-gateway prints no endpoints; a previous VM of an app with a domain is kept
08:42:59.081 [info] Gateway.Routes: publication 1798706577253123295699 confirmed by socket at generation 1
08:42:59.104 [warning] Deploy.Runtime: rehearsal previous VM H2jL36V7fMT2CqG5qkygoi kept (untyped)
```

Gateway of RH0 again (`cc0707cc…`; 26 routes with an endpoint, one alias without): the next redeploy, confirmed by `socket`, stopped `U2aXfcWeANRX4r99Ly2edz`.

## RH10. PASS

The controller stopped, `ss-spare-fixture.json` with `{"note":"rehearsal fixture, no valid record"}` put into the registry directory, `4b91a66f` started:

```
08:43:45.645 [warning] Deploy.Registry skipping /var/lib/mjolnir/deploy/registry/ss-spare-fixture.json: invalid_record
08:43:45.646 [error] Deploy.Registry: load incomplete (1 skipped); a routed deploy that has not yet read its write count keeps its previous VM, until the registry starts with a complete load
previous_vm: "kept", previous_vm_id: "DmDj9gvhw1cu5pHedL9ACo", previous_vm_reason: "registry"; route "pending", route_detail S2 with (registry)
    12.7 worker decided {:kept, "registry"}      requests sent: 0, reached: 0; the same process runs
08:44:05.900 [info] Gateway.Routes: publication 1798706644376712586146 confirmed by socket at generation 2
08:44:05.925 [warning] Deploy.Runtime: rehearsal previous VM DmDj9gvhw1cu5pHedL9ACo kept (registry)
```

The file moved out with the controller stopped, started again: base line check without a finding, and the next redeploy stopped `8Lyj2AX4mffRZoKsV4trBC`.

## RH9. PASS

The quiet interval of D12 first: the settings read from the running release (15000, 3000, 2000, 10000, 1000, so 31 s), no deploy, 32 s waited. Then `a39be848`:

```
controller up: "dr-new-a39be84880fa"          base line check: no finding
publication 1798706768284262602731 confirmed by unchanged at generation 3
redeploy: publication 1798706794192108415371 confirmed by socket at generation 4
previous RLQYiJZNUU9cau48Cw3fWn -> HrzvDcnz1NZkxdsbYEdAii: STOPPED (process gone), record :not_found
```

The displacement records were read after the restart: each has its decision line beside it. Forward again to `4b91a66f`: base line check without a finding, first publication `unchanged` at generation 4, and a redeploy confirmed by `socket` at generation 5 whose previous stand-in `HrzvDcnz1NZkxdsbYEdAii` is stopped, with the `stopped` line.

## What was not rehearsed

- A real guest and the end of a hypervisor. "Stopped" is the clause of `Mjolnir.VM` ending a stand-in's process; a real `terminate/2`, which takes seconds, was not in it, so `ending` and `abnormal` were not met.
- The deploy API and its last line, and the orchestrator's result (TB7 has them).
- The words `route`, `omitted`, `target`, `served`, `named`, `process`, `state`, `veto`, `count`, `stale`, `expired`, `not_running`, `gone`, `died`. A stop on an `unchanged` confirmation and one under `MJOLNIR_GATEWAY_SERVING_QUERY=off`.
- A deploy lost while its worker runs. `cutover-release.sh`: the link was moved and the unit restarted by hand.

## What is left in the VM

The VM runs; `mjolnir`, `mjolnir-gateway` and `ssh` are stopped, the gateway's unit disabled as before. `/opt/mjolnir` does not exist, as before.

- New: `/opt/mjolnir-releases/ss-new` (190 MB, `4b91a66f`), and `/srv/ss` (244 MB): `bin` (scripts), `rec/run` (the logs of the recorded run and of the extras), `rec/smoke` (dry runs and discarded attempts), `rec/journal.gz`, `rec/restore.log`, `logs` (the build), `orig` (what was there before), `last` (`/etc/mjolnir`, `/var/lib/mjolnir` and `/var/lib/mjolnir-gateway` at the end), `save` (`rh0`, three copies of it from the dry runs, the bad file, both gateway binaries), `run`.
- As they were: `/srv/dr`, `/srv/mj`, the releases `dr-old`, `dr-new`, `tr-base`, `tr-new` and the staged tree `a39be84880fa-20261231T071034Z-47620`. No package was installed; `openssh-server` and `rsync` are those of the last rehearsal. `epmd` runs.

Put back and compared equal by `restore.sh`: `/etc/mjolnir`, `/var/lib/mjolnir`, `/var/lib/mjolnir-gateway`, `/usr/local/bin/mjolnir-gateway` and `/etc/hosts`; put back as well: the gateway's unit file. Removed: `mjolnir.service`, `ss-issuer.service`, the `iptables` stub, the two routes, the issuer's key and the tokens. The VM has its way out.
