# Design

Revision 4, the fourth text, a small amendment after advise round 3 ([`reviews/2026-12-30-advise-3.md`](reviews/2026-12-30-advise-3.md)) and steer points 12 and 13; its places are marked "(fourth text, 2026-12-30)". Revision 3, the third text, followed advise round 2 ([`reviews/2026-12-30-advise-2.md`](reviews/2026-12-30-advise-2.md)) and steer points 9 to 11, which govern D8 and D9; places amended for it are marked "(third text, 2026-12-30)". Revision 2 followed the orchestrator's decisions in [`steer.md`](steer.md) and advise round 1 ([`reviews/2026-12-30-advise-1.md`](reviews/2026-12-30-advise-1.md)). The six forks are decided as recommended; the alternatives stay in the text as what was not chosen. Places amended for round 1 are marked "(second text, 2026-12-30)", and the last two sections say where each review point is answered. Line numbers refer to commit `96a5577a`. "The serving contract" is [`add-gateway-serving-query/design.md`](../archive/2026-12-31-add-gateway-serving-query/design.md); its decisions are cited as `SQ D7`, its twelve stop conditions as `SQ row 5`. "The store contract" is [`add-one-certificate-store/design.md`](../add-one-certificate-store/design.md). Each rule of this change is stated once, here. The proposal, the tasks and the spec delta cite it by number.

Six decisions were forks. They are marked **FORK** where they are made and collected in the section "Forks", with the steer point that decided each.

## D1. The line between writing and reading

The controller holds no parser of the gateway's configuration language. **The line is parsing** (second text, 2026-12-30): deriving a part from text of that language, which means a table, a key, an address, a port, a socket path or a class. Treating such text as one opaque value is not parsing. In `lib/` after this change:

- **Allowed.** Formatting a route file it writes (`Routes.render_toml/2`, `routes.ex:185–212`), the literal table headers in it, and the backend text `ip:port` inside it. Comparing the bytes of a file it wrote with the bytes it would write (`publisher.ex:174–185`). Reading JSON that the gateway binary or the serving socket printed, field by field. Testing that a `backend`, a `source` or an `fqdn` of that JSON is present and is a string, and comparing one with another string for byte equality: a `backend` as written with the text the controller itself writes for a route (the untyped rule, D4), a `source` with the name of the generated file. Parsing an IP address that arrives in a typed field, or that the controller holds for a VM, with `:inet` (D4). Using the apex list of its own application configuration in the mode without a gateway (D7): that list is the controller's setting, not gateway configuration.
- **Not allowed.** Splitting a configuration file into tables or keys, its own generated file included. Taking an address, a port or a socket path out of a `backend` string, also one the controller wrote itself. Deciding the class of a hostname from apexes, routes and aliases.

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
| h | `Publisher.try_unchanged/6` (`publisher.ex:146–171`), the veto (`runtime.ex` `serving_veto?`) | what is live now | socket | `SQ D9`, `SQ D10`. Unchanged in when and how the gateway is asked. What the veto decides changes in the one case D4 names. (third text, 2026-12-30) |
| i | `Gateway.Certs` (`certs.ex:468–469`, `613`) through `Config.validate_document/2` | is this candidate base file loadable | offline `config check` | Owned by node `.8`. Unchanged. |

No caller in `lib/` asks for the live class of a hostname. The socket's `host` member (`SQ D1`) keeps its one reader, the operator command `mjolnir-gateway serving HOST`. This change adds no use of the socket and no operation to it.

`Classify.classify/3`, which classifies documents passed as strings, has no caller in `lib/` (the only reference to the module is `api/certs.ex:122`, which uses `for_host/1`). It is deleted with its scratch directory (D8).

## D3. The wire: one addition to `config check --json`

**FORK 5 (grows a wire contract; decided, steer point 5).** Each entry of `hosts` gains the endpoint as the loader parsed it, in the representation of `SQ D1`, word for word:

- a route to a TCP backend: `"tcp": {"ip": "<canonical address>", "port": <0..65535>}`, with `"scope": <1..2^32-1>` only when an IPv6 scope id is not zero;
- a route to a unix socket: `"unix": "<path starting with />"`;
- an alias: neither.

The four existing fields (`fqdn`, `kind`, `source`, `backend` as written) stay. `version` stays `1`: the store contract added `http01` and `certificates` to version 1 in the same way (`src/config.rs:1907–1917`), and the deployed decoder requires `"version" => 1` (`config.ex:432`), so a new number would make the gateway undeployable before the controller. The loader already keeps the value: `CheckedHost.endpoint` (`src/config.rs:442–450`) is dropped only when `CheckHost` is printed (`1937–1943`, `1967–1976`). The Rust test that pins the four fields (`check_json_host_is_the_four_fields_from_0b0029e3`, `config.rs:2009`) is replaced on purpose. The digest covers file bytes and does not change.

Nothing else on any wire changes: not `config classify`, not the socket, not the answer.

Both orders of a rollback:

- *New gateway, earlier controller* (the first production step, and a controller rolled back alone). The earlier decoder matches the keys it needs and ignores others (`config.ex:430–443`, `278–288`). It keeps using its own parser. Nothing differs.
- *Earlier gateway, new controller* (a gateway rolled back alone). The body's hosts carry no endpoint. The controller applies the untyped rule of D4. **FORK 2**, decided: steer point 2.

