# Design

Second text of this change, 2026-12-31, after advise round 1 (`reviews/2026-12-31-advise-1.md`, send-back, eight points) and steer 7 to 9. Written against `main` at `d9698991`; `lib/`, `test/` and `scripts/` are unchanged since `0bf37fbb`, so the line numbers are those of both. The first text of this change is commit `ce2140bc`. Its header said "second text" because it continued the count of `add-serialised-vm-stop`, of whose first text (commit `c0dcf4ca`) this change was Part A. Places amended now carry "(second text, 2026-12-31)"; the last section answers the review point by point.

**Steer n** means point n of [`steer.md`](steer.md) in this directory (second text, 2026-12-31: the first text cited the steer of `add-serialised-vm-stop`, before this directory had one). Every rule is stated here once (steer 5); [`proposal.md`](proposal.md), [`tasks.md`](tasks.md) and the [spec delta](specs/app-domain-edit/spec.md) cite decisions by number.

**Numbering.** D1 here is D2 of the first text of `add-serialised-vm-stop`; D3 is the part of its D8 about `registry.ex`, `domains.ex` and the router, D4 Part A of its D10, D5 the part of its D11 about these tests, D6 the part of its D12 about this deploy. D2 is this change's own. The tasks A1 to A3, TA1 to TA3, RH2 and RH3 keep the names they had there.

Words. **A** is the previous VM of a deploy, **B** the new one. **Fact n** is a numbered fact of the proposal. `RP` is `remove-elixir-gateway-parser`. **The store's design** is `openspec/changes/add-one-certificate-store/design.md`. Paths without a root are under `lib/mjolnir/`. Adoption is `api/adopt.ex`; there is no `deploy/adopt.ex` (second text, 2026-12-31: every citation says so now).

## D1. A domain edit changes the row as it is, for whoever may change it then

The rule was found sound in review 3 of `add-gateway-serving-query` (`../add-gateway-serving-query/reviews/2026-12-29-advise-3.md`, "Checked and sound", fourth point), with four conditions. They are steps 1, 2, 3 and 6 below. Advise round 1 of this change confirms that the rule closes the stale edit for one unambiguous app key; step 4 is for the key that is not (steer 8).

**The race on `main` (reachable).** A domain edit runs in the API request's process. It reads the app's row (`api/domains.ex:86`, `130`), and later writes a complete row built from seven fields of what it read, the VM id among them (`domains.ex:88–89`, `131–132`, `260–271`), through `Registry.put/2`. It takes no lock. The router authorises against a row it read still earlier and discards (`api/authz.ex:117–135`, `api/router.ex:1722–1725`, `1770–1771`).

The schedule is for an app with a stored domain and with routes enabled, which is the only path on which a deploy asks before it stops (Fact 2).

1. The edit reads the row, which names A.
2. A deploy writes the row with B (`deploy/runtime.ex:501`). A is displaced with count *n* and the registry's epoch (`deploy/registry.ex:155`, `256–269`).
3. The publication is confirmed. The deploy takes A's lock, reads A's state, asks the gateway, and reads A's count and epoch last: still *n*, the same epoch (`runtime.ex:610–619`, `732–746`). It stops A.
4. The edit writes its row. The row names A again, and A's count rises too late (`registry.ex:153–154`). The next render finds A not running and publishes no route for the name. B runs, named by nothing.

(Second text, 2026-12-31.) On the other path, an app without a stored domain or a host with routes disabled, the deploy stops A at once and reads no count (`runtime.ex:507–513`, `885–895`); step 4 does the same damage there with no step 3.

With an operator's forced adoption between the authorisation and step 4 (`api/adopt.ex:57–66`), the former owner's edit is applied to a row that is no longer theirs.

**The rule.** The registry gains one operation, `Registry.set_domain(app, domain_or_nil, action, actor)`. It is one `GenServer.call`, and everything below runs in the one callback that answers it, in this order:

