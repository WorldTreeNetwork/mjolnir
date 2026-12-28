READER: codex gpt-6.3-astra high
VERDICT: send-back

Reviewed c7e6f97f and 11973277 together against the accepted interface, D8, rollout and both specs. Hold controller rollout and pin removal. Paths below are relative to the repository. “Existing” means the failure was possible before c7e6f97f.

## Must fix before production

### 1. Critical · Clearing a domain can stop the live backend

`lib/mjolnir/deploy/runtime.ex:495–505,516–575`, `lib/mjolnir/api/domains.ex:128–132`. Existing immediate stop, still reachable through the new guard. A serves the domain. Clear it, rename the new file without A, and let reload stall or fail. Redeploy without a domain. No retirement was recorded at clear time. `served_ips` reads the file on disk, so it sees no A and stops it immediately while the gateway still serves A. A render that already captured A can also publish it after this check. I reproduced the immediate stop without a publish call. On an enabled gateway, put displaced IDs through confirmed retirement whenever the prior VM might have been routed. A simple safe implementation queues every displacement there, keeping the domainless response unchanged. A fast path needs proof covering applied and in-flight configurations.

### 2. Critical · The stop guard misses valid references to the same VM

`lib/mjolnir/gateway/config.ex:179–190,208–220`, `publisher.ex:48–57,302–306`, `lib/mjolnir/vm.ex:2723–2728`. New guard, existing ID spelling mismatch. The local D7 binary accepted a second route to `[::ffff:10.200.12.34]:3000`. The parser discards it, so switching the primary route can stop the IPv4 guest still reached by the second name. A legacy UUID and its base58 spelling also compare unequal and hash to different IPs, although `VM.stop` resolves both to one process. I reproduced a stop callback against the current guest this way. Canonicalize IDs before comparing or resolving, use actual attached addresses where available, normalize mapped socket addresses and fail closed on unrecognized route data. Validate required fields in every check result. A v1 object with `hosts: [null]` was accepted.

### 3. Critical · A partial boot snapshot can replace the fleet’s routes

`lib/mjolnir/deploy/registry.ex:142–145,414–437`, `lib/mjolnir/gateway/routes.ex:228–229,567–590`, `publisher.ex:81–96,322–328`, `lib/mjolnir/state_store.ex:252–254,373–421`. Existing partial-read behavior, new confirmation treats it as success. Registry startup logs and skips a failed directory or record read. Its subsequent list succeeds with zero or fewer apps, even after disk repair. A failed intent read falls back to live VMs alone during asynchronous adoption. The candidate check only verifies routes that survived filtering. A valid but smaller file can replace all missing names and cancel retry. Even healthy reads can race if a new VM is committed between the VM snapshot and registry read. Track load completeness, retry failed reads, and refuse publication on an incomplete snapshot. Read registry first and verify its generation before rename. Preserve the distinction between genuinely gone and still resuming. Legacy files without `retiring` correctly decode to `[]`.

### 4. Critical · Domain edits can undo cutover and reintroduce a stopped VM

`lib/mjolnir/api/domains.ex:78–81,128–130,234–245`, `lib/mjolnir/deploy/registry.ex:266–299`, `lib/mjolnir/gateway/publisher.ex:44–61`. Existing stale full-row writes, now racing deferred stops. A domain change reads A. Deploy commits B with A retiring. The domain change writes A back as current, preserving A in the retirement list and losing B. A publisher holding the B snapshot can now stop current A. The inverse race loses a newly set or cleared domain. A forced adoption can likewise make an old ID current. Change only the domain on the latest row inside Registry, derive inheritance there or compare versions and re-admit, and fence retirement against reuse as a current VM across apps. Keep gateway calls outside callbacks.

### 5. High · Another app can claim a generated hostname

`lib/mjolnir/gateway/config.ex:99–108`, `admission.ex:24–46`, `lib/mjolnir/api/domains.ex:75–81`, `lib/mjolnir/gateway/routes.ex:82–98`. Existing collision, still admitted. B sets or deploys A’s name. Generated hosts are exempted wholesale, and registry iteration plus `Enum.uniq_by` picks a winner before checking liveness. B can receive A’s traffic, suppress it, or get success while A continues serving. Certificate ownership also becomes ambiguous. Check other active registry owners on set and deploy before streaming, enforce uniqueness atomically on write, and preserve self-rebind and alias shadowing. Handle existing duplicates explicitly.

### 6. High · File confirmation can falsely complete a deploy and wedge retirement