*Not chosen for FORK 5: a flag `--endpoints`, or a new subcommand.* It keeps the default output byte-equal to today's. Rejected as the recommendation because the output would then have two shapes to test, and the earlier controller is indifferent to the added keys.

## D4. One row type, three questions, and the two "may be anywhere" rules

One module (recommended name `Mjolnir.Gateway.Hosts`) holds the type of a declaration and the questions asked of a list of them. `Serving` builds rows from an answer, the check decoder builds rows from a check body, and both ask the same functions. The questions are those of `SQ D7`, moved: *served alone*, *points to*, *generated equals*, of which *points to* gains the port 0 clause below and nothing else is rewritten (third text, 2026-12-30); plus the per-name listing the publisher needs for D2 e and f (declarations of a name with their source).

A row's endpoint is one of:

- `{:tcp, address, port, scope_or_none}`, `address` being the tuple `:inet.parse_strict_address/1` gives for the typed `ip`, with an IPv4-mapped IPv6 address folded to its IPv4 tuple;
- `:unix`; `:alias`. A unix route is compared by its kind alone (third text, 2026-12-30): the path is validated (D3) and not kept, as today, where the deployed reader returns the path and no caller compares it (`config.ex:232–240`, `runtime.ex:792`). It equals no controller route and never points to an address. The loader refuses a second unix route of a name, a TCP route of such a name and an alias of it (`src/config.rs:1393–1396`, `1420–1424`, `1503–1507`), so no other declaration can coexist with a unix route. It **is** a rival of a wanted TCP target of that name (fourth text, 2026-12-30) (steer point 13): a hand-written unix route reserves the name, the generated route is dropped and the wanted spec stays (`routes.ex:110–119`, `442–447`), and the fresh check then holds the unix declaration alone, which the deployed `rivals/2` returns (`config.ex:315–324`, `publisher.ex:255–257`, `501–517`). So the name stays left out and the reconciler retries (`route_reconciler.ex:225–243`), as deployed;
- `{:untyped, backend_text}`, for a *route* of a check body that has neither `tcp` nor `unix` (second text, 2026-12-30). An alias is always `:alias`. An answer of the socket has no untyped rows: a route without an endpoint there makes the answer unusable, as today (`serving.ex:705–728`).

Addresses are compared as tuples, never as text. No text form of an address is compared anywhere in the controller. A VM's own address may travel between functions as text, as it does today, and is parsed where a question is asked (third text, 2026-12-30). (The two libraries print some IPv6 addresses differently, for example `::1.2.3.4`; a comparison of tuples cannot meet that.) An `ip` that does not parse strictly, or that contains `%`, makes the whole body or answer unusable, as in `SQ D7`.

A route the controller writes is built from an address and a port and keeps them (`%Route{}` gains the pair; today it holds only text, `routes.ex:60`). Its text is made from them at render. So the controller never reads its own backend text back (`publisher.ex:189–199` does today).

A question about a controller route is asked with a port from 1 to 65535 only (third text, 2026-12-30): the controller builds no other (`routes.ex:435–440`). This matters for port 0: the deployed check refuses a target with port 0 (`config.ex:371–378`), while equality of rows would match one (`serving.ex:774–782`), and so would equality of bytes. That limit is on rendered routes. A wanted spec can have an invalid port even when no route is built: `reachable_specs/3` does not look at the port (`routes.ex:110–119`), and a test gives 0 (`cutover_test.exs:2165–2178`). A wanted spec whose port is outside 1 to 65535 counts as unserved before any typed or byte comparison (fourth text, 2026-12-30) (steer point 13).

**The untyped rule.** An untyped row equals a controller route when, and only when, its `backend` text is byte-equal to the text the controller writes for that route. It equals nothing else. No address or port is read from it. So, of an untyped body (second text, 2026-12-30): a route of a wanted name with other bytes is a rival; a route with the same bytes from another file is no rival, and it does not stand in for the controller's own declaration, which must be listed from the generated file (`publisher.ex:489–496`).

**May be anywhere.** *Points to* an address is true of a route row that is untyped, or has a `scope`, or has port 0, whatever its address. A unix route and an alias never point to an address. The port 0 clause is **FORK 4**, D5. The question is shared, so the veto gets the port 0 clause too (second text, 2026-12-30): today it answers false for a route to another address on port 0 (`serving.ex:785–793`). When such a route appears only in a generation loaded between the confirmation and the veto, this change keeps a VM that the deployed controller stops. It is one more keep, and the only change in what the veto decides; its place in the order, its checks of the answer and its budgets are `SQ D9` and `SQ D7`, untouched.

A check body is usable only when every host entry is complete and its routes are either all typed or all untyped (second text, 2026-12-30). Complete is: `fqdn`, `kind`, `source` and `backend` are strings that are not empty, and `kind` is `route` or `alias`. The deployed decoder does not require `source` (`config.ex:278–288`); this one does, and the gateway always prints it. Unusable, `:gateway_config_unreadable`: a route with both `tcp` and `unix`; an alias with either; a `tcp` or `unix` key that is present with a value D3 does not allow, `null` included; a `unix` that does not start with `/`; a mixture of typed and untyped routes. The two decoders stay two at the boundary: the socket's reads ordered pairs and refuses a repeated key (`SQ D7`, `serving.ex:478–540`), the check's reads the map `Config.check/1` decoded. They share the validated row and the questions, and no check of the socket's is loosened. A check injected through the `:check` seam passes the same validation (`publisher.ex:596–619` validates its own way today). This is item 4 of bead `mjolnir-5lbe` for `hosts`; the rest of that item stays on the bead.

