# Design

Revision 6. Revision 4 closed the findings of review 3; this one closes the cutover findings of reviews 4 and 5. Revision 2 put several names in one certificate and gave the controller its own config parser. Most findings in both reviews came from those two choices, so both are gone: **one certificate per name**, and **the gateway is the only judge of its config**.

## D1. Wanted names
Computed once from the **base** file, before drop-ins merge. For each `[[domain]]`: `<suffix>`, and `*.<suffix>` when `wildcard` is on. For each valid base `[[route]]` and `[[alias]]`: its FQDN (an empty subdomain is the apex), including an alias that a generated route shadows.

- Each name is its own certificate with that single SAN. There are no name sets, so nothing expands, shrinks or needs a partial renewal.
- An exact name is always ordered, even when a wildcard covers it. Production has five such names under `vm.worldtree.network`. No name's renewal depends on another's.
- `wildcard` defaults to today's behaviour: true for `iroh`, `parked`, `sites`; false for `none`. It does not affect routing.
- `[[cert]]` hosts do not remove a name. Drop-ins do not add one; app hosts keep their HTTP-01 `[[cert]]` path.
- `[acme].domains`, when present, replaces the computed list, one certificate per entry. The binary and the production config can then change separately.

## D2. Zone check
Before an order, find the zone for the name's `_acme-challenge` FQDN. If the token cannot see one, skip the name without contacting the CA and log on change of state. Checked again on each reload and 12-hour tick, so widening the token takes effect at the next reload.

## D3. Issuance
One background task takes due names in sequence, soonest expiry first. Every network await is bounded and one attempt is limited to 5 minutes including TXT cleanup, which runs on every returned error and deletes only records this attempt created. A name and its wildcard share one TXT owner, so allow for the 60-second TTL of an earlier answer before signalling readiness. The token file is re-read on reload. Reloads during a pass coalesce into one following pass with the newest config.

Before creating an order, durably write the name's `attempt.json` with the next permitted time: 1 hour, doubling to 24, or the CA's Retry-After if longer. Remove it only after the certificate is stored. Any incomplete attempt waits, restarts included. If it cannot be written, do not order. A stored certificate that is fresh is never reordered.

## D4. Storage and upgrade
`acme/account.json` stays. Each name stores one file, `acme/names/<name>/bundle.pem` (`*.` becomes `_wildcard.`), holding key and chain, mode 0600: unique temporary file, validate, sync, rename, sync directory. A name's certificate can only be replaced by a newer valid one for the same name, so there is no publish rule. SANs and dates are read from the leaf; there is no metadata file. An unreadable bundle is a missing bundle.

The combined `acme/fullchain.pem` pair is read-only input and serves the names it covers until each has its own. The new binary never writes or deletes any file the old binary reads.

## D5. SNI selection
A candidate is usable when its key matches, its SANs cover the requested name, `not_before` has passed and it is outside `tls_expiry_fail_secs`. Order: 1. exact `[[cert]]`; 2. exact stored name; 3. one-label stored wildcard; 4. the combined certificate; 5. the default.

The default is the first usable certificate in `[[domain]]` order and serves absent SNI and any name nothing covers, as now. That client fails hostname verification either way, so a separate refusal adds nothing.

On reload, a still-declared `[[cert]]` whose files are unreadable or mismatched keeps its last good entry in memory. One resolver, initially empty and updated in place, serves TLS and QUIC.

## D6. Startup, reload, routing
- Register the SIGHUP stream first in `main`. Set `RestartForceExitStatus=SIGHUP` in the unit for the instant between exec and registration.
- Load the store, bind, serve, then issue. Missing certificates or token do not stop the gateway. A malformed config still exits.
- In TOML mode a reload that finds the file missing is an error and keeps the running config.
- **Explicit entries match by full hostname first.** Routes and aliases are indexed by FQDN. Classification looks up the host as a local route, then as an alias, and only then finds the longest apex for `fallthrough`. A nested apex therefore cannot strand a route or alias, and an alias at a bare apex still resolves. Declarations are validated as written; unix conflicts, duplicates and alias fallback attachment compare FQDNs.

