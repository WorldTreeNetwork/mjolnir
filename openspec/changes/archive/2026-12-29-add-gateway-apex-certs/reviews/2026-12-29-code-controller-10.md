READER: codex gpt-6.3-astra high
VERDICT: send-back

# Controller review at 41ca6e80

All three review 9 reproductions are closed. Two regressions remain against production, 9088dcfd (6370800a^). I found no incorrect stop in the reproduced VM lifecycle cases. This review covers offline functional behavior under D7 and D8. It excludes native implementation review, live guest testing and vulnerability discovery.

## Must-fix 1. Two batches of slow VM probes prevent every publication

`lib/mjolnir/gateway/routes.ex:248–267,628–635`, `lib/mjolnir/vm.ex:692–718`, `lib/mjolnir/gateway/publisher.ex:50–52`, `lib/mjolnir/gateway/route_reconciler.ex:223–229,305–309`.

I registered one responsive service VM with a new healthy.example.com route and suspended 17 unrelated local VM GenServers. I used real VM.list/0, its default 5,000 ms probe timeout, the default 10,000 ms publication budget and a valid local config. Two consecutive HEAD renders returned `{:error, :deadline}` after 10,014 and 10,001 ms. Both left the original file intact. Neither reached the first check. The production renderer with the same processes and inputs wrote healthy.example.com at 10.233.95.218:3000 and invoked reload after 10,032 ms.

The address map adds no second list call. The regression comes from charging an unbounded list operation to the new fixed deadline. With concurrency 16, the seventeenth blocked probe requires a second timeout. On a busy host, concurrent long boots in handle_continue or blocked guest calls can occupy those slots even when none of those VMs has a domain. Repeated timeouts keep unrelated deploys pending for as long as the condition persists. The 30-second retry repeats the same work. Production waits for enumeration and then renders.

Keep the absolute deadline. Bound the total probe time independently of the number of unrelated VMs, for example by collecting only referenced IDs with a shared time allowance and reserving time for validation and reload. Preserve known routes when the snapshot is inconclusive. Add a test covering more than one batch with a healthy sibling. The existing deadline test at `test/mjolnir/gateway/cutover_test.exs:1623` only checks refusal after expiration.

## Must-fix 2. The in-memory classification API ignores its documents

`lib/mjolnir/gateway/classify.ex:49–75`, `lib/mjolnir/gateway/config.ex:135–149`, `test/mjolnir/gateway/classify_test.exs:20–26`.

D7 keeps the API and errors of Gateway.Classify. I enabled routes and put a parked example.com on disk. I passed a local app.example.com route to classify/3 as a drop-in and separately to classify/2 in the base document. Both calls returned `{:ok, :parked}` at HEAD. Production returned `{:ok, :local}` for both. Both versions correctly returned parked from for_host/1. Installing the supplied drop-in made the real CLI return local.

An operator evaluating a candidate from a release console before installing it gets the current disk answer even if the proposed route changes the classification. This affects the documented public functions. The in-tree certificate caller at `lib/mjolnir/api/certs.ex:96` uses for_host/1, so I saw no live issuance-path failure. The existing test injects a host-only function. Preserve the supplied documents for the binary-backed API, for example with a private temporary base and isolated drop-in directory. Test with differing disk and input documents.

## Can-follow

1. **A missing live address can still replace a working backend with an allocation.** `lib/mjolnir/gateway/routes.ex:266,628–654`, `lib/mjolnir/gateway/publisher.ex:64–72,114–119`, `lib/mjolnir/vm.ex:731–742,3424–3441,5139–5147`, `lib/mjolnir/reconcile.ex:396–405`. I persisted running intent for the reattached VM below and suspended its process for the list probe. Both production and HEAD wrote 10.224.22.140 instead of 10.251.207.127. HEAD confirmed once and went idle. A fresh render after responsiveness returned restored the actual address. The second VM stayed correct. Intent before registration and a nil network after failed TAP recovery also use the allocator. Successful live attachment itself logs without emitting a route event. Boot sweeps can help but end after 180 seconds. Consider retaining a last observed endpoint and requesting a fresh snapshot after recovery. Keep allocator support for genuine intent-only boots. This test used a successful intent read.

2. **The domain API still reports a different backend.** `lib/mjolnir/api/domains.ex:276–291,304–315`. With the same live guest, list_apps returned 10.224.22.140:3000 for the canonical row and nil for the UUID row. Both routes now publish 10.251.207.127:3000. The release already used literal membership and allocation for listing and allocated the raw ID in the set response. Share canonical lookup and observed-address resolution with the renderer. Keep the distinction between a live listing and running intent.

