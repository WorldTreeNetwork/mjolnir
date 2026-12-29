READER: codex gpt-6.3-astra high
VERDICT: send-back

# Controller review at 091033ba

**B1's stop decision is fixed for the IPv4 guests Mjolnir creates and recovers.** I reproduced an earlier drop-in arriving after validation. With a matching digest for the resulting inventory, the deploy named A and the conflicting file, returned pending and recorded zero stops. The publisher can still lose a working route without retrying, and can install a candidate it never checked. A clean same-VM redeploy also regressed.

## Must-fix

### 1. A transient conflict removes a production extra domain indefinitely

`lib/mjolnir/gateway/publisher.ex:54–60,120–147,174–188`, `lib/mjolnir/gateway/route_reconciler.ex:223–229`, `config/prod.exs:10–18`.

I rendered a fixture twice with 12 domains, 14 registry routes, the production Zine extra, a Zine alias, a TLS-only Call socket and two relay routes including the checked-in Edge route. Both clean renders kept all 15 generated routes. Then I added a different TCP declaration for Zine in a later drop-in for the first real `--replace` check only. I removed it before the recheck. The publisher discarded Zine and rechecked only the other 14. The final inventory contained only the alias for Zine and the binary classified it as `iroh`. At `63d6faa8` the same edit left all 15 routes and Zine classified as `local`.

The omission list comes solely from registry rows. The reconciler therefore returned confirmed, had a nil retry timer and issued no second reload over three retry intervals. An unrelated future event could repair this. Carry every name removed during settlement into the retry decision, including extras. Keep the per-deploy decision specific to the requested name.

The B1 timing also misses retry at `publisher.ex:64–73,224–230` and `lib/mjolnir/deploy/runtime.ex:559–569,589–598`. I introduced `00-early.toml` during the reload callback, after a clean candidate check. The fresh body had both backends. Runtime correctly kept A, but the reconciler had already accepted a publication with no omissions. Removing the conflict produced no retry over three intervals. The missing timer predates the fix, but the new pending result still lacks the recovery requested in B1. Compare the intended routes with the fresh body when deciding which names need retry. I confirmed that a registry name removed during candidate checking **does** retry and recover without a late stop.

### 2. The last rewrite can go live without a candidate check

`lib/mjolnir/gateway/publisher.ex:58–63,136–147,166–171`.

I started with app, other and stable. I added an earlier conflicting app route for the first candidate check, then an earlier conflicting other route for the second. The binary checked files containing three and two routes. The publisher rewrote the candidate to just stable, returned the two-route inventory, passed `intended/2` and renamed the one-route file. Neither checked byte sequence nor either candidate digest matched the installed file. The first check of those bytes happened after reload. The remaining route was valid in this reproduction. This violates D7/D8 validation order independently of the stop decision.

Check every rewritten file before rename under the same deadline. Each pass that changes the file strictly reduces the route count. If validation cannot finish, keep the previous file and retry. I independently forced the second rewrite to return `:eacces` and verified that `091033ba` preserved the old file and skipped reload.

### 3. A confirmed same-VM redeploy always reports pending with the real registry

`lib/mjolnir/deploy/runtime.ex:580–601,703–708`, `lib/mjolnir/deploy/registry.ex:153–156,256–276`.

Seed app with vm-b, have spawn return vm-b again and confirm just its live address and port. The registry computes references after insertion, so the new row itself sets `named: true`. That guard returns pending before the same-VM branch. I observed pending at HEAD and success at `63d6faa8`, with no stop in either case. Validate the new endpoint first, then confirm a first or same-VM deploy. Apply the reference guard only to a distinct displaced VM.

## Can-follow

