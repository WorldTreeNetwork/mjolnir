READER: codex gpt-6.3-astra high
VERDICT: send-back

# Controller review at 59e7c933

All three review 8 reproductions pass. Three D8 failures remain. Two leave a reachable VM unserved and the reconciler idle. The third blocks unrelated publications. I reproduced the underlying failures on fee7eff2 too. The invalid-port warning introduces a new crash path at HEAD.

## Must-fix

### 1. A supported UUID can erase a working extra with no retry

`lib/mjolnir/gateway/routes.ex:107–113,366–380,429–439,604–627`, `lib/mjolnir/gateway/publisher.ex:64–72,114–119`, `lib/mjolnir/gateway/route_reconciler.ex:223–229`, `lib/mjolnir/api/adopt.ex:53–60`, `lib/mjolnir/vm.ex:2760–2775`.

I registered a local test process as running VM `99dn6s7bZoVpjzYciVNgN`. Real `VM.get/1` found it by UUID `01234567-89ab-cdef-0123-456789abcdef` and `VM.list/0` returned its base58 ID. Real `API.Adopt.adopt/4` accepted that UUID and stored it verbatim. The app had no custom domain. The CLI initially listed Zine from apps.toml at the VM's address, `10.224.22.140:3000`.

I tried the UUID directly in the extra and separately used `app_name: "zine"` to resolve it through that row. Both runs returned an empty `reachable_specs`, installed a header-only file, reloaded once and went idle with no retry. The base58 control preserved the route. A registry custom domain with the UUID kept retrying but never emitted the route.

A host can reach this state by retaining a UUID in static configuration across ID migration or adopting by UUID while an extra follows the app. Both build and retry use literal membership. Resolve both forms to the same running VM before filtering or choosing the backend. Keep genuinely absent extras excluded.

### 2. A reattached VM's working address can be overwritten and the wrong address confirmed

`lib/mjolnir/gateway/routes.ex:451–458,604–609`, `lib/mjolnir/gateway/publisher.ex:105–125,167–173`, `lib/mjolnir/vm.ex:5125–5147`, `lib/mjolnir/network.ex:125–141,216–224`, `config/runtime.exs:130–132`.

This reproduces with canonical IDs throughout. I used the allocator with `10.224.22.140` reserved for the host API. It assigned the guest `10.251.207.127`. After restoring the default host API address, I passed that guest's existing /32 through `Network.recover_tap/2` and `VM.attach_control_state/2`. The running VM still reported `10.251.207.127`, and the original CLI inventory pointed there on port 3000.

For a registry domain, a direct extra and an app-name extra, the publisher replaced that endpoint with `10.224.22.140:3000`. Each run reloaded once and went idle. The rebuilt wanted list trusts the same new allocation as the renderer, so the checked file and marker agree while the actual VM is elsewhere.

This can happen when the controller reattaches to a surviving guest after a change to `MJOLNIR_HOST_API_IP` frees its first allocation. The live TAP survives the configuration change. Preserve the observed guest IP in the VM snapshot and use it for both rendering and retry accounting. A VM known only by running intent still needs a fallback. This finding concerns route publication. The deploy stop guards are unchanged.

### 3. Logging a malformed extra can abort every healthy publication

`lib/mjolnir/gateway/routes.ex:366–380,408–425,485–490`, `lib/mjolnir/gateway/publisher.ex:54–56`, `lib/mjolnir/gateway/route_reconciler.ex:296–300`.

I added `app_name: %{name: "zine"}` to a running extra with an explicit VM ID alongside a new, valid stable.example.com registry route. With its apex present and port 3000, both routes confirmed. With its apex absent, the warning at line 486 raised `Protocol.UndefinedError` for `String.Chars`. With the apex present and port 70000, the new warning at line 417 raised the same exception. Each retry failed before candidate creation. The old file stayed in place, there were zero reloads and stable never appeared.

A manually maintained extra can carry a malformed optional label unnoticed until a gateway edit removes its apex. The registry loader requires a binary app name. The static path accepts any truthy label when the VM ID is supplied. Normalize the label to a binary or fall back to the VM ID before logging. Cover the warning paths with a healthy sibling.

## Can-follow

**An explicit false port selects 3000.** `lib/mjolnir/gateway/routes.ex:366–374`. A static `port: false` went through the default and the CLI confirmed `10.0.0.2:3000`. A string port was skipped. This predates the diff and did not impede healthy siblings. Consider applying the default only when the port is absent and rejecting explicit non-integer values.

## Review 8 replays

I ran the parent and HEAD controller modules with the same offline gateway binary and temporary TOML trees. The real reconciler used 80 ms retries with boot sweeps disabled. A separate live-file CLI check at each simulated reload supplied the applied digest. No external event intervened.

| Case | fee7eff2 | 59e7c933 |
| --- | --- | --- |
| Zine apex missing only on initial read | One empty reload, idle | Empty first reload, Zine restored on reload two |
| Apex missing from reload through the retry's initial read | Stable alone twice, idle | Stable stayed up, Zine restored on reload three |
| Zine port 70000 plus healthy stable | Repeated `:route_not_in_check`, no reload | Stable published, Zine omitted |
| Two base declarations, one matching the intended address, generated route skipped | Rewrote and loaded zero hosts | `:route_not_in_check`, unchanged bytes, zero reloads |

## Source, validation and timing

- `lib/mjolnir/gateway/config.ex:110–117`, `lib/mjolnir/gateway/publisher.ex:135–162`. Both the default and explicit production path `/etc/mjolnir/gateway.d/apps.toml` give `gateway.d/apps.toml`. In a temporary mirror the real CLI printed exactly that for the live file, replacement of an existing file, first insertion via replacement and subsequent live installation. I changed port 3000 to 65535 so the two inputs were distinguishable. Both replacement inventories and digests equalled the installed result.
- `lib/mjolnir/gateway/publisher.ex:55–61,138–151`. I introduced a TCP conflict on the first replacement check. The rewritten candidate received a second real check. Installed bytes and digest matched that last check. I observed no unchecked publisher rename.
- `lib/mjolnir/gateway/publisher.ex:63–79`. I delayed the second address resolution during omission accounting after a successful fresh read. The 500 ms publication returned pending at 613 ms. I observed no late publisher confirmation.

## Verification

Read D7, D8, review 8, the requested lib/test diff and the four controller modules. Used a temporary archive and the local debug gateway from the same-commit main checkout. VM state, the TAP /32, reload and marker were local fixtures. The VM spelling tests used the real registry, adoption, VM lookup and enumeration with a registered test process. Fifty single-field registry and extra cases retained the healthy sibling. The combined warning cases above failed separately.

Five independent mutations each failed its targeted test in `test/mjolnir/gateway/cutover_test.exs`. Restricting retry intent to rendered routes failed line 2115, widening the port range failed 2164, ignoring source failed 2180, skipping rewrite validation failed 1988 and removing the last deadline gate failed 2217. Restored and compared the files byte for byte.

Ran `mix test test/mjolnir/gateway test/mjolnir/deploy --include gateway_binary` before and after mutation with seeds 729 and 929. Both runs passed 472 tests with 2 excluded. No server, CA or DNS API calls. No commit.