## D7. `mjolnir-gateway config check`
`config check --json [--config PATH] [--replace FILE=CANDIDATE]` runs the real loader offline: no network, no writes, no environment fallback, logs on stderr. It exits non-zero on anything the gateway would refuse to load, and also when a drop-in cannot be read or parsed. Output: `apexes`, wanted `names`, `hosts` (FQDN, source file, kind, backend) and `digest`, a SHA-256 over the base file and each drop-in's name and bytes as loaded. `--replace` substitutes a candidate at that drop-in's sorted position, also when the destination does not exist yet.

After the server loads a config at startup or reload and swaps the route table, it atomically writes that digest to `applied-config` in its state directory. A rejected reload does not change it. This is the evidence that a route is live.

`config classify HOST` returns `local`, `iroh`, `parked` or `reject` from the same loader, with the tolerance `site-certs` requires: a missing base file is `reject`, an unparseable drop-in is skipped, any other base failure exits non-zero. It replaces the parser in `Gateway.Classify`, which keeps its API and errors.

### Interface between the two builds
`config check --json` on success, exit 0, one object on stdout:
```json
{"version": 1,
 "digest": "<64 lowercase hex>",
 "apexes": [{"suffix": "example.com", "fallthrough": "none", "wildcard": true}],
 "names": ["example.com", "*.example.com"],
 "hosts": [{"fqdn": "app.example.com", "kind": "route", "source": "gateway.d/apps.toml", "backend": "10.0.0.1:3000"}]}
```
`kind` is `route` or `alias`. `source` is `gateway.toml` or `gateway.d/<file name>`; with `--replace` it is the destination's name. `backend` is as written (`ip:port`, `unix:/path`), or the node id for an alias. `hosts` lists every accepted declaration, including an alias shadowed by a route. Failure: exit 1, nothing on stdout, reason on stderr. Unknown keys are ignored by the reader; a different `version` is an error.

`--replace FILE=CANDIDATE`: `FILE` is a bare name in the drop-in directory. `applied-config` is `<state dir>/applied-config` (production `/var/lib/mjolnir-gateway/applied-config`), mode 0644, holding the digest and a newline.

`config classify HOST`: exit 0 and one word on stdout, `local`, `iroh`, `parked` or `reject`. Any base file failure other than a missing file: exit 1, nothing on stdout. Both commands accept `--config PATH`.

## D8. Controller
`Mjolnir.Gateway.Config.check/1` runs D7 through an injectable seam. When `:gateway_routes_enabled` is false (dev, tests) it is not run and the configured apex list is used. Otherwise any failure, including a missing file or an older binary, is `{:error, :gateway_config_unreadable}`. It replaces `:gateway_apexes` reads in `Gateway.Routes`, `API.Domains` and `Gateway.Certs`.