`lib/mjolnir/gateway/admission.ex:32–46`, `routes.ex:392–425`, `publisher.ex:69–77,93–96,131–149`, `route_reconciler.ex:176–180`. New. A redeploy names an undeclared apex, or its route becomes reserved between checks. The renderer omits the route, verifies only what remains and confirms the file. I obtained `{:ok, [], :confirmed}`. The deploy reports success, yet the old route may already be gone. The blanket hold retains even unreferenced VMs and cancels retries. Two such retirements block deploys after repair without another event. Use the same checked apex and host snapshot for admission as for domain set. Keep file confirmation distinct from confirmation of the requested FQDN and exact backend. Report pending and retry missing cutovers. Drain IDs excluded by confirmed hosts under D8.

### 7. High · Retirement can forget a VM that is still running or will return

`lib/mjolnir/gateway/publisher.ex:55–61,309–312`, `lib/mjolnir/vm.ex:469–495,2612–2614,2687–2688`, `lib/mjolnir/application.ex:76–95`. New reliance on existing stop semantics. On restart a retiring guest can have running intent or an independent VMM but no registered process yet. Stop returns `:not_found`, the ID is removed, then adoption or resume brings it back untracked. A stop timeout also returns `:ok` after an unchecked kill attempt. A booting guest can preserve running intent. Complete retirement only after confirming no live VM, pending attach/resume or restartable intent remains. Retry uncertain stops.

### 8. High · Failed stops, deletion and persistence failures have no reliable retry

`lib/mjolnir/gateway/publisher.ex:50–64,93–96`, `route_reconciler.ex:154–180`, `lib/mjolnir/deploy/registry.ex:184–214,226–263`. New retirement lifecycle, existing unlink error handling. Delete after the boot sweeps schedules no render. A stop error is filtered out, a completion error is ignored, and confirmation cancels retry. A callback exit escapes rescue. Failed unlink still removes ETS state so a tombstone can reappear on reboot. In a quiet system two IDs can keep returning `409 cutover_pending` indefinitely. Trigger after durable deletion outside the callback, preserve ETS on unlink failure, isolate exits per ID, and schedule a 30-second retry for outstanding work independently of publication success.

### 9. High · Tombstones still act as apps and certificate owners

`lib/mjolnir/deploy/registry.ex:169–181,196–206`, `lib/mjolnir/api/domains.ex:165–180`, `api/certs.ex:126–128,301–311`, `api/router.ex:1899–1913`. New. Delete a bound app. Its retained domain and owner still appear in listings, accept edits and shadow a site alias. I confirmed the certificate resolver returns the deleted app. Renewal can bypass an unreadable alias index, the former owner can still see an otherwise operator-only certificate, and recreation can inherit the deleted binding. Give ordinary consumers an active-only view and reserve raw records for retirement and admission limits. Keep ownership checks for pending recreation separate from domain inheritance. With routes disabled, do not create cleanup work that has no consumer.

### 10. Critical · The base-file lock admits simultaneous writers

`lib/mjolnir/gateway/base_file.ex:7`, `certs.ex:119,185,218`. Existing lost update, new lock ineffective. The second element of a global lock ID is the requester. Every process supplies the same atom. I held one transaction at a barrier and a second completed inside it. An install or RPC renewal and unpin can both read the old base, then the last rename loses the other change. Use `:global.trans({__MODULE__, self()}, fun, [node()])` or equivalent mutual exclusion. Keep the lock through rename, bound reload and keep publish outside it.

### 11. Critical · Unpin deletes all ACME settings

`lib/mjolnir/gateway/certs.ex:218–224,394–419,614–620`. New. Rollout step 3 rejects the entire `[acme]` chunk, dropping enabled, account email, directory, token path and renewal settings along with domains. I reproduced the loss of enabled and email. A loadable result can disable issuance. Single-quoted suffixes also evade the wildcard edit. Remove only the complete domains assignment, including multiline arrays. Preserve other keys and cert paths, verify all requested suffixes changed, and fail without renaming on unsupported syntax or failed validation.

### 12. Critical · The binary runner needs a writable directory outside the service allowlist

`lib/mjolnir/gateway/config.ex:233–248`, `systemd/mjolnir.service:17,25–35`. New. With the checked-in unit and no writable TMPDIR override, strict filesystem protection permits `/tmp/mjolnir`, not ordinary `/tmp`. Shell redirection can fail before exec on every check and classification. Temp discovery itself is outside the try and can raise, breaking the promised list response. On writable shared temp the predictable root-created stderr file also risks exposure or clobbering. Both callers discard stderr. Redirect to `/dev/null` or use a private, exclusively created 0600 file in the service’s writable directory. Put setup inside error handling. Verify under the unit before rollout. I did not inspect live environment overrides.

### 13. High · The reconciler can stall all route work and outlive its callers

