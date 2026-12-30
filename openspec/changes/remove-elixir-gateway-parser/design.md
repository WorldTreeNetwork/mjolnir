# Design

Revision 1. Line numbers refer to commit `96a5577a`. "The serving contract" is [`add-gateway-serving-query/design.md`](../add-gateway-serving-query/design.md); its decisions are cited as `SQ D7`, its twelve stop conditions as `SQ row 5`. "The store contract" is [`add-one-certificate-store/design.md`](../add-one-certificate-store/design.md). Each rule of this change is stated once, here. The proposal, the tasks and the spec delta cite it by number.

Six decisions are forks for the orchestrator or the owner. They are marked **FORK** where they are made and collected in the last section but one.

## D1. The line between writing and reading

The controller holds no reader of the gateway's configuration language. In `lib/` after this change:

- **Allowed.** Formatting a route file it writes (`Routes.render_toml/2`, `routes.ex:185–212`), and the backend text `ip:port` inside it. Comparing the bytes of a file it wrote with the bytes it would write (`publisher.ex:174–185`). Reading JSON that the gateway binary or the serving socket printed, field by field. Parsing an IP address that arrives in a typed field, or that the controller holds for a VM, with `:inet` (D4).
- **Not allowed.** Splitting a configuration file into tables or keys, its own generated file included. Reading an address, a port or a socket path out of a `backend` string, also one the controller wrote itself. Deciding the class of a hostname from apexes, routes and aliases.

Two readers of text stay because other nodes own them, and this change does not touch them: the publication id comment (`routes.ex:219–224`, `publisher.ex:177`; node `mjolnir-08hs.7`) and the `[[cert]]` editor of `gateway.toml` (`lib/mjolnir/gateway/certs.ex`; node `mjolnir-08hs.8`). The acceptance check (task TC8) names both as the only exceptions.

## D2. Which interface answers each caller

"Offline" is a run of the binary on the files on disk. "Socket" is the running gateway (`SQ D1`). The reason column is the whole argument: a decision about what is live asks the process; a decision about what a write would produce, or about a file the gateway has not loaded, cannot.

| | Caller | Question | Answered by | Why |
|---|---|---|---|---|
| a | `API.Certs.resolve/2`, site alias branch (`api/certs.ex:122`, `350–363`) through `Classify.for_host/1` | class of one hostname | offline `config classify HOST` | The old issue path. The store contract freezes it (one permitted edit, FACT 12 on `mjolnir-08hs`) and node `.8` removes it. It asks today's question with today's command. |
| b | `API.CertStore` (`api/cert_store.ex:82`, `383`) through `Config.classify_declared/1` | class, `http01`, declared issuer of one name | offline `config classify --json HOST` | Fixed by the store contract (D8 there: "one question to the offline loader"). The issuer policy depends on the base file and the requests file, which a request is about to change. Unchanged. |
| c | `Admission.for_deploy/3`, `screen_name/2` (`gateway/admission.ex:42`, `60`, `87`), called from `api/router.ex:2888` and `deploy/runtime.ex:492`; `API.Domains` (`api/domains.ex:199–203`, `301–302`) | the apex list, and the route names other files declare | offline `config check --json` | Admission before a registry write. The next publication checks the same files. Reads `apexes`, and `fqdn`, `kind`, `source` of each host: no backend. Unchanged. |
| d | `Publisher`, step 1 (`publisher.ex:440`) | apexes and reserved names for building the routes | offline `config check --json` | As c. Unchanged. |
| e | `Publisher.settle/4` (`publisher.ex:470–493`) | does the candidate file list each of our routes, from our file, at its endpoint, and which names does another file contest | offline `config check --json --replace` | The candidate is not loaded. The running gateway cannot judge a file it has not read (`SQ D12`). Needs endpoints: D3. |
| f | `Publisher`, names left out (`publisher.ex:500–517`) | which wanted names the body does not serve at our endpoint alone | the body of the publication's fresh check | It is the body `SQ D6` step 8 judges, on both paths. Needs endpoints: D3. |
| g | `Deploy.Runtime`, `SQ` rows 5 and 9 (`runtime.ex:594`, `742–753`, `778–797`), and `conflict/6` (`718`) | is the domain routed to the new VM only, and does any route point to the previous VM | the same body | **FORK 1**, D5. |
| h | `Publisher.try_unchanged/6` (`publisher.ex:146–171`), the veto (`runtime.ex` `serving_veto?`) | what is live now | socket | `SQ D9`, `SQ D10`. Unchanged. |
| i | `Gateway.Certs` (`certs.ex:468–469`, `613`) through `Config.validate_document/2` | is this candidate base file loadable | offline `config check` | Owned by node `.8`. Unchanged. |