1. `action` is `:set_domain` with a non-empty domain, or `:remove_domain` with `nil`. Anything else is refused by the function head.
2. The row as it is at that moment, under the exact app name. No row: `{:error, :not_found}`, for the operator too. No row is created.
3. `Mjolnir.Policy.App.authorize(action, actor, row)` (`policy/app.ex:51–80`), the function the router used. `:error` gives `{:error, :not_found}`.
4. (Second text, 2026-12-31; steer 8.) **The file is still this app's.** The file the write would replace is the one `record_path/2` gives for the app (`registry.ex:317`). It is read and decoded with the reader the start uses (`registry.ex:356–381`, `402–406`), and its `app_name` must be exactly the app being edited. A file that is absent, cannot be read, is no valid record, or holds another name gives `{:error, :row_identity}`. Nothing is written, no count is raised, and the registry logs one error line with the app and what it found.
5. The new row is the current row with `custom_domain` and `updated_at` replaced. Every other field stays, the VM id, the URL and the four guest fields among them.
6. The file is written, synced and renamed. Only then the table is changed and the count of the VM the row names is raised by one. A failed write leaves the file, the table and the count as they were and returns the error.

The answer on success is `{:ok, row}` with the row as written. It carries no displacement: this write displaces no VM.

**Why step 4** (second text, 2026-12-31). The table is keyed by the exact name; the file name is the name in lower case with every other character replaced (`registry.ex:311–318`). `Shop` and `shop` both pass the validation of an app name (`api/validation.ex:22–36`, called at `api/router.ex:3012–3017`), are two rows in the table and one file on disk, and the file holds whichever was written last. Without step 4, an edit of `Shop` passes steps 2 and 3 on its own row and renames it over the file of `shop`; after a restart only `Shop` exists. With step 4 the edit of the app the file does not hold is refused, and the edit of the app it holds goes through. The step reads one small file per edit. It changes neither the file format nor `put`, `delete` or the load at start: a deploy and an adoption of two such names still overwrite each other's file, which is bead `mjolnir-08hs.30`.

**What the caller of a refused step 4 gets.** `Domains` passes `:row_identity` on as it passes any failed registry write, `{:error, {:registry_failed, :row_identity}}` (`domains.ex:116–117`, `137`), and the router answers it as it answers those: 500 with `{"error":"domain_set_failed"}` or `{"error":"domain_remove_failed"}` (`router.ex:1751–1753`, `1778–1780`). The body names no app and no reason, so the caller does not learn that another app exists; the reason is in the server's log. A caller the policy refuses never reaches step 4 and gets the 404 of step 3. The reconciliation is not triggered, as after every refused write.

*Not chosen: answer 404.* The caller owns the app and sees it in `GET /api/apps`; "not found" would be false, and it would hide a fault the operator has to repair.
*Not chosen: a 409 with its own error word.* It says that the name collides with something, which is the leak.
*Not chosen: compare the whole stored record with the row.* A hand edit of a registry file would then block every domain edit of that app; the name is what decides whose file it is.

**The callers.** `Domains.set_domain/3` and `Domains.remove_domain/2` take the actor in their options (`:actor`) and call this in place of their write. A call without `:actor` raises before anything is read: it is a fault of the caller, not a refusal (second text, 2026-12-31). Their `ops` seam offers `registry_set_domain` where it offered `registry_put` (`domains.ex:298`). The router passes `actor: %{user_id: conn.assigns[:user_id]}`, the value it authorised (`authz.ex:118`), in both calls. These are the only two callers (Fact 4).

**The order of the refusals does not change** (second text, 2026-12-31). `Domains` keeps its checks and their order: a name that is no canonical host (400), a gateway configuration that cannot be read (503), a reserved host (409), a missing app (404), a name under no configured apex (400), and then the write (`domains.ex:75–90`). The row it reads first (`domains.ex:86`, `130`) serves only the fourth of these. So the 404 this change promises is for the policy's refusal, or a missing row, **at the write**. A request that fails an earlier check gets that check's answer, as today: a former owner who sets a name under no apex gets the 400 when the app was transferred and the 404 when it was deleted. Neither answer follows a write.

So a domain edit never writes a VM id it read earlier, never changes a row its caller may not change at that moment, and never replaces a file that is another app's. The schedule above then ends with the row naming B under the edited domain, and A stopped.