`lib/mjolnir/gateway/route_reconciler.ex:74–85,113–143,154–180`, `publisher.ex:44–61,151–190,275–287`, `config.ex:260–297`, `lib/mjolnir/event_bus.ex:16–18,76–78`. New synchronous work on an existing blocking reload. Two 10-second checks, a fresh check started just before the confirmation deadline, VM enumeration, unbounded systemctl and serial 10-second stops exceed the 45-second call budget even with one queued render. Timed-out calls remain queued along with retries, lifecycle events and every app log. A late check can still confirm. Each stdout chunk restarts the timeout. A local 300 ms test took 645 ms and a separate timed-out wrapper left its sleep child alive. The unconditional later KILL also reuses a PID after TERM. Use absolute deadlines, bound output and reload, terminate and reap the owned process group safely, and keep one monitored publication worker with coalesced later requests. Bound retirement work and revalidate before delayed stops. Preserve serialization through retirement.

### 14. High · A newline in a label blocks every publication

`lib/mjolnir/gateway/names.ex:20–22`, `routes.ex:182–185,481–484`. Existing acceptance, new validator still permits it. PCRE `$` matches before a final newline in each label. I rendered `a\n.example.org` with a literal LF inside the quoted subdomain. JSON domain set can persist it under a valid apex, then every candidate fails instead of dropping only this route. Use absolute `\A` and `\z` anchors on each label and test both admission and persisted input.

### 15. High · Strict route checks break tolerant site installs and renewal

`lib/mjolnir/gateway/certs.ex:314–326,353–387`, `lib/mjolnir/api/certs.ex:173–178,215–229`. New. With a malformed drop-in the local binary classified a live site as parked, then strict check rejected the certificate edit after the PEM files were written. No entry or reload followed. For an existing same-path renewal, the next pass may see fresh disk bytes and skip while the gateway still serves the old pair. Keep strict validation for publication and unpin. Preserve the site path’s drop-in tolerance and renewal’s independence from classification. Avoid changing live files before any required validation, and reload a renewed pair even when TOML paths are unchanged.

### 16. High · The smoke recovery commands bypass serialized publication

`scripts/smoke-custom-domain.sh:206–210,256–276`, `lib/mjolnir/gateway/routes.ex:226–230`, `publisher.ex:258–269`. Existing bypass, newly unsafe with retirement. The recommended recovery mutates an ignored apex setting and starts a direct render. It can capture A, pause, then overwrite B after the reconciler confirmed B and stopped A. Broad candidate cleanup can also remove the other writer’s file. Restore-routes copies an old publication ID and possibly dead backends. Replace these commands with checked base-edit guidance and reconciler publication, remove stale replay, and clean only the caller’s candidate. Compare live backends and per-name certificates at rollout. The read-only combined fingerprint cannot detect new issuance.

## Can follow

- **Medium · File metadata** — `lib/mjolnir/gateway/certs.ex:331–342,690–697,783–802`, `publisher.ex:243–249`. Existing for base and PEMs, repeated for routes. Root rename under umask 077 leaves a gateway-unreadable config. Under 022 key temps can be readable before chmod. Preserve suitable owner/mode before rename and create key temps privately from the outset. Verify the rollout user can read both configs.
- **Medium · Client reporting** — `lib/mjolnir/deploy/runtime.ex:590–596`, `deploy/orchestrator.ex:156–167`, `native/mjolnir_client/src/deploy.rs:31–41,165–186`. New. Existing mj ignores the additive fields and prints success. First deploy and missed acknowledgement cannot establish who serves. Emit an ordinary progress warning and describe confirmation as unknown without asserting an old server exists.
- **Medium · Registry call ambiguity** — `lib/mjolnir/deploy/runtime.ex:253,417,472–476,498–512`, `deploy/registry.ex:92–100`. Existing. A stalled registry call after spawn can exit the stream, leaving an orphan or a committed VM without an explicit publish. Distinguish missing from failed reads and reconcile uncertain writes by VM ID before teardown or retry.
- **Medium · Diagnostic disclosure** — `lib/mjolnir/deploy/registry.ex:435–436`, `api/certs.ex:354–356`, `api/router.ex:2244–2250`. Existing. A malformed record’s decode exception includes raw input and failed issuance output is logged verbatim. Log safe codes and positions only. I found no new PEM field in the HTTP success/list shapes.
- **Low · Repeated checks and stale guidance** — `lib/mjolnir/api/domains.ex:75–81,105–112`, `gateway/config.ex:71–77,349–374`, `gateway/certs.ex:81–112`. New drift. Set can combine two different snapshots and mask a failed third check as 400. Boot renders never invoke the undeclared-env warning. Reuse one validated snapshot, warn on the first enabled check, and remove the obsolete ACME mode and apex-creation docs.
- **Medium · Registry filenames** — `lib/mjolnir/deploy/registry.ex:340–347`, `api/validation.ex:22–29`. Existing. Valid names such as `shop.one` and `shop_one` share one file. Updating or completing one can erase the other on restart. Refuse colliding slugs or migrate to a reversible encoding.

