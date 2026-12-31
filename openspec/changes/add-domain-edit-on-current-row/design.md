# Design

Second text, 2026-12-31, written against `main` at `0bf37fbb`. This change was Part A of `add-serialised-vm-stop` in that change's first text (commit `c0dcf4ca`) and was split out by steer point 1 of that change (`../add-serialised-vm-stop/steer.md`; DECISION 50 on `mjolnir-08hs`). "Steer point n" below always means that file. Every rule is stated here once (steer point 8); [`proposal.md`](proposal.md), [`tasks.md`](tasks.md) and the [spec delta](specs/app-domain-edit/spec.md) cite decisions by number.

**Renumbered.** The decisions start again at D1. D1 here is D2 of the first text. D2 is new. D3 is the part of its D8 that concerns `registry.ex`, `domains.ex` and the router. D4 is Part A of its D10, D5 the part of its D11 that concerns these tests, D6 the part of its D12 that concerns this deploy. The tasks keep their names from the first text (A1 to A3, TA1 to TA3, RH2, RH3).

Words. **A** is the previous VM of a deploy, **B** the new one. **Fact n** is a numbered fact of the proposal. `RP` is `remove-elixir-gateway-parser`. Line numbers are those of `0bf37fbb`; paths without a root are under `lib/mjolnir/`.

## D1. A domain edit changes the row as it is, for whoever may change it then

The rule was found sound in review 3 of `add-gateway-serving-query` (`../add-gateway-serving-query/reviews/2026-12-29-advise-3.md`, "Checked and sound", fourth point), with four conditions. They are steps 1, 2, 3 and 5 below.

**The race on `main` (reachable).** A domain edit runs in the API request's process. It reads the app's row (`api/domains.ex:86`, `130`), and later writes a complete row built from seven fields of what it read, the VM id among them (`domains.ex:88–89`, `131–132`, `260–271`), through `Registry.put/2`. It takes no lock. The router authorises against a row it read still earlier and discards (`api/authz.ex:117–135`, `api/router.ex:1722–1725`, `1770–1771`).

1. The edit reads the row, which names A.
2. A deploy writes the row with B (`deploy/runtime.ex:501`). A is displaced with count *n* (`deploy/registry.ex:155`, `256–269`).
3. The publication is confirmed. The deploy takes A's lock, reads A's state, asks the gateway, and reads A's count last: still *n* (`runtime.ex:610–619`, `732–746`). It stops A.
4. The edit writes its row. The row names A again, and A's count rises too late (`registry.ex:153–154`). The next render finds A not running and publishes no route for the name. B runs, named by nothing.

With an operator's forced adoption between the authorisation and step 4 (`api/adopt.ex:57–66`), the former owner's edit is applied to a row that is no longer theirs.

**The rule.** The registry gains one operation, `Registry.set_domain(app, domain_or_nil, action, actor)`. It runs inside the registry process, in this order:

1. `action` is `:set_domain` with a non-empty domain, or `:remove_domain` with `nil`. Anything else is refused by the function head.
2. The row as it is at that moment. No row: `{:error, :not_found}`, for the operator too. No row is created.
3. `Mjolnir.Policy.App.authorize(action, actor, row)` (`policy/app.ex:51–76`), the function the router used. `:error` gives `{:error, :not_found}`.
4. The new row is the current row with `custom_domain` and `updated_at` replaced. Every other field stays, the VM id, the URL and the four guest fields among them.
5. The file is written and renamed. Only then the table is changed and the count of the VM the row names is raised by one. A failed write leaves table and count as they were and returns the error.

The answer on success is `{:ok, row}` with the row as written. It carries no displacement: this write displaces no VM.

`Domains.set_domain/3` and `Domains.remove_domain/2` take the actor in their options (`:actor`, required) and call this in place of their read and write. Their `ops` seam offers `registry_set_domain` where it offered `registry_put` (`domains.ex:298`). Their validation, its order and their other errors do not change; the row they read first (`domains.ex:86`, `130`) serves only to answer `not_found` early. The router passes `%{user_id: conn.assigns[:user_id]}`, the value it authorised (`authz.ex:118`). These are the only two callers (Fact 4). The API answers a `not_found` from the registry with the 404 it gives today (`router.ex:1729–1730`, `1775–1776`), whose body is the one of a refused authorisation (`authz.ex:196–201`).