**Why the count is still raised.** A domain write on a row raises the count of the VM that row names. A deploy that displaced that VM from another app then keeps it (living requirement "An app binding cannot break routing", scenario "Another app starts using the previous VM", `openspec/specs/gateway-certs/spec.md:118`, `151–154`). Step 6 keeps that.

**Two things this repairs on the way** (second text, 2026-12-31: the first text said `put` takes every absent field as empty, which is wrong for the domain). `Registry.put/2` writes `nil` for each of the four guest attributes it is not given (`registry.ex:226–229`), and the edit gives it none of them (`domains.ex:260–271`), so today a domain edit erases `guest_kind`, `guest_pin`, `image_digest` and `image_path` (Fact 3). The domain is the one field `put` treats otherwise: omitted, it is inherited from the row; given as `nil`, it is cleared (`registry.ex:212–215`). And the URL of a microkernel app stays the one of its deploy, as today (`registry.ex:236–247`).

**Exclusion, time and what a lost caller knows** (second text, 2026-12-31; stated once, here).

- The exclusion is the one callback of the one registry process, which `Mjolnir.Deploy.Supervisor` starts and restarts (`deploy/supervisor.ex:24–29`, `registry.ex:138–185`). The table being protected is not what serialises the steps; that they are one callback is.
- Nothing bounds the time of the sync or the rename. The call has the default limit of five seconds, as `put` has (`registry.ex:93–95`). When it passes, the calling process exits and the callback goes on. `Domains` does not catch that exit, so the request ends without any answer of this contract, and the outcome is **unknown** to the caller: the write may still be made, complete, with its count, and this request triggers no reconciliation for it. A returned error is different: it means nothing was changed. After an exit the caller reads the app and repeats the edit; repeating is safe, and the repeated edit triggers the reconciliation.
- A restart of the whole controller ends a request in flight the same way. Before the rename the old file is what loads; after it, the new one, with a new epoch and zero counts.
- **No fence against a row deleted and created again.** When the app is deleted and created again by the same owner between the request's first read and the write, the edit is applied to the new row, because the policy allows that owner. A row has no incarnation to compare. Out of scope; no production caller deletes a row today (`registry.ex:180–181`, `197–208` have no caller in `lib`).

*Not chosen: a version on the row, and refusing a write that carries an old one.* Every caller would need a retry, and the edit has no reason to carry a row.
*Not chosen: the VM lock in the edit.* The lock names a VM, and the edit would have to read the row to learn which, which is the race again.
*Not chosen: passing a function for the registry to call.* The registry would run caller code in its own process. Naming the action and the actor is enough, because the policy is one pure function.

## D2. What this change does not do

1. It does not touch the stop of a previous VM: `deploy/runtime.ex`, `vm.ex` and `deploy/vm_lock.ex` are not edited, and their comparison with `87eec25f` stays (D3). The stop itself is `add-serialised-vm-stop`.
2. It does not change the other two writers of rows. A deploy still writes a full row for the VM it just started (`runtime.ex:501`), and an adoption still writes a full row under the VM's lock (`api/adopt.ex:48–71`). An adoption gives no guest attribute, so it still erases the four (`api/adopt.ex:57–64`, `registry.ex:226–229`). That is tracked as bead `mjolnir-08hs.29` (second text, 2026-12-31; steer 6 and 9) and is not built here.
3. It does not repair two names that share a file for a deploy or an adoption (bead `mjolnir-08hs.30`; D1, "Why step 4").
4. A VM that an operator adopts before the deploy that created it has committed stays open (bead `mjolnir-k9rm`; `../add-serialised-vm-stop/steer.md`, point 4).
5. `Registry.put/2`, `generation/1`, the displacement and the file format are unchanged. A row written by `set_domain/4` has the fields a row has today. The one addition beside the operation is the test seam of D5 in the registry's start options.

## D3. The comparison with `87eec25f`

`test/mjolnir/gateway/veto_test.exs:21–30` asserts that `vm.ex`, `deploy/vm_lock.ex`, `deploy/registry.ex` and `api/domains.ex` are byte-equal to commit `87eec25f`; `:31–66` that `deploy/runtime.ex` is equal outside permitted hunks; `:68–106` with `:517–533` that the router is that commit with the hunks of the certificate store, each at its one place.