## Weak or missing scenario tests

All seven controller scenarios in the gateway-certs change have gaps. References below are to `test/mjolnir/gateway/controller_certs_test.exs`.

| Scenario | What can break while the test stays green |
| --- | --- |
| New apex | Lines 16–32 call a fake suffix reader twice. Domain set could still use a static list or reject the new name. Exercise the actual bind before and after editing a fixture. |
| Invalid config, then repaired | Lines 34–58 and 165–182 manually invoke the second render, accept pending, and never exercise automatic retry. Let the reconciler recover without an event and verify the old file until successful validation. |
| Protected host | Lines 60–80 inject a ready-made set into deploy admission. There is no domain PUT, 409, registry/file invariant or successful subsequent load. The opt-in binary test rejects a replacement against a base unix route, not a bind against a drop-in. |
| Redeploy with an unreadable config | Lines 82–93 pass no previous app and supply an explicit name directly to Runtime. No inherited name, real 503 before streaming, retained old VM, or microkernel case. |
| Route cannot be published | Lines 95–109 reject the candidate before rename. Lines 440–457 fake an exit or missing publisher. Neither rejects reload after rename and checks served backend, durable retirement and final NDJSON together. |
| Confirmation is missed | Lines 111–134 append duplicate keyword options. The first entries win, both fixtures have empty retirement lists, and no later confirmation is exercised. Lines 660–695 change the marker during the first wait. Model applied-but-unobserved B, then C, a restart and a later confirmed stop exactly once on both runtimes. |
| Install during pin removal | Lines 136–142 and 728–792 signal only after the sleep, immediately before writing. The first can finish before the second reads. The fake check accepts everything and the test requires removal of the whole table. Block the first after read, prove the second cannot enter, then check both orders, retained ACME keys, cert map and wildcard. |

Other D8 holes include true domain clear with stale disk/marker, duplicate owners, partial registry startup, intent failures mid-resume, invalid stored labels alongside good routes, stop/completion failure without a new event, hidden and drained tombstones, deployment at the limit over HTTP, and listing with null apex status. Lines 290–340 manually retry, 342–367 explicitly pass a domain, 459–461 only check a constant, and 697–712 only reload JSON. The existing route-resume suite defaults to the disabled publishing path.

For site-certs, `test/mjolnir/api/router_test.exs:562–709,769–782`, `api/certs_test.exs:189–203,292–387`, `gateway/certs_test.exs:550–584` and `gateway/classify_test.exs:11–43` leave these gaps.

- **Site alias issues**, **Existing apex that still reaches sites is left alone**, **Host already routed elsewhere is refused** and **Unreadable gateway config** use fake installation, the disabled parser or injected answers. Run the enabled path with real fixtures, including malformed drop-ins. Assert the exact success keys, unchanged apex and no writes on refusal. **New site name does not declare an apex** has a useful isolated writer test.
- **App owner wins the whole host** lacks a non-owner 404 with both bindings. **Unparseable alias index** lacks an issue request with malformed readable bytes. **Unreadable alias index** does exercise a directory read error.
- **Site renewal does not add an apex**, **Hand-installed name renews without a new apex** and **Renewal does not refuse a host that later routes elsewhere** check options or use a fake installer. Connect the pass to an enabled writer. **Deleted alias does not capture a sibling** lacks the sibling classification assertion. **Unreadable index does not renew as a stranger** lacks malformed bytes and a deleted app row.
- **Another login sees a site certificate**, **Hand-installed host stays operator-only** and **Unreadable index omits alias-only hosts** test the predicate but the HTTP list can be empty. Exercise populated operator and non-operator responses, owned hosts, tombstones, unreadable bytes, check failure, 200 and no PEMs. **HTTPS serves the snapshot** has no controller-to-HTTPS proof in these tests and remains a rollout check.

## Evidence and limits

Two local focused Mix runs passed 236 and 8 tests respectively, including the opt-in controller binary test. Separate temporary probes exercised the lock, pin edit, clear path, missing route, malformed JSON shape, tombstone lookup, VM identity, newline, mapped backend, tolerant classification versus strict installation, and timeout behavior. The wrapper child expired and temporary fixtures were removed. Quoted arguments with spaces and separate stderr worked. I found no direct Deploy.Registry metering reader. TCP health filters by current VM ID (`lib/mjolnir/health/tcp_liveness.ex:129–141`), so a nil tombstone does not match a live ID. I did not run the production unit, contact the host or inspect gateway source. The local binary was used only through the controller interface.
