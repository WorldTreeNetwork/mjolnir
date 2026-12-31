# Rehearsal of `add-domain-edit-on-current-row`

2026-12-31, 06:56 to 07:05 by the guest's clock (UTC), in the Mjolnir VM `W3VjvTTEWVYuyUiaNuHXVE` from the snapshot `gateway-restructure-test-vm-2026-12-30`: Ubuntu 24.04, systemd, 2 cores, 8 GB. Code under test: `a39be848`, which holds this change and `add-registry-complete-load`; both were rehearsed in one run, and [the other record](../archive/2026-12-31-add-registry-complete-load/rehearsal.md) has that change's lines. No product code was changed. On the host only files under that VM's directory were written.

| Line | Result | In one line |
|---|---|---|
| RH0 | **PASS** | Release of `b66808ae` built, the registry directory copied, no `cert-requests.json`. A3 of `remove-elixir-gateway-parser` is not recorded yet, so production's release was used: RH4 is owed again before R1 |
| RH1 | **PASS** | The base line: a set on `b66808ae` erases the four guest fields |
| RH2 | **PASS** | Set and remove by HTTP change the domain and the time of update and nothing else; the redeploy between them is confirmed, stops its stand-in, and its row and URL are as given and as returned |
| RH3 | **PASS** | After a forced adoption the former owner gets 404 for both edits and the row file is untouched; the operator's edits succeed |
| RH4 | **PASS** | `b66808ae` starts over these rows, confirms, and edits as in RH1; forward again |

**The previous VM is a stand-in in every line**: this VM has no `/dev/kvm`. No defect of the change was found.

## Findings

| | Grade | Concerns | Finding |
|---|---|---|---|
| F1 | NOTE | as designed (D1) | A microkernel row keeps the URL of its deploy when its domain is changed or removed |
| F2 | NOTE | the task's wording | An operator's forced adoption over HTTP gives the row the owner `localhost`, not another user |
| F3 | NOTE | environment | Findings F2 and F3 of the parser change's record are met again |

**F1.** After the remove of RH2 the row has no domain and still `"url":"https://de-app.vm.worldtree.network"`; after the operator's set to `de-op…` in RH3 the URL still names `de-app…`. D1 says so ("stays the one of its deploy, as today"). Whoever reads the URL of an app after an edit reads the old name until the next redeploy.

**F2.** `PUT /api/apps/:app` takes the owner from the caller, and the operator is `localhost`. So "adoption to another owner" was made twice: over HTTP by the operator, and to a second user with `Mjolnir.API.Adopt.adopt/4` in the running release. The edits were refused after each.

**F3.** `ExecStop` is refused when the link moves to another build before the restart (seen in RH5 of the other change; in the lines here the controller was stopped before the link was moved). `Health.Monitor` and `Reconcile` do not know the stand-ins as guests.

## The method

**What ran**

| Name | Build | SHA-256 |
|---|---|---|
| gateway | release, sources of `a39be848`; `native` and `systemd` are equal to `4d4d4068`, from which production's live gateway was built | `cc0707cc520cbe59bbe7d4a03dac090fb346c7ac6fe1ff651b1e8ebae90f9acd` |
| `dr-old` | `MIX_ENV=prod mix release`, `b66808ae` | |
| `dr-new` | the same, `a39be848` | |

- The controllers were built with the compile and release steps of `build-release.sh`, in separate trees; both took the compiled dependencies of an earlier rehearsal's release (same `mix.lock`) and compiled the application afresh. The gateway was built with `cargo build --release --locked`, one job.
- Both services ran as the repository's units, `mjolnir-gateway.service` and `mjolnir.service`. P1 and P2 of the serving contract held.
- Not run of `build-release.sh`: `mix hex.audit`, the QUIC helper, the call page. Postgres was off, `iptables` a stub, `mjolnir` had the VM's ids.

**Configuration.** Production's `gateway.toml` and drop-ins as copied for rehearsal R2a, ACME off, self-signed certificates made in the VM; 15 names of production's `apps.toml` and the test app `rehearsal` as rows of the registry. `MJOLNIR_CERT_STORE_NAMES` and `MJOLNIR_GATEWAY_SERVING_QUERY` unset. The VM had no way out during these lines, and the names of Let's Encrypt and of the Cloudflare API resolved to 127.0.0.1.

**The app** is `de-app`, port 3000. "Seeded" is `Registry.put/2` in the running release with a stand-in's id, an owner and the four guest fields; the redeploy's guest metadata is the same values (`DR.guest/0` and `DR.guest_fields/0`).

**The edits** are HTTP requests. A user's go to `127.0.0.1:4000` with a bearer token of a stand-in issuer on the VM's loopback, checked by the release against that issuer's key set; the operator's go to `/run/mjolnir/operator.sock`. Each edit begins in a later clock second than the write before it, and is compared with the row's file as read immediately before it. "Memory equals file" compares `Registry.get/1` with that file, field by field.