No caller in `lib/` asks for the live class of a hostname. The socket's `host` member (`SQ D1`) keeps its one reader, the operator command `mjolnir-gateway serving HOST`. This change adds no use of the socket and no operation to it.

`Classify.classify/3`, which classifies documents passed as strings, has no caller in `lib/` (the only reference to the module is `api/certs.ex:122`, which uses `for_host/1`). It is deleted with its scratch directory (D8).

## D3. The wire: one addition to `config check --json`

**FORK 5 (grows a wire contract).** Each entry of `hosts` gains the endpoint as the loader parsed it, in the representation of `SQ D1`, word for word:

- a route to a TCP backend: `"tcp": {"ip": "<canonical address>", "port": <0..65535>}`, with `"scope": <1..2^32-1>` only when an IPv6 scope id is not zero;
- a route to a unix socket: `"unix": "<path starting with />"`;
- an alias: neither.

The four existing fields (`fqdn`, `kind`, `source`, `backend` as written) stay. `version` stays `1`: the store contract added `http01` and `certificates` to version 1 in the same way (`src/config.rs:1907–1917`), and the deployed decoder requires `"version" => 1` (`config.ex:432`), so a new number would make the gateway undeployable before the controller. The loader already keeps the value: `CheckedHost.endpoint` (`src/config.rs:442–450`) is dropped only when `CheckHost` is printed (`1937–1943`, `1967–1976`). The Rust test that pins the four fields (`check_json_host_is_the_four_fields_from_0b0029e3`, `config.rs:2009`) is replaced on purpose. The digest covers file bytes and does not change.

Nothing else on any wire changes: not `config classify`, not the socket, not the answer.

Both orders of a rollback:

- *New gateway, earlier controller* (the first production step, and a controller rolled back alone). The earlier decoder matches the keys it needs and ignores others (`config.ex:430–443`, `278–288`). It keeps using its own parser. Nothing differs.
- *Earlier gateway, new controller* (a gateway rolled back alone). The body's hosts carry no endpoint. The controller applies the untyped rule of D4. **FORK 2.**

*Alternative for FORK 5: a flag `--endpoints`, or a new subcommand.* It keeps the default output byte-equal to today's. Rejected as the recommendation because the output would then have two shapes to test, and the earlier controller is indifferent to the added keys.

## D4. One row type, three questions, and the two "may be anywhere" rules

One module (recommended name `Mjolnir.Gateway.Hosts`) holds the type of a declaration and the questions asked of a list of them. `Serving` builds rows from an answer, the check decoder builds rows from a check body, and both ask the same functions. The questions are those of `SQ D7`, moved, not rewritten: *served alone*, *points to*, *generated equals*; plus the per-name listing the publisher needs for D2 e and f (declarations of a name with their source).

A row's endpoint is one of:

- `{:tcp, address, port, scope_or_none}`, `address` being the tuple `:inet.parse_strict_address/1` gives for the typed `ip`, with an IPv4-mapped IPv6 address folded to its IPv4 tuple;
- `:unix`; `:alias`;
- `{:untyped, backend_text}`, for a host entry of a check body that has no typed field.

Addresses are compared as tuples, never as text. There is no canonical text form in the controller. (The two libraries print some IPv6 addresses differently, for example `::1.2.3.4`; a comparison of tuples cannot meet that.) An `ip` that does not parse strictly, or that contains `%`, makes the whole body or answer unusable, as in `SQ D7`.

