READER: codex gpt-6.3-astra high
VERDICT: send-back

# Controller review at fee7eff2

All four exact review 7 reproductions now pass. The recovery rule still misses a reachable extra when the initial inventory lacks its apex. A malformed static port can also prevent unrelated updates indefinitely. The candidate check still accepts another file as proof of a generated declaration.

## Must-fix

### 1. One initial read without the apex can erase a working extra indefinitely

`lib/mjolnir/gateway/publisher.ex:52–55,65,103–109,198–209`, `lib/mjolnir/gateway/routes.ex:421–471`, `lib/mjolnir/gateway/route_reconciler.ex:223–229`, `config/prod.exs:10–18`.

I started with the real CLI listing Zine from apps.toml, a running VM, a static zine.identikey.io entry and no registry rows. I kept example.com declared throughout. I removed identikey.io for the initial check alone and restored it before the replacement check. The replacement and fresh inventories both had the repaired apex and zero hosts. The reconciler installed a header-only file, reloaded once and went idle with no timer. No further event was supplied.

I also removed the apex at reload, kept it absent through the retry's initial read, then restored it. With a stable registry route alongside Zine, both reloads applied only stable and the second cancelled recovery. A valid intermediate gateway.toml during a base config rollout or rollback can cause either sequence. Restoring the base and reloading the gateway cannot restore a deleted generated line.

D8 requires recovery for omitted routes. The wanted list already excludes unmatched apexes, and only registry rows get a second accounting. Preserve the intent of canonical, reachable extras across apex resolution. Retry a missing apex while publishing healthy names. Keep intentionally absent VMs out of that set.

### 2. An out-of-range static port blocks every healthy change

`lib/mjolnir/gateway/routes.ex:84–89,351–365,431–436`, `lib/mjolnir/gateway/publisher.ex:139–143,157–159`, `native/mjolnir_gateway/src/config.rs:1314–1326`.

Set the running Zine extra's port to 70000 alongside a valid new stable.example.com registry route. The real replacement check succeeded and listed only stable. I saw eight consecutive `:route_not_in_check` failures with zero reloads, the old file intact and a retry still scheduled. This also failed at 8097a85e. An operator typo in the manually configured extra is sufficient. Normal HTTP adoption rejects this port.

D8 requires one invalid entry to leave unrelated publications free to proceed. Check the port range before emitting a candidate, log and account for the omitted name, and retain the strict listing check for routes actually emitted. This is malformed input, outside the normal steady-state question.

### 3. Two foreign declarations can still empty the file during validation

`lib/mjolnir/gateway/publisher.ex:139–151,157–159,171–180`, `lib/mjolnir/gateway/config.ex:270–278`, `test/mjolnir/gateway/cutover_test.exs:2093–2111`.

Repeat review 7 finding 3, but declare two bare-apex routes in the temporary base for zine.identikey.io, first 10.9.9.9:3000, then the intended 10.0.0.2:3000. The CLI skipped the orphaned generated line and listed both declarations from gateway.toml. Restore the base after this read. The matching foreign endpoint satisfied `own?/2`, the other counted as a rival, and the publisher removed Zine, checked a header-only file and reloaded zero hosts. The next retry restored Zine. This can happen during a move to an explicit apex with overlapping old and new manual routes.

The candidate never demonstrated that the loader accepted its generated declaration. Treat that as a pre-rename failure under D8, preserving the working file. Require the expected generated source as well as the endpoint in `listed/2`. Keep the fresh serving test endpoint-based. This case has automatic recovery and the empty rewrite did pass a check.

## Can-follow

- **Fixture fidelity.** `test/mjolnir/gateway/controller_certs_test.exs:424–441,528–541,811–821`, `test/mjolnir/gateway/cutover_test.exs:1928–1957,2077–2091`. The fixed body can claim a route even for an empty candidate. Changing rendered port 3000 to 3001 passed every controller-certs test and failed five cutover tests. Using the initial inventory for the final serving decision also passed controller-certs and failed four cutover tests. The missing-inventory test alone survived that mutation because its initial inventory was empty too. Derive hosts from the candidate or installed bytes and start the disappearance test with a working route.
- **Clock placement needs a regression test.** `test/mjolnir/gateway/cutover_test.exs:2113–2138`, `lib/mjolnir/gateway/publisher.ex:65–70`. Moving the clock read just before the omissions scan passed all 92 tests in the two files. With 2,100 hosts and a 500 ms budget, I returned the fresh body at 497 ms. HEAD returned pending at 526 ms. The mutant returned confirmed at 520 ms. Exercise expiry during the scan.
- **Reply delivery can lag a timely confirmation.** `lib/mjolnir/gateway/route_reconciler.ex:83–96,158–159,217–219`. Suspending the reconciler while its worker ran let the worker finish at 66 ms and the caller receive confirmed at 677 ms on a 500 ms publication budget and 2 s caller timeout. A busy mailbox can delay forwarding. D8 gives the caller a separate wait and the publication itself completed in time. I found no late confirmation decision in the publisher.

## Review 7 replays and other checks

I ran the same temporary TOML fixtures against both revisions' Publisher and Config modules with the real offline CLI. Reload and the applied marker were simulated from an additional real check. VM and registry inputs were fixtures. The real reconciler used 80 ms retries and no boot sweeps.

1. The TCP conflict introduced at replacement or reload and removed just after the retry's initial read stranded the extra after two reloads on the parent. HEAD restored both names on reload three and stopped retrying.
2. Removing identikey.io after validation for two registry routes and restoring it after the fresh read left one applied route on the parent. HEAD restored both on reload two.
3. The single wrong-address foreign route emptied the parent file. HEAD returned `:route_not_in_check`, kept the bytes and made zero reloads.
4. For 2,100 routes and a 10,000 ms budget, the parent confirmed at 10,477 ms. HEAD started reload at 438 ms, had the marker at 786 ms and confirmed at 1,169 ms.

I found no unchecked publisher rewrite reaching rename. Each recursive settlement reduces the route count and checks again. I found no additional normal steady-state retry loop. A clean extra, a stopped extra alone and a reservation serving the exact requested endpoint each settled after one reload. The deploy endpoint and displacement guards at `lib/mjolnir/deploy/runtime.ex:559–615` remain unchanged.

## Verification

Read D7, D8, controller review 7, the requested diff, Publisher, RouteReconciler and the surrounding route and inventory code. Built with `cd native && cargo build --offline --locked -p mjolnir-gateway`. In a temporary archive with local dependencies I ran eight independent mutations across controller-certs and cutover. In addition to the three above, using only settled routes for retries failed one test, ignoring zero declarations failed two, bypassing listing failed two, removing the final clock gate failed two and skipping rewrite validation failed two.

Restored the sources and ran `mix test test/mjolnir/gateway test/mjolnir/deploy --include gateway_binary --seed 729`. 469 passed, 2 excluded. No server, CA or DNS API calls. No commit.