*Decided (steer 2).* The comparison ends for the files this change edits, on the steer's condition.

- `deploy/registry.ex` leaves the list in the commit that adds D1's operation, `api/domains.ex` in the commit that makes it call the operation (D4).
- The router stays compared. Its scope check, its early authorisation, its mapping of errors and the certificate store's filters remain pinned (second text, 2026-12-31). The comparison gains two permitted hunks, the two calls that pass the actor, and nothing else. The hunk of the `PUT` is applied **after** the certificate store's hunk that has the old call as its context (`veto_test.exs:519–532`), so that hunk still finds its place in the text of `87eec25f`; the new hunk's context is the text that hunk leaves. The test's list of altered routers that must not pass (`veto_test.exs:74–98`) gains, for each of the two calls, the call with the operator `%{user_id: "localhost"}` in place of the actor and the call without the actor.
- `vm.ex`, `deploy/vm_lock.ex` and `deploy/runtime.ex` stay compared exactly as they are.

**The condition.** In the commit that lifts the comparison for a file, each condition that file guards has a test of its own, and the builder's report shows for each a mutant that the test catches. A mutant is one named edit of that commit's code, made in the working tree and never committed; the report gives the mutant, the test and the line of its failure. An existing test serves where it already fails on the mutant; the tables name the candidates by file and line, and the report says which were used (second text, 2026-12-31; steer 9).

**The conditions `deploy/registry.ex` guards** (second text, 2026-12-31: R5 changed, R8 to R12 added):

| | Condition | Where | Existing test that may serve |
|---|---|---|---|
| R1 | A write raises the count of the VM its row names, once | `registry.ex:153–154`, `249–254`; for `set_domain/4`, D1 step 6 | `test/mjolnir/gateway/cutover_test.exs:478` |
| R2 | The count is kept per canonical id, so both spellings of one VM share it | `registry.ex:185`, `250`, `305` | `cutover_test.exs:861` |
| R3 | The displacement gives the row that was replaced and that VM's count at the write | `registry.ex:155`, `256–269` | `cutover_test.exs:175` |
| R4 | `named` is true when another row names the displaced VM. The by-name extra belongs here: see below | `registry.ex:273–277` | `cutover_test.exs:387`; by name, `:337–349` |
| R5 | `named` is true when a configured extra names the displaced VM by its id, under the key `:vm_id` and under the key `"vm_id"`, with no row left that names it | `registry.ex:279–295` | `cutover_test.exs:316`, `:782` |
| R6 | A registry that restarted has another epoch and a zero count | `registry.ex:143`, `184–186` | `cutover_test.exs:494` |
| R7 | The table and the count change only after the file is in place | `registry.ex:151–154`; D1 step 6 | none |
| R8 | A `put` that omits the domain inherits the row's; one that gives `nil` clears it; one that gives a name stores that name | `registry.ex:212–215` | `test/mjolnir/deploy/runtime_registry_integration_test.exs:87–110`, `112–124`, `126–134`, `136–144`; the clear has none |
| R9 | The displacement carries the domain the write stored and the registry's epoch | `registry.ex:155`, `268` | none that reads the two members |
| R10 | `named` compares canonical ids, for a row and for an extra | `registry.ex:275`, `285` | `cutover_test.exs:861` in part |
| R11 | The domain, the port, the owner, the VM id, the URL, the stateful flag and the four guest fields are in the file and come back at a start | `registry.ex:338–381` | `test/mjolnir/deploy/registry_test.exs:49`, `:169`, `:301`, `:327`; `runtime_registry_integration_test.exs:146–159`; the owner has none |
| R12 | A domain edit is refused when the file is not that app's (D1 step 4) | new | new |

*R5 and the by-name extra* (second text, 2026-12-31; round 1 point 3). An extra that names an app resolves to a VM only through a row of that app (`registry.ex:297–301`). For it to resolve to the displaced VM, a row must still name that VM, and then R4 is already true. So resolving an extra by app name can never change `named`, and a mutant that drops it cannot be caught: none is asked for. The example `cutover_test.exs:337–349` stays, as an example of R4. R5 is shown with extras that give the VM id directly, where no remaining row names the VM, so that the extra alone decides.