## D5. The stop conditions keep their input and change their reader

**FORK 1.** DECISION 16 on `mjolnir-08hs` gives this node "moving the deploy's stop conditions from the `config check` body and `Gateway.Config.parse_backend` onto the gateway's typed socket answer". This design takes the second half and not the first.

*Decided (steer point 1, which supersedes DECISION 16 in this part).* `SQ` rows 3, 5, 9 and 12 keep judging the body of the publication's fresh `config check`, tied to the loaded table by digest (`SQ D6` step 7, `SQ D10` condition 7). What changes is how one backend in that body is read: from the endpoint the gateway's loader parsed (D3, D4), not by `Config.parse_backend/1`. The order of the conditions, the lock, the registry reads and the fallback are not touched, nor where the veto stands and how it asks; what the veto decides changes in the one case D4 names (third text, 2026-12-30). The inference path gets the same reader, so this change does not depend on node `.7`.

*Not chosen.* Drop the fresh check on the socket path and judge the socket's answer. The serving contract's fourth review found the sequence that this loses: files on disk that route a name to the previous VM and that the gateway has not loaded are seen by a check of the disk and not by the live table (`SQ D10`, "Why the order matters"). Taking the alternative reopens that review, and the conditions would need the previous VM's address inside the publisher, which runs for several deploys at once. If it is wanted, it belongs with node `.9`, which rebuilds the stop.

**What may differ in a decision.** The deployed reader turns three spellings into "unreadable" (`config.ex:360–383`, `runtime.ex:778–797`; `SQ D9`, "What it cannot do"). All of this is about a body whose routes are typed. For an untyped body D6 applies, on every confirmation path.

The table is read from the top, and the first row that applies decides (second text, 2026-12-30). Each input has one row: `[fe80::1%0]:0` is row 1, `[::ffff:10.0.0.2%3]:3000` is row 2, `[::ffff:10.0.0.2%0]:3000` is row 3. "Unreadable" has three consequences in the deployed controller, not one: the declaration is a rival of a wanted name at settlement and when names left out are worked out (`publisher.ex:476–485`, `511–516`), it fails `SQ` row 5 for its own name (`config.ex:303–307`), and it keeps every stop under `SQ` row 9.

| | Backend in the body | Deployed reader | Here |
|---|---|---|---|
| 1 | port 0, with any address and any scope | unreadable | **the same in all three.** It equals no rendered route, whose port is never 0; a wanted spec with port 0 is unserved before any comparison (D4) (fourth text, 2026-12-30); and it may be anywhere (D4). **FORK 4**, decided: steer point 4. The scenario "A route to port 0 keeps the previous VM, as before" of the serving spec stays true. *Not chosen:* compare its address like any other. |
| 2 | otherwise, an IPv6 scope id that is not zero, also on an IPv4-mapped address | unreadable | **the same in all three.** The gateway reports the scope (`src/config.rs:472–481`, `2058–2074`), a row with a scope equals no controller route, and it may be anywhere (D4). |
| 3 | otherwise, a scope id written as zero, also on an IPv4-mapped address (`[fe80::1%0]:80`, `[::ffff:10.0.0.2%0]:3000`) | unreadable | **differs in all three.** The gateway reports no scope, so the row is the plain address it is. A second declaration of a wanted name at `[::ffff:10.0.0.2%0]:3000` is then the same endpoint as the controller's `10.0.0.2:3000`: no rival, the name is not left out, row 5 holds. Under row 9 it is compared by address. This is the one relaxation of this change (steer point 4). It cannot be kept without parsing backend text. |
| 4 | any other TCP route the loader accepts | read | read, to the same address and port (third text, 2026-12-30) |
| 5 | a unix route | read as a unix path, which matches no address and no VM | the kind `unix` (D4): the same in all three. No other declaration of its name can exist. It never points to a VM. It is a rival of a wanted TCP target of its name in the fresh check, as deployed (D4). (fourth text, 2026-12-30) |

The claim of row 4 is not argued here. It is measured once (third text, 2026-12-30): in D9 step 2, while the deployed predicates still exist, both readers judge the same declarations, one case at a time, and every difference outside row 3, in either direction, fails (task TC2; steer point 11). One scoped row in a shared body would make *points to* true for everything and hide every other result, which is why the cases are judged alone. What a probe may ask depends on the kind of backend, and TC2 says so per kind.

## D6. When there is no answer

Never a default class, and never "local". What each caller does today when the binary gives no answer is already fail-closed; this change keeps it, and adds the second column for callers d to g.