A route the controller writes is built from an address and a port and keeps them (`%Route{}` gains the pair; today it holds only text, `routes.ex:60`). Its text is made from them at render. So the controller never reads its own backend text back (`publisher.ex:189–199` does today).

**The untyped rule.** An untyped row equals a controller route when, and only when, its `backend` text is byte-equal to the text the controller writes for that route. It equals nothing else. No address or port is read from it.

**May be anywhere.** *Points to* an address is true of a route row that is untyped, or has a `scope`, or has port 0, whatever its address. A unix route and an alias never point to an address. The port 0 clause is **FORK 4**, D5.

A check body is usable only when every host entry is complete (the four fields, as today, `config.ex:278–288`) and its routes are either all typed or all untyped. A route with both `tcp` and `unix`, an alias with either, a `tcp` out of range, or a mixture of typed and untyped routes is `:gateway_config_unreadable`. This is item 4 of bead `mjolnir-5lbe` for `hosts`; the rest of that item stays on the bead.

## D5. The stop conditions keep their input and change their reader

**FORK 1.** DECISION 16 on `mjolnir-08hs` gives this node "moving the deploy's stop conditions from the `config check` body and `Gateway.Config.parse_backend` onto the gateway's typed socket answer". This design takes the second half and not the first.

*Recommended, and what the rest of this document assumes.* `SQ` rows 3, 5, 9 and 12 keep judging the body of the publication's fresh `config check`, tied to the loaded table by digest (`SQ D6` step 7, `SQ D10` condition 7). What changes is how one backend in that body is read: from the endpoint the gateway's loader parsed (D3, D4), not by `Config.parse_backend/1`. The order of the conditions, the lock, the registry reads, the veto and the fallback are not touched. The inference path gets the same reader, so this change does not depend on node `.7`.

*Alternative.* Drop the fresh check on the socket path and judge the socket's answer. The serving contract's fourth review found the sequence that this loses: files on disk that route a name to the previous VM and that the gateway has not loaded are seen by a check of the disk and not by the live table (`SQ D10`, "Why the order matters"). Taking the alternative reopens that review, and the conditions would need the previous VM's address inside the publisher, which runs for several deploys at once. If it is wanted, it belongs with node `.9`, which rebuilds the stop.

**What may differ in a decision.** The deployed reader turns three spellings into "unreadable", and an unreadable TCP backend counts as pointing to the previous VM, so every stop on the host is kept (`config.ex:360–383`, `runtime.ex:778–797`; `SQ D9`, "What it cannot do").

| Backend in the body | Deployed reader | Here |
|---|---|---|
| port 0 | unreadable: keeps every stop | **FORK 4.** *Recommended:* the same, by the port 0 clause of D4. The scenario "A route to port 0 keeps the previous VM, as before" of the serving spec stays true. *Alternative:* compare its address like any other; a route to another address on port 0 then no longer keeps. |
| an IPv6 scope id that is not zero | unreadable: keeps every stop | the same, by the `scope` clause of D4 |
| an IPv6 scope id written as zero (`[fe80::1%0]:80`) | unreadable: keeps every stop | **differs.** The gateway reports no scope for it (`SQ D1`), so it is compared as the plain address it is. This is the one decision this change relaxes. It cannot be kept without reading backend text. |
| anything else the loader accepts | read | read, to the same address and port |

`SQ` row 5 is unaffected by all three: none of them can equal an IPv4 VM address with the app's port.

The claim "anything else reads the same" is not argued here. It is tested: before the parser is deleted, both readers run over one corpus and every difference outside this table fails the build (D9 step 2, task TC2).

## D6. When there is no answer

Never a default class, and never "local". What each caller does today when the binary gives no answer is already fail-closed; this change keeps it and adds two rows.