Why R8 matters to a stop: a redeploy gives no domain, and a `put` that did not inherit it would leave the row without one, so the deploy would take the immediate stop of Fact 2 instead of asking (`runtime.ex:501–513`, `541–543`).

**The conditions `api/domains.ex` guards** (second text, 2026-12-31: N2 to N10 added):

| | Condition | Where | Existing test that may serve |
|---|---|---|---|
| N1 | A domain write names no VM but the one the current row names, and raises that VM's count | D1, steps 5 and 6 | none |
| N2 | The write is made for the actor given and for the action of the function: `:set_domain` from the set, `:remove_domain` from the removal; without an actor nothing is read | D1, "The callers" | none |
| N3 | A name that is no canonical host is refused before anything is read | `domains.ex:75` | `cutover_test.exs:1862–1867` |
| N4 | The reserved hosts and the apexes come from one checked snapshot of the gateway's configuration | `domains.ex:197–217` | `cutover_test.exs:1850–1860`; `test/mjolnir/gateway/controller_certs_test.exs:335–346` |
| N5 | A configuration that cannot be read refuses, and nothing is written | `domains.ex:207–213`, `219–226`, `233–234` | to be mapped |
| N6 | A reserved host is refused, and nothing is written | `domains.ex:85`, `228–232` | none: `controller_certs_test.exs:61–74` tests the admission of a deploy |
| N7 | A name under no configured apex is refused, and nothing is written | `domains.ex:87`, `113–114` | `test/mjolnir/api/domains_test.exs:85–94`; `controller_certs_test.exs:335–344` |
| N8 | The reconciliation is triggered once after a write that succeeded, and not after a refusal or a failed write | `domains.ex:90`, `133` | `domains_test.exs:62–83`, `103–113` |
| N9 | The app list carries each row's owner, which the router's filter of the app list and of the certificate list use | `domains.ex:167–183`; `router.ex:1797–1803`, `1906–1922` | to be mapped |
| N10 | The order of the refusals of D1: canonical name, configuration, reserved host, missing app, apex, write | `domains.ex:75–90` | none for the whole order |

**The order test** of steer 3 is the order of D1's six steps, observed at the write itself (second text, 2026-12-31; round 1 point 5). It lands in the commit that lifts `registry.ex`, and D5 says how each step is seen. The order of the stop's own conditions is not this change's to assert: the files that hold it stay under the byte comparison.

*Not chosen: compare against a new base commit with permitted hunks.* Steer 2.

## D4. Order of commits

One invariant binds, not a list (steer 5): **every commit compiles with no warning that is not in `openspec/changes/remove-elixir-gateway-parser/logs/warnings-4acf8ce9.txt`, and passes the gateway, deploy and API suites on its own. A test, a fixture or a caller is changed in the commit that breaks it.** A missing entry in the inventories below is a should-change of the review.

1. `Registry.set_domain/4` and the start option of D5; TA1 and TA4 at the registry; the tests of R1 to R12 and the order test (D3). No caller yet. *Breaks:* the entry `deploy/registry.ex` in `veto_test.exs:22–30`.
2. `Domains` and the router call it and pass the actor; the override of D5; TA2, TA3, TA4 through the API, and the tests of N1 to N10. *Breaks* (second text, 2026-12-31: the direct callers are named, and told apart from the rest):
   - the entry `api/domains.ex` in `veto_test.exs:22–30`, and the router comparison, which gains the two hunks in the order D3 gives;
   - **direct callers of `Domains` that give it a `registry_put` or no actor**, which are migrated: `test/mjolnir/api/domains_test.exs:28–117` (its fake registry and the set and remove tests), `test/mjolnir/gateway/controller_certs_test.exs:335–344`, `test/mjolnir/gateway/cutover_test.exs:1855–1865`;
   - **HTTP fixtures that set or remove a domain through the router**, which need no actor of their own and change only where they replace the registry write: `test/mjolnir/api/router_test.exs`, `cert_store_test.exs`, `test/support/old_cert_path.ex`, `test/support/gateway_cutover.ex`;
   - **tests that only deploy** (`cutover_paths_test.exs`, `no_answer_test.exs`, `path_split_test.exs`, `serving_query_test.exs` and the rest of `cutover_test.exs`) give `registry_put` to the deploy, not to `Domains`, and are not touched. One of them that edits a domain belongs to one of the two groups above.