- **Render:** get apexes, build routes, write a candidate, run `check --replace`, rename, reload, and wait up to 10 seconds for confirmation. Every render puts a new unique publication ID in an `apps.toml` comment, so no two publications share a digest. A publication is confirmed when `applied-config` equals the digest of a fresh `config check` and the file still carries that ID or a later one. An unrelated drop-in edit changes the digest without causing a false failure. An error before the rename leaves `apps.toml` alone. Any error, including a reload that was not applied and an app whose route was left out, retries every 30 seconds until one is applied. A route left out by the renderer (invalid, reserved or undeclared name, or a VM that is gone) never holds back the others: the rest are published, and only the deploy that asked for the missing route is unconfirmed. Renders are serialized in the reconciler, also across a restart of it, which also offers a synchronous `publish/0`.
- **Host rules:** a domain must be a canonical lowercase DNS name (400 `invalid_fqdn`) and must not be a `[[route]]` host in any file other than the generated one (409 `host_reserved`). Aliases do not reserve, because generated routes shadow them on purpose. An app may set its own domain again. `build_routes` applies the same rules to stored values, dropping and logging only that route.
- **Deploy:** when the app has an effective custom domain, given or inherited, run the check, the host rules and the declared-apex rule before the response is committed; return the same 400, 409 or 503 as setting the domain. Then, on both runtime paths, record the new VM in the registry and call `publish/0`.
- **The deploy stops the previous VM itself, or nobody does.** It stops it only when the publication is confirmed and, in that confirmed config, the app's domain points to the exact address and port of the new VM and no host points to the previous VM on any port. The address of the previous VM is read from its running process under the lock, and that same process is the one stopped; if there is none, or it changed, the VM is kept. Backends are compared as normalized addresses, and a TCP backend that cannot be parsed counts as pointing to the previous VM. A `unix:` backend and an `alias` never do: production has one of each, and neither is a generated route to a VM address.
- **"Previous" is the entry the registry write displaced.** That same serialized write returns it, on both runtime paths; it is never taken from an earlier read. An explicit domain is written as given. Otherwise the write keeps the domain stored in the row at that moment, as today, even if it changed since admission: whoever changed it passed the same host rules. The write returns the domain it stored, and the deploy confirms that one. There is no conflict error and no new reason to tear down the new VM. If the domain was cleared meanwhile, the deploy continues as one without a domain.
- **A deploy stops the previous VM only if nothing else could route to it from the replacement until the stop.** Generated routes get a VM from two places only: registry rows, and `gateway_extra_domains` entries that name a VM id. So two facts are enough:
  1. The displacing write finds no remaining row and no `gateway_extra_domains` entry that names the previous VM, whether or not its hostname currently wins. It returns this with the displaced entry.
  2. No registry write since then has produced a row that names it. The registry keeps a count per canonical VM id, in memory, raised in every successful write whose resulting row names that VM, whatever the write was for. The displacing write returns the count.
  With both, no render made after the replacement can contain the previous VM, and the confirmed config shows that no earlier one is in force. If fact 1 fails the deploy never stops that VM, even if the reference goes away later.
- **The stop excludes other writers.** The deploy checks fact 2 and stops while holding a node-local lock on the canonical id. It skips the stop if the count has changed, the registry cannot be read, or the registry process has restarted since the write. Adoption holds the same lock around its liveness check and its registry write. So either the adoption commits and the VM survives, or the stop wins and the adoption fails. Builds and publications are never done under this lock.
- In every other case (publish error, timeout, missing route, crash of the deploy) the previous VM keeps running. If there was a previous VM and the request is still open, the final result and an ordinary progress line, which existing `mj` clients print, say that the route is not confirmed, name the previous VM id, and say to check that no route or app still uses it before `mj kill <id>`. They also say that until then both versions can run, including scheduled jobs against a shared database. The controller logs the app and both ids when the registry entry is replaced, so a crash can be traced. Publishing still retries every 30 seconds, but nothing stops that VM later, and a late confirmation never does.
- There is no list of VMs waiting to be stopped, no background stop, no registry record for a deleted app, and no limit on deploys. The cost is that an unconfirmed deploy, or a controller restart in the middle of one, leaves one extra VM running until someone kills it. That is preferred over a background process that can stop a serving VM.
- Clearing a domain, deleting an app, and deploying an app without a domain stop VMs as they did before this change.
- One publication has one absolute deadline covering both checks, the reload and the confirmation, and a caller waits a bounded time that covers the publication in progress and the one after it; when that ends the result is unconfirmed. Commands run under GNU `timeout -s KILL`, so a command that runs out of time is killed with its process group, also when the controller side has died. The two commands run this way, `mjolnir-gateway config` and `systemctl reload`, start no background children; one that exits early and leaves a child behind is not covered. Triggers that arrive during a publication collapse into one later publication.
- `publish/0` is called outside the base-file lock and outside registry callbacks.
Apps with no domain are unaffected.
- Listings still return 200, with apex status `null` when the check fails.
- `MJOLNIR_GATEWAY_APEXES` no longer applies in production; log once if it names an undeclared apex. The 400 text says to add a `[[domain]]` and reload.
- Every read-modify-write of the base `gateway.toml` (`Certs.ensure`, `Certs.remove`, renewal, which runs in the controller through rpc) takes one node-wide lock and uses a unique temporary file. `Gateway.Certs.remove_acme_pin/1` drops `[acme].domains`, and sets `wildcard = false` on the suffixes it is given, in one edit under the same lock, validating the result with `config check` first. This closes `mjolnir-gljv`.
- App install does not invent a `[[domain]]`. Remove the unused `:acme` mode of `Gateway.Certs`.