| Caller (D2) | No binary, a timeout, a non-zero exit, an unusable body | Binary too old |
|---|---|---|
| a | `{:error, :gateway_config_unreadable}`, which the API answers `503 gateway_config_unreadable` (`router.ex:2301–2302`). As today. | a binary without `config classify` exits non-zero: the first column |
| b | as today: `503` (`cert_store.ex:102–119`) | `:unsupported` when `--json` is refused, `503 certificate_requests_unsupported`. As today. |
| c | `503 gateway_config_unreadable`, nothing written (`router.ex:1748–1749`, `2918–2919`). As today. | not affected: admission reads no endpoint |
| d, e | the publication is refused before anything is written, and the reconciler retries (`gateway-certs`, "The gateway validates configuration for the controller"). As today. | D4, the untyped rule: our routes are recognised by their text, every other declaration of a wanted name is a rival |
| f | the publication is unconfirmed. As today. | as e |
| g | the previous VM is kept. As today. | **FORK 2.** *Recommended:* row 5 by the untyped rule; row 9 by "may be anywhere", so **every displaced VM is kept** while the earlier binary is installed. Routes are still published and deploys go live. The publication logs the word `untyped` and the path of the binary once per pass. *Alternative:* treat an untyped body as unusable. Simpler by one row type, but then no route is published at all while an earlier binary is installed, and a gateway cannot be rolled back alone. |
| h | `SQ D11`. Unchanged. | `SQ D11`. Unchanged. |

A kept VM is not stopped later (bead `mjolnir-migo`); the rollout says how long the untyped state may last.

## D7. The mode without a gateway

`:gateway_routes_enabled` is `false` by default (`config/config.exs:121`), `true` in production (`config/prod.exs:9`). Who runs with it off: `mix test`, a developer's controller on a Mac, and `scripts/acceptance/unikernel.exs:35`. In that mode today the reconciler is not started (`application.ex:279–285`), `Config.check/1` returns the configured apex list with no hosts (`config.ex:564–581`), `classify_declared/2` answers `:unsupported` (`config.ex:174–176`), and `Classify.for_host/1` runs the Elixir parser (`classify.ex:85–86`). That last one is the only production use of the parser, and it is a use in which no gateway reads the file being parsed.

**FORK 3.** *Recommended: keep the mode, with no classification.* With routes disabled, `Classify.for_host/1` returns `{:error, :gateway_config_unreadable}` (caller a of D6). Nothing else in the mode changes: apexes stay the configured list, no name is reserved, no route is published. What is lost: on a controller without a gateway, `POST /api/certs/issue` for a site alias answers `503` where it used to go on to the issuer. The issuer is the gateway binary (`api/certs.ex:427`), so the call could not have issued there. Tests that need a class set it through the existing seams (`Process.put(:mjolnir_gateway_classify, …)`, `ops.classify`), or run the real binary (D10).