So a domain edit never writes a VM id it read earlier, and never changes a row its caller may not change at that moment. The schedule above then ends with the row naming B under the edited domain, and A stopped.

**Why the count is still raised.** A domain write on a row raises the count of the VM that row names. A deploy that displaced that VM from another app then keeps it (living requirement "An app binding cannot break routing", scenario "Another app starts using the previous VM", `openspec/specs/gateway-certs/spec.md:118`, `151–154`). Step 5 keeps that.

Two things this repairs on the way. `Registry.put/2` takes every field it is not given as empty (`registry.ex:217–231`), so today a domain edit erases `guest_kind`, `guest_pin`, `image_digest` and `image_path` of the app (Fact 3). And the URL of a microkernel app stays the one of its deploy, as today (`registry.ex:236–247`).

*Not chosen: a version on the row, and refusing a write that carries an old one.* Every caller would need a retry, and the edit has no reason to carry a row.
*Not chosen: the VM lock in the edit.* The lock names a VM, and the edit would have to read the row to learn which, which is the race again.
*Not chosen: passing a function for the registry to call.* The registry would run caller code in its own process. Naming the action and the actor is enough, because the policy is one pure function.

## D2. What this change does not do

1. It does not touch the stop of a previous VM: `deploy/runtime.ex`, `vm.ex` and `deploy/vm_lock.ex` are not edited, and their comparison with `87eec25f` stays (D3). The stop itself is `add-serialised-vm-stop`.
2. It does not change the other two writers of rows. A deploy still writes a full row for the VM it just started (`runtime.ex:501`), and an adoption still writes a full row under the VM's lock (`adopt.ex:48–71`). An adoption gives no guest field, so it still erases them (`adopt.ex:57–64`, `registry.ex:217–231`). No bead owns that; it is reported with this text.
3. A VM that an operator adopts before the deploy that created it has committed stays open (bead `mjolnir-k9rm`; steer point 4).
4. `Registry.put/2`, `generation/1`, the displacement and the file format are unchanged. A row written by `set_domain/4` has the fields a row has today.

## D3. The comparison with `87eec25f`

`test/mjolnir/gateway/veto_test.exs:21–30` asserts that `vm.ex`, `deploy/vm_lock.ex`, `deploy/registry.ex` and `api/domains.ex` are byte-equal to commit `87eec25f`; `:31–66` that `deploy/runtime.ex` is equal outside permitted hunks; `:68` that the router is equal outside the hunks of the certificate store.

*Decided (steer point 5).* The comparison ends for the files this change edits, on the steer's condition.

- `deploy/registry.ex` leaves the list in the commit that adds D1's operation, `api/domains.ex` in the commit that makes it call the operation (D4).
- The router stays compared. Its comparison gains two permitted hunks, the two calls that pass the actor, and nothing else, so the certificate store's hunks remain guarded.
- `vm.ex`, `deploy/vm_lock.ex` and `deploy/runtime.ex` stay compared exactly as they are.

**The condition.** In the commit that lifts the comparison for a file, each condition that file guards has a test of its own, and the builder's report shows for each a mutant that the test catches. A mutant is one named edit of that commit's code, made in the working tree and never committed; the report gives the mutant, the test and the line of its failure.

The conditions `deploy/registry.ex` guards for a stop:

| | Condition | Where |
|---|---|---|
| R1 | A write raises the count of the VM its row names, once | `registry.ex:153–154`, `249–254`; for `set_domain/4`, D1 step 5 |
| R2 | The count is kept per canonical id, so both spellings of one VM share it | `registry.ex:185`, `250`, `305` |
| R3 | The displacement gives the row that was replaced and that VM's count at the write | `registry.ex:155`, `256–269` |
| R4 | `named` is true when another row names the displaced VM | `registry.ex:273–277` |
| R5 | `named` is true when a configured extra names it, by VM id or through an app | `registry.ex:279–303` |
| R6 | A registry that restarted has another epoch and a zero count | `registry.ex:143`, `184–186` |
| R7 | The table and the count change only after the file is in place | `registry.ex:151–154`; D1 step 5 |