## D5. Tests

A rule that guards a registry write has a test that fails when the rule is broken; the task names the wrong implementation. No race is forced with a sleep. No test of this change needs the gateway binary.

**Two seams, and why production cannot reach them** (second text, 2026-12-31; round 1 points 5 and 6).

- *The registry's rename.* `Registry.start_link/1` takes an option `:rename`, a function of the temporary and the final path, by default `File.rename/2` (`registry.ex:329`). A test gives one that records its call, reads the table of the process it runs in, and returns an error or renames. It is needed because, with step 4, a destination that cannot be written is refused before any write, so nothing on disk can make the rename fail after a temporary file was written. In production the supervisor starts the registry with no options (`deploy/supervisor.ex:24–29`), and nothing reads the option from the configuration.
- *The edit's ops, in the process of the request.* `Domains` merges into its defaults the map under the key `:mjolnir_domain_ops` of the calling process's dictionary, and then the `:ops` option (`domains.ex:293`), as `Mjolnir.API.CertStore` does with its own key (`api/cert_store.ex:392`). The router calls `Domains` with the actor alone, so this is the only way a test reaches the edit that a real request makes. A test puts the key in the process that then calls the router. In production the key is never set: no code under `lib/` writes it, which a test asserts by reading the sources; a request runs in a process the HTTP server starts for it; and no part of a request is put into a process dictionary.

**The gate.** Through that key the test replaces `registry_get` with a function that makes the real read, tells the test, and waits to be released, and `reconcile` with one that counts. The request has then passed the router's authorisation and made its first read (`domains.ex:86`, `130`), and has not written.

**What is observed at the write** (the order test and TA1):

- *One callback.* The test traces the messages the registry receives during one edit (`:erlang.trace/3`, `:receive`): exactly one call arrives, the edit's. A version that reads and writes in two calls fails here, whatever its results.
- *The row before the policy.* The operator on a missing row gets `not_found`, no file appears and the rename is not called.
- *The policy before the file.* After a refusal the rename was called zero times, no temporary file is left, and the file's bytes are those of before.
- *The file before the table and the count.* At the moment of the rename the table still holds the old row. When the rename then fails, after the temporary file was written, the row read back, the count and the file's bytes are those of before, and the temporary file is gone.
- *What is on disk.* After each success the file decodes to exactly the row the call returned and the row a read returns. After each refusal the bytes are unchanged. So a write that reaches only the disk, a write from an older row, and a write made before a refusal all fail.
- *Time.* The row is seeded with the time of update `1` (`registry.ex:230` takes it); the edit must leave a later one. No test waits for the clock's second to pass.

## D6. Rehearsal, rollout and the way back

**Nothing on disk changes shape** (D2, point 5). So the way back is the controller release that was live before, and it reads every row this change wrote.

**The precondition of the rollout** (second text, 2026-12-31; steer 7; this replaces "the restart preflight" of the first text). An activation restarts the controller, and when its verification fails it restarts it once more, with the previous release; nothing between the two looks at the certificate requests (`scripts/cutover-release.sh:6`; `scripts/release_control.py:294–309`). The guard for that is bead `mjolnir-08hs.24`, and this change does not build it. The rollout has a precondition in its place:

- `CertRequests.status/0` gives the value `dormant` and `claimed: []`; `MJOLNIR_CERT_STORE_NAMES` is unset or empty in `/etc/mjolnir/env`; and `/etc/mjolnir/cert-requests.json` does not exist.
- It is checked at entry, and again immediately before the activation.
- When a name is on the allow-list, or the file exists, this change is not deployed until `mjolnir-08hs.24` has landed.
- When the status cannot be read, zero claims are not inferred and the deploy does not start.
- The same precondition governs a rollback of the controller, the one of R4 included.

