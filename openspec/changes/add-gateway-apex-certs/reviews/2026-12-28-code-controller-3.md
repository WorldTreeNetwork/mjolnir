READER: codex gpt-6.3-astra high
VERDICT: send-back

Hold controller rollout step 2 and therefore step 3. I reviewed the controller from `c7e6f97f^` through `6d882d49`, including the last commit separately, against D8, the interface, rollout and both specs. “Existing” means present at `c7e6f97f^`. Code references below are under `lib/mjolnir/` unless marked otherwise.

## Must fix

### 1. Critical — A normal reconciler stop lets an obsolete worker put a stopped VM back in service

`gateway/route_reconciler.ex:83–96,101–103,158–166,188–220`, `gateway/publisher.ex:47–64`, `application.ex:114–116,148,272–275`.

Hold a render of A at replacement validation. Stop the reconciler with `GenServer.stop(pid)`. The default reason is `:normal`, which the linked, non-trapping worker ignores. A permanent supervisor child can restart immediately. Let the replacement publish B and confirm it. The deploy can now stop A. Release the old check within its budget. Its worker still renames A's candidate over B and reloads. The stale result goes to a dead PID and the gateway can route to a stopped VM. I repeated the restart test with a normal stop. For the same hostname I observed B confirmed at `10.0.0.2:3000`, then only A at `10.0.0.1:3000` on disk after releasing the old worker. The checked-in test kills the parent and waits for worker death before starting the replacement, excluding this interleaving.

Production rendered in the server and had no orphan writer. Smallest fix is to terminate the active worker and wait for its DOWN in the server's normal termination path, retaining the abnormal-exit link. A node-local writer lock around snapshot through publication also covers generations. Test a normal stop at the barrier with the replacement starting immediately.

A worker dying first behaves correctly. I killed one and saw the live server return `{:error, {:render_exit, :killed}}` to the current caller, start the queued publication and give its caller the new confirmation. The server schedules retry on error. A caller that loses the server gets no reply and waits up to 45 seconds for pending. No such timeout authorizes a stop.

### 2. Critical — The stop guard substitutes a hash for a reattached VM's live address

`deploy/runtime.ex:588–595,616–637,986–995`, `vm.ex:426–447,2721–2731,3385–3398,5082–5104`, `network.ex:125–140,212–224,303–308`. Rendering separately uses `gateway/routes.ex:407,435,582–605` and `gateway/publisher.ex:99–106`.

A is reattached with a recovered TAP address of `10.253.0.107`. Its legacy UUID `01234567-89ab-cdef-0123-456789abcdef` resolves to `99dn6s7bZoVpjzYciVNgN`, whose allocator address is `10.224.22.140`. A hand-written route still points to `10.253.0.107:9876`. B displaces A with no other registry or extra reference. The real D7 checker confirms the app at B's exact address and port and returns the hand-written route too. Runtime compares only against the hash of A's canonical ID and calls stop on A. The second hostname loses its backend. I reproduced the stop callback with both registry spellings, real TAP recovery from a supplied /32, a registered test VM answering `VM.get`, real checks and simulated applied markers. A missing recovered network also becomes an apparently certain address.

Production already used raw IDs for rendering and stopped unconditionally. The new defect is authorizing a delayed stop despite positive evidence in the confirmed table. Smallest fix is to remove the allocator fallback from the stop proof. Read the live `net_config.guest_ip` of the VM that `VM.stop` resolves, use B's actual spawn or live address, normalize both and retain A if either is unavailable. Keep canonical IDs for locking and counts. Test a differing TAP address and a nil network. Raw-ID matching in boot rendering is a separate existing issue.

### 3. High — The timeout runner can signal a recycled PID and loses cleanup when its owner dies

`gateway/config.ex:351–365,372–412,416–519`, `gateway/publisher.ex:300–315`, `systemd/mjolnir.service:10`.

The root controller opens a Perl leader which forks the command. It first samples `ps lstart` at timeout, with no launch-time identity to compare against. TERM makes the leader exit. If the leader is gone, the controller lists the remaining group and starts a separate `/bin/kill -KILL <pid>` for each member. A listed member can exit and its number can be reassigned before kill runs, for example to a new VMM or gateway. There is no identity check on those PIDs. The leader check also races between ps and kill, and a second-resolution timestamp first taken at timeout can describe an already recycled process. Failed ps also looks like absence. I did not force PID reuse.

