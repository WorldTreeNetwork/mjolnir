# remove-elixir-gateway-parser

> **ACTIVE BUILD, FOLDED 2026-12-31** into living specs [`gateway-certs`](../../../specs/gateway-certs/spec.md) and [`gateway-serving-query`](../../../specs/gateway-serving-query/spec.md); archived here.
>
> Fold reconciliation. The text below is the original proposal. Live on production since 2026-12-31: the gateway from `4d4d4068` at 01:25 UTC, the controller at 14:42 UTC inside `a39be848`. `GET /api/certs` was not checked after the deploy. `add-one-certificate-store`, named below as folded first, is still open; no requirement here rests on its delta.

Contract only. Node `mjolnir-08hs.4` (retire-elixir-gateway-parser) of the campaign `mjolnir-08hs` (restructure-gateway-boundaries). Second text (second text, 2026-12-30): the six forks are decided ([`steer.md`](steer.md)), and advise round 1 sent the first text back with five points, answered in [`design.md`](design.md), last section. Third text (third text, 2026-12-30): advise round 2 sent the second text back with six points; steer points 9 to 11 govern the answers, which are in `design.md`, last section. The build does not start before a review has accepted the contract.

**Rigor:** architecture (deploy cutover, public TLS endpoint)
**Capabilities:** `gateway-certs`, `gateway-serving-query`
**Depends on:** `add-gateway-serving-query` (node `.1`, live since 2026-12-29) and `add-one-certificate-store` (node `.2`, live since 2026-12-30), both to be folded first.
**Independent of:** `mjolnir-08hs.7`, `.8`, `.9` (design D11).

## Why

The gateway's configuration has two readers: the Rust loader, and a copy in Elixir. The first-principles review of 2026-12-29 found that they had disagreed on a nested apex and on IPv6 scopes, and that each disagreement had been a review finding. `add-gateway-serving-query` made the gateway say what it serves, but left the controller reading backend text with its own parser wherever a `config check` body is judged, which includes the conditions on which a deploy stops the VM it replaced (DECISION 16 on `mjolnir-08hs`). The copy should go, and the gateway should give every value the controller compares.

## What

1. `mjolnir-gateway config check --json` prints, for each route, the endpoint as its loader parsed it, in the representation the serving socket already uses (design D3). This is the only change on any wire.
2. The controller compares parsed endpoints, from a check body or from the socket's answer, with one set of questions (D4). It no longer parses an address, a port or a socket path out of text, its own included; where the line is, is D1.
3. The conditions for a stop keep their input, the body of the publication's fresh check, and their order. Only the reader of a backend changes (D5; steer point 1).
4. The Elixir TOML reader in `Classify`, `parse_backend` and `normalize_addr` in `Gateway.Config`, the document classifier with its scratch directory, and a read-back of the generated route file are deleted: about 600 lines of `lib/` (D8).
5. A controller without a gateway gives no class for a hostname, where it used to run the copy (D7).

## What does not change

The serving socket, its answer, the checks and budgets of its client, and the setting `MJOLNIR_GATEWAY_SERVING_QUERY`; of what the client's questions decide, one case changes (design D4) (third text, 2026-12-30). How routes are written. The order, the lock and the registry reads of a stop. `config classify`, admission of a domain, and the certificate store's question to the offline loader. The files `lib/mjolnir/api/domains.ex`, `lib/mjolnir/vm.ex`, `lib/mjolnir/deploy/vm_lock.ex`, `lib/mjolnir/deploy/registry.ex`, `lib/mjolnir/api/certs.ex`, `lib/mjolnir/gateway/certs.ex` and `base_file.ex` are not edited.

## Facts observed (commit `96a5577a`)