In that state neither sticky reason can arise during the deploy, because the store's design closes the list of their triggers at two: `unreadable` needs a damaged file at the requests path, and `lost` needs a published real claim (the store's design, "A requests file that goes away", "The two triggers. The list is closed", lines 409–412; line 458 says the same of a host that never had a requests file). A `dormant` controller writes no file and admits no request (the same design, "Dormant until used", line 266), so only a hand can end the state; the second check is against that hand. Both restarts of an activation are covered by the one state.

*How "immediately before the activation" is done with the tool as it is.* `scripts/deploy.sh` builds and activates in one run and leaves no pause between (`deploy.sh:106–114`). The second check is therefore read from a second shell while the build unit runs, as late as the build allows, and from the entry check to the end of the activation nobody changes the allow-list or the requests path. Whether that is close enough to "immediately before" is reported with this text as a `decision`.

Under `unreadable` or `lost` there is no restart, no deploy and no rollback; "Withdraw by hand" of `docs/runbooks/application-releases.md` comes first (its lines 17–31 and 864–882).

**Order with the sibling node.** The controller half of `RP` is on `main` and waits for its soak (`../remove-elixir-gateway-parser/rollout.md`, A2; its `tasks.md`, A3). A controller deploy of this change carries it. So this change's controller deploy comes after A3 of `RP` is done and recorded, never in its place (steer 1).

**What the way back goes back to** (second text, 2026-12-31). The rollback target of the rollout is the release that is live when R0 is saved, which is the release A3 of `RP` left. The rehearsal's way back is made against a release of that commit. When the rehearsal ran before that commit was known, its way back is repeated against the real target before R1.

**Edits around a rollback** (second text, 2026-12-31). The release before this change erases the four guest fields at every domain edit (Fact 3) and has the race of D1. So from the decision to roll back until the checks after it are done, no domain is edited, and after a rollback a domain edit of a microkernel app is followed by a redeploy of that app.

**Deploy command.** `MJOLNIR_CALL_ARTIFACT=/var/lib/mjolnir/call-artifacts/<build_id> MJOLNIR_CALL_ARTIFACT_SHA256=<sha256> MJOLNIR_REQUIRE_CALL_PAGE=1 ./scripts/deploy.sh root@45.76.77.97 --app-only`, with build and digest from `clients/call-crypto/logs/artifacts/`. The gateway is not deployed by this change. The campaign's test VM is killed before it (`mjolnir-08hs.20`).

The lines themselves are in the tasks. The previous VM of the rehearsal is a stand-in process, as in the `RP` rehearsal: the test VM has no KVM.

## Unverified

Read from the code and the reviews, not run.

- The existing tests the tables of D3 name were read by their titles and, for the lines the review cites, by their text. That each fails on its mutant is for the builder to show; where one does not, a new test is written (task A3).
- "To be mapped" in D3 (N5, N9) means no test was looked for beyond `domains_test.exs`, the two gateway tests cited and a search of `router_test.exs`.
- The inventory of D4 comes from a search for `registry_put`, `set_domain` and `remove_domain` in `test/` and from the review, not from a run.
- What the HTTP server sends when the request process exits at the five-second limit (D1) was not looked up; the contract promises only that it is not one of this change's answers.
- That tracing the registry's received messages shows one call per edit in a test run alongside other tests of the same registry assumes a registry started for that test.
- That the HTTP tests run the router in the calling process, so that the key of D5 is seen, is how `test/mjolnir/api/cert_store_test.exs` is read to use its key; not run.
- The exact command of the runbook's controller rollback is cited, not restated.

## Answers to advise round 1

`reviews/2026-12-31-advise-1.md`. Each cited place was read in the code before the answer was written.

**Must change**

