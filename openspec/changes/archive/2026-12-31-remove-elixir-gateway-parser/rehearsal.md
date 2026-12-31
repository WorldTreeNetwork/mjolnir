# Rehearsal of `remove-elixir-gateway-parser`

2026-12-31, 00:53 to 01:13 by the guest's clock (UTC; the evening of 2026-12-30 where it was run), in the Mjolnir VM `UkiCufqhM38mEEtQfEKMEs` from the snapshot `gateway-restructure-test-vm-2026-12-30`: Ubuntu 24.04, systemd, 2 cores, 8 GB. Code under test: `be2bfd87`. No product code was changed. On the host only files under that VM's directory were written.

| Line | Result | In one line |
|---|---|---|
| TR0 | **PASS** | Originals and the frozen input saved; that pair confirms by `socket` and stops the previous VM |
| TR1 | **PASS** | Gateway of G1, controller of TR0: `socket`, previous VM stopped |
| TR2 | **PASS** | Both of this change: `socket`, then `unchanged`, stopped; with the drop-in kept; without it stopped again |
| TR3 | **PASS** | Gateway of TR0, controller of this change: confirmed, `untyped` logged, deploy live, previous VM kept, with the setting unset and with `off`. G1 again: stopped |
| TR4 | **PASS** | Controller of TR0, gateway of G1: as TR1 |
| TR5 | **PASS** | Byte-equal on the frozen input |

**The previous VM is a stand-in in every line.** This VM has no `/dev/kvm` and no hypervisor. See "The method". No defect of the change was found.

## Findings

| | Grade | Concerns | Finding |
|---|---|---|---|
| F1 | NOTE | this change, by a text older than it | A VM kept because of an untyped check is reported as "the route is not confirmed", although the route is confirmed |
| F2 | NOTE | environment, known | `ExecStop` of `mjolnir.service` is refused when the link `/opt/mjolnir` moves to another build before the restart |
| F3 | NOTE | environment | The controller reports the stand-ins as dead and gives up on two of the kept ones |

**F1.** TR3, setting unset, one deploy:

```
01:07:32.445 [warning] Gateway.Routes: untyped check: /usr/local/bin/mjolnir-gateway prints no endpoints; a previous VM of an app with a domain is kept
01:07:33.944 [info] Gateway.Routes: publication 1798679252219043910667 confirmed by socket at generation 2
01:07:33.954 [warning] Deploy.Runtime: rehearsal the route is not confirmed; previous VM XFmsT7uQdreiuaNpW6qBAD may still be running. Check that no route or app still uses it before mj kill …
```

The deploy's result carries the same sentence with `route: "pending"`. The text is from `3b78e7a5` and covers every reason to keep a VM; TR2 shows it for the drop-in too. While an earlier gateway is installed, every redeploy of an app with a domain gives it, and only the `untyped` line in the journal says why. The caller of the deploy does not see that line. The VM to stop by hand is named, which is what rollout line A4 needs. A sentence in the runbook (O1) would do.

**F2.** Finding F5 of [the store rehearsal](../../add-one-certificate-store/rehearsal.md), seen again at both switches between the two controllers: `Connection attempt from node … rejected. Invalid challenge reply`. systemd then stops the node.

**F3.** `Health.Monitor: VM … DEAD (unreachable over vsock AND TCP), not auto-healing`, and twice `Reconcile: VM … rootfs is gone … Retired after 10 failed attempts`. The first is said of processes without a guest, the second of kept stand-ins that were not started again after a controller restart. Neither touched a line above.

## The method

**What ran**

| Name | Build | SHA-256 |
|---|---|---|
| gateway before G1 | release, `54f9c0b1` | `ab8033275c7348127c4b00fe4982c4cb9242b9d5451790dd16a6a175cabc8210` |
| gateway of G1 | release, `be2bfd87` | `cc0707cc520cbe59bbe7d4a03dac090fb346c7ac6fe1ff651b1e8ebae90f9acd` |
| `rp-old` | `MIX_ENV=prod mix release`, `b66808ae` | |
| `rp-new` | the same, `be2bfd87` | |