`api/domains.ex` guards one: **N1**, a domain write names no VM but the one the current row names, and raises that VM's count (D1, steps 4 and 5).

**The order test** of steer point 5 is, for this change, the order of D1's five steps: the row before the policy, the policy before the file, the file before the table and the count. It lands in the commit that lifts `registry.ex`. The order of the stop's own conditions is not this change's to assert: the files that hold it stay under the byte comparison. This reading of steer point 5 is reported with the text.

*Not chosen: compare against a new base commit with permitted hunks.* Steer point 5.

## D4. Order of commits

One invariant binds, not a list (steer point 8): **every commit compiles with no warning that is not in `openspec/changes/remove-elixir-gateway-parser/logs/warnings-4acf8ce9.txt`, and passes the gateway, deploy and API suites on its own. A test, a fixture or a caller is changed in the commit that breaks it.** A missing entry in the inventories below is a should-change of the review.

1. `Registry.set_domain/4`, its tests (TA1), the tests of R1 to R7 and the order test (D3). No caller yet. *Breaks:* the entry `deploy/registry.ex` in `veto_test.exs:22–30`.
2. `Domains` and the router call it and pass the actor; TA2, TA3 and the test of N1. *Breaks, not exhaustive:* the entry `api/domains.ex` in `veto_test.exs:22–30`; the router comparison, which gains the two hunks (`veto_test.exs:68` and its helpers); every test that gives `Domains` a `registry_put` or calls it without an actor (`test/mjolnir/api/domains_test.exs`, `router_test.exs`, `cert_store_test.exs`; in `test/mjolnir/gateway/`: `controller_certs_test.exs`, `cutover_test.exs`, `cutover_paths_test.exs`, `no_answer_test.exs`, `path_split_test.exs`, `serving_query_test.exs`, each where it edits a domain and not where it only deploys); `test/support/old_cert_path.ex` and `test/support/gateway_cutover.ex` where they set a domain.

## D5. Tests

A rule that guards a registry write has a test that fails when the rule is broken; the task names the wrong implementation. The race is forced with a gate, not with a sleep: a gate is a function the test passes through the `ops` seam of `Domains` (`domains.ex:293–309`, `registry_get`), which blocks until the test releases it. No test of this change needs the gateway binary.

## D6. Rehearsal, rollout and the way back

**Nothing on disk changes shape** (D2, point 4). So the way back is the controller release that was live before, and it reads every row this change wrote.

**The restart preflight.** Immediately before every step that restarts the controller, in rehearsal and on production: `CertRequests.status/0`. Under `value: {:unresolved, :unreadable}` or `{:unresolved, :lost}` there is no restart and no deploy; "Withdraw by hand" of `docs/runbooks/application-releases.md` comes first. Before a rollback of the controller the same, and zero claims.

**Order with the sibling node.** The controller half of `RP` is on `main` and waits for its soak (`../remove-elixir-gateway-parser/rollout.md`, A2; its `tasks.md`, A3). A controller deploy of this change carries it. So this change's controller deploy comes after A3 of `RP` is done and recorded, never in its place.

**Deploy command.** `MJOLNIR_CALL_ARTIFACT=/var/lib/mjolnir/call-artifacts/<build_id> MJOLNIR_CALL_ARTIFACT_SHA256=<sha256> MJOLNIR_REQUIRE_CALL_PAGE=1 ./scripts/deploy.sh root@45.76.77.97 --app-only`, with build and digest from `clients/call-crypto/logs/artifacts/`. The gateway is not deployed by this change. The campaign's test VM is killed before it (`mjolnir-08hs.20`).

The lines themselves are in the tasks. The previous VM of the rehearsal is a stand-in process, as in the `RP` rehearsal: the test VM has no KVM.

## Unverified

Read from the code and the reviews, not run.

- Which existing tests already cover R1 to R7 was not established. `test/mjolnir/deploy/registry_test.exs` has none that names the count, the epoch or `named`; the cutover tests exercise them through a deploy. The builder maps or adds them (task A3).
- The inventory of D4 comes from a search for `registry_put`, `set_domain` and `remove_domain` in `test/`, not from a run.
- The exact command of the runbook's controller rollback is cited, not restated.