3. **Malformed address state needs explicit coverage.** `lib/mjolnir/gateway/routes.ex:632–635`, `lib/mjolnir/deploy/runtime.ex:578–607,661–675`, `lib/mjolnir/network.ex:125–141`. An injected empty binary bypassed fallback and caused the real replacement check to omit the declaration, so publication failed with `:route_not_in_check` and retried. A consistently incorrect but syntactically valid IP supplied to both reads was trusted by both. These were artificial states. I found no normal producer of an empty IP or independent evidence that the guest had another address in the latter case. Fresh boot uses the TAP allocation and recovery requires a single eligible address. Validate the snapshot address before emission and test invalid state with a healthy sibling. A syntactically valid stale address would require independent evidence to distinguish it.

4. **The version 1 reader accepts partial payloads.** `lib/mjolnir/gateway/config.ex:232–243,385–398`. With an injected runner, deleting names or a host source from real JSON still yielded success. The missing source made the generated route look reserved. An apex list containing null passed check/1 but failed admission_snapshot/1. I saw no such output from the real binary. Validate required fields once at decode time and retain tolerance for unknown keys.

## Review 9 replay

I compared the 59e7c933 Routes module with HEAD using the same controller harness and binary. Each run began with an installed Zine route verified by the CLI. A real reconciler ran with boot sweeps disabled and 80 ms retries. Its reload callback checked the installed files separately and wrote that digest as the local applied marker.

- **UUID closed.** A registered local process answered VM.get/1 by UUID 01234567-89ab-cdef-0123-456789abcdef. VM.list/0 returned 99dn6s7bZoVpjzYciVNgN. API.Adopt.adopt/4 stored the UUID in the real registry. At 59e7c933 a direct UUID extra and an app-name extra each lost the route and went idle. A registry domain kept retrying empty. HEAD kept 10.224.22.140:3000 in all three cases with one reload each.
- **Reattachment closed.** Reserving the first allocation for the host API yielded 10.251.207.127. I reset the reservation and supplied that /32 through Network.recover_tap/2 and VM.attach_control_state/2. For a direct extra, app-name extra and registry domain with canonical IDs, 59e7c933 confirmed 10.224.22.140:3000. HEAD kept 10.251.207.127:3000 and went idle after one reload each.
- **Malformed label closed.** With an explicit VM ID, a map label and a healthy stable.example.com sibling, a missing apex and port 70000 separately crashed 59e7c933 with String.Chars errors and zero reloads. HEAD published stable in both cases and retried the omitted name. Valid inputs kept both routes. Explicit false and nil ports now skip the extra, while absence still defaults to 3000.

## Publication, confirmation and stop

- I traced pre-response admission, the common commit on Linux and Bun, registry displacement and canonical counts, adoption locking, candidate validation and rewrites, rename, reload, fresh digest and ID checks, final time gate, listener coalescing and retries. The suite covers competing routes, late answers, reconciler restart, changed epochs and intervening references. A confirmed file can still yield a pending deploy. No retry owns a deferred stop.
- I exercised Runtime.start/4 with local registered processes, real registry writes, reconciler, CLI and VM.stop_if/2. Spawn, ticket and guest exec were fixtures. A matching recovered address stopped only the displaced process. Missing old or new address, a shared address and a new address changed after publication each kept the old process and returned pending. The latter two reads can disagree without a publisher retry because the file matched its snapshot. The runtime checks the new address again and never substitutes the allocator there. The old running PID supplies its own address under the lock and the count and epoch are checked last.
- The snapshot includes running and booting states. An injected booting state with the exact new endpoint passed the address guard. Runtime does not separately require new state running. Ordinary spawn waits for boot, and the Bun path waits for TCP readiness. I did not reproduce a premature cutover through normal startup. Linux, unikernel and Bun boots retain TAP data at `lib/mjolnir/vm.ex:3573,2923,3081`. Bun uses the same IP for readiness at line 3064. Unikernel resume is refused at line 1401. No guest-kind-specific second allocation appeared in the new resolver.

## Verification

Read the requested diff first, D7/D8, review 9, all five requested modules, and related call sites. Compared against 6370800a^ using release modules renamed only for side-by-side execution. Used a temporary git archive, local dependencies and the same-commit main checkout's debug gateway and test helpers. An initial helper build ran out of disk space. Reusing the local binaries resolved it.

Ran `mix test test/mjolnir/gateway test/mjolnir/deploy --include gateway_binary` before and after mutations, seeds 303459 and 1010. Both runs passed 475 tests with 2 excluded. Four independent mutations in the archive each failed the selected cutover test. Removing registry ID normalization failed line 2207, bypassing observed addresses failed 2231, accepting map labels failed 2253 with Protocol.UndefinedError, and restoring truthy port defaulting failed 2253 on false. Restored routes.ex and compared it byte for byte. Additional probes ran with `MIX_ENV=test mix run --no-start --no-compile`. No server, CA or DNS API calls. No commit.