- `git diff b88df5b2 54f9c0b1 -- native systemd` is empty, so the gateway before G1 has the sources of the production gateway. `54f9c0b1` was used, as the brief names it. The unit file is the same for both gateways.
- The gateways were built with the command of `build-native.sh` (`cargo build --release --locked` in `native/mjolnir_gateway`, one job), called directly because the `mise` shims fail here. Registry crates came from the warm release cache of `/srv/mj`, whose `Cargo.lock` is the same. The workspace crates were compiled for each.
- The controllers were built with the compile and release steps of `build-release.sh`. `rp-new` took the compiled dependencies of `rp-old` (same `mix.lock`) and compiled the application itself afresh.
- Both services ran as the repository's units, `mjolnir-gateway.service` and `mjolnir.service`. P1 and P2 of the serving contract held after each of the four gateway starts.

**Configuration.** Production's `gateway.toml` and drop-ins as copied for rehearsal R2a, with ACME off and self-signed certificates made in the VM. The 15 names of production's `apps.toml` were rows of the deploy registry, each on a VM id whose address is the one in that file, plus the test app `rehearsal.vm.worldtree.network`: 16 generated routes. The VM had no way out during the lines (`unreachable 0.0.0.0/1` and `128.0.0.0/1`), and the names of Let's Encrypt and of the Cloudflare API resolved to 127.0.0.1.

**The stand-in.** R2a ran no VM process, and no earlier rehearsal reached the stop, so this extends its method with the one of the change's own tests (`Mjolnir.Test.StandInVm`). A stand-in is a process in `Mjolnir.VMRegistry` that answers the state read with a `%Mjolnir.VM{}` and has a `StateStore` record `running`. A redeploy is `Mjolnir.Deploy.Runtime.start/4` in the running release with three operations replaced: `spawn` (starts a stand-in), `get_ticket` and `exec`. Everything else is the release's own with its defaults: admission, the deploy registry, `RouteReconciler`, `Publisher`, `config check`, `systemctl reload`, the socket, the veto, the lock and `Mjolnir.VM.stop_if/2`. "Stopped" means the process is gone and its record with it; "kept" means the process runs and its record says `running`.

A **forced** difference is another port for the test app and then `RouteReconciler.publish()`, as in R2a. `publish()` also returns its evidence, quoted below without the instance.

**The restart preflight of D9** was read before each of the six restarts of the controller (TR2 one, TR3 four, TR4 one). Every time `value: :dormant, state: :dormant, claimed: [], durability: :ok`, and no requests file. Before the first start of TR0 no controller ran, so there was nothing to ask. Before each gateway replacement: `%{value: :dormant, claimed: []}`.

The scripts are in the VM under `/srv/rp/bin` (`tr0.sh` to `tr5.sh`, `lib.sh`, `rp.exs`), their full output under `/srv/rp/rec`.

## TR0. PASS

`bash /srv/rp/bin/tr0.sh`. Saved in `/srv/rp/save/tr0`: the gateway binary before G1 (digest above), its unit (`902fa34828782c4b…`), `controller-release.txt` (`/opt/mjolnir-releases/rp-old`, commit `b66808ae`), and `frozen/` with `gateway.toml` and `gateway.d/`. `apps.toml` there carries its comment, `# mjolnir-publication: 1798678466364074018026`, and 16 routes. There was no `cert-requests.json`; `no-requests-file` records that.

The saved pair, as the baseline:

```
routes of config check with an endpoint: {"with":0,"without":25}
redeploy: RQpMKVWNoXmjzbiGzGUYG4 -> 2dkJQxfChQVyPyD4poMhti    PREVIOUS: STOPPED (process gone), record :not_found
publication 1798678466364074018026 confirmed by socket at generation 4
publication 1798678468187950457042 confirmed by unchanged at generation 4
```

