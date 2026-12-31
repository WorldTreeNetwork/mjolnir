# 0025. The controller asks the running gateway

2026-12-29 · Accepted, live in production since 2026-12-29 · Bead `mjolnir-08hs.1`

A deploy may stop the VM it replaced only when the gateway routes the app's
domain to the new VM and nothing to the old one. The controller used to infer
that from `applied-config`, a file the gateway writes after a reload. A file
can be stale or late, and it does not say which process wrote it. The
controller now asks the gateway process over a read-only unix socket.

This extends [ADR 0024](0024-gateway-apex-certs.md). The full argument, with
the rejected alternatives, is decisions D1 to D16 of the
[design](../../openspec/changes/archive/2026-12-31-add-gateway-serving-query/design.md).

## The socket

The gateway serves `/run/mjolnir-gateway/serving.sock`: mode `0600`, owner
`mjolnir`, in the unit's `RuntimeDirectory` (`0750`). systemd creates that
directory empty at each start and removes it at each stop. Beside the socket
is `serving.lock`. A copy of the gateway examines, binds or removes the path
only while it holds `flock` on that file, and it holds it until it exits.

One connection carries one line of JSON each way. The answer names the
process (`instance`, random per start), the reload counters, and the table
that is live: `generation`, `digest`, `apexes` and every host declaration with
its parsed endpoint. All of it is one instant, taken under the lock that also
covers the swap of the route table. A `SIGHUP` raises `started`; the end of
that attempt raises `finished`.

Rules for every operation on the socket, `serving` and any later one:

1. It only reads. No operation changes routing, certificates, configuration,
   a counter or a file.
2. An operation the gateway does not know gets `bad_request`. That is never
   treated as a missing socket.
3. Each operation says which instant its answer describes.
4. All of them have the same peer rule and the same limits, and the controller
   asks through `Mjolnir.Gateway.Serving`.

The gateway reads the peer's user id from the kernel and serves root and its
own user. Four connections are served at a time, a request has one second and
an answer two. If the socket cannot be created, or its listener fails, the
gateway logs it and keeps serving routes.

## Who is believed

A listener at the path is not evidence that the public gateway answered. For
every answer the controller reads the peer's process id from the kernel and
requires it in `cgroup.procs` of `mjolnir-gateway.service`, read once before
the connection and once after the answer.

This proves that the listener was created by a process with the number of one
in the unit's control group. It means "the gateway" only while the unit
invariant holds:

- **U1.** The serving gateway starts no process.
- **U2.** The listening socket and the lock file are close-on-exec.
- **U3.** `KillMode` is `control-group`.
- **U4.** `Delegate` is `no`.
- **U5.** One `ExecStart`, the gateway; one `ExecReload`,
  `/bin/kill -HUP $MAINPID`; no other `Exec` command.

The proof ends there. Process ids are reused, so a listener inherited from a
dead process whose number the gateway now has would pass. A compromised
gateway is still the gateway. The invariant is therefore checked on the
effective unit after every gateway deploy and rollback (precondition P2 in the
[runbook](../runbooks/application-releases.md#the-serving-socket)).

## A confirmation still judges a check run by root

After writing `apps.toml` the controller notes the gateway's counter, reloads,
and asks until the gateway is at rest with a newer generation. It then runs a
fresh `mjolnir-gateway config check` and requires the same digest. Only the
source of the digest moved, from the marker to the process.

The check stays because the conditions for a stop judge its body, with the
same code and the same input as before. The gateway contributes a digest and
counters, as it did with the marker. Three review rounds showed that moving
those conditions onto the gateway's typed answer is a change of its own; it
belongs to `mjolnir-08hs.4`.

When the gateway already serves exactly what would be written, and a check run
after its answer has the same digest, the publication is `unchanged`: nothing
is written and nothing is reloaded.

## The veto

Just before the stop is sent, under the lock on the previous VM, the deploy
asks once more. The stop goes ahead only if the same gateway process is at
rest, its last reload was applied, the domain is served at the new VM alone,
and no declaration points to the previous VM. Any other result, no answer
included, keeps the VM.

The veto can only keep. It is an additional condition, and the registry count
is still read after it. It is not an exclusion: a reload that begins after the
answer's instant can still route a name to the previous VM before the stop
takes effect.

## The fallback

`MJOLNIR_GATEWAY_SERVING_QUERY` is `auto` (the default), `off` or `required`.
`auto` falls back to the marker only when no entry exists at the socket path.
A socket that refuses, times out or answers badly leaves the publication
unconfirmed and both VMs running. `off` always uses the marker and asks no
question before a stop. `required` never uses the marker. Any other value,
the empty string included, is read as `required` and logged as a warning.

The gateway still writes `applied-config`. On the fallback the guarantee is
the earlier one: whoever wrote the marker is believed. The marker and the
fallback are removed by `mjolnir-08hs.7`, after its entry conditions (design,
D12) are met.

## What is claimed

Every condition the controller of `87eec25f` required before a stop is still
required, on evidence at least as current, and the veto is added. It is not
claimed that no sequence of events can stop a VM that is still routed.

| Not covered | Owner |
|---|---|
| Anything that changes after the veto's answer: a reload, a later publication, a file saved by an operator | `mjolnir-08hs.9` |
| A domain edit or certificate install that writes back what it read before the deploy | `mjolnir-08hs.9` |
| A stop that was sent and timed out; it can still take effect | `mjolnir-08hs.9` |
| A new VM adopted before its deploy commits, then displaced | `mjolnir-k9rm` |
| A kept VM. Nothing stops it later | `mjolnir-migo` |
| A gateway whose publisher task has died: it answers and no longer reloads | `mjolnir-zbz1` |
| Who wrote the marker, on the fallback | `mjolnir-08hs.7` |
| A broken unit invariant that nobody noticed; a process that writes in the socket's directory without the lock | none, stated limit |
| An answer beyond 8 MiB, the 64 MiB worker heap or one second: unconfirmed, VMs kept, until the setting is `off` | none, stated limit |
| An app without a domain: its previous VM stops at once | none, stated limit |

"Served" means first choice for new connections. It does not mean that the
guest is healthy or that older connections have ended.

## Production (2026-12-29)

Both halves were built from `980bce60`. The gateway (sha256
`a4cefdac43f115390fd7dc05762df9f9ebe91e1b3f2d24b1f3eb1a76aeac7fa3`) has been
live since 23:15 UTC and the controller since 23:21 UTC, on `auto`. The first
passes were confirmed as `unchanged`. A redeploy that replaces a VM, with the
veto asked, has not been run in production yet
([record](../../openspec/changes/archive/2026-12-31-add-gateway-serving-query/reviews/2026-12-29-rollout.md)).

**Amended 2026-12-31 (fold).** The redeploy that the paragraph above calls
missing was made on 2026-12-31: `identikey-website`, confirmed by `socket`,
previous VM stopped. A VM kept because a reload was made to fail has not been
tried on production. Living spec:
[`gateway-serving-query`](../../openspec/specs/gateway-serving-query/spec.md).

**Amended 2026-12-31 (fold of `add-domain-edit-on-current-row`).** In the table
under "What is claimed", the domain edit that writes back what it read before
the deploy is closed: the edit now changes the row as it is at the write, for
whoever may change it then. The certificate install in the same line is not
closed by that change. Living spec:
[`app-domain-edit`](../../openspec/specs/app-domain-edit/spec.md).