| Caller (D2) | No binary, a timeout, a non-zero exit, an unusable body | Binary too old |
|---|---|---|
| a | `{:error, :gateway_config_unreadable}`, which the API answers `503 gateway_config_unreadable` (`router.ex:2301–2302`). As today. A missing base file is not this case: the binary answers `reject` for it (`main.rs:2178–2199`), which is an answer. (second text, 2026-12-30) | a binary without `config classify` exits non-zero: the first column |
| b | as today: `503` (`cert_store.ex:102–119`) | `:unsupported` when `--json` is refused, `503 certificate_requests_unsupported`. As today. |
| c | (fifth text, 2026-12-30) A failed gateway check while setting a domain or during the router's initial deploy admission returns `503 gateway_config_unreadable` (`router.ex:1748–1749`, `2918–2919`). A failure at Runtime's admission recheck returns `{:error, :gateway_config_unreadable}` before the service VM is spawned (`deploy/runtime.ex:161–180`, `203–209`, `480–492`), and an open HTTP 200 deploy stream ends with `ok: false` at stage `run` (`router.ex:2943–2947`, `2973–2994`; `deploy/orchestrator.ex:147–155`, `175–178`). Neither failure writes the app registry. As today. | not affected: admission reads no endpoint |
| d, e | (third text, 2026-12-30) the publication is refused before the published file is replaced, and no reload is asked for. For e the candidate file has been written beside it by then (`publisher.ex:83–101`, `469–475`); it is not renamed. The reconciler retries (`gateway-certs`, "The gateway validates configuration for the controller"). As today. | D4, the untyped rule: our routes are recognised by their text, and a route of a wanted name with other bytes is a rival |
| f | (third text, 2026-12-30) a fresh check that gives no answer is a failed observation: it confirms nothing. It does not end the publication. An unchanged attempt that fails this way goes on to the write (`publisher.ex:158–170`), and a later round can bring a valid check (`388–396`, `417–425`, `570–593`). The publication is unconfirmed when no valid evidence arrives by its deadline. As today. | as e |
| g | the previous VM is kept. As today. | **FORK 2.** *Decided (steer point 2):* row 5 by the untyped rule; row 9 by "may be anywhere", so **every displaced VM of an app with a routed domain is kept** while the earlier binary is installed, **however the publication was confirmed: `socket`, `unchanged` or `inference`, and under every value of the setting** (second text, 2026-12-30). This is a deliberate difference from the earlier controller, which stops such a VM under `off` with the same binary; the serving requirement is modified to say so. Routes are still published and deploys go live. The publication logs the word `untyped` and the path of the binary once per pass. *Not chosen:* treat an untyped body as unusable. Simpler by one row type, but then no route is published at all while an earlier binary is installed, and a gateway cannot be rolled back alone. |
| h | `SQ D11`. Unchanged. | `SQ D11`. Unchanged. |
| i | the candidate base file is not put in place (`certs.ex:463–473`, `587–620`). As today. (second text, 2026-12-30) | not affected: no endpoint is read |

The untyped rule needs a binary that returns a valid version 1 check. One older than that has no answer at all, and the first column applies. A kept VM is not stopped later (bead `mjolnir-migo`); the rollout says how long the untyped state may last.

## D7. The mode without a gateway

`:gateway_routes_enabled` is `false` by default (`config/config.exs:121`), `true` in production (`config/prod.exs:9`). Who runs with it off: `mix test`, a developer's controller on a Mac, and `scripts/acceptance/unikernel.exs:35`. In that mode today the reconciler is not started (`application.ex:279–285`), `Config.check/1` returns the configured apex list with no hosts (`config.ex:564–581`), `classify_declared/2` answers `:unsupported` (`config.ex:174–176`), and `Classify.for_host/1` runs the Elixir parser (`classify.ex:85–86`). That last one is the only production use of the parser, and it is a use in which no gateway reads the file being parsed.