## TR1. PASS

`tr1.sh`: stop, binary of G1, unit, `daemon-reload`, start; the controller of TR0 ran throughout.

```
gateway running cc0707cc520cbe59; routes of config check with an endpoint: {"with":26,"without":0}
forced, port 3000 -> 3001:  publication 1798679140911788599154 confirmed by socket at generation 1
nothing changed:            publication 1798679142410226048659 confirmed by unchanged at generation 1
redeploy:                   publication 1798679143068472225202 confirmed by socket at generation 2
2dkJQxfChQVyPyD4poMhti -> 7nBAS5KwXFZc8HwtnHakmM    PREVIOUS: STOPPED (process gone), record :not_found
```

## TR2. PASS

`tr2.sh`: preflight, controller `rp-new`, setting unset.

```
first pass:                 publication 1798679195704142857954 confirmed by unchanged at generation 2
forced, port 3001 -> 3002:  publication 1798679196123434202427 confirmed by socket at generation 3
nothing changed:            publication 1798679197668640442970 confirmed by unchanged at generation 3
redeploy:                   publication 1798679198402817059002 confirmed by socket at generation 4
7nBAS5KwXFZc8HwtnHakmM -> UNPu4HaFmeDAZBULzNFUWN    PREVIOUS: STOPPED (process gone), record :not_found
```

`gateway.d/hand.toml` then routed `other.vm.worldtree.network` to `10.244.32.254:9`, the address of the VM about to be replaced, and the gateway was reloaded. The live table had it: `"source":"gateway.d/hand.toml","tcp":{"ip":"10.244.32.254","port":9}`.

```
publication 1798679213441699401098 confirmed by socket at generation 6
[warning] Deploy.Runtime: rehearsal the route is not confirmed; previous VM UNPu4HaFmeDAZBULzNFUWN may still be running. …
UNPu4HaFmeDAZBULzNFUWN -> Tdh4Pg46sjNjxpVj3je1c4    PREVIOUS: KEPT (process runs), record :running
```

There is no `veto kept` line, so the condition on the fresh check's body kept it (`SQ` row 9), before the veto was asked. The drop-in was removed and the gateway reloaded: the name is neither in the live table nor on disk. A control redeploy stopped its previous VM (`Tdh4…`, confirmed by `socket` at generation 8).

## TR3. PASS

`tr3.sh`: the gateway alone back to the binary of TR0. `gateway running ab8033275c734812; … {"with":0,"without":26}`.

| Setting | Forced publication | Redeploy | Previous VM |
|---|---|---|---|
| unset | `socket`, generation 1 | `socket`, generation 2, live | `XFmsT7uQdreiuaNpW6qBAD` KEPT, record `:running` |
| `off` | `inference` | `inference`, live | `BASNoHTn1ZkJu84UFzwAXH` KEPT, record `:running` |
| `required` (extra, for D6 "every value") | `socket`, generation 7 | `socket`, generation 8, live | `8wnJ3wc8BjfNTSSKLZbNwG` KEPT, record `:running` |

"Live" is that the publication with the new VM's route was confirmed and the registry row names the new VM. Each redeploy logged the line of F1 for its previous VM, and none a `veto kept`. Under `off`:

```
01:08:20.800 [warning] Gateway.Routes: untyped check: /usr/local/bin/mjolnir-gateway prints no endpoints; a previous VM of an app with a domain is kept
01:08:22.162 [info] Gateway.Routes: publication 1798679300571796161795 confirmed by inference
```

**Once per pass.** While this gateway ran under this controller there were 12 confirmed passes (5 `inference`, 4 `socket`, 3 `unchanged`) and 12 `untyped` lines, one before each. In the rest of the rehearsal there is none.

Then the gateway of G1 again, setting unset:

```
publication 1798679416278828573698 confirmed by socket at generation 1
UDcpe7srqvZMBaboiMvMLJ -> 9PFpPMy1Z6PAV8ywj7fDRS    PREVIOUS: STOPPED (process gone), record :not_found
```

Extra: G1 and `off`: confirmed by `inference`, `9PFpPMy1Z6PAV8ywj7fDRS` STOPPED.

## TR4. PASS

`tr4.sh`: preflight, controller `rp-old`, setting unset, gateway of G1 still running (`{"with":26,"without":0}`).

```
first pass:                 publication 1798679529685911725019 confirmed by unchanged at generation 4
forced, port 3005 -> 3006:  publication 1798679530209686084362 confirmed by socket at generation 5
nothing changed:            publication 1798679532121667809394 confirmed by unchanged at generation 5
redeploy:                   publication 1798679532993028596035 confirmed by socket at generation 6
DEi5iCf5EDQsVgjNUcBXQL -> JGESyPno8aJV56J4cGysvr    PREVIOUS: STOPPED (process gone), record :not_found
```

## TR5. PASS

`tr5.sh`: each binary with `config check --json --config /srv/rp/save/tr0/frozen/gateway.toml`. The gateway looks for the requests file beside the base file, and there is none. The input was the same afterwards.

```
764ff58623d491e6f3b15d333bec3df7b3be904946ddc2c801f85c2d642cc6d3  frozen.g0.s   (jq -S)
764ff58623d491e6f3b15d333bec3df7b3be904946ddc2c801f85c2d642cc6d3  frozen.g1.s   (jq 'del(.hosts[].tcp, .hosts[].unix)' | jq -S)
```

Both outputs carry digest `a3ed99f3ce971cca…`. Without the `del` they differ, as they must. G1 gives 25 routes with `tcp`, one with `unix`, and one alias with neither.

Extra: the change's own fixture `endpoints.toml`, with a scope, mapped addresses, port 0, a unix route and an alias: byte-equal as well (`a6c63ee0390fba19…`).

## What was not rehearsed

- A real guest: its boot, its ticket, its unit, and the end of a hypervisor. "Stopped" is `Mjolnir.VM.stop_if/2` ending a process.
- The deploy through the API and `mj`; `Deploy.Runtime.start/4` was called in the running release.
- The veto refusing a stop. It was passed in each `socket` stop and never reached in a kept one. No publication changed between a confirmation and its veto.
- TR5 with a requests file present. Production has none today.
- An earlier gateway without the serving socket under this controller.
- The earlier controller with the earlier gateway under `off`, which D6 says stops the VM that TR3 keeps.
- `deploy.sh`, `build-native.sh`, `build-release.sh` and `cutover-release.sh` themselves: their commands were run by hand. `mix hex.audit`, the QUIC helper and the call page were left out. Postgres was off, `iptables` a stub, and `mjolnir` had the VM's ids and not production's.
- A sticky certificate state (`unreadable`, `lost`) at a preflight.

## What is left in the VM

The VM runs; `mjolnir` and `mjolnir-gateway` are stopped, and the gateway's unit is disabled as before. Created:

- `/srv/rp`: `bin` (scripts), `rec` (the logs, `journal.gz`, `tr5/`), `logs` (builds), `save/tr0` (the originals and the frozen input), `save/orig` (what was there before), `save/last` (the state at the end), `src-g0` and `src-g1` (sources), `target-g0` and `target-g1` (cargo builds, 891 MB each).
- `/opt/mjolnir-releases/rp-old` and `rp-new` (189 MB each).
- `/tmp/mjolnir`, empty, made by the unit.

Put back and compared equal by `restore.sh`: `/etc/mjolnir`, `/var/lib/mjolnir`, `/var/lib/mjolnir-gateway`, `/usr/local/bin/mjolnir-gateway`, the gateway's unit file and `/etc/hosts`. Removed again: `/opt/mjolnir`, `mjolnir.service`, the `iptables` stub and the two routes. The VM has its way out again.