1. **The Elixir parser already runs only where there is no gateway.** `Classify.for_host/1` and `classify/3` ask the binary when `:gateway_routes_enabled` is true and fall to the Elixir reader otherwise (`lib/mjolnir/gateway/classify.ex:61–71`, `77–88`). Production sets it true (`config/prod.exs:9`). So in production the copy is dead code for classification, and it is live in `mix test` and on a developer's controller.
2. **`Classify` has one caller in `lib/`:** `api/certs.ex:122`, the site alias branch of the old issue path, with `for_host/1`. `classify/3`, the scratch directory it writes documents to (`classify.ex:90–148`) and the two leftovers of `mjolnir-5lbe` about that directory have no production caller.
3. **The copy still disagrees with the gateway**, in the mode where it runs. It looks for a route under the longest matching apex only (`classify.ex:210–233`, `250–252`), so a route `shop.team` under `example.com` beside a nested apex `team.example.com` is not `local`; the gateway says `local` (`test/mjolnir/gateway/config_binary_test.exs:57–58`). It accepts a route only when the backend looks like `host:port` (`classify.ex:387–400`), so a route to a unix socket, which is how production serves the call page, is not a route to it.
4. **The live use of the second parser is the backend reader** (second text, 2026-12-30). `Config.parse_backend/1` and `normalize_addr/1` (`lib/mjolnir/gateway/config.ex:223–255`, `360–394`) are reached from: `Publisher`, which builds backend text for every wanted name (`publisher.ex:448–452`), parses its own routes (`189–199`), and parses both sides to see that its routes are listed from its file, to find rivals at settlement and to find the names left out (`469–517`); `Config.serves_unambiguous?/4`, `route_index/1` and `conflicting_source/4`, which parse the text of a check body for route equality, for the index by name and for the conflict line (`config.ex:295–344`); and the stop conditions (`deploy/runtime.ex:594–596`, `715–719`, `742–753`, `781–797`). `Serving` formats an address the gateway already parsed (`serving.ex:730–735`) and splits no backend. `backend_ip/1` (`config.ex:396–402`) has no caller. Design D8 has the full list with what becomes of each.
5. **The controller parses text it wrote itself**, and compares by parsing where equality would do. A `%Route{}` holds only `backend` text (`routes.ex:60`); `expected_endpoints/1` reads the address and port back out of it, and `listed/3` and `rivals/2` parse the controller's side as well as the gateway's.
6. **The gateway already has the parsed endpoint and drops it when printing.** `CheckedHost.endpoint` (`native/mjolnir_gateway/src/config.rs:442–450`) is filled by the loader and used for the socket's answer; `CheckHost`, the printed form, has four fields (`config.rs:1937–1943`, `1967–1976`), and a test pins that (`config.rs:2009`).
7. **What the gateway offers today.** Offline: `config check --json` (`version`, `digest`, `apexes`, `names`, `hosts`, `http01`, `certificates`; `config.rs:1907–1917`), `config classify HOST` (one word) and `config classify --json HOST` (`class`, `http01`, `declared`; `main.rs:2173–2203`, `2268–2298`). Live: the socket's `serving` operation, with typed endpoints and, for a named host, its class; and `certificates`. Every classification a caller needs is answered offline already (design D2). The one thing missing is the endpoint in the offline check.
8. **Admission needs no endpoint.** `Admission` and `API.Domains` read the apex list and the `fqdn`, `kind` and `source` of each host (`config.ex:98–108`, `258–275`).
9. **Bead `mjolnir-08hs.16`, the `ConfigBinaryTest` line.** The test "classify/3 gives the gateway's answer for its documents" fails on Linux with `{:ok, :local}` where it expects an error. Three assertions of it expect an error. Two cannot yield `:local` (`config_binary_test.exs:59`: a name with no route; `:83`: an empty list of scratch parents). The third makes a directory mode `0555` its only scratch parent and expects that nothing can be created in it (`:71–80`). The Linux runs were made as root, which ignores the mode. `mjolnir-5lbe` already notes that this test "depends on file permissions". So the failure says nothing about the two parsers: the binary classified correctly. Read from the code, not reproduced. The test goes with `classify/3`.
10. **Tests that lean on the copy.** `test/mjolnir/gateway/classify_test.exs:39–43`, `test/support/old_cert_path.ex` (which replays the old certificate path against the fixture recorded at `980bce60`) and four places in `test/mjolnir/api/router_test.exs` pin a `gateway.toml` and get their class from the Elixir reader.
11. **A text reader outside the two named modules.** `Routes.existing_route_keys/1` reads the generated file back with a regular expression (`routes.ex:344–371`), only on the render path that runs without a gateway.
12. **The mode without a gateway** is used by the test suite, by development, and by `scripts/acceptance/unikernel.exs:35`. Its answers today are in design D7.

## Impact

- Capabilities: `gateway-certs` gains three requirements. `gateway-serving-query`: one requirement modified ("with the same code" becomes "the same conditions"; it names the one spelling that is decided differently, and says what holds for a check without endpoints).
- Code: `native/mjolnir_gateway/src/config.rs` (the printed host); `lib/mjolnir/gateway/{classify,config,publisher,routes,serving}.ex`, a new module for rows and questions, `lib/mjolnir/deploy/runtime.ex` (private functions of the stop decision); `test/`, `test/test_helper.exs`, `test/support/`.
- Documents: `CLAUDE.md` and `docs/runbooks/application-releases.md` where they describe `config check --json`; no new ADR (ADR 0025 already says the gateway is asked).
- Beads: closes the `Classify` items of `mjolnir-5lbe` and the `ConfigBinaryTest` line of `mjolnir-08hs.16`.

## User journey & surfaces

No new UI because no command, endpoint or output line is added. Two existing surfaces differ:

- **Working**: `mjolnir-gateway config check --json` shows `tcp` or `unix` beside each route. A deploy's output is unchanged.
- **Failed**: with an earlier gateway binary installed under the new controller, a deploy that replaces the VM of an app with a routed domain (third text, 2026-12-30) ends with the existing line that the route is not confirmed and names the previous VM, and the controller log says `untyped`, under every value of the serving setting (design D6).
- **Off**: on a controller without a gateway, `POST /api/certs/issue` for a site alias on the old path answers the existing `503 gateway_config_unreadable` (design D7).

## Risks

- **A stop decided differently.** The reader of a backend changes under conditions that guard a running VM. Bounded by design D5: one stated relaxation (a scope id written as zero, which also reaches which names count as contested), and a differential test over both readers that fails on any other difference before the old reader is deleted. A late route to port 0 adds one keep at the veto (D4).
- **An earlier gateway binary.** After the controller of this change is live, rolling the gateway back alone leaves every VM displaced from an app with a routed domain running until the gateway is restored (third text, 2026-12-30), also under the setting `off`, where the earlier controller would stop it (D6). Kept VMs are not stopped later (`mjolnir-migo`).
- **Tests that pass without a gateway.** Once the copy is gone, a test of what the gateway says needs the binary. On a machine without it those tests do not run (design D10).
- **Two live contracts.** The serving and store contracts were reviewed with the present reader. This change must not alter the order or the inputs they fixed; design D5 and D11 say what is held still. The store's rule about restarting a controller binds this rollout too (D9).

## Out of scope

Design, section "Non-goals".