**FORK 3.** *Decided (steer point 3): keep the mode, with no classification.* With routes disabled, `Classify.for_host/1` returns `{:error, :gateway_config_unreadable}` (caller a of D6). Nothing else in the mode changes: apexes stay the configured list, no name is reserved, no route is published. What is lost: on a controller without a gateway, `POST /api/certs/issue` for a site alias on the old path answers `503` where it used to go on to the issuer (the store's path is chosen first, `router.ex:1872–1890`, and already answers `503` there). The issuer is the gateway binary (`api/certs.ex:427`), so the call could not have issued there. Tests that need a class set it through the existing seams (`Process.put(:mjolnir_gateway_classify, …)`, `ops.classify`), or run the real binary (D10).

*Not chosen, A: move the parser to `test/support`.* The suite keeps a second parser that production does not have, and tests go on passing against behaviour no gateway has (the nested apex and the unix route of the proposal's facts).
*Not chosen, B: remove the mode.* Every controller needs a built gateway binary. It deletes `configured_snapshot` and the `:gateway_apexes` list, and it changes how the suite, development and the unikernel acceptance run. That is larger than this node and is not proposed.

## D8. What is deleted, and what remains

| File | Deleted | Lines |
|---|---|---|
| `lib/mjolnir/gateway/classify.ex` (512) | `classify/3` (`49–72`); `with_documents/3`, `scratch_parents/0`, `in_directory/4`, `write_dropins/2` (`90–148`); `parse/3`, `do_classify/3`, `toml_path/0`, `dropin_dir/1`, `read_dropins/1` (`150–208`); `disposition/4` to `parse_basic_string/2`, the whole TOML reader (`210–511`); the file reading in `for_host/1` and the `legacy` argument of `delegate/2` | about 450 |
| `lib/mjolnir/gateway/config.ex` (637) | `parse_backend/1` (`223–244`), `normalize_addr/1` (`246–255`), `parse_tcp/1`, `split_host_port/1`, `format_addr/1` (`360–394`), `backend_ip/1` (`396–402`, no caller) | 72 |
| `lib/mjolnir/gateway/config.ex` | moved to the module of D4 and rewritten over rows: `serves_unambiguous?/4`, `route_index/1`, `conflicting_source/4`, `route_declarations/2`, `normal_fqdn/1` (`290–358`) | 69 moved |
| `lib/mjolnir/deploy/runtime.ex` | (third text, 2026-12-30) `points_at_previous?/2` (`778–797`); `serves_new_only?/5` (`742–753`) becomes two questions of D4; the calls at `594` and `718` name the questions of D4; the body of `normalize_ip/1` (`799`) changes, see below | about 25 |
| `lib/mjolnir/gateway/serving.ex` (795) | nothing deleted: `endpoint/2`, `address/1`, `winners/1`, `answer/2`, `served_alone?/2`, `points_to?/2` (`703–795`) move to the module of D4; `address/1` stops calling `Config.normalize_addr/1` (`734`) | about 90 moved |
| `lib/mjolnir/gateway/routes.ex` (681) | `warn_on_removed_routes/2`, `route_key/1`, `existing_route_keys/1`, `capture_toml_value/2` (`322–371`) and their call in `legacy_render/1` | about 50 |
| `lib/mjolnir/gateway/publisher.ex` | `expected_endpoints/1` (`189–199`); see the next table | about 45 rewritten |

**`normalize_ip/1` stays** (third text, 2026-12-30) (steer point 10, the first way). It keeps its name, its arity and its place, and still gives text or `nil`. Only its body at `runtime.ex:799` changes: it calls the address function of D4 in place of the deleted `Config.normalize_addr/1`, and gives the text of the parsed address, an IPv4-mapped one as dotted IPv4. Why this way and not the second: `live_ip/2` and `state_ip/1` (`761`, `770`) then stay byte for byte, and so do the `is_binary` guards on the two addresses outside the permitted hunks (`591`, `613`, `716`), the `:unknown` result of `live_ip/2`, and the veto's call, which hands both addresses to `Serving` as text (`639`). With tuples crossing that boundary each of those lines would become a permitted hunk. A VM's own address is not gateway configuration (D1), and its text is not compared: each question parses it (D4).

**The permitted hunks of `deploy/runtime.ex`**, which is what the comparison with `87eec25f` allows from D9 step 4 beside what it allows today: the call at `594`; the call at `718`; the body of `serves_new_only?/5` (`742–753`); the removal of `points_at_previous?/2` with its comment (`778–797`); the one-line body of `normalize_ip/1` (`799`). Every other line of the file is pinned, lines `761` and `770` and the order of the decision included, and so are the four files of D11.

**Every reader of backend text in production, and what becomes of it** (second text, 2026-12-30). The first text named fewer than there are (advise round 1, fact 5).

| Where | What it does with the text today | Here |
|---|---|---|
| `publisher.ex:189–199` `expected_endpoints/1` | parses the controller's own route text | typed: the route carries its pair (D4) |
| `publisher.ex:448–452` `wanted/3` | builds `"ip:port"` for each wanted name, to be parsed later | typed: `{fqdn, address, port}`; a port outside 1 to 65535 is unserved before comparison (D4) (fourth text, 2026-12-30) |
| `publisher.ex:469–496` `settle/4`, `listed/3` | parses both sides to see that each route is listed from the generated file at its endpoint | typed rows. The `source` is compared for equality and stays. For an untyped body, byte equality (D4) |
| `publisher.ex:498–517` `unserved/2`, `target/1`, `rivals/2` | parses both sides to find rivals of a wanted name | typed rows; for an untyped body, byte equality (D4); a unix declaration of a wanted name is a rival (D4) (fourth text, 2026-12-30) |
| `publisher.ex:519` on, `warn_contested/2` | prints the `source` of a rival | stays: it prints, it derives nothing |
| `config.ex:295–311` `serves_unambiguous?/4` | parses every route of the name | typed: the question *served alone* |
| `config.ex:313–324` `route_index/1` | parses every route into an index by name | typed rows by name |
| `config.ex:326–344` `conflicting_source/4` | parses to find a route of the name elsewhere, returns its `source` | typed comparison; the `source` is returned as it is |
| `config.ex:98–108` `reserved_set/2` | compares `kind` and `source`, collects `fqdn` | stays: equality and presence |
| `runtime.ex:594–596`, `715–719`, `742–753`, `781–797` | the stop conditions and the conflict line | typed: the questions of D4 |
| `publisher.ex:174–185` `file_is_r?/3` | compares the bytes of the generated file | stays (D1); its id line is node `.7`'s |
| `serving.ex:668–684` | requires `backend` to be a string that is not empty | stays: presence |
| `serving.ex:730–735` `address/1` | formats the typed `ip` through `normalize_addr/1` | typed: a tuple (D4) |
| `config.ex:279–288` `host_complete?/1`, used by the decoder (`434`), the publisher's seam (`publisher.ex:604`) and the stop (`runtime.ex:747`) | requires `fqdn`, `backend` and `kind` | becomes the completeness of D4, in the one decoder; it parses nothing (third text, 2026-12-30) |
| `routes.ex:205`, in `render_toml/2` | writes `r.backend` | formats the route's pair (D4): rendering (third text, 2026-12-30) |

The last `routes.ex` row of the first table reads the generated file back with a regular expression to warn about a route that a render removes. It runs only in `legacy_render/1`, which is reached only with routes disabled and no `:check` seam (`routes.ex:273–280`), so not in production, where `Publisher` renders. `legacy_render/1` itself stays: the route tests use it.

What remains in Elixir:

- `Mjolnir.Gateway.Classify`: `for_host/1` and the test seam, about 40 lines. `api/certs.ex` is not edited. The module goes when node `.8` removes its caller.
- `Mjolnir.Gateway.Config`: the runner of the binary and the decoders of its JSON (`check/1`, `apex_suffixes/1`, `reserved_hosts/1`, `reserved_set/2`, `admission_snapshot/1`, `classify_host/2`, `classify_declared/2`, `validate_document/2`, `exec_group/2`, `host_complete?/1`, `hosts_of/1`, `host_field/2`), the paths, and the configured snapshot of D7. The three functions used by `api/domains.ex:199–203` keep their names and arities: it compares the captures of `apex_suffixes/0` and `reserved_hosts/0` and calls `admission_snapshot/1` directly (fifth text, 2026-12-30).
- The module of D4.

## D9. Order

**The invariant** (third text, 2026-12-30) (steer point 9). Every commit of the sequence, on its own, compiles, adds in a forced compile no warning to the set at `4acf8ce9` ([`logs/warnings-4acf8ce9.txt`](logs/warnings-4acf8ce9.txt)) (steer 14), and passes the gateway and API suites, the tagged tests included, on macOS and on Linux; the known-failure allowance of task TC10 applies to every one of those runs. A test, a fixture or a caller is migrated in the commit that breaks it. A private function or an alias leaves in the commit that removes its last caller. This paragraph binds. The builder owes it, and the code review checks it commit by commit.

The "Migrates" sentences below are a **starting inventory and are not exhaustive**: they hold what two reviews found by reading, and a build will find more. An entry that is missing is the builder's to add in the commit it belongs to.

1. Gateway: the endpoint in `config check --json` (D3). Deployable alone. *Migrates:* the two assertions of the wire that insist on four fields, `check_json_host_is_the_four_fields_from_0b0029e3` (`src/config.rs:2009`) and `test/mjolnir/gateway/serving_binary_test.exs:120–135`, which refuses a `tcp` key.
2. Controller: the module of D4 and the typed check decoder. The decoder is wired through `Config.check/1` here (third text, 2026-12-30): a body is validated as D4 says and handed on as the same map, so the present callers and their parser go on as they are. TC1 runs here. The differential test TC2 is run here, tagged, against the binary of step 1 and against the deployed predicates; its case count and outputs are committed (steer point 11). *Migrates:* any test body that reaches `Config.check/1` through its runner without a `source`.
3. TC3 replaces TC2 first (third text, 2026-12-30). Then `%Route{}` keeps its address and port; `Publisher` asks rows (D2 e, f; D8, second table), and the `:check` seam passes the same validation (D4). From this commit an untyped body means an earlier binary, so every fixture that gives a check becomes complete typed rows here, each with its `source`, the rival's included. Untyped fixtures remain only in the tests that are about an earlier binary. *Migrates:*
   - the route fixtures that compare a whole `%Route{}`, build one from text or match its `backend` (`routes_test.exs:126–128`, `166`, `260`, `281–282`; `cutover_test.exs:2221`, `2251`);
   - the simulated gateway (`test/support/gateway_sim.ex:215–227`); its simulated endpoints for a scope and a mapped address (`454–469`) are replaced by the ones TC2 recorded;
   - the fixtures that do not pass through the simulator: `cutover_paths_test.exs:24`, `56`, `85–99`, `124`, `360–362`, `528–537`, which add a route without an endpoint to every check, so that the first check would be a mixed body; `cutover_test.exs:71–95`, `143–151`, `806–837`, `1726–1746`, `2501–2516`, of which the last two give no `source`; `path_split_test.exs:62–66`, `100–122`, `210–235`, `330–345`; `serving_query_test.exs:419–429`, `454–466`, `562–577`;
   - the rewrite fixture of task C8 (`cutover_test.exs:1232–1275`), whose generated row and rival row get different sources here;
   - the mixed body, which gets a test of its own: the first check is refused, with its counts asserted. The case that used a row without an endpoint to exercise `SQ` row 9 to its end uses a valid typed row with port 0 or a scope.
4. `Deploy.Runtime` asks rows (D2 g, D5), within the permitted hunks of D8. `Serving` uses the moved questions. `serves_unambiguous?/4`, `conflicting_source/4` and `route_index/1` leave `Config` with their last callers, here or in step 3. *Migrates:* the comparison of `deploy/runtime.ex` with commit `87eec25f` (`veto_test.exs:20–56`, `299–305`), which from here allows the permitted hunks of D8 and nothing more; the body of `veto_test.exs:420–434`, typed; and the tagged calls of the functions that leave `Config` (`config_binary_test.exs:209–216`, `249`) (third text, 2026-12-30).
5. Deletions of D8 and `Classify` reduced (D7); `parse_backend/1` and `normalize_addr/1` leave with their last callers. *Migrates:* the remaining direct calls of deleted functions (`cutover_test.exs:1948`, `2422`; `classify_test.exs:25`, `36`), the scratch test (`config_binary_test.exs:15–84`), the two assertions of the deleted warning (`routes_test.exs:395–416`), and the tests that leaned on the Elixir parser, which move to a seam (task C8).
6. The test helper of D10.

Held still through all six: the order of the stop decision, every line of `deploy/runtime.ex` outside the permitted hunks of D8, the four files of D11, `api/certs.ex`, and the bytes of `test/fixtures/certs/old_path.json`.

**The certificate store's restart preflight** (second text, 2026-12-30). A controller deploy and a controller rollback each start a new controller, which the store contract forbids while `CertRequests.status/0` is unresolved for `unreadable` or `lost` (store contract D10; `docs/runbooks/application-releases.md`, "Deploy" and "Under `unreadable` or `lost`"). Neither `deploy.sh` nor `cutover-release.sh` checks it (`mjolnir-08hs.24`). So the check is made immediately before the controller step and immediately before any controller rollback, not once at the start: the state can change during the days between. Under either sticky reason the by-hand procedure is completed first. The same holds before each controller restart of the rehearsal, without condition (fourth text, 2026-12-30): a missing requests file can itself go with `lost`, so the presence of the file is never a reason to skip the check. The check is the operator's: the automatic recovery inside `scripts/release_control.py` (`296–309`) starts a controller without it.

Production: gateway first (`deploy.sh --gateway`), then a controller release that contains steps 2 to 6 (`--app-only` with the call page variables). Rollbacks are in `tasks.md`, one per step. No setting is added: the controller's way back is the saved release, and the gateway's way back is covered by FORK 2.

## D10. Tests and the real binary

`test/support/gateway_binary.ex` runs the debug binary that `cargo build` left in `CARGO_TARGET_DIR` or `native/target` (`17–26`); it does not build it. Tests tagged `:gateway_binary` are excluded always (`test/test_helper.exs:28`), so on a machine that has the binary they are skipped unless someone passes `--include`.

- Every test whose subject is what the gateway says (a class, an endpoint, an apex list) runs against the real binary and is tagged `:gateway_binary`. Tests of what the controller does with an answer use the seams (`:check`, `:serving`, `:mjolnir_gateway_classify`) with bodies built by one helper that emits typed hosts.
- **FORK 6 (small).** *Decided (steer point 6):* the test helper includes `:gateway_binary` by itself when the binary exists and is not older than the newest file under `native/mjolnir_gateway/src`, and prints one line saying which it did and why. A fresh binary without the test hooks, which is what a plain `cargo build` leaves, is treated like an older one: the tests that hold the gateway at its gate cannot run on it. The helper reads this from the binary, which carries the name of the gate's variable, `MJOLNIR_TEST_PUBLISH_GATE`, only with the hooks (`native/mjolnir_gateway/src/hooks.rs`); a release build cannot have them (steer 15). With `MJOLNIR_REQUIRE_GATEWAY_BINARY=1` a missing or older binary, or one without the hooks, fails the run before any test. The Linux run before a deploy sets it. No checked-in workflow runs the Elixir suite today (`.forgejo/workflows/` builds the client), and adding one is not owed here (second text, 2026-12-30). *Not chosen:* leave the tag opt-in and set `--include gateway_binary` in the documented commands only.
- On a machine without the binary: the tagged tests are excluded with that one line, and everything else passes as it does today, because no other test needs the parser this change removes (third text, 2026-12-30). The simulated gateway of the test support reads its own fixture files (`test/support/gateway_sim.ex:375–432`); that is the test's stand-in, not production code. The test that a controller without a gateway gives no class and starts no process is not tagged, so it runs there too (second text, 2026-12-30).

`ConfigBinaryTest`'s `classify/3` test (`config_binary_test.exs:15–84`) is deleted with `classify/3`. Its failure on Linux (bead `mjolnir-08hs.16`) is in the proposal's facts.

## D11. Boundaries with the sibling nodes

- **`mjolnir-08hs.7` remove-gateway-route-inference** owns the marker, the publication id comment and its two readers (D1), the digest comparison, `Publisher.confirm/await`, and the setting. This change edits none of them. It gives both paths the same reader (D5), so the two nodes can land in either order; whichever lands second rebases over a few lines of `publisher.ex`.
- **`mjolnir-08hs.9` serialised-vm-stop** owns where and when the stop is decided, the VM lock, `Registry.set_domain` and the domain API. This change alters only what a condition calls to read a backend, inside private functions of `deploy/runtime.ex`. If `.9` lands first, the same questions of D4 are called from wherever its step lives, and the sentence of the modified serving requirement that says where the stop is decided is rebased on `.9`'s text (second text, 2026-12-30).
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

All six are decided as recommended ([`steer.md`](steer.md), points 1 to 6) (second text, 2026-12-30).

| | Decision | Decided | Not chosen | Steer |
|---|---|---|---|---|
| 1 | What the stop conditions judge (D5) | the fresh check's body, read through typed endpoints | the socket's answer in place of the fresh check | 1 |
| 2 | An earlier gateway binary under the new controller (D6) | the untyped rule: publish, keep every displaced VM | unusable: publish nothing, roll back as a pair | 2 |
| 3 | The mode without a gateway (D7) | keep, with no classification | the parser in `test/support`; removing the mode | 3 |
| 4 | A route to port 0 (D5) | keeps every stop, as deployed; a scope id written as zero is compared by address | compared by address | 4 |
| 5 | The wire (D3) | `tcp`/`unix` on every host of `config check --json`, version 1 | a flag or a new subcommand | 5 |
| 6 | The real binary in `mix test` (D10) | included when present and fresh, required by an environment variable | opt-in as today | 6 |

## Unverified

- That the loader accepts a backend with port 0, and one with scope id zero, and reports the second without `scope`: taken from `SQ D1`, `SQ D7` and `SQ` "Unverified hypotheses", not run for this contract. TC2 runs it.
- The cause of the `ConfigBinaryTest` failure on Linux is read from the test, not reproduced (proposal, fact 9).
- Which controller release is live when this is rolled out. The rollout records it.
- No consumer of `config check --json` outside this repository is known; `scripts/` has none and the runbook reads `digest` and names with `jq`.

## Answers to advise round 1 (second text, 2026-12-30)

[`reviews/2026-12-30-advise-1.md`](reviews/2026-12-30-advise-1.md). None of the five reopens a steer decision.

1. **Mapped scope zero and overlapping rows.** D5: the table is ordered and single-valued, port 0 first, then a scope that is not zero, then a scope written as zero, each "also on an IPv4-mapped address", and row 3 says the difference reaches settlement, names left out and row 5 as well as row 9. Tests: TC2, TC4, TC5.
2. **The rollback rule under the serving SHALL.** D6 row g names all three confirmation paths. The modified requirement qualifies both exhaustive comparisons with "for a check whose routes all carry an endpoint" and has a sentence and a scenario for a check that carries none.
3. **Parsing, not reading.** D1 draws the line once. The `gateway-certs` SHALL and TC8 cite it.
4. **Migrations in the commit that breaks.** D9, each step with its "Migrates"; D8, second table, for the readers the first text left out. Proposal facts 4 and 5 corrected.
5. **The restart preflight.** D9, last paragraph; tasks A3 and its rollback, and A4.

Should-change. *Taken:* TC2 run and recorded before the deletion, case by case, both directions (D5, TC2, TC3); the two decoders apart at the boundary, untyped only for a route, `source` required, a present invalid field refused, the seam validated (D4, TC1); the late port 0 route at the veto (D4, TC4); the spec examples placed at the observation they are about, and D6 e worded for a route with other bytes; the rehearsal made runnable (tasks, Rehearsal, A0); the gates on the affected paths (TC6, TC9, TC10, C8, D10); the second test that depends on file permissions (C8). From the notes: caller i in D6 and TC7; a missing base file is an answer (D6 a); the `503` example scoped to the old path (D7); the rebase under `.9` (D11). *Left:* a checked-in workflow that runs the Elixir suite on Linux; it is `mjolnir-08hs.16`'s ground and D10 says so.

## Answers to advise round 2 (third text, 2026-12-30)

[`reviews/2026-12-30-advise-2.md`](reviews/2026-12-30-advise-2.md), with steer points 9 to 11.

1. **Fixtures when validation starts** (repeat). D9: the invariant binds and the inventory is marked as not exhaustive (steer 9); the inventory takes in the fixtures that bypass the simulator, the decoder through `Config.check/1` in step 2, the mixed body as its own test and both `backend` matches.
2. **The step-4 deletion and the comparison** (repeat). D8: `normalize_ip/1` stays and one line of it changes (steer 10), and the permitted hunks are listed once. D9 step 4 takes the tagged calls of `config_binary_test.exs`.
3. **The differential test.** D5 and D9 steps 2 and 3, task TC2: run once against the deployed predicates, recorded, replaced by TC3 at the start of step 3 (steer 11).
4. **Probes per kind of backend.** D5 rows 4 and 5, D4 on a unix route and on the port of a target; task TC2.
5. **Outcomes of d, e and f.** D6; task TC7.
6. **The serving baseline.** Tasks TR5, A0 and A1.

Should-change, all four taken: `host_complete?/1` and `routes.ex:205` in D8's second table; "unchanged" scoped to D4 in D2 h, D4 and D5, and "every replaced VM" scoped to a routed displacement in the proposal and in A4; the test baseline stated once, in D9's invariant, and D10's claim about a machine without the binary narrowed; "Where supplied" in the serving requirement and its note on the late-marker scenario. From the notes: the preflight before rehearsal restarts, and the automatic recovery that does not make it (D9).

## Answers to advise round 3 (fourth text, 2026-12-30)

[`reviews/2026-12-30-advise-3.md`](reviews/2026-12-30-advise-3.md), with steer points 12 and 13.

1. **A sole unix declaration is a rival of a wanted TCP target** (steer 13). D4, D5 row 5, D8; task TC2.
2. **An invalid wanted port** (steer 13). D4, D5 row 1, D8; tasks TC2 and TC5.
3. **A1's table check** (steer 12). Task A1: no fallback comparison.

Should-change, all three taken: the requests file held fixed in the wire comparison (TR0, TR5, A1); the rehearsal preflight without condition (D9); the failure without C5 attributed to the zero-scope and earlier-binary lines (TC4). From the notes: what TC7's recovery line needs.