- **Misleading source in warnings.** `lib/mjolnir/deploy/runtime.ex:562–565,585–604`, `lib/mjolnir/gateway/config.ex:270–283`. With one correct generated route and no new live IP, the empty-string substitute normalizes to nil and the warning blames `gateway.d/apps.toml` for a conflict. A real conflict removed at candidate time takes the omission shortcut and loses the source in the deploy response, even when the publisher logged it. Handle unknown IP explicitly and preserve the known conflict source for omitted names.
- **Scoped IPv6 addresses collapse.** `lib/mjolnir/gateway/config.ex:204–211,258–262,302–305`, `native/mjolnir_gateway/src/config.rs:1314–1345`, `native/mjolnir_gateway/src/main.rs:932–937`. The binary accepted `[fe80::1%2]:3000` first and `[fe80::1%3]:3000` second. Rust retains the interface index. On this OTP, `:inet.parse_address` discarded both indices. The predicate returned true for scope 3 and Runtime recorded a stop with a synthetic scope-3 live guest. This needs a guest address outside today's allocator and recovery path (`lib/mjolnir/network.ex:56–63,125–137,207–220`). Reject scoped inputs or compare the scope before supporting such guests.
- **Tests miss important branches.** `test/mjolnir/gateway/cutover_test.exs:1080–1115,1118–1229,1231–1274`. The retry test reseeds A and starts another deploy. The publisher test manually renders twice and returns empty hosts with a constant digest for the fresh check. Neither exercises automatic recovery. The permission test passed against `63d6faa8` because directory permissions also prevented the final rename. It correctly failed against `0a844952` when the second check restored permissions and reload ran. Inject a rewrite failure independently of rename permissions and cover both passes. Add a real reconciler timer assertion, a checked-bytes assertion and first/same-VM cases.

## Other checks

The loader validates ASCII labels, lowercases accepted names, records TCP declarations before first-wins deduplication and indexes by full hostname (`native/mjolnir_gateway/src/config.rs:535–558,1275–1352,1396–1421`, `route.rs:139–149,174–190`). A wildcard route was skipped. Domain wildcard settings do not override a route. I checked nested apex spellings, case and terminal dots, both file orders including a relay drop-in, exact duplicates, changed ports, ordinary IPv6, IPv4-compatible and dotted/hex mapped forms. A same-name alias remains a fallback if TCP dial fails (`main.rs:1188–1211`). Confirmation proves the configured primary, with no reachability guarantee. The previous-address scan still covers every TCP declaration on any port.

Unrelated routes published during ordinary TCP conflicts. A new same-name Unix route during validation makes the real loader reject the entire candidate (`config.rs:1279–1283`). The prior file survived and the next render published the unrelated route. First deploy confirmed a matching route on both runtime paths. Linux first deploy stayed pending for missing IP, absent, wrong or conflicting routes. The generation read remains last under the lock (`lib/mjolnir/deploy/runtime.ex:607–615`).

## Verification

- Reviewed `git diff 63d6faa8..091033ba -- lib test`, D7, D8, the specification and the previous B1 and controller-fit review. Built this checkout with `cargo build --offline --locked -p mjolnir-gateway` from `native`. Used local dependencies and test helper binaries.
- Ran `mix test test/mjolnir/gateway test/mjolnir/deploy/{runtime_test,runtime_guest_test,registry_test}.exs --include gateway_binary --seed 631` before and after mutations. Both runs passed 219 tests.
- Independently changed all to any (failed `config_binary_test.exs:91` and `cutover_test.exs:1011`), cleared omissions (failed `:1118`), ignored the first rewrite error (failed `:1231`), bypassed the generation check and separately moved it before the state read (both failed `:982`). Removing the second rewrite or restoring unconditional first/same-VM success each passed all 53 tests in the two changed test files. Restored all mutations.
- Ran 13 temporary offline probes, four controls using the prior Runtime and Publisher, and the five new cutover tests against those prior modules. Four of the five failed as expected. Rechecked the rewrite test against the intermediate commit. Real gateway CLI and temporary TOML files, simulated reload, digest marker and VM operations. No live gateway, production inspection, CA or DNS calls. No commit.