There is a second failure in the same ownership model. Kill a worker blocked in a check. The port closes but the helper only waits for its child. Nobody executes `reap/1`. In a local probe the child wrote a sentinel at one second despite a 500 ms deadline and a completed worker-error reply. A wedged command can persist across retries. The production unit's whole-service cleanup does not run on a worker restart.

On macOS both ordinary timeout probes removed a TERM-ignoring same-group child, including when the immediate command exited early. Linux also runs the ps branch. There is no Linux /proc identity check. Procps gets its own process snapshot from /proc, while macOS uses BSD ps. Neither snapshot pins a PID. Even Linux start ticks alone would leave the check-to-signal race. The extra ps and kill commands have no deadline. I could not execute Linux locally and did not contact production.

Production had a blocking reload, with no new root timeout reaper capable of killing unrelated processes. Remove the ps walk and numeric member kills. Have the helper own a checked private group, keep its identity alive through cleanup, enforce the remaining deadline and watch port EOF itself. Signal only that owned group while still anchored and reap the command. Refuse failed group setup. Exercise both timeout and owner death on Linux and macOS.

## Status of the eight

| Prior item | Status at 6d882d49 |
| --- | --- |
| 1. One omitted app blocks the file | Closed. Only emitted routes must pass replacement validation. Omissions travel separately, trigger retry and keep the affected deploy pending. |
| 2. Address comparison | Partial, must fix 2. Dotted and hexadecimal mapped forms normalize and unknown TCP blocks stop. The live address is still guessed. |
| 3. Old worker survives restart | Partial, must fix 1. Abnormal exit propagates. A normal exit leaves the old writer alive. |
| 4. Adoption snapshots before refusal | Closed for the regression. Existence and conflict precede snapshot and repeat under the canonical lock through put. Reconciliation follows unlock. Disappearance during snapshot remains an existing race. |
| 5. Microkernel URL | Closed. The serialized write derives it from the effective domain or guest URL and Runtime returns the written value. |
| 6. Quoted pin survives success | Closed. The decoded semantic key must be absent before rename. A quoted key fails safely. |
| 7. Deadline and cleanup | Partial, must fix 3. The budget now starts before enumeration, is shared through reload and fresh check, and gates rename and late success. OS-process ownership is still unsafe. |
| 8. Unix route or alias prevents stop | Closed. Both are excluded. The production-shaped happy path stopped A with both present. |

## Six walk-throughs

1. **First controller start.** After the gateway-only rollout, compare the dry render. The registry loads existing JSON and starts a new epoch. Reattachment runs concurrently. After the 500 ms debounce, live running and booting IDs plus durable running intent feed the renderer. The old file needs no ID. D7 supplies current apexes and non-generated route reservations, including call and the two hand-written files. The alias reserves nothing. The worker validates the marked candidate at the destination, renames, reloads and checks the marker against a fresh digest and publication ID. My persisted 15-route fixture retained all 19 host declarations with a new digest. Failure before rename preserves the file. Omissions and failures retry at 30 seconds, with settle passes at 15, 60 and 180 seconds. Compare every deployed backend apart from the ID, especially legacy rows.
2. **Ordinary custom-domain redeploy.** Admission checks the supplied or inherited name before streaming and Runtime checks again before spawn. Linux waits for ticket and unit setup, microkernel for readiness. The serialized put returns B, A, the effective domain, other references, count and epoch. A caller arriving mid-render waits for the next publication. On confirmation, with no other reference, unchanged generation under A's lock, B's exact route and no TCP route to A, Runtime stops A. The Unix route and alias do not interfere. Both paths share this decision, subject to findings 1 and 2.
3. **Gateway down.** With the checker installed and files valid, B can start, commit and reach disk. Reload cannot establish a fresh matching marker. Pending leaves both running and reports A, the check before manual kill and the shared-job warning in progress and the final result. Retry can restore routing but never stops A. A missing checker instead fails admission.
4. **Invalid config.** A failing preflight returns 503 `gateway_config_unreadable` before streaming or spawning. A and the old file stay in place. Listings retain 200 with unknown apex status. A new failure at Runtime admission prevents spawn after streaming has started. Failure after commit but before rename keeps the old file and both VMs, reports pending and retries after repair.
5. **Controller restart mid-deploy.** Before put, the old row wins and a started B can be left over. After put, B survives on disk even if the old file still names A. Independent VM scopes survive and reattach. Boot republishes the stored row. There is no deferred stop. A surviving caller across a registry-only restart fails the epoch check. A reconciler-only normal restart has the distinct stale-write risk in finding 1.
6. **Step 3.** RPC `Mjolnir.Gateway.Certs.remove_acme_pin(["park.worldtree.network"])` locks the base from read through rename, removes the assignment, forces that wildcard off, checks the edit and decoded key absence, then runs strict D7 on a sibling candidate with production routing enabled. It replaces the base and requests reload outside the lock. Unsupported syntax or validation failure leaves the file alone. The local fixture retained all six wanted names, disabled the park wildcard and preserved the certificate map. Success reports the edit. Check the six names, full host-to-path map and applied digest after reload.