*Alternative A: move the parser to `test/support`.* The suite keeps a second parser that production does not have, and tests go on passing against behaviour no gateway has (the nested apex and the unix route of the proposal's facts).
*Alternative B: remove the mode.* Every controller needs a built gateway binary. It deletes `configured_snapshot` and the `:gateway_apexes` list, and it changes how the suite, development and the unikernel acceptance run. That is larger than this node and is not proposed.

## D8. What is deleted, and what remains

| File | Deleted | Lines |
|---|---|---|
| `lib/mjolnir/gateway/classify.ex` (512) | `classify/3` (`49–72`); `with_documents/3`, `scratch_parents/0`, `in_directory/4`, `write_dropins/2` (`90–148`); `parse/3`, `do_classify/3`, `toml_path/0`, `dropin_dir/1`, `read_dropins/1` (`150–208`); `disposition/4` to `parse_basic_string/2`, the whole TOML reader (`210–511`); the file reading in `for_host/1` and the `legacy` argument of `delegate/2` | about 450 |
| `lib/mjolnir/gateway/config.ex` (637) | `parse_backend/1` (`223–244`), `normalize_addr/1` (`246–255`), `parse_tcp/1`, `split_host_port/1`, `format_addr/1` (`360–394`), `backend_ip/1` (`396–402`, no caller) | 72 |
| `lib/mjolnir/gateway/config.ex` | moved to the module of D4 and rewritten over rows: `serves_unambiguous?/4`, `route_index/1`, `conflicting_source/4`, `route_declarations/2`, `normal_fqdn/1` (`290–358`) | 69 moved |
| `lib/mjolnir/deploy/runtime.ex` | `points_at_previous?/2` (`778–797`), `normalize_ip/1` (`799–800`); `serves_new_only?/5` (`742–753`) becomes two questions of D4 | about 25 |
| `lib/mjolnir/gateway/serving.ex` (795) | nothing deleted: `endpoint/2`, `address/1`, `winners/1`, `answer/2`, `served_alone?/2`, `points_to?/2` (`703–795`) move to the module of D4; `address/1` stops calling `Config.normalize_addr/1` (`734`) | about 90 moved |
| `lib/mjolnir/gateway/routes.ex` (681) | `warn_on_removed_routes/2`, `route_key/1`, `existing_route_keys/1`, `capture_toml_value/2` (`322–371`) and their call in `legacy_render/1` | about 50 |
| `lib/mjolnir/gateway/publisher.ex` | `expected_endpoints/1` (`189–199`); `listed/3`, `unserved/2`, `rivals/2` (`489–517`) rewritten over rows | about 40 rewritten |

The last `routes.ex` row reads the generated file back with a regular expression to warn about a route that a render removes. It runs only in `legacy_render/1`, which is reached only with routes disabled and no `:check` seam (`routes.ex:273–280`), so not in production, where `Publisher` renders. `legacy_render/1` itself stays: the route tests use it.

What remains in Elixir:

- `Mjolnir.Gateway.Classify`: `for_host/1` and the test seam, about 40 lines. `api/certs.ex` is not edited. The module goes when node `.8` removes its caller.
- `Mjolnir.Gateway.Config`: the runner of the binary and the decoders of its JSON (`check/1`, `apex_suffixes/1`, `reserved_hosts/1`, `reserved_set/2`, `admission_snapshot/1`, `classify_host/2`, `classify_declared/2`, `validate_document/2`, `exec_group/2`, `host_complete?/1`, `hosts_of/1`, `host_field/2`), the paths, and the configured snapshot of D7. The three functions `api/domains.ex:199–203` compares by capture keep their names and arities.
- The module of D4.

## D9. Order

Commits, each leaving `mix compile --warnings-as-errors` and the suite green:

1. Gateway: the endpoint in `config check --json` (D3). Deployable alone.
2. Controller: the module of D4 and the typed check decoder, beside the present code and used by nothing. With it the differential test (TC2), which is the only new caller of `parse_backend/1`.
3. `%Route{}` keeps its address and port; `Publisher` asks rows (D2 e, f).
4. `Deploy.Runtime` asks rows (D2 g, D5). `Serving` uses the moved questions.
5. Deletions of D8, `Classify` reduced (D7), the differential test deleted with the parser, its recorded outcomes kept as a table test (TC3). Tests that leaned on the Elixir parser move to a seam.
6. The test helper of D10.

Production: gateway first (`deploy.sh --gateway`), then a controller release that contains steps 2 to 6 (`--app-only` with the call page variables). Rollbacks are in `tasks.md`, one per step. No setting is added: the controller's way back is the saved release, and the gateway's way back is covered by FORK 2.

## D10. Tests and the real binary

`test/support/gateway_binary.ex` runs the debug binary that `cargo build` left in `CARGO_TARGET_DIR` or `native/target` (`17–26`); it does not build it. Tests tagged `:gateway_binary` are excluded always (`test/test_helper.exs:28`), so on a machine that has the binary they are skipped unless someone passes `--include`.

- Every test whose subject is what the gateway says (a class, an endpoint, an apex list) runs against the real binary and is tagged `:gateway_binary`. Tests of what the controller does with an answer use the seams (`:check`, `:serving`, `:mjolnir_gateway_classify`) with bodies built by one helper that emits typed hosts.
- **FORK 6 (small).** *Recommended:* the test helper includes `:gateway_binary` by itself when the binary exists and is not older than the newest file under `native/mjolnir_gateway/src`, and prints one line saying which it did and why. With `MJOLNIR_REQUIRE_GATEWAY_BINARY=1` a missing or older binary fails the run before any test. The Linux run before a deploy and CI set it. *Alternative:* leave the tag opt-in and set `--include gateway_binary` in the documented commands only.
- On a machine without the binary: the tagged tests are excluded with that one line, and everything else passes, because nothing else executes the gateway or parses its files.

`ConfigBinaryTest`'s `classify/3` test (`config_binary_test.exs:15–84`) is deleted with `classify/3`. Its failure on Linux (bead `mjolnir-08hs.16`) is in the proposal's facts.

## D11. Boundaries with the sibling nodes

- **`mjolnir-08hs.7` remove-gateway-route-inference** owns the marker, the publication id comment and its two readers (D1), the digest comparison, `Publisher.confirm/await`, and the setting. This change edits none of them. It gives both paths the same reader (D5), so the two nodes can land in either order; whichever lands second rebases over a few lines of `publisher.ex`.
- **`mjolnir-08hs.9` serialised-vm-stop** owns where and when the stop is decided, the VM lock, `Registry.set_domain` and the domain API. This change alters only what a condition calls to read a backend, inside private functions of `deploy/runtime.ex`. If `.9` lands first, the same questions of D4 are called from wherever its step lives.
- **`mjolnir-08hs.8` certificate-handover** owns `lib/mjolnir/gateway/certs.ex`, `base_file.ex`, the old issue path in `api/certs.ex` and with it the last caller of `Classify.for_host/1`. This change edits none of those three files and leaves `validate_document/2` as it is.

Of the four files the store contract froze, this change touches none: `lib/mjolnir/api/domains.ex` (it only calls three `Config` functions that keep their names, D8), `lib/mjolnir/vm.ex`, `lib/mjolnir/deploy/vm_lock.ex`, `lib/mjolnir/deploy/registry.ex`.

## Non-goals

- Removing the fresh `config check` after a reload, the digest tie, or the await loop (FORK 1, alternative).
- Any change to the serving socket, its answer, its client's budgets or the setting `MJOLNIR_GATEWAY_SERVING_QUERY`.
- The publication id, the marker, the `[[cert]]` editor (D1, D11).
- Removing the mode without a gateway (FORK 3, alternative B), or `legacy_render/1`.
- The other items of `mjolnir-5lbe` (the address of a reattached VM, the address list of `api/domains.ex`, validating `guest_ip`, the other fields of a check body), and `mjolnir-zbz1`, `mjolnir-migo`, `mjolnir-k9rm`: none is about classification or parsing.
- Making the whole controller suite green on Linux (`mjolnir-08hs.16`). This change removes one of its failing tests and explains it; the others are not gateway parsing.

## Forks

| | Decision | Options | Recommended |
|---|---|---|---|
| 1 | What the stop conditions judge (D5) | (a) the fresh check's body, read through typed endpoints; (b) the socket's answer in place of the fresh check, as DECISION 16 is worded | (a) |
| 2 | An earlier gateway binary under the new controller (D6) | (a) the untyped rule: publish, keep every displaced VM; (b) unusable: publish nothing, and roll the two back as a pair, controller first | (a) |
| 3 | The mode without a gateway (D7) | keep with no classification; keep with the parser in `test/support`; remove the mode | keep with no classification |
| 4 | A route to port 0 (D5) | (a) keeps every stop, as deployed; (b) compared by address | (a). Either way a scope id written as zero stops keeping; the owner should know that one relaxation. |
| 5 | The wire (D3) | (a) `tcp`/`unix` on every host of `config check --json`, version 1; (b) behind a flag or a new subcommand | (a) |
| 6 | The real binary in `mix test` (D10) | (a) included when present and fresh, required by an environment variable; (b) opt-in as today | (a) |

## Unverified

- That the loader accepts a backend with port 0, and one with scope id zero, and reports the second without `scope`: taken from `SQ D1`, `SQ D7` and `SQ` "Unverified hypotheses", not run for this contract. TC2 runs it.
- The cause of the `ConfigBinaryTest` failure on Linux is read from the test, not reproduced (proposal, fact 9).
- Which controller release is live when this is rolled out. The rollout records it.
- No consumer of `config check --json` outside this repository is known; `scripts/` has none and the runbook reads `digest` and names with `jq`.