**The stand-in** is the one of [the parser change's rehearsal](../archive/2026-12-31-remove-elixir-gateway-parser/rehearsal.md): a process in `Mjolnir.VMRegistry` with a `StateStore` record `running`, which a normal stop ends and removes. The redeploy is `Mjolnir.Deploy.Runtime.start/4` in the running release with `spawn`, `get_ticket` and `exec` replaced and the `:guest` option given, which selects the microkernel path. After each start of the controller every record of intent `running` got its stand-in again.

**The certificate-store precondition** was read before each restart of the controller. Before the first start no controller ran, so it was read just after. Every time: `value: :dormant, state: :dormant, requested: [], claimed: [], allow_list: [], durability: :ok`, no allow-list line in `env`, no requests file.

The rows below leave out the owner's id. Fields not shown did not change.

## RH0. PASS

`/srv/dr/save/rh0`: the registry directory (16 files, `diff -r` equal), the state store, and `controller-release.txt` (`/opt/mjolnir-releases/dr-old b66808ae612f`). `ls /etc/mjolnir/cert-requests.json`: no such file. Started, the base line check of the plan had no finding: 16 files, 16 rows, no matching line.

## RH1. PASS

Release `b66808ae`. The row as seeded:

```
{"app_name":"de-app","custom_domain":null,"guest_kind":"bun-microkernel","guest_pin":"dr-pin-1","image_digest":"b3:dr-seeded-digest","image_path":"/var/lib/mjolnir/images/dr-seeded.img","owner_id":"…","port":3000,"release_snapshot":"seed-1","service_vm_id":"W2xoH1C2sWuW8CVog7RLJn","stateful":false,"updated_at":1798700260,"url":"http://10.215.189.156:3000"}
```

`PUT /api/apps/de-app/domain` by the owner, 200:

```
custom_domain: null -> "de-app.vm.worldtree.network"
guest_kind:    "bun-microkernel" -> null
guest_pin:     "dr-pin-1" -> null
image_digest:  "b3:dr-seeded-digest" -> null
image_path:    "/var/lib/mjolnir/images/dr-seeded.img" -> null
updated_at:    1798700260 -> 1798700263
publication 1798700263852502731274 confirmed by socket at generation 1
```

`DELETE`, 200: `custom_domain` to `null`, `updated_at` to 1798700272, nothing else; the guest fields stay erased. Publication `1798700273371762011370` confirmed by `socket` at generation 2.

## RH2. PASS

Release `a39be848`, every record loaded. Seeded again:

```
{"app_name":"de-app","custom_domain":null,"guest_kind":"bun-microkernel","guest_pin":"dr-pin-1","image_digest":"b3:dr-seeded-digest","image_path":"/var/lib/mjolnir/images/dr-seeded.img","owner_id":"…","port":3000,"release_snapshot":"seed-1","service_vm_id":"GVrjSpKyK3jfmyy2LojaMd","stateful":false,"updated_at":1798700438,"url":"http://10.225.221.26:3000"}
```

**Set by HTTP**, 200. The whole difference to the row of just before:

```
custom_domain: null -> "de-app.vm.worldtree.network"
updated_at:    1798700438 -> 1798700441
publication 1798700441519306069811 confirmed by socket at generation 7
gateway: serving, tcp 10.225.221.26:3000        memory equals file: true
```

**The routed redeploy**, microkernel path:

```
result ok: %{url: "https://de-app.vm.worldtree.network", service_vm_id: "NCjhKR9ZpzFGx6YryfU4d9", release_snapshot: "rel-1798700456", guest_pin: "dr-pin-1"}
publication 1798700457105847543843 confirmed by socket at generation 8
previous GVrjSpKyK3jfmyy2LojaMd -> NCjhKR9ZpzFGx6YryfU4d9: STOPPED (process gone), record :not_found
row: "custom_domain":"de-app.vm.worldtree.network","guest_kind":"bun-microkernel","guest_pin":"dr-pin-1","image_digest":"b3:dr-seeded-digest","image_path":"/var/lib/mjolnir/images/dr-seeded.img","release_snapshot":"rel-1798700456","service_vm_id":"NCjhKR9ZpzFGx6YryfU4d9","updated_at":1798700457,"url":"https://de-app.vm.worldtree.network"
```

The result has no `route` field, which is a confirmed route. VM, release and the four guest fields are those given to the deploy; the row's URL is `https://` and the stored domain, and equals the returned one. The count of the previous VM was 2 before the redeploy: the seeding and the edit.

**Remove by HTTP**, 200. The whole difference to the row of just before:

```
custom_domain: "de-app.vm.worldtree.network" -> null
updated_at:    1798700457 -> 1798700461
publication 1798700461532611298859 confirmed by socket at generation 9
gateway: the name is gone                       memory equals file: true
```

The row names `NCjhKR9ZpzFGx6YryfU4d9`, which is B. (The log of the script quotes generation 8 here, a timed render that had begun before the edit. The line above is the next one in the journal; `pubcheck.py` compared the start of every quoted publication with its edit and found no other such case.)

## RH3. PASS

Before the adoption the row has the four guest fields as seeded. The owner set the domain once more, so that there was one to remove (difference: domain and time).

**Adoption by the operator over HTTP**, `force: true`, 200: `owner_id` becomes `localhost`, `release_snapshot` `adopted-1`, `stateful` true, and the four guest fields become `null` (bead `mjolnir-08hs.29`). Then, with the former owner's token, still valid:

```
HTTP set by owner:    {"error":"app_not_found","app":"de-app"} [404]    differs in: nothing
HTTP remove by owner: {"error":"app_not_found","app":"de-app"} [404]    differs in: nothing
row file: same SHA-256, inode and modification time
```

**Adoption to a second user** (F2): `owner_id` becomes that user's. The same two requests, the same two answers, the file untouched again.

*Extra.* Those requests are refused by the router, which reads the row first. So after each adoption `Domains.set_domain/3` and `Domains.remove_domain/2` were called in the running release with the former owner as `:actor`, past the router: `{:error, :not_found}` twice each time, the file untouched. That answer is the policy's inside the registry's one callback.

**The operator's own edit**, over the socket: set to `de-op.vm.worldtree.network`, 200, difference domain and time, confirmed by `socket` at generation 11; remove, 200, the same, generation 12. Memory equals file.

## RH4. PASS

`a39be848` seeded the app again (stand-in `TCPtdrV1sGH63yGejHfyYE`) and set its domain; the registry directory was copied. Then the controller of `b66808ae`, with no domain edit before these checks:

```
controller up: "dr-old-b66808ae612f"
publication 1798700551085011754034 confirmed by unchanged at generation 13
base line check: files 17, rows 17, no finding
registry files as a39be848 left them (diff -r)     memory equals file: true
gateway: de-app.vm.worldtree.network serving, tcp 10.229.27.222:3000
```

A set to `de-app2.vm.worldtree.network` on this release: 200, the domain and the time change **and the four guest fields become `null`**, as in RH1; publication `1798700577570637185674` confirmed by `socket` at generation 15. The remove: 200, domain and time, generation 16.

**Forward again** to `a39be848`: starts, first publication `1798700617378564235730` confirmed by `unchanged` at generation 16, base line check without a finding, registry files as `b66808ae` left them. A set to `de-app.vm.worldtree.network`: 200, difference domain and time only (the guest fields were already `null`), publication `1798700639547640807146` confirmed by `socket` at generation 18.

This way back was made against `b66808ae`. When A3 records another commit, or `add-registry-complete-load` is deployed first, the line is repeated against that release before R1.

## What was not rehearsed

- A real guest: its boot, its image, the end of a hypervisor. "Stopped" is `Mjolnir.VM.stop_if/2` ending a process.
- The race itself over HTTP, an adoption or a redeploy between the router's authorisation and the write. RH3's extra shows the refusal at the write; the interleaving is the tests'.
- `:row_identity` (step 4 of D1) and a failed write in a running release. No line asks for them.
- A deploy through the API and `mj`.
- The previous VM's address in a second app, the veto refusing a stop, and `MJOLNIR_GATEWAY_SERVING_QUERY` at another value.

## What is left in the VM

One run for both changes, one state. The VM runs; `mjolnir` and `mjolnir-gateway` are stopped, and the gateway's unit is disabled as before. `/opt/mjolnir` does not exist, as before.

- `/srv/dr`, 105 MB: `bin` (scripts), `rec/run` (the logs of the recorded run), `rec/smoke` (the dry run), `rec/journal.gz`, `rec/restore.log`, `logs` (builds), `orig` (what was there before), `last` (`/etc/mjolnir`, `/var/lib/mjolnir` and `/var/lib/mjolnir-gateway` at the end, the activation records among them), `save` (`rh0`, the spare fixture, the gateway of `a39be848`, the earlier gateway build `ab803327`).
- `/opt/mjolnir-releases/dr-old` (189 MB), `dr-new` (190 MB) and the staged tree of the aborted deploy, `a39be84880fa-20261231T071034Z-47620` (231 MB, its build complete, never activated).
- `/srv/mj/native/target/release/mjolnir-gateway` is now the build `cc0707cc…`; the one it replaced is in `/srv/dr/save`.
- Packages `openssh-server` and `rsync` installed and `openssh-client` upgraded with them; `ssh.service` and `ssh.socket` are stopped and disabled. `hex` under mise's Elixir, mise's trust of the staged tree, `/var/cache/mjolnir`, and `/tmp/mjolnir`, empty.

Put back and compared equal by `restore.sh`: `/etc/mjolnir`, `/var/lib/mjolnir`, `/var/lib/mjolnir-gateway`, `/usr/local/bin/mjolnir-gateway` and `/etc/hosts`; put back as well: the gateway's unit file and `/root/.ssh/authorized_keys`. Removed: `mjolnir.service`, `dr-issuer.service`, the stubs `iptables`, `psql` and `pg_isready`, the routes, the `sshd` drop-in, the issuer's key and the tokens. The VM has its way out. On the Mac the worktree of RH5 was removed with `git worktree remove`, and the temporary key deleted.
