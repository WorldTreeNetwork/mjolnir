# Application releases

`/opt/mjolnir` is the stable symlink to a complete deployed source/build tree
under `/opt/mjolnir-releases/<revision>-<timestamp>-<pid>`. Systemd and helper
commands continue to use `/opt/mjolnir`. VM roots, databases and credentials
remain in `/var/lib/mjolnir` and `/etc/mjolnir`.

## Deploy

Before restarting a production controller, take fresh protected database/configuration
backups, verify an off-host copy, and retain a tested restore path. On local
development and other non-production hosts, a protected local backup with a
verified restore is sufficient; an off-host destination is optional and must not
block an upgrade. Include durable signing keys in the protected backup and retain
the previous release for rollback in either environment.

Before every controller deploy, and before every other restart of the controller,
read the state of the certificate requests on the host. `mjrpc` is defined under
"[Call the running controller](#call-the-running-controller)":

```sh
mjrpc 'IO.inspect(Mjolnir.Gateway.CertRequests.status(), limit: :infinity)'
```

**Do not deploy when `value` is `{:unresolved, :unreadable}` or
`{:unresolved, :lost}`.** A new controller would forget which names the gateway
still orders. Go to "[Under `unreadable` or `lost`](#under-unreadable-or-lost)".
The deploy does not check this itself (`mjolnir-08hs.24`). It applies to every
form of `deploy.sh` that builds the controller, which is all but `--gateway` and
`--relay` without `--full`, and to `scripts/cutover-release.sh`. When `status/0`
does not answer, read `CertRequests.unresolved()` in the same way.

Two more things before every controller restart: 31 seconds without an app deploy
("[Times, and a restart after a deploy](#times-and-a-restart-after-a-deploy)"),
and no `load incomplete` in the journal
("[`Deploy.Registry: load incomplete`](#deployregistry-load-incomplete)").

A controller restart briefly interrupts its API and tenant PostgreSQL connections; guest
hypervisors stay in independent systemd scopes. Active database transactions
must quiesce before activation, and clients must tolerate reconnecting.

```sh
just host=root@server deploy
# Controller, dependencies and bundled runtime only; leave host sidecars alone:
./scripts/deploy.sh root@server --app-only
# Gateway only; does not restart or modify the controller release:
./scripts/deploy.sh root@server --gateway
# Controller plus gateway:
./scripts/deploy.sh root@server --gateway --full
```

The core Rust workspace is portable across release directories. The optional
LAN-files guest executable has its own workspace/lockfile because it requires
pinned sibling source checkouts; see its README for explicit builds.

Existing `--agent`, `--rootfs`, `--runner`, and `--no-iroh` options remain.
Gateway-only cannot be combined with those options without `--full`.
The deployment syncs the working tree, as before; commit intended changes first.

Every deployment creates a new tree, copying dependency/build caches and installed
helpers without hardlinks. Rsync never writes through the active symlink. The
host's `.mise.toml` pins select the compiler/runtime through `mise exec`. Native
compilation and the Hex advisory audit finish before controller
activation. `scripts/build-release.sh` runs `mix hex.audit` and refuses the
release when the SARIF report has any result. On 2026-12-29 that refused
mint 1.12.1; 1.12.2 is the fix. An activation that fails on a `TimeoutError`
in its pre-switch guest check changed nothing: rerun
`scripts/cutover-release.sh` on the staged tree. That check allows 35 seconds for
each VM, and a VM with a very large root filesystem takes longer (31 to 33
seconds at 25 GB, `mjolnir-08hs.20`). Before a controller deploy, make sure none
is running: `mj info <id> --json` has `rootfs_bytes`. Snapshot and kill your own
test VM first. Elixir and native builds each run with a two-CPU quota and4GiB memory limit;
native compilation also limits Cargo to one concurrent job. Build and activation
run as separate transient systemd units and
survive SSH disconnection. A disconnected build can finish, but deployment does
not automatically advance from build into activation after its client exits.

Activation is serialized by a host file lock. It checks the current controller,
all hypervisor PIDs, guest boot IDs, agent exec, secret mounts, and PostgreSQL
transactions before switching the symlink with atomic rename. It installs the
canonical unit, restarts the controller, and verifies the same guest identities,
PostgreSQL readiness, release marker, every loaded packaged dependency version,
bundled ERTS, and actual code/release root. IEx is bundled for remote shells and
is allowed to be unloaded. There is no application-only hotload in this procedure.

Optional `/etc/mjolnir/release-checks.json` extends verification to public URLs:

```json
{"urls": ["https://example.com/", "https://api.example.com/api/health"]}
```

Previously responding statuses below500 must remain the same. Baseline timeouts
and5xx responses are recorded as pre-existing failures, not successful probes.
An empty/missing configuration supplies no public endpoint coverage.
Evidence is private under `/var/lib/mjolnir/releases/<activation>/`.

If restart or verification fails, activation restores the old link and unit,
restarts it, verifies its original marker and guest baseline, and exits nonzero.
A failed rollback remains explicitly `rollback_requested` in the journal and
requires operator investigation. Automatic rollback applies to the controller
release/unit, not database contents, gateway, Redis, blob door or base images.
Application data/schema compatibility with the prior release must be reviewed
before deployment. No release or backup is automatically deleted.

Default full deployments apply host sidecar installations after controller
verification; failures there report a failed command with the controller already
updated. `--app-only` provides the isolated controller maintenance path.

## Deploys, domain edits and the previous VM

Live since 2026-12-31: the registry load and the domain edit with `a39be848`
(14:42 UTC), the stop of the previous VM with `4b91a66f` (14:49 UTC). Record:
`openspec/changes/archive/2026-12-31-add-registry-complete-load/rollout.md`. It also has the first
redeploys and the first domain edit, made the same day on `5c6b8b58`.

"Routed" below means an app with a stored custom domain, on a controller with
routes enabled. For any other app a redeploy stops the previous VM at once, and
the three results, the write count and `named` do not apply (`mjolnir-08hs.32`).

### What became of the previous VM

A routed redeploy first publishes the new route. Then it decides about the VM it
displaced. There are three results:

| Result | Meaning | Journal line |
|---|---|---|
| `stopped` | The VM accepted the stop and its process ended normally | `Deploy.Runtime: <app> previous VM <id> stopped` |
| `kept` | This deploy sent no stop, or the VM refused it. The VM may still be running | `Deploy.Runtime: <app> previous VM <id> kept (<word>)` |
| `unknown` | A stop may have been sent, and no clean end was seen. The VM may have ended, may be ending or may still be running | `Deploy.Runtime: <app> previous VM <id> unknown (<word>)` |

After `stopped` the deploy's answer has no `route` field. After the other two,
the last line of the API's answer has `route: "pending"`, `route_detail` (a
sentence, also sent as a progress line), `previous_vm` (`kept` or `unknown`),
`previous_vm_id` and `previous_vm_reason` (the word).

**`route: "pending"` means that the cutover is not complete.** It does not say
that the route failed. `route_detail` says which part is missing:

- "the route is not confirmed": the publication was not confirmed.
- "the publication is confirmed, but `<domain>` is not verified at the new VM".
- "the route is confirmed; previous VM `<id>` was not stopped (`<word>`)".
- "the route is confirmed; a stop may have been sent to previous VM `<id>`".

A first deploy, or a redeploy onto the same VM, can also answer `pending`. It
then has no `previous_vm` fields and no line of the table.

The words of `kept`:

| Word | What failed |
|---|---|
| `route` | The publication was not confirmed |
| `omitted` | The publication left the domain out |
| `target` | The address of the new VM is not known |
| `served` | The domain is not served at the new VM alone, in the publication's check |
| `named` | Another app or a configured extra domain names the previous VM |
| `process` | The previous VM has no registered process, or it changed during the decision |
| `state` | Its state could not be read, is not `running`, or has no usable address |
| `untyped` | The publication's check gives no typed endpoint |
| `points` | A route in the check may point to the previous VM |
| `veto` | The running gateway did not confirm. Its own word is in the line `veto kept the previous VM (<word>)`; see [the table](#count-confirmations-and-kept-vms) |
| `base` | A pass through the lock of `gateway.toml` overlapped the deploy, for example a certificate install or renewal |
| `registry` | The registry's load was incomplete; see [below](#deployregistry-load-incomplete) |
| `count` | The registry wrote a row naming this VM since the displacement, or restarted, or the count could not be read |
| `deadline` | The decision took too long |
| `stale` | Too much time passed between the question to the gateway and the last check |
| `expired` | The stop request reached the VM too late, and the VM refused it |
| `not_running` | The VM refused because it was not `running` |
| `died` | The process that decides ended before it announced a stop |

The words of `unknown`: `abnormal` (accepted, ended with an error), `ending`
(accepted, end not seen in time), `gone` (ended without an answer), `no_answer`,
`died` and `deadline` (the deciding process ended after it announced a stop),
`unproven` (no result by the cutoff).

What to do after `kept` or `unknown`: nothing stops that VM later
(`mjolnir-migo`), and the deploy does not try again. Until it is gone, both
versions can run, scheduled jobs against a shared database included. Look at
`mj info <id>`, check that no app row and no route uses the VM, then
`mj kill <id>`.

```sh
mjolnir-gateway serving | jq .     # the routes; none may point to the VM's address
# The rows that name it. mjrpc: "Call the running controller"
mjrpc 'Mjolnir.Deploy.Registry.list() |> Enum.map(&{&1.app_name, &1.service_vm_id}) |> IO.inspect(limit: :infinity)'
```

### Find a displaced VM afterwards

The lines of the results are best effort: a deploy that died may leave none. The
displacement record is written before the decision:

```
Deploy.Runtime: replaced '<app>' service VM <id> with <new>
```

```sh
journalctl -u mjolnir --since "2026-12-31 14:49 UTC" -o short-iso |
  grep -E "Deploy\.Runtime: (replaced '|veto kept |.* previous VM [^ ]+ (stopped|kept|unknown))"
```

For each `replaced` line without a `stopped` line for the same id, look at the VM
itself, as above.

### Times, and a restart after a deploy

The decision uses five application settings, in milliseconds. No environment
variable sets them.

| Setting | Default | Limit |
|---|---|---|
| `stop_decide_ms` | 15000 | The last check must be made within this time |
| `stop_evidence_ms` | 3000 | Longest time from the question to the gateway to that check |
| `stop_accept_ms` | 2000 | How long the VM may accept the request after that check |
| `vm_stop_timeout_ms` | 10000 | The wait for the VM to end, and for the read of its state |
| `stop_cleanup_ms` | 1000 | From the end of the decision to the deploy's return |

A decision takes at most about 30 seconds with the defaults, after the
publication. Before any restart of the controller, start no app deploy and wait
31 seconds after the last one returned or was lost. The wait is the sum of all
settings but `stop_evidence_ms`, plus 3 seconds. Read the values in force:

```sh
mjrpc 'IO.inspect(Mjolnir.Deploy.Stop.settings())'
```

After the restart, look at the VMs displaced since the last such look
("Find a displaced VM afterwards"): a restart can cut a stop short.

### `Deploy.Registry: load incomplete`

The deploy registry is one JSON file per app under
`/var/lib/mjolnir/deploy/registry/`, read when the registry starts. When a
`.json` file gave no row, or the directory could not be listed, the journal has:

```
Deploy.Registry: load incomplete (<n> skipped); a routed deploy that has not yet read its write count keeps its previous VM, until the registry starts with a complete load
```

Beside it stands the cause: `Deploy.Registry skipping <path>: <reason>` for each
file, or `Deploy.Registry could not list <dir>: <reason>`, with `<n>` then 0.

What it means: an app whose file was skipped has no row. A routed redeploy of any
app that gets as far as the write count keeps its previous VM, with the word
`registry`. An earlier check that fails gives its own word. Nothing but a start
of the registry with a complete load ends this state. A later deploy of the
skipped app does not.

What to do: do not move, edit or delete a registry file, and make no controller
deploy. Note the lines and the files they name, and take them to the owner. The
repair procedure is not written yet (`mjolnir-08hs.33`).

Check this before and after a controller deploy (the base line check of
`openspec/changes/archive/2026-12-31-add-registry-complete-load/rollout-plan.md`, "The registry
precondition"):

```sh
I=$(systemctl show mjolnir -p InvocationID --value); echo "$I"    # not empty
systemctl show mjolnir -p ExecMainStartTimestamp
journalctl -u mjolnir _SYSTEMD_INVOCATION_ID="$I" -o short-iso | sed -n 1,2p
journalctl -u mjolnir _SYSTEMD_INVOCATION_ID="$I" -o cat |
  grep -cE 'Deploy[.]Registry (skipping|could not list)|Deploy[.]Registry: load incomplete'
```

The first journal line must be from the start of the invocation, or the count
proves nothing. The count must be 0. A line from before a restart of the registry
alone still counts. The plan also compares the files with the rows: every file
decodes, the names in the files are all different and equal the names of the
rows, and each file is named after its app (lower case, every character outside
`a-z`, `0-9`, `_` and `-` replaced by `_`).

### Domain edits

A domain edit (`PUT` or `DELETE /api/apps/<app>/domain`) changes the app's row as
it is at the write. Only the domain and `updated_at` change, so an edit that
overlaps a deploy cannot put the old VM back into the row. The right to edit is
checked again at the write.

**404 `app_not_found`**: there is no such app, or the caller may not change it.
It can mean that the app changed owner, also between the start of the request and
the write. Nothing was changed.

**500 `domain_set_failed` or `domain_remove_failed`**: the registry refused or
failed the write, and nothing was changed. The body gives no reason. The journal
does. When every edit of one app fails and the line says `row_identity`, the
app's stored record failed its check:

```
Deploy.Registry row_identity for "<app>": <what was found>
```

| What was found | Cause | What to do |
|---|---|---|
| `the stored record: enoent` | The file is absent | Redeploy the app. That writes the file |
| `the stored record: ` and another reason, such as `eacces`, `invalid json at <n>` or `invalid record` | The file cannot be read or decoded | Do not edit it. The next start would skip it: treat it as "load incomplete" |
| `the stored record is of "<other>"` | Another app name is at that path. Two names that differ only in case or in replaced characters share one file (`mjolnir-08hs.30`) | Do not redeploy either app: a deploy overwrites the file. Take it to the owner |

A request that ends without one of these answers, for example on a timeout, may
still have been written. Read the app's domain before you repeat it.

## Gateway certificates

Decision record: `docs/decisions/0024-gateway-apex-certs.md`. State root is
`$STATE_DIRECTORY`, in production `/var/lib/mjolnir-gateway`. Certificates by
request, withdrawal and the rollback of that change: "The certificate store".

### What the gateway issues

One certificate per name, each with a single SAN, in
`<state>/acme/names/<name>/` (`_wildcard.<apex>` for a wildcard). The old
combined certificate in `<state>/acme/{fullchain,privkey}.pem` is read only,
and serves a name only until that name has its own certificate.

Wanted names come from the base file, before drop-ins merge. For each
`[[domain]]`: the suffix, plus `*.<suffix>` when `wildcard` is on. `wildcard`
defaults to true for fallthrough `iroh`, `parked` and `sites`, and false for
`none`. It does not change routing. Each base `[[route]]` and `[[alias]]`
host is wanted too. `[acme].domains`, when present, replaces that list.

The gateway starts on the certificates it has stored and issues in the
background. A failed order does not stop serving. Due names run one at a
time: names of the base file first, then requested names, soonest expiry
first in each. One attempt is limited to 5 minutes, including
TXT cleanup. Before an order the issuer writes that name's `attempt.json`
with the next permitted time: 1 hour, doubling up to 24 hours, or the CA's
`Retry-After` when that is longer. The file is removed only after the
certificate is stored. An incomplete attempt waits, including across a
restart of the process. When the account cannot be opened, no name is
ordered until one shared time: an hour when the request may have reached
registration, the CA's `Retry-After` if that is longer, and five minutes
when the CA was not reached. That wait is in memory, so a process restart
tries once more. A changed directory or email may be tried at once. A changed
Cloudflare token does not end the wait; restart the gateway.
Before any order or account registration the store's parent directories are
synced.

`native/vendor/instant-acme` is vendored instant-acme 0.7.2 (see its
`VENDOR.md`). Let's Encrypt staging serves a `dns-persist-01` challenge
without a `token`, which the upstream crate (also 0.8.6) refuses for the
whole authorization. Production Let's Encrypt did not offer that challenge
on 2026-12-29. The gateway refuses a selected challenge whose token is
empty or not base64url.

At load, the listener check refuses TCP listeners, including the QUIC
metrics endpoint, that this host cannot bind together. `SIGHUP`
(`systemctl reload mjolnir-gateway`) reloads config and certificates in
place. The unit sets `RestartForceExitStatus=SIGHUP`.

`applied-config` in the state root holds the digest of the config the
running gateway applied. The controller reads it only on the fallback path
(see "The serving socket"). On start the gateway exits 1 when a marker with a
different digest cannot be removed or truncated.

Run `mjolnir-gateway config check --json` as user `mjolnir`. It prints
version, digest, apexes, names and hosts, and since 2026-12-30 `http01` and
`certificates`, the declared issuer of every name. `mjolnir-gateway config classify <host>`
prints one word: `local`, `iroh`, `parked` or `reject`. Neither command
reads `GATEWAY_CONFIG`. The controller takes apexes from this check, not
from `MJOLNIR_GATEWAY_APEXES`.

A deploy of an app with a domain stops the previous VM only after the gateway
confirms the route on the new VM. Otherwise both keep running, and the warning
names the old one. How it is confirmed: "The serving socket".

### Production on 2026-12-29

This describes the certificate rollout of that morning. The gateway and the
controller were replaced the same evening ("The serving socket") and again on
2026-12-30. The current state and rollback set are under "The certificate store".

Gateway binary from commit `899b72c6`, sha256
`53561a5e15c9083e1b1f995c78b3a3c2d461b9b5f0aa1d182c64f4f1fedc4c27`, live
since 2026-12-29 08:36 UTC. It was built in a `ci-ubuntu-24.04` Mjolnir VM
and installed with the same steps `deploy.sh --gateway` runs. Controller
release `87eec25f` live since 08:53 UTC. That controller expects the new
gateway's `config check`. The previous gateway binary is a valid rollback
only together with the previous controller. Rollback material is
`/var/lib/mjolnir/rollback/gateway-2026-12-29` (previous binary, unit and
config).

These six names each have their own certificate, valid to 2027-03-29. They
were issued within 15 seconds of the first start because Let's Encrypt
still held valid authorizations:

- `*.vm.worldtree.network`
- `vm.worldtree.network`
- `worldtree.network`
- `mimir.worldtree.network`
- `*.sites.worldtree.network`
- `sites.worldtree.network`

`[acme].domains` is still in `/etc/mjolnir/gateway.toml` and must stay for
now (bead `mjolnir-xies`). `Mjolnir.Gateway.Certs.remove_acme_pin/1` was
not run. Without the pin the production config yields 22 names, because
every `[[domain]]` suffix is ordered and eight of the twelve are in zones
the Cloudflare token cannot write: identikey.me, identikey.io,
hypersigil.world, intentional.agency, mutualdream.net, provisions.coop,
startupcentral.build, taskmaster.dev.

A new wildcard apex in a worldtree zone needs a `[[domain]]` block, its
names added to `[acme].domains`, then `systemctl reload mjolnir-gateway`.
No deploy. A failed issue keeps the current certificates.

### Issuance test before a gateway deploy

This is the staging procedure that worked on 2026-12-29. Never print the
token.

Copy the binary to the host. Write a config with loopback listeners (for
example `127.0.0.1:18080` and `127.0.0.1:18443`), directory
`https://acme-staging-v02.api.letsencrypt.org/directory`, the production
token file path, and one throwaway `[[domain]]` under `worldtree.network`
with `wildcard = true`. Start it with its own state directory:

```sh
systemd-run --unit=<name> \
  -p User=mjolnir -p Group=mjolnir \
  -p StateDirectory=<own name> \
  -E GATEWAY_CONFIG=<file> \
  <binary>
```

Expect `certificate stored` in the journal once per name, after about a
minute each. Check a name with:

```sh
openssl s_client -connect 127.0.0.1:18443 -servername <name>
```

`systemctl kill -s HUP <name>` must keep the same pid. A restart must log
`no certificate is due`. Then stop the unit and remove its config and its
state directory.

## The serving socket

The running gateway says what it serves on a read-only unix socket, and the
controller confirms publications with it. Decision record:
`docs/decisions/0025-controller-asks-running-gateway.md`. Live since
2026-12-29, gateway 23:15 UTC and controller 23:21 UTC, both from `980bce60`.

| Path | What it is |
|---|---|
| `/run/mjolnir-gateway/` | `mjolnir:mjolnir 0750`. systemd creates it at each start of the unit and removes it at each stop |
| `/run/mjolnir-gateway/serving.sock` | The socket, `0600`. Serves root and user `mjolnir` only |
| `/run/mjolnir-gateway/serving.lock` | Empty file, `0600`. The gateway holds `flock` on it until it exits. Do not remove it while the gateway runs |
| `/sys/fs/cgroup/system.slice/mjolnir-gateway.service/cgroup.procs` | Read by the controller. An answer counts only when the process that listens is in this list |
| `/var/lib/mjolnir-gateway/applied-config` | Still written by the gateway. Read by the controller only on the fallback path |

### Ask it

```sh
mjolnir-gateway serving | jq .                      # table on stdout, answering pid on stderr
mjolnir-gateway serving mimir.worldtree.network | jq .host
systemctl show -p MainPID mjolnir-gateway           # must equal the pid
```

`--socket PATH` asks at another path. The command shows what the socket says
and does not make the control group check, so compare the pid. Exit 1 with one
line on stderr means there was no usable answer.

In the answer, `reload.started` equal to `reload.finished` means no reload is
in flight. `reload.rejected` names the last reload when it was refused (`io`,
`parse`, `invalid`, `marker` or `internal`); the reason is in
`journalctl -u mjolnir-gateway`. `applied.generation` counts from 0 at each
start of the gateway.

### The setting

`MJOLNIR_GATEWAY_SERVING_QUERY` in `/etc/mjolnir/env`, read when the
controller starts:

- `auto`, also when it is unset. The socket confirms. The marker is used only
  when nothing exists at the socket path.
- `off`. The marker confirms, and no question is asked before a stop. The
  setting governs those two things only; it does not switch off other reads of
  the socket that later releases add.
- `required`. The marker is never used. A missing socket is unconfirmed.

Any other text, an empty value included, acts as `required`. The controller
logs the mode in force once at start:
`Gateway.Routes: serving query mode is auto`.

### Check the unit (P2)

The control group check is worth something only while the gateway is alone in
its unit. Run this after every gateway deploy and every gateway rollback, on
the effective unit, with no reload in progress:

```sh
systemctl show mjolnir-gateway -p ControlGroup -p KillMode -p Delegate \
  -p DropInPaths -p MainPID -p ExecStart -p ExecReload -p ExecStop \
  -p ExecStartPre -p ExecStartPost -p ExecStopPost -p ExecCondition
stat -fc %T /sys/fs/cgroup
cat /sys/fs/cgroup/system.slice/mjolnir-gateway.service/cgroup.procs
find /sys/fs/cgroup/system.slice/mjolnir-gateway.service -mindepth 1 -type d
```

Expected: `ControlGroup=/system.slice/mjolnir-gateway.service`,
`KillMode=control-group`, `Delegate=no`, `DropInPaths=` empty, `ExecStart` with
the one path `/usr/local/bin/mjolnir-gateway`, `ExecReload` with
`/bin/kill -HUP $MAINPID`, and no line for the other five. Then `cgroup2fs`,
exactly `MainPID`, and no directory.

After a gateway deploy also compare the digest the gateway serves, the marker
and the files. All three must be equal:

```sh
mjolnir-gateway serving 2>/dev/null | jq -r .applied.digest
cat /var/lib/mjolnir-gateway/applied-config
sudo -u mjolnir mjolnir-gateway config check --json 2>/dev/null | jq -r .digest
```

The controller renders at about 0.5, 15, 60 and 180 seconds after its start.
A release from before this change rewrites `apps.toml` and reloads each time,
so the marker and the check can differ for a moment. Compare again before
calling it a failure.

### What `config check --json` prints

`mjolnir-gateway config check --json` reads the files on disk, not the running
gateway. It prints one JSON object. When the files do not load it prints the
reason on stderr and exits 1. The controller uses it for its candidate route
file (`--replace FILE=CANDIDATE`) and for the last check of a publication.

| Field | Content |
|---|---|
| `version` | `1` |
| `digest` | SHA-256 over the base file and the drop-ins. The requests file is not in it |
| `apexes` | `suffix`, `fallthrough` (`iroh`, `none`, `parked` or `sites`) and `wildcard` of each |
| `names` | The DNS-01 list: `[acme].domains` when set, otherwise every name of the base file whose issuer is `dns-01` |
| `hosts` | Every accepted route and alias: `fqdn`, `kind` (`route` or `alias`), `source` (the file) and `backend` (as written), and the endpoint below |
| `http01` | Whether ACME is enabled, so that requested names are ordered |
| `certificates` | `name`, `issuer`, `declared_by`, `apex`, `reason` and `requested` of each name; see [Read the state](#read-the-state) |

The endpoint is what the gateway's loader parsed from `backend`. It is there since
the gateway of 2026-12-31 01:25 UTC:

- a route to an address has `tcp`: `ip`, `port`, and `scope` only for an IPv6
  scope id that is not zero;
- a route to a unix socket has `unix`, the path;
- an alias has neither.

The controller reads the endpoint and never takes an address out of `backend`.

**`untyped`** means that the check printed routes without `tcp` or `unix`: the
installed gateway binary is older than these fields. The controller logs
`Gateway.Routes: untyped check: <binary> prints no endpoints; a previous VM of an
app with a domain is kept`. Routes are still published, but every redeploy of an
app with a domain keeps its previous VM, under every value of the setting. This is
the state after a rollback of the gateway alone to such a binary. Install the
newer gateway again within the day, and look at the VMs named as kept. A body in
which some routes have an endpoint and others have none is refused as unreadable.

**In the tests.** The Elixir tests tagged `:gateway_binary` run the real gateway,
`native/target/debug/mjolnir-gateway`, or `debug/mjolnir-gateway` under
`CARGO_TARGET_DIR` when that is set. `mix test` does not build it:

```sh
(cd native/mjolnir_gateway && cargo test --no-run)   # not `cargo build`: it leaves out the test hooks
MJOLNIR_REQUIRE_GATEWAY_BINARY=1 mix test
```

`mix test` includes these tests by itself when the binary exists, is not older
than the files under `native/mjolnir_gateway/src` and has the test hooks.
Otherwise it leaves them out. It prints one line that says which, and why. With
`MJOLNIR_REQUIRE_GATEWAY_BINARY=1` an unusable binary ends the run before any
test; set it for the run before a deploy.

### Count confirmations and kept VMs

```sh
journalctl -u mjolnir --since "2026-12-29 23:21 UTC" -o cat |
  grep -oE "confirmed by (socket|unchanged|inference)" | sort | uniq -c
journalctl -u mjolnir --since "2026-12-29 23:21 UTC" -o cat |
  grep -E "Gateway.Routes: publication .*(was not confirmed|after the deadline|did not return)"
journalctl -u mjolnir --since "2026-12-29 23:21 UTC" -o cat |
  grep -oE "veto kept the previous VM \([a-z_]+\)" | sort | uniq -c
```

`socket` wrote the file and saw the gateway load it. `unchanged` wrote nothing,
because the gateway already served the routes. `inference` used the marker.
Look at every `inference` outside a gateway restart and at every unconfirmed
publication: both count against removing the marker (`mjolnir-08hs.7`).

An unconfirmed publication is retried after 30 seconds. A deploy that was
waiting for it returns `route: "pending"` and keeps the previous VM.

A veto is the last question before a stop. Its words:

| Word | The gateway |
|---|---|
| `busy` | had a reload in flight |
| `refused` | had refused its most recent reload |
| `instance` | had restarted since the confirmation |
| `generation`, `contradiction` | gave a lower generation, or the same one with another digest |
| `served` | did not serve the domain at the new VM alone |
| `points` | still had a route to the previous VM, or one with an IPv6 scope |
| `absent` | had no socket |
| `connect`, `deadline`, `peer`, `procs`, … | gave no answer that passed the checks; the word names the check (`lib/mjolnir/gateway/serving.ex`) |

Nothing stops a kept VM later (`mjolnir-migo`). The deploy's output and the
log name it. Check that no route or app uses it before `mj kill`. All reasons for
a kept VM: "[What became of the previous VM](#what-became-of-the-previous-vm)".

### When it goes wrong

- **The socket stays dead after an accept error.** Any error from `accept`, a
  short lack of file descriptors included, ends the serving socket until the
  gateway restarts. The gateway logs `serving listener ended` once and keeps
  proxying. Publications are then unconfirmed (`connect`) and VMs are kept.
  Restart the gateway, or set `off`.
- **An answer is outside a budget.** The log line of the publication says
  `too_large`, `frame`, `heap` or `deadline`. The budgets are 8 MiB for the
  answer, 64 MiB of heap for the process that reads it, and one second. In
  the measurements for this change a growing table met the heap first, at
  roughly 15,000 routes; on a slow host the one-second limit can come sooner.
  Production has 26 hosts. Nothing is confirmed from part of an answer and the
  marker is not used. Set `off`.
- **`serving socket absent … confirming by inference`** at each written
  publication is expected on `auto` after a gateway rollback. Otherwise the
  gateway was restarting or did not create its socket; look for
  `serving socket was not created` in its journal.

### Roll back the controller's behaviour

Fastest first:

1. Set `MJOLNIR_GATEWAY_SERVING_QUERY=off` in `/etc/mjolnir/env` and
   `systemctl restart mjolnir` (about four seconds; VMs keep running).
2. Activate the previous controller release ("Inspect and roll back"). It
   needs only the marker, which the gateway still writes.
3. Roll back the gateway, below. The controller on `auto` then uses the marker.

### Roll back the gateway

This goes back beyond the socket. The gateway that runs since 2026-12-30 is
rolled back one step by "Roll back the certificate store", and that comes first.

The saved set is `/var/lib/mjolnir/rollback/gateway-serving-query-2026-12-29/`:
the binary from `899b72c6` (sha256
`53561a5e15c9083e1b1f995c78b3a3c2d461b9b5f0aa1d182c64f4f1fedc4c27`), its unit,
and copies of `gateway.toml`, `gateway.d/` and `applied-config`. Do not use
`gateway-2026-12-29` beside it: that binary (`c163b599…`) has no `config`
subcommand, and neither this controller nor `87eec25f` can publish with it.
The configuration copies are for comparison. The controller has written
`apps.toml` since, so do not copy them back as a routine step.

Five lines, as root on the host, each checked before the next:

1. `systemctl stop mjolnir-gateway`. The installed unit still declares the
   runtime directory, so systemd removes it. Public sites are down from here
   until line 4.
2. `sh /opt/mjolnir/scripts/gateway-runtime-dir-clean.sh`. It prints that
   nothing is at `/run/mjolnir-gateway`, or removes a leftover. It refuses
   (exit 1, nothing removed) when the directory is not `mjolnir`'s, holds
   anything but the socket `serving.sock` and the file `serving.lock`, or a
   process has either open. Then stop and look. The script is newer than
   release `980bce60`; if the active release does not have it, copy it from
   the repository first.
3. Put the saved binary and unit back:

   ```sh
   R=/var/lib/mjolnir/rollback/gateway-serving-query-2026-12-29
   install -m755 $R/mjolnir-gateway /usr/local/bin/mjolnir-gateway
   install -m644 $R/mjolnir-gateway.service /etc/systemd/system/mjolnir-gateway.service
   systemctl daemon-reload
   ```

4. `systemctl start mjolnir-gateway`. The unit is active, P2 holds, public
   hosts answer as before, and `applied-config` equals the digest of
   `config check --json`.
5. Prove that a publication is confirmed. Ask for one:

   ```sh
   (set -a; . /etc/mjolnir/env; set +a
    /opt/mjolnir/_build/prod/rel/mjolnir/bin/mjolnir rpc \
      'IO.inspect(Mjolnir.Gateway.RouteReconciler.publish(), limit: 5)')
   ```

   - With the controller of this change on `auto`: it returns
     `{:ok, :confirmed, …}` and the log says `confirmed by inference`.
   - With the controller of `87eec25f`, which logs no such word: it returns
     `{:ok, :confirmed, …}` and `applied-config` equals the digest of
     `config check --json`.

The order matters because systemd removes the runtime directory at the stop
only while it knows the unit that declares it. With the old unit and
`daemon-reload` first, the directory stays. After an orderly stop it holds only
the lock file, and `auto` still falls back. After a killed gateway it can also
hold a dead socket. That is an entry at the path, so `auto` refuses to fall
back and every publication stays unconfirmed until line 2 is done.

## The certificate store

The gateway can obtain a certificate by HTTP-01 for a name the controller asks
for, and keep it in its own store. Decision record:
`docs/decisions/0026-one-certificate-store.md`. Contract:
`openspec/changes/add-one-certificate-store/`. It is a trial for at most 16
*proof names* in all. It is live since 2026-12-30. Since 2026-12-31 the allow-list holds one name,
`store.ishadai.org`, which the gateway obtained and serves. Every other
certificate still takes the old path: a one-shot, a `[[cert]]` block, the
nightly timer.

Three rules before anything else:

- **Only the controller writes the requests file.** Never move, rename, edit or
  delete it while a controller runs. The one exception is "Withdraw by hand",
  with the controller stopped.
- **Zero claims before the saved gateway or the saved controller release is
  installed.** See "Roll back the certificate store".
- **No restart and no deploy of the controller while the value is `unresolved`
  with `unreadable` or `lost`.** See "Under `unreadable` or `lost`".

| Path or setting | What it is |
|---|---|
| `MJOLNIR_CERT_STORE_NAMES` in `/etc/mjolnir/env` | The allow-list. Read when the controller starts |
| `/etc/mjolnir/cert-requests.json` | Requested names and names being withdrawn. `root:mjolnir 0640`. Present since 2026-12-31 16:47 UTC |
| `/var/lib/mjolnir-gateway/acme/names/<name>/` | One directory per name: `bundle.pem`, `authority`, `provenance.json`, and `attempt.json` while an attempt is incomplete |
| `/etc/mjolnir/certs/<slug>/`, `/var/lib/mjolnir-gateway/issued/<slug>/` | The two directories of the old path |
| `mjolnir-cert-renew.timer`, `.service` | The nightly renewal of `[[cert]]` blocks. It never renews a requested name |

`<proof-name>` below stands for a name the owner has chosen. The first, chosen 2026-12-31, is `store.ishadai.org`.

Commands marked † come from the code or are standard tools, and no record shows
them run on a host in this form. For the others the call itself is in the rollout
or the rehearsal record
(`openspec/changes/add-one-certificate-store/rollout.md`, `rehearsal.md`); the
`jq`, `grep` and copying around it is not.

### Call the running controller

A plain `bin/mjolnir rpc '…'` as root answers
`RPC failed with reason :noconnection`. It needs three variables of the running
unit. Define this once, in `bash`, as root on the host. Every `mjrpc` below uses
it:

```sh
mjrpc() {
  local P
  P=$(systemctl show mjolnir -p MainPID --value)
  env $(tr '\0' '\n' < /proc/$P/environ | grep -E '^RELEASE_(NODE|COOKIE|DISTRIBUTION)=') \
    /opt/mjolnir/_build/prod/rel/mjolnir/bin/mjolnir rpc "$1"
}
```

Do not print those variables: one of them is the node's cookie.

### Read the state

```sh
mjrpc 'IO.inspect(Mjolnir.Gateway.CertRequests.status(), limit: :infinity)'
```

This is `CertRequests.status/0`:

| Key | Meaning |
|---|---|
| `allow_list` | The list in force in this process. The environment file can differ until the next restart |
| `state` | `:dormant` (empty list, no file), `:active`, or `{:fault, reason}` (the file cannot be used, or the value is `unreadable` or `lost`) |
| `value` | What the old path decides on: `:dormant`, `:resolved` or `{:unresolved, reason}` |
| `claimed` | Every claimed name, `:requested` or `:withdrawing`. The old path refuses these |
| `requested`, `requested_count` | The names in force as requests |
| `withdrawing` | `{name, what is missing}`: `:durability`, `:agreement`, `:turn_running` or `{:answer, reason}` |
| `base_held` | `{name, issuer, declared_by}`: withdrawn, and still ordered by the base file |
| `outranked` | Requested names that the base file declares or reserves |
| `acknowledged` | `{:yes, time}`, `{:no, what the gateway reported}` or `{:unknown, reason}` |
| `durability` | `:ok`, or `:owed` when a sync to disk failed |

The healthy state today is `value: :dormant`, `durability: :ok` and empty lists.
While `value` is unresolved, a name that is in none of the lists may still be
claimed. Take no step that rests on an absent name.

The process asks the gateway every 60 seconds while it is not dormant, and
reloads it when the list in force is another one.

What the gateway says about one name †:

```sh
mjrpc 'IO.inspect(Mjolnir.Gateway.Serving.ask([host: "<proof-name>"], op: :certificates, host: "<proof-name>"))'
```

`covered` and `exact` say whether it serves a certificate of that very name,
`served` has the expiry and the fingerprint, `directory` says whether the store
has a directory for it, and `last_attempt` has one word for a failure. The full
message is in `journalctl -u mjolnir-gateway`. The command
`mjolnir-gateway serving` shows routes and has no option for this operation.

What the files on disk declare:

```sh
sudo -u mjolnir mjolnir-gateway config check --json 2>/dev/null |
  jq '.certificates[] | select(.name == "<proof-name>")'
```

`declared_by` is `pin`, `cert`, `domain` or `request`. No output means that the
name is undeclared. An *automatic owner* is a row with `declared_by` `pin` or
`domain` and an `issuer` of `dns-01` or `http-01`. A row with `issuer` null is
reserved, and `reason` says why.

### The allow-list

Exact hostnames separated by commas. No wildcard and no pattern. At most 16
count. An entry that does not count is logged as an error at the start and
ignored. To change it, read `status/0` first: under `unreadable` or `lost` there
is no restart. Then edit `/etc/mjolnir/env` and `systemctl restart mjolnir`. The
log then says
`Gateway.CertRequests: active, MJOLNIR_CERT_STORE_NAMES holds [<proof-name>]`.

The list decides which path an API call takes. **It does not end anything.** A
name that leaves the list without a withdrawal stays requested, served and
renewed by the gateway. The API then answers for it from the old path:
`cert_present` is false, `GET /api/certs` leaves it out, and issuing is refused
with `409 name_has_certificate_request`. Before every change of the list,
compare the rollout record with `claimed`.

### Issue and withdraw a proof name (A3 to A5: the owner's steps)

A3 was done on 2026-12-31 with `store.ishadai.org` (record below). A4 and A5 are not done, and each needs the owner's go-ahead. A3 is a real order
with Let's Encrypt production and counts against its limits.

**While any name is requested, withdrawing or held, the base file is frozen.** No
edit of `gateway.toml` by hand, the six-name pin stays, and no route or alias is
published that makes an apex yield a proof name. The one permitted edit removes
an automatic owner ("Remove an automatic owner"). Nothing enforces this.

**A3, the proof.**

1. Choose a name that is an app's custom domain or a live site alias and
   resolves to this host. `config check` (above) shows nothing for it. It has
   never had a certificate on the old path. Both directories must be missing:

   ```sh
   N=<proof-name>
   S=$(mjrpc "IO.puts(Mjolnir.Gateway.Certs.slugify(\"$N\"))")      # †
   ls -ld "/etc/mjolnir/certs/$S" "/var/lib/mjolnir-gateway/issued/$S"
   ```

2. Give it a numbered row in the rollout record, with an owner and a review date.
3. Put it on the allow-list and restart the controller. `status/0` names it.
4. Check that no one-shot of the old path runs. This prints nothing †:
   `pgrep -f '[m]jolnir-gateway cert issue'`. The brackets keep it from finding
   the shell that runs it.
5. Issue it as the owner of the app or site: `mj cert issue <proof-name>` †.
   The call waits up to 120 seconds. `installed` means that the gateway serves it.
   `pending` means not yet: the request stands, and the gateway goes on.
6. Check:
   - `acknowledged` is `{:yes, …}` and the name is in `requested`.
   - A handshake returns a certificate for exactly that name †:

     ```sh
     openssl s_client -connect 45.76.77.97:443 -servername <proof-name> </dev/null 2>/dev/null |
       openssl x509 -noout -ext subjectAltName -enddate -fingerprint -sha256
     ```

   - `sha256sum /etc/mjolnir/gateway.toml` still gives the digest of A0
     (`1093f3bc…`, "Production on 2026-12-30").
   - `cert authority show <proof-name>` prints the record `request`.

**A4, renewal.** About sixty days later the gateway renews by itself. Expect a
new fingerprint with a later expiry, and changes only under
`acme/names/<proof-name>/` and in `acme/account.json`. Record it. Do not raise
`renew_before_secs` to bring it forward: it would make the six pinned names due too.

**A5, withdrawal.** At least one name, as a test of the way out: next section.
Expect `:complete`, no `config check` row, the certificate still served, and no
further order.

### Withdraw a name

If the base file may have gained an automatic owner since the gateway last
started, or if that is not known, restart the gateway first and read its first
hand-over line ("Read the hand-over line"). `status/0` is no witness for this:
an `outranked` name is listed the same before and after such an edit.

```sh
mjrpc 'IO.inspect(Mjolnir.Gateway.CertRequests.withdraw("<proof-name>"))'
```

`withdraw/1` waits up to 30 seconds.

| Answer | Meaning | Do |
|---|---|---|
| `:complete` | The gateway holds a list without the name, no turn runs, the base file has no automatic owner for it, and the final write is durable | The name is released |
| `:pending` | The withdrawal is durable and goes on by itself, across restarts, unless the value turns `unreadable` or `lost`. A running turn also gives this | Read `withdrawing` in `status/0` for what is missing |
| `:base_held` | The request is gone and the base file orders the name. It stays claimed | "End a hold" |
| `{:error, :unknown}` | It is not known whether the withdrawal is durable; it may still be made. This permits no deletion and no use of the old path | Read `status/0`, or repeat the call |
| `{:error, :not_requested}` | The name has no request. Normal after `remove_automatic_owner`, when the controller has finished the withdrawal by itself | Read `status/0` |
| `{:error, :uncertain}` | The withdrawal is in the file and its directory could not be synced. A crash of the host may undo it | Look at the disk; `durability` turns `:ok` by itself after a sync that succeeds |
| `{:error, :unconfirmed}` | It was in the file before, and the file could not be written again | As above, then repeat the call |
| `{:error, :unwritable}` | Nothing was written. The request stands | Find out why (`cannot be written` in `journalctl -u mjolnir`), then repeat |
| `{:error, :unresolved}` | The name is not in the file, and the file is not known to be durable, so its absence says nothing | "When the requests are unresolved" |
| `{:error, :unreadable}` | The file cannot be used, or the process is not there. Under `unreadable` and `lost` every name gets this | The same |

**A withdrawal is complete** when `withdraw/1` returned `:complete`, or when
`status/0` is resolved and lists the name in none of `requested`, `withdrawing`,
`base_held` and `claimed`. Until then it is not issued on the old path, its
directory is not deleted, and it is not requested again. The API refuses the
first and the last. No call forces a withdrawal.

After it the gateway orders nothing for the name and serves the stored
certificate until it becomes unusable. Then choose one:

- **No certificate.** Leave it.
- **Back on the old path.** Take the name off the allow-list and restart the
  controller. Check both slug directories as in A3: when one exists for another
  host, the name does not go back, because two names can share a slug
  (`mjolnir-v8g6`). Then `mj cert issue <proof-name>` installs a `[[cert]]`
  block and the nightly timer renews it.
- **On the store again.** Remove the directory first.

#### Remove a stored directory

Only when all three hold:

1. `status/0` is resolved and lists the name in none of the four places.
2. `config check --json` shows no row for the name. A name whose request was
   outranked is declared there, and its directory belongs to that issuer.
3. You have read `attempt.json` in it, when there is one. Deleting it erases the
   wait after a failed attempt. If `next_permitted_unix` is still ahead, do not
   request the name again before that time.

```sh
sudo -u mjolnir cat /var/lib/mjolnir-gateway/acme/names/<proof-name>/attempt.json   # †
sudo -u mjolnir rm -r /var/lib/mjolnir-gateway/acme/names/<proof-name>              # †
systemctl reload mjolnir-gateway
```

The reload takes the certificate out of service. Check that it was applied
(`mjolnir-gateway serving`, "Ask it") before the name is requested again. Close
the name's row in the record.

#### After the last withdrawal

After the last withdrawal the file holds no name and the controller still asks
once a minute. That can stay. To make it dormant again, empty the allow-list and
remove the file by "Withdraw by hand".

### End a hold

`base_held` is a fail-safe. It says that the frozen base file was changed. It is
not a state to work in: the name counts among the 16 rows, and the old path
refuses it with `409 name_has_certificate_request`, state `withdrawing`. While
the name is still on the allow-list, a call for it adds no request and reports
what the gateway serves.

1. See which owner it is: `base_held` in `status/0`, and `config check --json`.
2. Remove every automatic owner of the name (next section). Read
   `config check --json` again each time, because an apex can declare the name
   beneath a pin entry.
3. `systemctl restart mjolnir-gateway`, a restart and not a reload. Open
   connections drop and sites are away for the seconds of a start.
4. Read `status/0` until it is resolved and lists the name in none of
   `requested`, `withdrawing`, `base_held` and `claimed`. A repeated `withdraw/1`
   may answer `{:error, :not_requested}`. That is normal: step 2 reloads the
   gateway, and the controller can then finish by itself.
5. Only now issue the name on the old path, if it is to go there.

### Remove an automatic owner

While a controller runs, **never edit `gateway.toml` from a shell**. A
certificate install reads the whole file and writes its copy back. An entry you
deleted in between returns, and a restart of the gateway cannot discard that
pending write. This call holds the controller's lock from the read to the
replacement:

```sh
mjrpc 'IO.inspect(Mjolnir.Gateway.Certs.remove_automatic_owner("<proof-name>", :pin))'
mjrpc 'IO.inspect(Mjolnir.Gateway.Certs.remove_automatic_owner("<proof-name>", {:apex, "<suffix>"}))'
```

`:pin` takes that one entry out of `[acme].domains`. Never remove the pin
itself, and do not use `remove_acme_pin/2` here: without the pin the gateway
orders names of its own. `{:apex, suffix}` sets `certificates = "none"` on that
`[[domain]]`, and so takes the issuer from **every** name the apex decides. Check
those names in `config check --json` first.

The gateway binary checks the edited file before it replaces the old one. The
gateway is reloaded and not restarted.

| Answer | Meaning |
|---|---|
| `{:ok, :removed}` | Written. A reload that fails is only logged |
| `{:ok, :absent}` | There was nothing to remove. Nothing written |
| `{:error, :not_a_hostname}` | The name is not an exact hostname, for example a wildcard |
| `{:error, :unknown_owner}` | The second argument is neither `:pin` nor `{:apex, "…"}` |
| `{:error, :unrelated_suffix}` | The suffix does not cover the name |
| `{:error, :no_such_apex}` | The suffix covers the name, and no `[[domain]]` has it |
| `{:error, :last_pin_entry}` | It would empty the pin. Not reachable with today's six names: two are wildcards, which this call never removes |
| `{:error, :ambiguous_duplicates}` | The pin lists the name more than once |
| `{:error, :unsupported_syntax}` | The file does not parse, or is spelled in a way the editor does not handle |
| `{:error, :gateway_config_unreadable}` | The gateway binary refused the edited file, or could not check it |

After any error the file is unchanged. A file that cannot be read or replaced
gives the system's own word, such as `{:error, :eacces}`.

Two cases it does not solve:

- **A route or alias of the base file makes an apex yield the name.** Do not edit
  it beside a running controller. Set the deciding apex to `none`, after checking
  its other names. If those need their issuer, keep the hold and make the edit
  with the controller stopped: `systemctl stop mjolnir`, edit, run
  `config check --json`, restart the gateway, start the controller, read
  `status/0`.
- **A `[[cert]]` block.** Removing one clears no automatic owner. It can expose an
  apex beneath it that then orders the name.

The saved controller release does not have this function. Remove owners before
going back to it.

### Who may replace a stored certificate

Each directory in the store has a record, `authority`, with one word: `dns-01`,
`http-01` or `request`.

```sh
sudo -u mjolnir mjolnir-gateway cert authority show <name>            # †
sudo -u mjolnir mjolnir-gateway cert authority set <name> request     # †
systemctl reload mjolnir-gateway
```

`show` prints the record, the declaration on disk, and what the issuer will do.
`held` means that the record has the word of the base file and only a request
declares the name now: the gateway orders nothing until an operator decides.
`set` hands the name over. `blocked` means that the record cannot be used, and
`set` writes it anew. `set` runs as the gateway's user, takes the store's lock,
and refuses a name without a directory. It changes no certificate. The reload
starts a pass at once.

### What the API answers

| Answer to `POST /api/certs/issue` | Do |
|---|---|
| `202`, `pending` | Nothing. Ask again later, or read `last_attempt` |
| `409 name_has_certificate_request` | The name is claimed and off the allow-list; `state` says `requested` or `withdrawing`. Withdraw it to completion. A requested name can also go back on the list |
| `409 certificate_withdrawal_in_progress` | Wait until the withdrawal is complete |
| `409 name_managed_by_gateway` | The base file has the name (`detail` says how). A name with a `[[cert]]` block is no proof name; its block goes on being served and renewed |
| `409 name_has_old_path_files` | `detail` names the directory. The name, or one that shares its slug, was on the old path. Choose another name; do not delete the files |
| `409 name_has_stored_directory` | The name was in the store before. "Remove a stored directory" |
| `409 host_routed_elsewhere` | A site alias whose host is routed locally or to Iroh. As before this change |
| `503 certificate_requests_full` | 16 rows, requested and withdrawing together, whatever the allow-list says. Withdraw one |
| `503 certificate_store_unobserved` | The gateway gave no usable answer. Look at the socket ("When it goes wrong"), then send it again |
| `503 certificate_requests_unsupported` | The running binary lacks this change, or ACME is off |
| `503 gateway_config_unreadable` | The base file cannot be read |
| `503 certificate_requests_unwritable` | A write failed. `detail` says whether an earlier request may be in force. Look at the disk, send it again |
| `503 certificate_requests_uncertain` | The request may be written, or may not survive a crash. Send it again |
| `503 certificate_requests_unreadable` | The file turned unusable under a controller that had resolved the value. Leave the file alone and read `status/0`: "A fault under a resolved value" in the next section. A call that comes just as the value turns `unreadable` or `lost` can also get this; the next one gets the row below |
| `503 certificate_requests_unresolved` | Every name gets this, also one that has nothing to do with a request. Next section |
| `500 cert_issue_failed` with `reason` | The CA or the gateway refused this attempt. The request stands, and the gateway tries again after one hour, then two, then four, doubling up to a day, or later when the CA asks for it |

### When the requests are unresolved

At a start the controller has to read the requests path, and sync the file when
there is one, before anything may rest on a name being absent. Until then the
value is `unresolved`. **Every one-shot issue is refused with
`503 certificate_requests_unresolved`, and the nightly renewal renews no block at
all.** With an empty allow-list and no file this lasts only until the first look
has answered.

Read the reason first, before any restart:

```sh
mjrpc 'IO.inspect(Mjolnir.Gateway.CertRequests.unresolved())'     # † nil, or the reason
journalctl -u mjolnir | grep 'Gateway.CertRequests' | tail
```

This call reads a published value and needs no process, so it also answers when
`status/0` does not. There are four reasons:

| Reason | What it means | Clears by itself | Do |
|---|---|---|---|
| `not_read` | The path has not been read yet, or cannot be: the look failed (`io`) or took more than five seconds (`timeout`) | Yes, at the next look that succeeds. A look comes about once a minute | Leave the file alone. After `io`, look at the path and its disk: `stat /etc/mjolnir/cert-requests.json`, `journalctl -k`. When there is no process, see below |
| `not_durable` | The list was read, and the disk refuses the sync | Yes. The controller tries again every minute | Repair the disk: `journalctl -k`, `df /etc/mjolnir`, a read-only mount. If it cannot be repaired, "Withdraw by hand" |
| `unreadable` | **Sticky.** This controller found something at the path that is no valid list, before it had resolved the value | **No** | "Under `unreadable` or `lost`" |
| `lost` | **Sticky.** The record of which names are claimed was lost while this controller ran. Either a restarted requests process found the file gone while names from it were still claimed, or the value was `unreadable` and the path then held no file or a valid list | **No** | "Under `unreadable` or `lost`" |

What shows each of them:

| Reason | `status/0` | Log line of `mjolnir.service` | `detail` in the API's 503 |
|---|---|---|---|
| `not_read` | `value: {:unresolved, :not_read}`; after a failed look `state: {:fault, "io"}` or `{:fault, "timeout"}` | `… cannot be used (io); it is read again within a minute, leave the file alone`, or `(timeout)` | `the requests file has not been read, or cannot be` |
| `not_durable` | `value: {:unresolved, :not_durable}`, `durability: :owed` | None for a sync that fails at a start | `the requests file could not be synced to the disk` |
| `unreadable` | `value: {:unresolved, :unreadable}`, `state: {:fault, "<what was found>"}` | `… cannot be used (<what was found>); do not move or edit it while the controller runs: stop the controller and follow the by-hand procedure, …` | `the requests file is no valid list` |
| `lost` | `value: {:unresolved, :lost}`, `state` as above | The same line | `the record of the requested names was lost while the controller ran` |

`<what was found>` is, for `unreadable`: `not JSON`, `unsupported version`,
`not understood`, `more than 16 rows`, `too large` or `not a regular file`. For
`lost` it is `no file, and names from it may still be ordered`, or
`a valid list, and not known to be the one that was lost`, or one of the words
before when the file was damaged later. After a restart of the requests process
it is `not read since the start` until the next look that finds something.

The body of the 503 also has the `reason`. The renewal unit fails with every
reason: `systemctl status mjolnir-cert-renew.service` shows it as failed, and its
journal has `cert renewal failed: {:unresolved, :<reason>}`.

**When `status/0` finds no process.** Read `unresolved()`. When it says
`unreadable` or `lost`, the next section applies and there is no restart. For
any other answer, check that `/etc/mjolnir/cert-requests.json` exists if the
rollout record has a name whose withdrawal is not complete. If it is missing,
use "Withdraw by hand". Otherwise `systemctl restart mjolnir`.

**A fault under a resolved value.** `state` can be `{:fault, …}` while `value` is
`:resolved`: the file turned unusable after this controller had resolved it. The
claims then stand, the names of the allow-list are refused as well, and every
other name is issued and renewed as usual. `io` and `timeout` clear by
themselves. Any other word is damage: leave the file alone and use "Withdraw by
hand". A plain restart would read the damaged file and end in `unreadable`.

#### Under `unreadable` or `lost`

Nothing clears these two in the life of that controller: no repair of the file in
place, no valid file that appears at the path, no removal, no restart of the
requests process. The controller writes nothing to the file meanwhile. **The only
safe way out is "Withdraw by hand"**: the controller is stopped, the gateway is
restarted, its first hand-over line is read, and only then is a controller
started.

Until that procedure is complete:

- **Never move, rename, edit or delete `/etc/mjolnir/cert-requests.json` while
  the controller runs.**
- **No `systemctl restart mjolnir`, no controller deploy, no rollback of the
  controller, and no change of `MJOLNIR_CERT_STORE_NAMES` with a restart.** A new
  controller knows nothing of the old value. On a path without a file it says
  `dormant` or `resolved` with no claim, and it can issue a name that the gateway
  still orders.

Nothing enforces this today (`mjolnir-08hs.24`). A restart made against it is an
incident and not a repair, also when `status/0` looks healthy afterwards. Enter
each name of the rollout record as an accepted overlap, run "Withdraw by hand"
all the same, and then make the checks listed under "A switch under a live
claim".

**What it costs.** While a sticky reason stands, no `[[cert]]` block renews and
nothing is issued on the old path, so there is a deadline: the earliest expiry of
a block. Read it on the host †:

```sh
bash /opt/mjolnir/scripts/operator-curl.sh -s http://127.0.0.1:4000/api/certs |
  jq -r '.certs[] | "\((.not_after // "" | (strptime("%b %e %H:%M:%S %Y GMT") | mktime | todate)?) // "no date")  \(.host)"' |
  sort
```

The first row is the deadline. Rows with `no date` come last; look at each of
them by itself. On 2026-12-30
the earliest expiry was 2027-02-02. A block is due thirty days before its expiry
and one run renews one block, so when several expire close together, count one
night for each. The pinned names are not affected. The gateway also goes on
ordering the requested names of the list it holds; a restart, or a reload after
the file changed, can change that list.

**`withdraw/1` and a new request** change nothing under a sticky reason:

| Call | Answer |
|---|---|
| `withdraw/1`, any name | `{:error, :unreadable}`, also when the reason is `lost`. `{:error, :unknown}` when the process did not answer in time. Never `:pending`: a withdrawal that was running is not finished by this controller |
| `POST /api/certs/issue` for a name the caller may issue, on or off the allow-list | `503 certificate_requests_unresolved` with the reason. Nothing is written and nothing is ordered |

`claimed` in `status/0` shows the claims published before. It is no inventory: a
name that only the damaged or missing file held is not in it. Use the rollout
record.

#### What is not detected

- **A controller started anew without the by-hand procedure.** It resolves on
  what it finds, an absent path included. This is also what happens when systemd
  restarts a crashed controller (`Restart=always`) or the host reboots.
- **A hand edit of a readable file while the requests process is down.** The next
  process takes the file as its list, and a claimed name that is missing from it
  is released without evidence. While the process runs, an edit is taken over in
  the same way, with the warning `was replaced by something else`.
- **A process that is killed after it read the damage and before it published
  it.** If the file then goes away, the next process can say `dormant` or
  `resolved`. The log has the line `cannot be used` and the value does not show
  it (`mjolnir-08hs.25`).

#### Afterwards

Run the renewal once by hand and look for blocks that expired or came due
meanwhile (`mj cert ls`). One run renews one block:

```sh
systemctl start mjolnir-cert-renew.service
systemctl show mjolnir-cert-renew.service -p Result -p ExecMainStatus
```

### Read a renewal run

A run of `mjolnir-cert-renew.service` logs in the journal of
**`mjolnir.service`**:

```sh
journalctl -u mjolnir --since today | grep 'cert renew'
```

| Line | Meaning |
|---|---|
| `cert renew: none due` | No block is due |
| `cert renew: issuing <host>` | The one block of this run |
| `cert renew: <host> has a certificate request, its [[cert]] is not renewed` | The host is claimed and also has a block, and nothing renews it by the timer. Withdraw the request, or remove the block |
| `cert renew: nothing is renewed, the certificate requests are unresolved: <reason>` | The section above |

The renewal unit's own journal shows only the exception of a failed run. The unit
**fails** when the requests are unresolved:
`cert renewal failed: {:unresolved, :unreadable}`, or `:lost`, `:not_read` or
`:not_durable`. Release `b88df5b2` and older end such a run with success and say
nothing.

### Roll back the certificate store

The saved set of this rollout is
`/var/lib/mjolnir/rollback/cert-store-2026-12-30/` (root, `0700`):

| File | For |
|---|---|
| `mjolnir-gateway` | The gateway binary of `980bce60`. SHA-256 `a4cefdac43f115390fd7dc05762df9f9ebe91e1b3f2d24b1f3eb1a76aeac7fa3` |
| `mjolnir-gateway.service` | Its unit file |
| `gateway.toml`, `gateway.d/` | For comparison. Do not copy them back as a routine step: the controller has written `apps.toml` since |
| `controller-release.txt` | The saved controller release, `/opt/mjolnir-releases/980bce60b4e0-20261229T231638Z-61439` |
| `fingerprints.txt` | Fingerprint and expiry served on port 443 for 33 names: the six pinned names (wildcards probed as `probe.<apex>`) and the 27 `[[cert]]` hosts |
| `api-certs.json` | The body of `GET /api/certs` |

| Going back | The old path | Certificates of proof names | To take the names out |
|---|---|---|---|
| Empty the allow-list, restart the controller | Used for every name once the value is resolved. Refuses claimed names | Served and renewed | `withdraw/1` to completion |
| The saved controller release | Has no refusal and knows no requests file | Served. Renewed unless withdrawn first | **Before** the switch, to zero claims. Afterwards only by hand |
| The saved gateway, controller kept | Refuses claimed names until the controller releases them on that gateway's `bad_request`, by itself | Served until they end, at most ninety days. **Not renewed** | **Before** the switch, to zero claims |
| Both | As the second row | As the third row | **Before** the switch, then the gateway, then the controller |

With the saved gateway and the new controller, a name on the allow-list is
answered `503 certificate_requests_unsupported`, and `cert_state` is `unknown`.

**The order.** The gateway of this change gives the evidence that a claim has
ended, so it is replaced only after all claims are gone.

Read `status/0` before step 1. Under `unreadable` or `lost` there is no ordinary
restart: run "Withdraw by hand" first, and empty the allow-list while the
controller is stopped. The start that ends that procedure takes the place of the
restart in step 1.

1. Empty the allow-list and restart the controller. No name can be admitted from
   here on. If the base file may have gained an owner, restart the gateway too.
2. `withdraw/1` every name in `claimed`. Compare `claimed` with the rollout
   record, not with the allow-list. End every hold.
3. **3a.** `status/0`: `value` is `:resolved` or `:dormant`, `durability` is
   `:ok`, `claimed` is `[]`. Do not go on without this. When the start in step 1
   was the one that ends "Withdraw by hand" and the whole file was removed, the
   value is `:dormant`. That is accepted on the evidence of that procedure, its
   hand-over line read before the start, and not on this report alone.
4. The saved gateway, if it is to go back †:

   ```sh
   R=/var/lib/mjolnir/rollback/cert-store-2026-12-30
   systemctl stop mjolnir-gateway                  # public sites are down from here
   install -m755 $R/mjolnir-gateway /usr/local/bin/mjolnir-gateway
   install -m644 $R/mjolnir-gateway.service /etc/systemd/system/mjolnir-gateway.service
   systemctl daemon-reload
   systemctl start mjolnir-gateway
   sha256sum /proc/$(systemctl show mjolnir-gateway -p MainPID --value)/exe
   ```

   The digest is the one in the table. Then check the unit (P2, above).
5. **3b.** The saved controller release, if it is to go back: "Inspect and roll
   back", with the path in `controller-release.txt`. From here its API and its
   nightly timer refuse nothing.
6. Compare what is served with `fingerprints.txt`, name by name, with the
   `openssl` command of A3. Look at the file's layout first. A certificate that
   was renewed since has a later expiry and another fingerprint; any other
   difference is a fault.
7. Issue the names that should have a certificate again on the old path, after
   the slug check.

Today there is no claim and no requests file, so steps 1 to 3 are one look at
`status/0`. To drop only amendment 8, activate
`/opt/mjolnir-releases/d0e5289b62df-20261230T191515Z-45687`; to drop the renewal
fix as well, `/opt/mjolnir-releases/b88df5b24f54-20261230T173831Z-39313`. Both
have no lasting reason: when a damaged file is moved away, they release its names
without evidence. Their log line says "until it is repaired or moved". Do not
follow it.

Going further back, beyond the serving socket, is "Roll back the gateway" above,
after this procedure.

**The saved gateway was installed first, with claims outstanding.** Its
`bad_request` lets a running controller release every withdrawing name, whatever
the base file declares. That is the incident below. Do not run "Withdraw by hand"
on it: it never logs the line that step 4 needs. The way back is forward. Install
the gateway of this change again, withdraw, then go back in order.

**A switch under a live claim is an incident.** Enter each name that was claimed
in the rollout record as an accepted overlap. Nothing bounds the orders: the
gateway orders the name when its declaration says so, the saved release at every
authorized call and at night once it has a block. `POST /api/certs/issue` there
has no check of its own for "once per period"; only the CA's limits bound it. The
gateway waits one, two, four hours after a failure, doubling to a day.
Afterwards, with the gateway of this change restarted on the final files, check
for each such name:

- `config check --json` shows no automatic owner, and none beneath a pin entry
  that was removed.
- The gateway's journal shows no order for it since that restart.
- `status/0` is resolved and lists it in none of the four places.
- Which certificate the origin serves, by fingerprint. An exact `[[cert]]` block
  is selected while it is usable.
- The expiry of every certificate whose renewal may have been missed.

Mark the row as checked. The row and the incident stay in the record, also after
the name's directory is removed.

### Withdraw by hand

For a controller that cannot run, for a value that is `unreadable` or `lost`, for
a damaged file, and to remove an empty file. The gateway of this change must be installed, because step 4 reads a line
that only it writes. It stops the API and the tenant databases while it lasts.

1. `systemctl stop mjolnir`, then `systemctl is-active mjolnir` prints
   `inactive`. Do not start it before step 4 is done. `forgejo-runner.service`
   wants `mjolnir.service`, so starting the runner starts it too.
2. Keep a copy of the file. Remove the rows of the names, or the whole file, and
   make that durable:

   ```sh
   cp -p /etc/mjolnir/cert-requests.json /root/cert-requests.json.$(date +%s)
   rm /etc/mjolnir/cert-requests.json
   sync -f /etc/mjolnir
   ```

   When there is no file, as can be under `lost`, only the `sync` is left to do.
   Something that is not a regular file is moved to `/root` instead. For a
   damaged file, removing it whole is the plain way. If it is mended instead, it
   has to be a valid list, and the line of step 4 has to show its digest.

   Removing the file ends **every** request. A name that should stay requested
   needs its row kept: its directory in the store refuses a new request.
   After an edit instead of a removal, also `sync -f /etc/mjolnir/cert-requests.json`,
   and leave the file `root:mjolnir 0640`. Then compare every row of the rollout
   record, open or closed, with `config check --json`. Remove an automatic owner
   of a proof name by editing `gateway.toml` directly; no installer runs now.
3. `systemctl restart mjolnir-gateway`. **A restart, not a reload**: a load that
   read the earlier bytes can outlive a reload and hand them over later.
4. Read the hand-over line.

#### Read the hand-over line

```sh
I=$(systemctl show mjolnir-gateway -p InvocationID --value)
journalctl _SYSTEMD_INVOCATION_ID=$I -o cat -a | grep -m1 requests.in_force      # †
sha256sum /etc/mjolnir/cert-requests.json                                        # when it still exists
```

The first such line of the new process is the evidence. It says
`source="missing" … count=0` when the file is gone, or `source="file"` with the
digest that `sha256sum` prints. `source="none"` means that the gateway could not
read the file, and is no evidence of a withdrawal.

Only then start a controller, this one or the saved one (`systemctl start
mjolnir`), and only then issue a name on the old path. After `unreadable` or
`lost`, go on with "Afterwards" in "When the requests are unresolved". A further edit is a further run of the whole procedure.

**If the gateway of this change cannot start**, there is no such line. Five
checks take its place. When the switch was made under a claim this is recovery
from an incident, and the record says so.

1. No name of the rollout record has an issuer by the pin or a domain in the
   final `gateway.toml`. The saved binary orders what the pin lists.
2. The controller is stopped.
3. The requests file is removed and `sync -f /etc/mjolnir` was run.
4. The gateway was restarted after that.
5. `sha256sum /proc/<MainPID>/exe` equals the digest recorded at A0 for the saved
   binary, `a4cefdac…` in the table above. That binary never reads the file.

Empty the allow-list before a controller of this change is started again.

### After the Cloudflare token is changed

When the ACME account could not be opened, no name is ordered until a shared
wait ends. A new token (`cloudflare_api_token_file` in `[acme]`) and a reload do
not end that wait. `systemctl restart mjolnir-gateway` does, at once.

### Rollout record and review dates

Every proof name has a numbered row from before its admission until its
withdrawal is complete **and** its directory is removed, also when it has left
the allow-list. A number is not used twice, and the trial ends at sixteen. Until
the change is folded the rows are kept in
`openspec/changes/add-one-certificate-store/rollout.md`; then they move here.
The first row was made on 2026-12-31. The columns:

| No. | Name | Binding (app or site) | Owner (a person) | Issued | Review date | State |
|---|---|---|---|---|---|---|

The review date is at most thirty days ahead. At each review the owner checks:

- The app or site alias still exists and still has the name. Nothing withdraws a
  request by itself.
- `status/0`: the name is in `requested`, not in `outranked`, `withdrawing` or
  `base_held`, and `acknowledged` is `{:yes, …}`.
- The expiry at the origin.
- Which gateway binary runs. The saved one does not renew the name.

Then set the next date, or withdraw the name.

### Production on 2026-12-30

| Step | What | Active (UTC) |
|---|---|---|
| A0 | Saved set and record. `gateway.toml` SHA-256 `1093f3bc1b36043443388761987e4a2885bf2c462410e3381cc2f4b9b8e83fdc` | 17:20 |
| A1 | Gateway from `b88df5b2` | 17:37:53 |
| A2 | Controller from `b88df5b2`, release `/opt/mjolnir-releases/b88df5b24f54-20261230T173831Z-39313` | 17:53:17 |
| A2, renewal fix | Controller from `d0e5289b`, release `/opt/mjolnir-releases/d0e5289b62df-20261230T191515Z-45687` | 19:19:40 |
| Amendment 8, a requests file that goes away | Controller from `b66808ae`, release `/opt/mjolnir-releases/b66808ae612f-20261230T212742Z-85737` | 21:31:56 |
| A3 | Proof name 1, `store.ishadai.org`, site `ishadai-store`: allow-list set and controller restarted 16:46:48; `mj cert issue` answered `installed` in 7 s; Let's Encrypt production, expiry 2027-03-31; `gateway.toml` digest unchanged | 2026-12-31 16:47:28 |
| A4, A5 | **Not done. The owner's** | |

After each step the six pinned names were unchanged, all 33 fingerprints equal
`fingerprints.txt`, and `gateway.toml` had its digest. `status/0` says `dormant`,
and no requests file exists. The evidence is in
`openspec/changes/add-one-certificate-store/rollout.md`.

## Inspect and roll back

```sh
readlink -f /opt/mjolnir
systemctl show mjolnir -p ExecStart -p DropInPaths
cat /var/lib/mjolnir/releases/<activation>/activation.json
# Same guarded activation procedure for a retained, compatible older release.
# First read the state of the certificate requests, as before a deploy:
systemd-run --wait --pipe --collect --unit=mjolnir-manual-rollback \
  /bin/bash /opt/mjolnir/scripts/cutover-release.sh \
  /opt/mjolnir-releases/<previous-release>
```

The canonical unit has no release-specific override. `UnsetEnvironment=RELEASE_ROOT`
prevents an old environment file selecting a different root; the release launcher
resolves `/opt/mjolnir` to its physical tree. Changing the symlink alone does not
change a running VM or controller.

Legacy directory installations must be migrated explicitly: preserve their full
tree, populate a complete versioned release with all installed native helpers,
replace `/opt/mjolnir` with its symlink, and remove only reviewed release-specific
unit overrides. Standard deployment refuses a directory or dangling symlink
before rsync. Do not bootstrap or rsync an old deployment script over a live
versioned tree. Release directories become read-only by convention after
publication; root can still change them, so use the deploy procedure.

## Validation

```sh
bash scripts/deploy_test.sh -v
python3 -m unittest discover -s scripts -p test_controlled_reboot.py
python3 scripts/test_native_workspace.py -v
shellcheck scripts/deploy.sh scripts/build-release.sh scripts/build-native.sh scripts/cutover-release.sh scripts/gateway-runtime-dir-clean.sh
```

The deployment tests exercise the actual shell procedure with isolated transport
fixtures, real atomic filesystem switching and locking, build/activation errors,
rollback verification, installed helper preservation, and guest/runtime checks.
They do not emulate a real hypervisor or PostgreSQL server; verify those against
the live baseline during the authorized deployment.