## Ten repeated breaks

Each change was applied alone to an isolated copy and restored. All used `test/mjolnir/gateway/cutover_test.exs`, 37 tests, seed 789. All ten previously missed mutations were caught. I did not repeat the other 32.

| Deliberate break | Failing tests |
| --- | ---: |
| Ignore the new IP | 1 |
| Ignore the new port | 1 |
| Disable the remaining registry row scan | 1 |
| Ignore the returned named flag | 2 |
| Ignore the registry epoch | 2 |
| Bypass the adoption lock | 1 |
| Use the last pre-put read as the displaced row | 1 |
| Write the earlier inherited domain into Linux attrs | 1 |
| Cancel retry on pending | 1 |
| Drop triggers during a render | 1 |

## Can follow

- **High, existing** — `deploy/registry.ex:383–410`, `gateway/routes.ex:592–605`. A partial boot read can drop a route. Track completeness and retry, mjolnir-zdea.
- **High, existing** — `api/domains.ex:82–86,127–130,233–243`. A late full-row edit can restore a displaced VM after the generation read. Update just the current domain, mjolnir-zdea.
- **High, existing** — `gateway/routes.ex:82–99`, `deploy/runtime.ex:577–582`. Duplicate owners can select another backend and first deploy accepts file confirmation alone. Check ownership and target, mjolnir-u552.
- **Medium, existing** — `deploy/registry.ex:311–318`. Distinct names can overwrite one slug. Use reversible filenames, mjolnir-lvqm.
- **High, existing** — `gateway/routes.ex:407,435,582–605`. A legacy row can miss a canonical running ID or render a different address. Join by canonical identity and prefer recovered addresses.
- **Medium, existing** — `api/adopt.ex:44–50,118–124`, `vm.ex:518–526`. A VM disappearing between precheck and snapshot still exits with noproc in my probe. Map disappearance to the existing 404.
- **Medium, new** — `gateway/admission.ex:15–29`. A domainless deploy runs the checker twice and can wait two budgets. Move snapshot materialization inside the effective-domain branch.
- **Medium, new** — `api/domains.ex:73–86,271–275`. Domain set can mix apexes and reservations from different revisions. Reuse the deploy admission snapshot.
- **Medium, new** — `gateway/certs.ex:59–64,390–399`, `gateway/config.ex:160–174`. A base edit changes ownership to 999:988 and mode to 0644. Preserve base metadata and restrict the validation copy.
- **Medium, new** — `gateway/route_reconciler.ex:83–96,188–198`, `gateway/routes.ex:226–244`. A slow enumeration can outlast the budget and hold the sole worker. Bound the read and monitor the server so lost callers finish promptly.
- **Low, existing** — `scripts/smoke-custom-domain.sh:193–195,217–228`. A present route and old fingerprint cannot verify the served backend or new per-name certificate. Compare both for every host during rollout.

## Verification boundary

300 unmodified tests passed in 17 single-file runs including four opt-in local gateway binary tests. Eight temporary probes passed, several by asserting the failure. I used ports 4395 and 4399, real file operations and local D7 commands, simulated VM effects, reload and applied markers. The macOS prctl warning was nonfatal. Shell syntax, diff whitespace and source restoration checked. No full suite, Linux unit, KVM, production host, live HTTPS, deploy, commit or push.
