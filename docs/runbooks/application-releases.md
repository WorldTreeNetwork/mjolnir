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
`scripts/cutover-release.sh` on the staged tree. Elixir and native builds each run with a two-CPU quota and4GiB memory limit;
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

## Gateway certificates

Decision record: `docs/decisions/0024-gateway-apex-certs.md`. State root is
`$STATE_DIRECTORY`, in production `/var/lib/mjolnir-gateway`.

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
time, soonest expiry first. One attempt is limited to 5 minutes, including
TXT cleanup. Before an order the issuer writes that name's `attempt.json`
with the next permitted time: 1 hour, doubling up to 24 hours, or the CA's
`Retry-After` when that is longer. The file is removed only after the
certificate is stored. An incomplete attempt waits, including across a
restart of the process. When the account cannot be opened, no name is
ordered until one shared time: an hour when the request may have reached
registration, the CA's `Retry-After` if that is longer, and five minutes
when the CA was not reached. That wait is in memory, so a process restart
tries once more. A changed directory, email or token may be tried at once.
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
running gateway applied. On start the gateway exits 1 when a marker with a
different digest cannot be removed or truncated.

Run `mjolnir-gateway config check --json` as user `mjolnir`. It prints
version, digest, apexes, names and hosts. `mjolnir-gateway config classify <host>`
prints one word: `local`, `iroh`, `parked` or `reject`. Neither command
reads `GATEWAY_CONFIG`. The controller takes apexes from this check, not
from `MJOLNIR_GATEWAY_APEXES`.

A deploy stops the previous VM only after the gateway confirms the route on
the new VM. Otherwise both keep running, and the warning names the old one.

### Production on 2026-12-29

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

## Inspect and roll back

```sh
readlink -f /opt/mjolnir
systemctl show mjolnir -p ExecStart -p DropInPaths
cat /var/lib/mjolnir/releases/<activation>/activation.json
# Same guarded activation procedure for a retained, compatible older release:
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
shellcheck scripts/deploy.sh scripts/build-release.sh scripts/build-native.sh scripts/cutover-release.sh
```

The deployment tests exercise the actual shell procedure with isolated transport
fixtures, real atomic filesystem switching and locking, build/activation errors,
rollback verification, installed helper preservation, and guest/runtime checks.
They do not emulate a real hypervisor or PostgreSQL server; verify those against
the live baseline during the authorized deployment.