## Rollout
0. Save the running gateway binary, unit, `gateway.toml` and `gateway.d`. Record the served certificate and backend for every public host.
1. Deploy with `--gateway` only, config unchanged. Run the new binary's `config check` on the live files before the restart. Check every host, and QUIC. The six pinned names get their own certificates.
   *Rollback window:* until step 2 begins, restore the saved binary and unit. First confirm as user `mjolnir` that the token is not empty, the combined pair matches, its metadata parses, it covers the pinned names, and it has more than 30 days left.
2. Compare a dry render with the live `apps.toml`, deploy the controller, confirm the routes are identical apart from the publication ID. The controller now needs the new gateway binary, so from here fix forward.
3. Run `remove_acme_pin/1` over rpc with `park.worldtree.network`. Confirm `config check` still lists the six names and the `[[cert]]` host-to-path map is unchanged. The pin can be restored at any time.

## Not fixed here
Each exists today and is not made worse: an HTTP-01 `[[cert]]` pair is written as two files, so a crash between them loses that pair after a restart (`mjolnir-v8g6`, with the slug collision); app owners can claim operator names that have no route (`mjolnir-nq5x`); a failing exact renewal starves others (`mjolnir-l2g1`).

## Review 2 findings
| # | Disposition |
|---|---|
| 1 | Removed: single-name certificates have no fallback renewal or publish rule |
| 2 | Removed: D1, an exact name is always ordered |
| 3 | Fixed: D6, full-hostname lookup before apex handling |
| 4 | Fixed: D7, the gateway's own loader validates |
| 5 | Fixed: D8, check before replacing a VM, and retry until rendered |
| 6 | Group half removed by D4. The `[[cert]]` half exists today and is filed. Default rule stated in D5 and the spec |
| 7 | Fixed: the old binary is only a step 1 rollback, checked first |
| 8 | Fixed: D8, the edit runs in the controller under the writers' lock |

## Review 3 findings
| # | Disposition |
|---|---|
| 1 | Removed: D1, exact names are never suppressed |
| 2 | Fixed: D7 `applied-config`, D8 publish before stopping the old VM |
| 3 | Fixed: D8 lock and `remove_acme_pin/1`; rollout reordered |

## Review 4 finding
A missed confirmation could stop the VM that was serving. Fixed in D8, see below.

## Review 5 finding
Restoring the old route recreates an earlier digest, so a stale marker could confirm it. Removed: D8 has no restore step, and every publication has a unique ID.

## Revision 7, after the controller code review
Revision 6 kept a durable `retiring` list and stopped old VMs in the background. The code review (`reviews/2026-12-28-code-controller.md`) found nine ways that machinery could stop a serving VM, forget one, or refuse deploys for ever. Revision 7 removes it. Findings 1, 2, 7, 8 and 9 and the retirement parts of 4, 6 and 13 go with it. Findings 3, 5 and the rest of 4 existed before this change and are filed separately.

Design review 7 found two gaps in that, both fixed in D8: an owner could adopt the previous VM back while the deploy waited, and two overlapping deploys could name the wrong previous VM.

Design review 8 found that two adoptions in a row could hide a serving VM from the final check, and that the new domain-conflict error could tear down an adopted VM. The first is fixed by the count; the second by removing the conflict error. Design review 9 found that a domain edit on a second app could do the same as an adoption, so the count now covers every write that names the VM. Design review 10 found that a reference which already existed at replacement could be hidden and surface later; fact 1 covers it, and makes a separate reference check at the stop unnecessary.