1. *Taken.* Fact 2 now says: on the routed path only, after the other guards, the stop needs the count and the epoch to match; without a stored domain or with routes disabled the deploy stops at once and reads neither. Fact 3 now says: omitting the four guest attributes writes `nil`; an omitted domain is inherited and an explicit `nil` clears it. D1's schedule names its path, has the epoch in steps 2 and 3, and has a sentence for the other path. Read: `deploy/runtime.ex:498–514`, `586–626`, `732–746`, `874–895`; `deploy/registry.ex:211–232`.
2. *Taken (steer 8).* D1 step 4, "Why step 4" and "What the caller of a refused step 4 gets"; condition R12; task TA4 with `Shop` and `shop`, both actions, and a start on the same directory; a spec scenario. The caller gets the 500 of a failed registry write, whose body names nothing. The other writers are bead `mjolnir-08hs.30`. Read: `registry.ex:147–163`, `190–195`, `311–336`, `402–411`; `api/validation.ex:22–36`; `api/router.ex:3012–3017`, `1751–1753`, `1778–1780`.
3. *Taken.* R5 is the direct extra under each of its two keys with no row left that names the VM; the by-name example stays under R4, and the implication is written under the table. Read: `registry.ex:273–303`; `test/mjolnir/gateway/cutover_test.exs:325–349`.
4. *Taken.* D3 gains R8 to R11 and N2 to N10, each with the existing tests that may serve; A3 lists a mutant for each. The router's scope, early authorisation, error mapping and certificate filters stay pinned, and the comparison refuses each new hunk with the operator in place of the actor or with no actor. Read: `registry.ex:153–156`, `211–247`, `256–285`, `338–381`; `runtime.ex:501–513`, `541–543`; `api/domains.ex:72–119`, `126–139`, `162–184`, `197–236`; `api/router.ex:1797–1803`, `1906–1922`; the tests the tables cite.
5. *Taken.* D5, "What is observed at the write": one call seen by a trace, the rename seam with a failure after the temporary write, the table read at the moment of the rename, the file decoded after each success and compared after each refusal, a seeded time of update. A3 names the split-call mutant, the write before the refusal and the write to disk alone. The seam is an addition to the registry's start options; it is needed because step 4 refuses an unwritable destination before the write. Read: `registry.ex:130–144`, `320–336`.
6. *Taken.* D5, "Two seams" and "The gate": a process-local key that `Domains` merges, with the three reasons production cannot reach it. TA2 and TA3 run through the router for `PUT` and `DELETE`; TA3 has the adoption, the deletion and the re-creation by another owner separately, the complete answer compared with that of the same name missing, the file, the table and the counts unchanged, nothing created, no reconciliation, a call without an actor and a Sites actor equal to the stored string. Read: `api/domains.ex:293–309`; `api/cert_store.ex:385–393`; `policy/app.ex:51–80`; `api/authz.ex:117–135`.
7. *Taken as steer 7 decides, with one `decision` reported.* D6, "The precondition of the rollout", and tasks RH, R1 and R4. The sentence on the two sticky reasons was checked against the store's design and holds (lines 409–412, 458, 266). The review asked for a guarded activation path; steer 7 decides that this change does not build one and waits for `mjolnir-08hs.24` whenever the precondition fails. `deploy.sh` has no pause before the activation, so how the second check is made is reported as a `decision`. Read: `scripts/deploy.sh:1–116`; `scripts/cutover-release.sh`; `scripts/release_control.py:280–309`; `docs/runbooks/application-releases.md:15–31`, `864–882`.
8. *Taken.* D2 point 2 names bead `mjolnir-08hs.29`; O2 links it.

**Should change**

- *D4, G1, G2: taken.* D4 names the three direct migrations and tells them from HTTP fixtures and from tests that only deploy; D3 gives the place of the new `PUT` hunk; G2 reports the known Linux failures apart from the gate.
- *The validation boundary: taken.* D1, "The order of the refusals does not change"; the proposal's journey and the spec say "at the write".
- *Rehearsal and checks: taken.* D6, "What the way back goes back to" and "Edits around a rollback"; RH0, RH1 to RH4, R2 and R4.

**Notes**

Stated once, in D1, "Exclusion, time and what a lost caller knows": the one callback of the supervised process, no bound on sync or rename, the five-second limit and the unknown outcome, the full restart, and the missing fence for a row deleted and created again. Every citation of adoption is `api/adopt.ex`. The note on which write wins for one exact key is what D1's rule gives and is not restated.
