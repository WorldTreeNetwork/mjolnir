# Design

Second text of this change, 2026-12-31, after advise round 1 (`reviews/2026-12-31-advise-1.md`, send-back, eight points) and steer 7 to 9. Written against `main` at `d9698991`; `lib/`, `test/` and `scripts/` are unchanged since `0bf37fbb`, so the line numbers are those of both. The first text of this change is commit `ce2140bc`. Its header said "second text" because it continued the count of `add-serialised-vm-stop`, of whose first text (commit `c0dcf4ca`) this change was Part A. Places amended now carry "(second text, 2026-12-31)"; the last section answers the review point by point.

Third text, 2026-12-31, after advise round 2 (`reviews/2026-12-31-advise-2.md`, send-back, seven points) and steer 10 to 13. A small amendment: only what the seven points and the three should-change items need was changed. `lib/`, `test/` and `scripts/` are still those of `0bf37fbb`. Places amended now carry "(third text, 2026-12-31)"; the section at the end answers round 2.

Fourth text, 2026-12-31, after advise round 3 (`reviews/2026-12-31-advise-3.md`, send-back, three points and three should-change items, no repeat) and point 2 of `../archive/2026-12-31-add-registry-complete-load/steer.md`. Seven edits, each marked "(fourth text, 2026-12-31)"; nothing else was re-worded. `RL` is [`add-registry-complete-load`](../archive/2026-12-31-add-registry-complete-load/design.md).

Fifth text, 2026-12-31, after advise round 4 (`reviews/2026-12-31-advise-4.md`, send-back, two points, both on R11) and steer 14 and 15. Steer 14 supersedes steer 2 for `deploy/registry.ex`: the file stays compared with `87eec25f` by permitted hunks, and the conditions R1 to R14 are divided into those whose mutants bind and those the comparison holds (D3). Places amended now carry "(fifth text, 2026-12-31)"; the last section answers round 4. One fork is reported with this text (D3, hunk P4).

Sixth text, 2026-12-31, after advise round 5 (`reviews/2026-12-31-advise-5.md`, send-back, one point and three should-change items; round 4 answered in full, P1 to P5 and the division confirmed) and steer 16. Four edits, each marked "(sixth text, 2026-12-31)": the mutant on `put`'s path, the wrapper's head, TA4's invalid record, and the answers. Nothing else was re-worded.

Seventh text, 2026-12-31, after advise round 6 (`reviews/2026-12-31-advise-6.md`, send-back, two rollout points and one should-change; round 5 answered in full, nothing against the operation, its hunks or its tests) and steer 17. D6 is rewritten and shorter: the rules of a controller rollout are `RL`'s D6 and bind here by reference. D1 to D5 are as they were, but for one sentence in D3. Places amended carry "(seventh text, 2026-12-31)".

**Steer n** means point n of [`steer.md`](steer.md) in this directory (second text, 2026-12-31: the first text cited the steer of `add-serialised-vm-stop`, before this directory had one). Every rule is stated here once (steer 5); [`proposal.md`](proposal.md), [`tasks.md`](tasks.md) and the [spec delta](specs/app-domain-edit/spec.md) cite decisions by number.

**Numbering.** D1 here is D2 of the first text of `add-serialised-vm-stop`; D3 is the part of its D8 about `registry.ex`, `domains.ex` and the router, D4 Part A of its D10, D5 the part of its D11 about these tests, D6 the part of its D12 about this deploy. D2 is this change's own. The tasks A1 to A3, TA1 to TA3, RH2 and RH3 keep the names they had there.

Words. **A** is the previous VM of a deploy, **B** the new one. **Fact n** is a numbered fact of the proposal. `RP` is `remove-elixir-gateway-parser`. **The store's design** is `openspec/changes/add-one-certificate-store/design.md`. Paths without a root are under `lib/mjolnir/`. Adoption is `api/adopt.ex`; there is no `deploy/adopt.ex` (second text, 2026-12-31: every citation says so now).

## D1. A domain edit changes the row as it is, for whoever may change it then

The rule was found sound in review 3 of `add-gateway-serving-query` (`../archive/2026-12-31-add-gateway-serving-query/reviews/2026-12-29-advise-3.md`, "Checked and sound", fourth point), with four conditions. They are steps 1, 2, 3 and 6 below. Advise round 1 of this change confirms that the rule closes the stale edit for one unambiguous app key; step 4 is for the key that is not (steer 8).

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

**The order of the refusals does not change** (second text, 2026-12-31). `Domains` keeps its checks and their order: a name that is no canonical host (400), a gateway configuration that cannot be read (503), a reserved host (409), a missing app (404), a name under no configured apex (400), and then the write (`domains.ex:75–90`). The row it reads first (`domains.ex:86`, `130`) serves only the fourth of these. So the 404 this change promises is for the policy's refusal, or a missing row, **at the write**. A request that fails an earlier check gets that check's answer, as today. (Third text, 2026-12-31; round 2 point 4.) For a former owner who sets a name under no apex, the answer depends on where the change of the row falls. The router looks the app up and applies the policy before it calls `Domains` (`api/authz.ex:117–135`), so a transfer or a deletion before that lookup gives the 404, whatever the name. After the router authorised the request and before `Domains` reads the row (`domains.ex:86`), a transfer gives the 400 of the apex check and a deletion the 404 of the missing app. After that read, both give the 400. None of these answers follows a write.

So a domain edit never writes a VM id it read earlier, never changes a row its caller may not change at that moment, and never replaces a file that is another app's. The schedule above then ends with the row naming B under the edited domain, and A stopped.

**Why the count is still raised.** A domain write on a row raises the count of the VM that row names. A deploy that displaced that VM from another app then keeps it (living requirement "An app binding cannot break routing", scenario "Another app starts using the previous VM", `openspec/specs/gateway-certs/spec.md:118`, `151–154`). Step 6 keeps that.

**Two things this repairs on the way** (second text, 2026-12-31: the first text said `put` takes every absent field as empty, which is wrong for the domain). `Registry.put/2` writes `nil` for each of the four guest attributes it is not given (`registry.ex:226–229`), and the edit gives it none of them (`domains.ex:260–271`), so today a domain edit erases `guest_kind`, `guest_pin`, `image_digest` and `image_path` (Fact 3). The domain is the one field `put` treats otherwise: omitted, it is inherited from the row; given as `nil`, it is cleared (`registry.ex:212–215`). And the URL of a microkernel app stays the one of its deploy, as today (`registry.ex:236–247`).

**Exclusion, time and what a lost caller knows** (second text, 2026-12-31; stated once, here).

- The exclusion is the one callback of the one registry process, which `Mjolnir.Deploy.Supervisor` starts and restarts (`deploy/supervisor.ex:24–29`, `registry.ex:138–185`). The table being protected is not what serialises the steps; that they are one callback is.
- Nothing bounds the time of the sync or the rename. The call has the default limit of five seconds, as `put` has (`registry.ex:93–95`). (Third text, 2026-12-31; round 2 point 6: the advice to repeat the edit was wrong.) When it passes, the call raises an exit in the calling process and the callback goes on. `Domains` does not catch the exit, which unwinds it, so the request ends without any answer of this contract, and the outcome is **unknown** to the caller: the write may still be made, complete, with its count, and this request triggers no reconciliation for it. The HTTP status says nothing either way, since the server may catch the exit and try an empty 500 (see Unverified). "Nothing was changed" holds only for an explicit error that this registry operation returned. A retry is no repair. It is a fresh authorised write, made only if the edit is still intended: the first set to X may have been committed, another allowed edit may since have set Y, and a replay of X then overwrites Y and raises the count again. The retry can itself be refused, by a name check or by the policy. Only a retry that succeeds triggers the reconciliation.
- (Third text, 2026-12-31; a finding of round 2.) A write whose caller was lost is in the row and may not be in the gateway's output. With the reconciliation enabled it stays so until the next publication trigger of `gateway/route_reconciler.ex`: the render at the controller's start; the settle renders 15, 60 and 180 seconds after it (line 36); a VM event among `vm_spawned`, `vm_started`, `vm_restored`, `vm_stopped` and `vm_dormant` (line 39); the retry of a pending publication; or another `trigger`, which every later successful domain edit makes (lines 119–156). On a quiet, settled controller none of these comes by itself, so the stale output can last. A restart of the registry alone publishes nothing.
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

*Decided (steer 2; for `deploy/registry.ex` steer 14, which supersedes it there; fifth text, 2026-12-31).* The comparison ends for `api/domains.ex`, on the condition of steer 2. `deploy/registry.ex` stays compared with `87eec25f`, with permitted hunks.

- `api/domains.ex` leaves the list in the commit that makes it call the operation (D4). Its two functions are rewritten, so nothing of it can stay pinned, and N1 to N10 bind.
- (Fifth text, 2026-12-31; steer 14. This replaces what the fourth text said here of "lifting" the file.) `deploy/registry.ex` is not lifted. It is compared with `87eec25f` outside this change's permitted hunks, which are listed below, and beside the hunks of `RL`. The comparison is built as the router's is (`veto_test.exs:66–106`): the permitted file is made from the text of `87eec25f`, each hunk put at the one place its surrounding lines name, and the whole is compared with the file. Everything outside the hunks stays pinned, and no test or mutant is owed for it.
- (Fifth text, 2026-12-31.) **The two changes' hunks, in either order.** With `RL` first, as `RL` steer 2 expects, `RL` has built that comparison with its own hunks, and this change adds its hunks to it in commit 1. With this change first, it finds the byte entry of `main`, replaces it by the comparison with its own hunks, and `RL` adds its hunks to that. One place is touched by both: the last line of `init/1`, where each puts a member into the state. There the second change's hunk is applied after the first's and has the text the first leaves as its context, as D3 already does for the two hunks of the router's `PUT`. Which case holds is read from `veto_test.exs` when the build starts, and the builder's report says which. (Seventh text, 2026-12-31; steer 17.) That is the order of commits on `main`; the order of deploys is another thing, and there `RL` is never after this change (D6). The rules L1 to L4 of `RL` D4 are `RL`'s and stay under `RL`'s tests; this change owes nothing for them. Every line number of `registry.ex` in this text is that of `main` today, the code of `0bf37fbb`, and moves by `RL`'s hunks; this is said once, here.
- The router stays compared. Its scope check, its early authorisation, its mapping of errors and the certificate store's filters remain pinned (second text, 2026-12-31). The comparison gains two permitted hunks, the two calls that pass the actor, and nothing else. The hunk of the `PUT` is applied **after** the certificate store's hunk that has the old call as its context (`veto_test.exs:519–532`), so that hunk still finds its place in the text of `87eec25f`; the new hunk's context is the text that hunk leaves. The test's list of altered routers that must not pass (`veto_test.exs:74–98`) gains, for each of the two calls, the call with the operator `%{user_id: "localhost"}` in place of the actor and the call without the actor.
- `vm.ex`, `deploy/vm_lock.ex` and `deploy/runtime.ex` stay compared exactly as they are.

**The permitted hunks of `deploy/registry.ex`** (fifth text, 2026-12-31; steer 14). Read from the code: this is what D1's operation and the `:rename` option of D5 need, and nothing else.

| | Hunk | Where on `main` | Kind |
|---|---|---|---|
| P1 | The public function `set_domain/4`, with its doc and spec | in "Public API", after `delete/2` (`registry.ex:109–113`) | added |
| P2 | `init/1`: the state gains the rename function, read from the start options, by default `File.rename/2` | the last line of `init/1` (`:143`) | changed, one line |
| P3 | The `handle_call` clause of the operation: the six steps of D1 | among the clauses, after that of `put` (`:147–163`) | added |
| P4 | `write_atomic`: `write_atomic/2` keeps its head and calls `write_atomic/3` with `File.rename/2`; `write_atomic/3` has today's body with the rename of `:329` made by the function it is given. (Sixth text, 2026-12-31.) The head of `:320` stays letter for letter and its body says `_ = app_name`, so that the name it binds raises no new warning; the body of today is reused as it stands around `:329`. The wrapper returns what `/3` returns | `:320–336` | changed |
| P5 | A private function that reads and decodes the stored record for step 4, without putting it into the table | in "Internals" | added |

Not touched, and so pinned: the rest of `init/1` with the load (`:131–141`); the clauses of `put`, `get`, `list`, `delete` and `generation` (`:147–186`), so that `put` goes on calling `write_atomic/2` and renames by `File.rename/2`; `build_entry/3` and `stored_url/2` (`:211–247`); `bump/2`, `displacement/3`, `names_vm?/2` and the extras (`:249–303`); `canonical/1`, `safe_slug/1`, `record_path/2` (`:305–317`); `entry_to_json/1` and `entry_from_map/1` (`:338–381`); `load_from_disk/2` and `load_one/2` (`:383–411`). `load_one/2` is not changed to share P5.

The operation calls these unchanged helpers: `lookup/2` (`:190–195`), `record_path/2`, `entry_from_map/1`, `entry_to_json/1` through the writer, and `bump/2` with `canonical/1`. The helpers are held by the comparison; that the operation uses them rightly is tested through the operation's own mutants. It does not call `build_entry/3`, `stored_url/2` or `displacement/3`.

The comparison test holds altered files that must not pass, as the router's does (`veto_test.exs:74–98`): the clause of P3 without its step 1; a hunk at another place; a file that is longer; and **one alteration outside the permitted hunks**, which is the review's of round 4: the `when` guard of `entry_from_map/1` removed and its key pattern kept (`registry.ex:357–358`), under which a record with every key and a string for its time of update would become a row.

*The escape, stated once* (steer 14). If the builder cannot write the operation without changing a function listed above as not touched, that function's conditions return with their mutants, as the fourth text had them, and the builder reports it before going on.

*Hunk P4 is the one place where the division is not clean, and is reported as a fork.* `put` writes through `write_atomic/2`, whose body P4 changes. Written here: the writer is changed code, so its conditions bind (R7 below), tested through the operation and by one mutant of `put`'s path; the handler of `put` is not touched. (Sixth text, 2026-12-31; steer 16; round 5 point 1.) The comparison holds only what the handler does with the writer's answer (`:151–161`). What the wrapper answers is inside P4 and binds. *Not chosen: a second writer for the operation alone, with `write_atomic/2` byte-equal.* The division would be clean and twelve lines would exist twice. *Not chosen: `put`'s handler passing the state's function.* It widens the hunks to the handler of `put`.

**The division of R1 to R14** (fifth text, 2026-12-31; steer 14). "Binds": the condition describes the new operation or code a hunk changes, and each of its mutants fails a test in commit 1. "Held": no permitted hunk touches the code that implements it, the comparison holds it, and no test is owed; a test the builder adds is welcome. The table of conditions below is kept as it was; this table says which of its rows still ask for anything.

| | Class | Why |
|---|---|---|
| R1 | for `put`: held. For `set_domain/4`: binds | `put`'s clause and `bump/2` are not touched; step 6 of the operation is P3 |
| R2 | held | `bump/2`, `canonical/1` and the `generation` clause are not touched. The operation's use of `bump/2` is under R1 |
| R3 | held | `displacement/3` and `put`'s clause; the operation computes no displacement |
| R4, R5, R10 | held | `names_vm?/2` and the extras; the operation does not call them |
| R6 | binds | the epoch and the empty counts are made on the line P2 changes (`:143`). The `generation` clause is held |
| R7 | for `put`'s order of file, table and count: held. For `set_domain/4`: binds. For the writer: binds | `put`'s clause is not touched; P3; P4 |
| R8 | held | `build_entry/3`; the operation does not call it. That the operation keeps or replaces the domain is under "What the operation writes" below |
| R9 | held | `displacement/3` and `put`'s clause |
| R11 | held, with what a start admits, the types of a record and the missing owner | `entry_to_json/1`, `entry_from_map/1`, `load_from_disk/2`, `load_one/2`. What the operation's own write puts into the file is under "What the operation writes" below |
| R12 | binds | step 4 is new (P3, P5) |
| R13 | held | the `get` clause. That the operation finds its row by the exact name is under R12 |
| R14 | held | the `list` clause |

Mutants that must be caught, in commit 1, for the conditions that bind:

- R1, the operation: `set_domain/4` without the count; the count raised under the id as given and not through `bump/2`, on a row whose VM id is in the other spelling.
- R6: a fixed epoch; a start that does not begin with empty counts. Candidate: `cutover_test.exs:494`.
- R7, the operation: the table changed before the rename in `set_domain/4`; the rest is the list of "The order test".
- R7, the writer: the sync omitted; a failed rename leaving the temporary file; and, on `put`'s path, the wrapper `write_atomic/2` discarding a failed result of `/3` (sixth text, 2026-12-31; round 5 point 1: this replaces "`write_atomic/2` not renaming by `File.rename/2`", which a successful `put` could not tell from the mutant that matters). The first two are seen through the operation. For the third: an app is stored on A; `<app>.json.tmp` is made a directory; `put` writes B. The call returns the error it returns today, and the file's bytes, the row read back and the counts of A and of B are those of before. The existing test of a successful rename by `put` stays (`test/mjolnir/deploy/registry_test.exs:147–150`).
- R12: step 4 removed; step 4 comparing the file's name without regard to case; the operation looking its row up without regard to case, on the case of TA4; step 4 comparing the name in the file without decoding the file by the start's reader, on TA4's invalid record (sixth text, 2026-12-31).
- *What the operation writes and what it leaves* (D1, step 5): the row built anew from the domain, so that the four guest fields are lost; the URL changed; the VM id, the owner, the port, the release or the stateful flag changed; the time of update left; a set that stores no domain; a removal that leaves the domain.
- The action guard, the order inside the callback and the failed rename: the list of "The order test".

**The condition.** (Fifth text, 2026-12-31: for `deploy/registry.ex` this now reads "in the commit that adds a hunk, each condition that binds"; for `api/domains.ex` it stands as written.) In the commit that lifts the comparison for a file, each condition that file guards has a test of its own, and the builder's report shows for each a mutant that the test catches. A mutant is one named edit of that commit's code, made in the working tree and never committed; the report gives the mutant, the test and the line of its failure. An existing test serves where it already fails on the mutant; the tables name the candidates by file and line, and the report says which were used (second text, 2026-12-31; steer 9).

**A test line binds by the mutants it must catch, not by how it observes** (third text, 2026-12-31; steer 12; stated once, here). For every rule of this change that guards a write, a route or an authorisation, this design gives the rule and a list headed "Mutants that must be caught". Each mutant of a list fails a test in the commit that introduces the rule or lifts the comparison for its file. The builder chooses the observation: a trace of the registry process, local function traces, the seams of D5, or another. The report shows each mutant caught, and the code review (G3) checks that. Where this text describes a way of observing, it is a suggestion and binds nobody. The lists for R1 to R12 and N1 to N8 and N10 are in task A3, one line per condition, as before; the lists the third text adds stand below, each under its rule, and A3 cites them. (Fifth text, 2026-12-31: of R1 to R14 only the conditions that bind keep a list, and those lists are in "The division" above; A3 cites them.)

**The conditions `deploy/registry.ex` guards** (fifth text, 2026-12-31: which of them bind is in "The division" above; the column of existing tests matters only for those) (second text, 2026-12-31: R5 changed, R8 to R12 added; third text, 2026-12-31: the candidates of R1 to R3, R5, R10 and R11 corrected, R13 and R14 added):

| | Condition | Where | Existing test that may serve |
|---|---|---|---|
| R1 | A write raises the count of the VM its row names, once | `registry.ex:153–154`, `249–254`; for `set_domain/4`, D1 step 6 | none: `test/mjolnir/gateway/cutover_test.exs:478` synthesises the increment. An assertion on the registry itself |
| R2 | The count is kept per canonical id, so both spellings of one VM share it | `registry.ex:185`, `250`, `305` | none: `cutover_test.exs:861` exercises the live IP. An assertion on the registry itself, with both spellings of one id |
| R3 | The displacement gives the row that was replaced and that VM's count at the write | `registry.ex:155`, `256–269` | none: `cutover_test.exs:175` substitutes the displacement. An assertion on the registry itself, with unequal counts of the two VMs |
| R4 | `named` is true when another row names the displaced VM. The by-name extra belongs here: see below | `registry.ex:273–277` | `cutover_test.exs:387`; by name, `:337–349` |
| R5 | `named` is true when a configured extra names the displaced VM by its id, under the key `:vm_id` and under the key `"vm_id"`, with no row left that names it | `registry.ex:279–295` | `cutover_test.exs:316`; `:782` forces `named` and does not serve. An assertion on the registry itself |
| R6 | A registry that restarted has another epoch and a zero count | `registry.ex:143`, `184–186` | `cutover_test.exs:494` |
| R7 | The table and the count change only after the file is in place | `registry.ex:151–154`; D1 step 6 | none |
| R8 | A `put` that omits the domain inherits the row's; one that gives `nil` clears it; one that gives a name stores that name | `registry.ex:212–215` | `test/mjolnir/deploy/runtime_registry_integration_test.exs:87–110`, `112–124`, `126–134`, `136–144`; the clear has none |
| R9 | The displacement carries the domain the write stored and the registry's epoch | `registry.ex:155`, `268` | none that reads the two members |
| R10 | `named` compares canonical ids, for a row and for an extra | `registry.ex:275`, `285` | none: `cutover_test.exs:861` exercises the live IP. An assertion on the registry itself, with mixed spellings of the id |
| R11 | The domain, the port, the owner, the VM id, the URL, the stateful flag and the four guest fields are in the file and come back at a start | `registry.ex:338–381` | `test/mjolnir/deploy/registry_test.exs:49`, `:169`, `:301`, `:327`; `runtime_registry_integration_test.exs:146–159`; the owner has none; `registry_test.exs:49` checks the stateful flag in the JSON only, so `true` is checked after a start too |
| R12 | A domain edit is refused when the file is not that app's (D1 step 4) | new | new |
| R13 | `get/1` answers by the exact app name: a name that differs from a stored one only in case is not found | `registry.ex:165–173` | none |
| R14 | `list/0` gives every row, each with its own fields | `registry.ex:175–178` | none: `test/mjolnir/deploy/registry_test.exs:114–121` compares names only and cannot be the test |

*R5 and the by-name extra* (second text, 2026-12-31; round 1 point 3). An extra that names an app resolves to a VM only through a row of that app (`registry.ex:297–301`). For it to resolve to the displaced VM, a row must still name that VM, and then R4 is already true. So resolving an extra by app name can never change `named`, and a mutant that drops it cannot be caught: none is asked for. The example `cutover_test.exs:337–349` stays, as an example of R4. R5 is shown with extras that give the VM id directly, where no remaining row names the VM, so that the extra alone decides.

*R11, what a start admits* (fourth text, 2026-12-31; round 3 point 2. Fifth text, 2026-12-31; steer 14 and 15: **held by the comparison**; nothing below is owed a test). R11 is about the fields of a committed record. Which files and records become rows at a start is a condition of its own, and it guards a route and an authorisation: a row with a domain, a port and a VM contributes a desired route that can be published if the routing checks pass (`gateway/routes.ex:90–111`; fifth text, 2026-12-31: it said "is routed"), and a row's owner may edit it (`policy/app.ex:61–76`). R11 therefore also holds these three:

- only a file whose name ends in `.json` is loaded (`registry.ex:387`). A write that was cut after its sync and before its rename leaves a complete `<app>.json.tmp` (`registry.ex:318`, `325–329`), and that is no row;
- a record without one of the required fields, the app name, `release_snapshot` or the time of update, is no row, whatever else it holds (`registry.ex:356–358`, `378–380`);
- a valid record without an owner key loads with no owner (`registry.ex:370`), so that it is closed to users.

Examples of what the comparison holds (fifth text, 2026-12-31: the fourth text asked a test for each; none is owed now):

- R11: a loader that accepts a `.json.tmp` file; a loader that accepts a record missing a required field, with a domain, a port and a VM in it; a loader that gives a missing owner key the id of a user; and, from round 4, the type guard of a record removed with its key pattern kept (`registry.ex:357–358`), which the comparison test names among its altered files.

Candidates, as far as reading shows (fifth text, 2026-12-31: kept as a record; nothing depends on them). `test/mjolnir/deploy/registry_test.exs:240–256` gives a record without `release_snapshot` and expects no row: it fails on the second mutant when the field dropped from the requirement is that one, and not for the other two fields, and its record has no domain, port or VM. `:213–238` is about a file that is not JSON and fails on none of the three. `:357–377` loads an old record without an owner key and asserts nothing about the owner: it does not fail on the third. Nothing in that file starts a registry beside a `.json.tmp` file (`:147–150` looks only for its absence after a write): the first has no candidate.

*Where this meets `RL`.* This change only pins what a start admits as a row; what a start does about a file it did not admit is `RL`'s rule (a skipped `.json` file makes the load incomplete, a `.json.tmp` file is not looked at and does not), and the two say the same of every file.

*R13 and R14, the registry's reads* (third text, 2026-12-31; round 2 point 2. Fifth text, 2026-12-31; steer 14: **held by the comparison**; the two mutants below are examples of what it holds, and no test is owed). These two guard an authorisation and a route. The deploy's authorisation reads the row by `get` (`api/authz.ex:149–168`): a `get` that lowercased its key would answer one owner's `Shop` with another owner's `shop`. The publication and the lookup of a certificate's app read `list` (`gateway/publisher.ex:688–699`, `gateway/routes.ex:91–102`, `api/certs.ex:145–154`): a dropped row removes a route, and two swapped domains give a certificate to the wrong owner, while `get` and a restart stay right. The case of R14 has two rows with two distinct owners, domains, ports and VMs, and the whole list is compared as a set, whatever its order.

Examples of what the comparison holds (fifth text, 2026-12-31: no test is owed):

- R13: the public `get` lowercasing its key, where only `shop` is stored and the missing `Shop` is asked for (fourth text, 2026-12-31: the third text had the two the other way round, and lowercasing `shop` changes nothing).
- R14: `list` dropping one row; `list` giving two rows each other's domain.

Why R8 matters to a stop: a redeploy gives no domain, and a `put` that did not inherit it would leave the row without one, so the deploy would take the immediate stop of Fact 2 instead of asking (`runtime.ex:501–513`, `541–543`).

**The conditions `api/domains.ex` guards** (second text, 2026-12-31: N2 to N10 added; third text, 2026-12-31: a candidate for N5, N9 widened):

| | Condition | Where | Existing test that may serve |
|---|---|---|---|
| N1 | A domain write names no VM but the one the current row names, and raises that VM's count | D1, steps 5 and 6 | none |
| N2 | The write is made for the actor given and for the action of the function: `:set_domain` from the set, `:remove_domain` from the removal; without an actor nothing is read | D1, "The callers" | none |
| N3 | A name that is no canonical host is refused before anything is read | `domains.ex:75` | `cutover_test.exs:1862–1867` |
| N4 | The reserved hosts and the apexes come from one checked snapshot of the gateway's configuration | `domains.ex:197–217` | `cutover_test.exs:1850–1860`; `test/mjolnir/gateway/controller_certs_test.exs:335–346` |
| N5 | A configuration that cannot be read refuses, and nothing is written | `domains.ex:207–213`, `219–226`, `233–234` | `test/mjolnir/gateway/no_answer_test.exs:205–219`, an HTTP fixture: 503 before the lookup and the write |
| N6 | A reserved host is refused, and nothing is written | `domains.ex:85`, `228–232` | none: `controller_certs_test.exs:61–74` tests the admission of a deploy |
| N7 | A name under no configured apex is refused, and nothing is written | `domains.ex:87`, `113–114` | `test/mjolnir/api/domains_test.exs:85–94`; `controller_certs_test.exs:335–344` |
| N8 | The reconciliation is triggered once after a write that succeeded, and not after a refusal or a failed write | `domains.ex:90`, `133` | `domains_test.exs:62–83`, `103–113` |
| N9 | The app list carries each row's owner, which the router's filter of the app list and of the certificate list use, and each row's own domain, port and VM | `domains.ex:167–183`; `router.ex:1797–1803`, `1906–1922` | none found |
| N10 | The order of the refusals of D1: canonical name, configuration, reserved host, missing app, apex, write | `domains.ex:75–90` | none for the whole order |

*N9* (third text, 2026-12-31; round 2 point 2). N9 carries the associations of R14 to the two answers. Its case has two ordinary owners and two hosts that are no alias of each other: each owner sees their own app, with its own domain, port and VM, and their own certificate, and neither sees the other's; the owner is not in the response. A test made as the operator passes the filter by and cannot be the test.

Mutants that must be caught:

- N9: the owner left out of the app list; a row dropped from the app list; two rows of the app list given each other's domain; the filter of the app list removed; the filter of the certificate list removed.

**The order test** of steer 3 is the order of D1's six steps, observed at the write itself (second text, 2026-12-31; round 1 point 5). It lands in the commit that adds the hunks to `registry.ex` (fifth text, 2026-12-31: it said "lifts"). (Third text, 2026-12-31; steer 12; round 2 point 1.) The rule is D1's: the lookup, the policy, the identity read, the temporary file written and synced, the rename, the table, the count, in that order and in one callback. D5 suggests a way to see it, which does not bind.

Mutants that must be caught:

- (fourth text, 2026-12-31; round 3 point 1) the registry accepting `:list`, or any action outside the two, with a nonempty domain. The policy allows the collection action `:list` to every user with a binary id, whoever owns the row (`policy/app.ex:54–59`), so a registry without step 1 lets a non-owner write. The case is TA1's: an ordinary non-owner, such as `%{user_id: "bob"}` against Alice's app, an existing app, a matching file (fifth text, 2026-12-31: not the Sites actor, whom the policy refuses before `:list` and who would hide the mutant);
- the policy applied before the row is looked up, so that the operator creates or passes a missing row;
- the policy and the identity check swapped (steps 3 and 4);
- the file written before the policy refuses;
- the sync omitted;
- the table changed before the rename;
- the count raised before the rename;
- the read and the policy in one call and the write in a second (the split call, kept);
- the file written from a row read before the call;
- the file written and the table left;
- anything left changed by a rename that fails after the temporary file was written (the failed rename, kept).

*The combined denial and conflict*, for both actions. A request by the owner of `Shop` passes the router's authorisation and is held; `Shop` is given to another owner; then `shop` is committed, so that the file holds `shop`; the request is released. The former owner gets the complete answer of a missing app, the 404, and not the 500 of step 4; nothing is written. It is the case on which the swapped checks fail.

The order of the stop's own conditions is not this change's to assert: the files that hold it stay under the byte comparison.

*Not chosen: compare against a new base commit with permitted hunks.* Steer 2. (Fifth text, 2026-12-31: for `registry.ex` steer 14 chooses permitted hunks on the same base, `87eec25f`; a new base commit stays not chosen.)

## D4. Order of commits

One invariant binds, not a list (steer 5): **every commit compiles with no warning that is not in `openspec/changes/archive/2026-12-31-remove-elixir-gateway-parser/logs/warnings-4acf8ce9.txt`, and passes the gateway, deploy and API suites on its own. A test, a fixture or a caller is changed in the commit that breaks it.** A missing entry in the inventories below is a should-change of the review.

1. `Registry.set_domain/4` and the start option of D5; TA1 and TA4 at the registry; the tests of the conditions that bind (D3, "The division"; fifth text, 2026-12-31: the fourth text said R1 to R14) and the order test (D3). No caller yet. *Breaks:* the comparison of `deploy/registry.ex` in `veto_test.exs`, which gains the hunks P1 to P5; when this change is first, the byte entry of `veto_test.exs:22–30`, which that comparison replaces.
2. `Domains` and the router call it and pass the actor; the override of D5; TA2, TA3, TA4 through the API, and the tests of N1 to N10. *Breaks* (second text, 2026-12-31: the direct callers are named, and told apart from the rest):
   - the entry `api/domains.ex` in `veto_test.exs:22–30`, and the router comparison, which gains the two hunks in the order D3 gives;
   - **direct callers of `Domains` that give it a `registry_put` or no actor**, which are migrated: `test/mjolnir/api/domains_test.exs:28–117` (its fake registry and the set and remove tests), `test/mjolnir/gateway/controller_certs_test.exs:335–344`, `test/mjolnir/gateway/cutover_test.exs:1855–1865`;
   - **HTTP fixtures that set or remove a domain through the router**, which need no actor of their own and change only where they replace the registry write: `test/mjolnir/api/router_test.exs`, `cert_store_test.exs`, `test/support/old_cert_path.ex`, `test/support/gateway_cutover.ex`, and `test/mjolnir/gateway/no_answer_test.exs:205–219` (third text, 2026-12-31: it was listed below, among the tests that only deploy);
   - **tests that only deploy** (`cutover_paths_test.exs`, the rest of `no_answer_test.exs`, `path_split_test.exs`, `serving_query_test.exs` and the rest of `cutover_test.exs`) give `registry_put` to the deploy, not to `Domains`, and are not touched. One of them that edits a domain belongs to one of the two groups above.

## D5. Tests

A rule that guards a registry write has a test that fails when the rule is broken; the task names the wrong implementation. No race is forced with a sleep. No test of this change needs the gateway binary.

**Two seams, and why production cannot reach them** (second text, 2026-12-31; round 1 points 5 and 6).

- *The registry's rename.* `Registry.start_link/1` takes an option `:rename`, a function of the temporary and the final path, by default `File.rename/2` (`registry.ex:329`). (Fifth text, 2026-12-31: it reaches the operation's write alone; `put` keeps `File.rename/2`, D3, hunk P4.) A test gives one that records its call, reads the table of the process it runs in, and returns an error or renames. (Third text, 2026-12-31; round 2 point 3: the reason given before was wrong.) The option forces that failure deterministically. Step 4 reads and decodes the destination and never tests whether it can be written: a readable record in a directory that refuses a new file passes step 4 and fails when the temporary file is opened, and a filesystem can fail a rename after the sync (`registry.ex:325–334`). A test cannot arrange the second of these on a disk at will. In production the supervisor starts the registry with no options (`deploy/supervisor.ex:24–29`), and nothing reads the option from the configuration.
- *The edit's ops, in the process of the request.* `Domains` merges into its defaults the map under the key `:mjolnir_domain_ops` of the calling process's dictionary, and then the `:ops` option (`domains.ex:293`), as `Mjolnir.API.CertStore` does with its own key (`api/cert_store.ex:392`). The router calls `Domains` with the actor alone, so this is the only way a test reaches the edit that a real request makes. A test puts the key in the process that then calls the router. (Third text, 2026-12-31; round 2 point 3: two of the three reasons given before were wrong.) The boundary in production is this. No code under `lib/` writes that fixed key, which a test asserts by reading the sources, and none maps data of a request or of the configuration to it. A process dictionary is written only by its own process, so no other process can set the key for a request. And the supervisor gives the registry no `:rename`. Nothing is claimed about a fresh process for each request, nor about request data staying out of process dictionaries: a deploy puts its connection under `:deploy_conn` (`api/router.ex:2962–2968`), and the HTTP server may use one connection process for several requests (see Unverified).

**The gate.** Through that key the test replaces `registry_get` with a function that makes the real read, tells the test, and waits to be released, and `reconcile` with one that counts. The request has then passed the router's authorisation and made its first read (`domains.ex:86`, `130`), and has not written. (Third text, 2026-12-31; round 2 point 4.) For a transfer or a deletion that must fall before that read (D1, "The order of the refusals"; TA5), the function tells the test and waits **before** it makes the real read: the request has then passed the router's authorisation and has read nothing in `Domains`.

**A suggested way to observe the write** (the order test and TA1; third text, 2026-12-31: a suggestion, which binds nobody. What binds is the mutant lists of D3 and of task A3, steer 12):

- *One callback.* The test traces the messages the registry receives during one edit (`:erlang.trace/3`, `:receive`): exactly one call arrives, the edit's. A version that reads and writes in two calls fails here, whatever its results.
- *The row before the policy.* The operator on a missing row gets `not_found`, no file appears and the rename is not called.
- *The policy before the file.* After a refusal the rename was called zero times, no temporary file is left, and the file's bytes are those of before.
- *The file before the table and the count.* At the moment of the rename the table still holds the old row. When the rename then fails, after the temporary file was written, the row read back, the count and the file's bytes are those of before, and the temporary file is gone.
- *What is on disk.* After each success the file decodes to exactly the row the call returned and the row a read returns. After each refusal the bytes are unchanged. So a write that reaches only the disk, a write from an older row, and a write made before a refusal all fail.
- *Inside the callback* (third text, 2026-12-31). End states and a count of calls do not show a sync left out, a count raised early, or two checks in the other order. A trace of the registry process with local function traces of the lookup, the policy, the read of the file, the sync, the rename, the table insert and the count shows their order within the one callback.
- *Time.* The row is seeded with the time of update `1` (`registry.ex:230` takes it); the edit must leave a later one. No test waits for the clock's second to pass.

## D6. Rehearsal, rollout and the way back

*(Seventh text, 2026-12-31; steer 17: rewritten. The earlier texts stated the certificate-store precondition, the second read and the checks of a rollback here; round 6 found two of them behind what `RL` had since decided.)*

**The rules of the rollout are the plan's.** "The plan" below is [`../archive/2026-12-31-add-registry-complete-load/rollout-plan.md`](../archive/2026-12-31-add-registry-complete-load/rollout-plan.md), in the text accepted there (steer 17; steer 21 of that directory moved them out of that change's D6, which this paragraph named before). Nothing is deployed before the plan is accepted. This rollout takes from it, by reference and without restating:

- the certificate-store precondition, with its second read made while the deploy driver is stopped and under a time limit, and the read before a restart that has no build;
- the registry precondition, that is the base line check, and what a finding does;
- the hold over every registry write;
- the table "After the deploy";
- the base line, and that a rollback after the hold has ended takes its own;
- the deploy command.

Where the plan says R0 to R4, the lines of this change's tasks with those names are meant. Where it names the test redeploy of its R3, this change's test edit stands in: it is the one registry write the hold allows, it runs only in the table's row for a clean verified candidate, it ends as the plan's "The end of a test step" says, and the base line advances only by what it wrote. In a returned release it would be the earlier code's edit, which proves nothing and erases the guest fields (Fact 3).

**Order** (steer 1, steer 17). After A3 of `RP` is done and recorded (`../archive/2026-12-31-remove-elixir-gateway-parser/rollout.md`, A2; its `tasks.md`, A3), never in its place. `RL` is deployed before this change, or in the same controller deploy; this change is not deployed first. `ST` comes after both. In one deploy with `RL`, the lines of both rollouts are read together: one hold, one activation, and the two exceptions to the hold, `RL`'s test redeploy and this change's test edit, each recorded.

**The test edit, and what it records.** On the owner's test app the domain is set to the value it has. The row is recorded before and after: only the time of update differs. The publication that follows is confirmed.

**The way back.** Nothing on disk changes shape (D2, point 5). So the way back is the controller release that was live at R0, and it reads every row this change wrote. That release is the one A3 of `RP` left only when nothing was deployed between A3 and R0; with `RL` deployed before, it is the release that holds `RL` (fifth text, 2026-12-31). The rehearsal's way back is made against a release of the target's commit, and is repeated against the real target before R1 when that commit was not known at the rehearsal.

**Edits after a rollback** (second text, 2026-12-31). The release before this change erases the four guest fields at every domain edit (Fact 3) and has the race of D1. The hold keeps domain edits out until the rollback's checks are done. After it, a domain edit of a microkernel app is followed by a redeploy of that app.

**The rehearsal.** The gateway is not deployed by this change. The previous VM of the rehearsal is a stand-in process, as in the `RP` rehearsal: the test VM has no KVM. (Third text, 2026-12-31; round 2 point 5.) So a deploy of the rehearsal is no HTTP deploy, which cannot be given a stand-in spawn (`api/router.ex:2973–2980`). It is `Mjolnir.Deploy.Runtime.start/4` called in the running release with `spawn`, `get_ticket` and `exec` replaced, as `../archive/2026-12-31-remove-elixir-gateway-parser/rehearsal.md:56` records, and on the microkernel path, whose write carries the four guest fields (`deploy/runtime.ex:252–296`); the Linux path gives none of them and so clears them (`409–466`). The guest metadata given to it equals the seeded. The domain edits of the rehearsal are HTTP requests. A redeploy changes A to B and may change the release and the URL, so each edit is compared with its own row of just before, and B with what the deploy was given. (Fourth text, 2026-12-31.) B's URL is not given to the start: it is `https://` and the stored domain (`deploy/registry.ex:236–247`), and is compared with that and with the URL the deploy returned. The lines are in the tasks.

## Unverified

Read from the code and the reviews, not run.

- (Fifth text, 2026-12-31.) That the operation can be written inside the hunks P1 to P5 was reasoned from the code, not built; the escape of D3 is for the case that it cannot. That each hunk can be placed by its surrounding lines in the text of `87eec25f`, and that the shared line of `init/1` takes both changes' hunks one after the other, was not tried.
- The existing tests the tables of D3 name were read by their titles and, for the lines the review cites, by their text. That each fails on its mutant is for the builder to show; where one does not, a new test is written (task A3).
- (Third text, 2026-12-31.) The candidate of N5 is the review's and was read here (`no_answer_test.exs:205–219`). No existing test was found for N9, R13 or R14; none was looked for beyond `domains_test.exs`, `registry_test.exs`, the gateway tests cited and a search of `router_test.exs`.
- (Third text, 2026-12-31.) That each mutant of the lists of D3 can be caught was not tried. Steer 12 leaves the observation to the builder; a mutant that no observation catches is reported, not dropped.
- The inventory of D4 comes from a search for `registry_put`, `set_domain` and `remove_domain` in `test/` and from the review, not from a run.
- (Third text, 2026-12-31.) What the HTTP server does when the call exits at the five-second limit (D1), and that it may use one connection process for several requests (D5), is the review's reading of Bandit 1.14.1 (`mix.lock:2`; its `lib/bandit/pipeline.ex:57–59`, `271–283`, `lib/bandit/http1/handler.ex:23–54`), not looked up here. The contract promises only that the status is no answer of this change and proves nothing about the write.
- That tracing the registry's received messages shows one call per edit in a test run alongside other tests of the same registry assumes a registry started for that test.
- That the HTTP tests run the router in the calling process, so that the key of D5 is seen, is how `test/mjolnir/api/cert_store_test.exs` is read to use its key; not run.
- The exact command of the runbook's controller rollback is cited, not restated.

## Answers to advise round 1

`reviews/2026-12-31-advise-1.md`. Each cited place was read in the code before the answer was written.

**Must change**

1. *Taken.* Fact 2 now says: on the routed path only, after the other guards, the stop needs the count and the epoch to match; without a stored domain or with routes disabled the deploy stops at once and reads neither. Fact 3 now says: omitting the four guest attributes writes `nil`; an omitted domain is inherited and an explicit `nil` clears it. D1's schedule names its path, has the epoch in steps 2 and 3, and has a sentence for the other path. Read: `deploy/runtime.ex:498–514`, `586–626`, `732–746`, `874–895`; `deploy/registry.ex:211–232`.
2. *Taken (steer 8).* D1 step 4, "Why step 4" and "What the caller of a refused step 4 gets"; condition R12; task TA4 with `Shop` and `shop`, both actions, and a start on the same directory; a spec scenario. The caller gets the 500 of a failed registry write, whose body names nothing. The other writers are bead `mjolnir-08hs.30`. Read: `registry.ex:147–163`, `190–195`, `311–336`, `402–411`; `api/validation.ex:22–36`; `api/router.ex:3012–3017`, `1751–1753`, `1778–1780`.
3. *Taken.* R5 is the direct extra under each of its two keys with no row left that names the VM; the by-name example stays under R4, and the implication is written under the table. Read: `registry.ex:273–303`; `test/mjolnir/gateway/cutover_test.exs:325–349`.
4. *Taken.* (Fifth text, 2026-12-31: of the R conditions, those held by the comparison owe no mutant any more; steer 14.) D3 gains R8 to R11 and N2 to N10, each with the existing tests that may serve; A3 lists a mutant for each. The router's scope, early authorisation, error mapping and certificate filters stay pinned, and the comparison refuses each new hunk with the operator in place of the actor or with no actor. Read: `registry.ex:153–156`, `211–247`, `256–285`, `338–381`; `runtime.ex:501–513`, `541–543`; `api/domains.ex:72–119`, `126–139`, `162–184`, `197–236`; `api/router.ex:1797–1803`, `1906–1922`; the tests the tables cite.
5. *Taken.* D5, "What is observed at the write": one call seen by a trace, the rename seam with a failure after the temporary write, the table read at the moment of the rename, the file decoded after each success and compared after each refusal, a seeded time of update. A3 names the split-call mutant, the write before the refusal and the write to disk alone. The seam is an addition to the registry's start options; it is needed because step 4 refuses an unwritable destination before the write (third text, 2026-12-31: that reason was wrong, and the list of observations no longer binds; D5 and D3 as amended). Read: `registry.ex:130–144`, `320–336`.
6. *Taken.* D5, "Two seams" and "The gate": a process-local key that `Domains` merges, with the three reasons production cannot reach it (third text, 2026-12-31: two of them were wrong; D5 has the boundary). TA2 and TA3 run through the router for `PUT` and `DELETE`; TA3 has the adoption, the deletion and the re-creation by another owner separately, the complete answer compared with that of the same name missing, the file, the table and the counts unchanged, nothing created, no reconciliation, a call without an actor and a Sites actor equal to the stored string. Read: `api/domains.ex:293–309`; `api/cert_store.ex:385–393`; `policy/app.ex:51–80`; `api/authz.ex:117–135`.
7. *Taken as steer 7 decides, with one `decision` reported.* D6, "The precondition of the rollout", and tasks RH, R1 and R4. The sentence on the two sticky reasons was checked against the store's design and holds (lines 409–412, 458, 266). The review asked for a guarded activation path; steer 7 decides that this change does not build one and waits for `mjolnir-08hs.24` whenever the precondition fails. `deploy.sh` has no pause before the activation, so how the second check is made is reported as a `decision`. Read: `scripts/deploy.sh:1–116`; `scripts/cutover-release.sh`; `scripts/release_control.py:280–309`; `docs/runbooks/application-releases.md:15–31`, `864–882`.
8. *Taken.* D2 point 2 names bead `mjolnir-08hs.29`; O2 links it.

**Should change**

- *D4, G1, G2: taken.* D4 names the three direct migrations and tells them from HTTP fixtures and from tests that only deploy; D3 gives the place of the new `PUT` hunk; G2 reports the known Linux failures apart from the gate.
- *The validation boundary: taken.* D1, "The order of the refusals does not change"; the proposal's journey and the spec say "at the write".
- *Rehearsal and checks: taken.* D6, "What the way back goes back to" and "Edits around a rollback"; RH0, RH1 to RH4, R2 and R4.

**Notes**

Stated once, in D1, "Exclusion, time and what a lost caller knows": the one callback of the supervised process, no bound on sync or rename, the five-second limit and the unknown outcome, the full restart, and the missing fence for a row deleted and created again. Every citation of adoption is `api/adopt.ex`. The note on which write wins for one exact key is what D1's rule gives and is not restated.

## Answers to advise round 2

(Third text, 2026-12-31.) `reviews/2026-12-31-advise-2.md`; steer 10 to 13. Each cited place was read in the code before the answer was written.

**Must change**

1. *Taken as steer 12 decides.* D3, "A test line binds by the mutants it must catch", and under "The order test" the rule with its list: the swapped checks, the omitted sync and the early count are added; the split call and the failed rename are kept; the combined denial and conflict is a case for both actions (TA3, a spec scenario). D5's observations are a suggestion and say so. The review asked that a trace of the registry process be required; steer 12 decides that the method is the builder's, so the trace is suggested, not required. Read: `registry.ex:147–163`, `320–336`.
2. *Taken.* (Fifth text, 2026-12-31: R13 and R14 are held by the comparison now, steer 14; N9 binds.) R13 and R14 with their mutants, the case with two distinct owners, domains, ports and VMs, and N9 with the same associations. `registry_test.exs:114–121` is named as no test of R14. Read: `registry.ex:165–178`; `api/authz.ex:149–168`; `gateway/publisher.ex:688–699`; `gateway/routes.ex:91–102`; `api/certs.ex:145–154`; `api/router.ex:1797–1803`, `1906–1922`.
3. *Taken (steer 13).* D5, "Two seams": the rename option forces the failure deterministically; the boundary of the key is that nothing in production writes it or maps data to it, that no other process can set it, and that the supervisor gives no rename option. The claims of a fresh process and of no request data in a dictionary are withdrawn. Read: `registry.ex:320–336`; `api/router.ex:2962–2968`; `deploy/supervisor.ex:24–29`.
4. *Taken (steer 13).* The Sites actor gets `:not_found` in a direct registry call, and the scope denial of HTTP stays (TA1, the spec scenario). D1, "The order of the refusals", D5, "The gate", TA5 and the last name-check scenario put the transfer or the deletion after the router's authorisation and before the read of `Domains`, gated before the real read. Read: `sites/token.ex:74`; `api/authz.ex:15–28`, `117–135`; `api/router.ex:1716`, `1767`; `api/domains.ex:84–88`, `113–114`, `130`.
5. *Taken (steer 13).* D6 and RH2: HTTP for the two edits; `Runtime.start/4` in the release, on the microkernel path, with a stand-in spawn and matching guest metadata for the deploy between; each edit compared with its own row of just before; B checked against the deploy's inputs. "The other fields are as seeded throughout" is gone. Read: `api/router.ex:2973–2980`; `deploy/runtime.ex:252–296`, `409–466`; `../archive/2026-12-31-remove-elixir-gateway-parser/rehearsal.md:56`.
6. *Taken (steer 13).* D1, "Exclusion, time and what a lost caller knows": the exit unwinds `Domains`, the outcome is unknown, a retry is a fresh authorised write only if still intended, only a successful retry triggers the reconciliation, and "nothing was changed" holds only for an explicit error of that registry operation. The review's note on stale output is there too, with the triggers by name. Read: `registry.ex:93–95`; `gateway/route_reconciler.ex:36–39`, `119–156`.
7. *Taken (steer 13).* O1 tells absence, a failed read or decode, and a mismatch of the exact name apart; only the last means another name at that path.

**Should change**

- *The candidates: taken.* D3's tables and D4's inventory: `no_answer_test.exs:205–219` is an HTTP fixture and N5's candidate; `cutover_test.exs:175`, `478`, `782` and `861` do not serve R1 to R3, R5 and R10, which are shown on the registry itself with unequal counts and mixed spellings; the stateful flag is checked as `true` after a start. Read: `test/mjolnir/gateway/no_answer_test.exs:205–219`; `test/mjolnir/deploy/registry_test.exs:49`, `114–121`. The four lines of `cutover_test.exs` are taken as the review reads them.
- *The collision mutant: taken.* TA4 makes the start right after the refused attempts, or edits the winner in a separate directory; the byte checks stay.
- *The rollback diagnosis: taken.* D6, under the precondition, and R4. Read: `docs/runbooks/application-releases.md:846–865`.

**Notes**

The note on stale output is in D1. The notes on N5 and N9 are in D3. The other notes confirm D1 and D6 and change nothing.

## Answers to advise round 3

(Fourth text, 2026-12-31.) `reviews/2026-12-31-advise-3.md`; no new steer point: the three are taken as the review states them. Each cited place was read in the code before the answer was written.

**Must change**

1. *Taken.* D3, the first mutant of the order test's list; TA1's outside action. The mismatched pairs stay. Read: `policy/app.ex:51–80`.
2. *Taken.* (Fifth text, 2026-12-31: held by the comparison now, steer 14; the three are examples.) D3, "R11, what a start admits", with its three mutants, the candidates and where it meets `RL`; A3's line for R11. Read: `deploy/registry.ex:317–329`, `356–381`, `383–411`; `test/mjolnir/deploy/registry_test.exs:147–150`, `212–257`, `357–380`. The review's "release" is the field `release_snapshot`.
3. *Taken.* The spec scenario and TA1 use two apps. Read: `api/auth.ex:140–153`; `deploy/owner.ex:113–118`, `155–177`; `policy/app.ex:51–76`.

**Should change**

- *R13's fixture: taken.* D3.
- *D4's inventory: taken.* R1 to R14. (Fifth text, 2026-12-31: now the conditions that bind.)
- *RH2: taken.* B's URL is compared with `https://<stored-domain>` and with the URL the deploy returned. Read: `deploy/registry.ex:233–247`.

**Besides the review** (`RL` steer 2): D3 says what this change finds when `RL` has landed first, and when it has not; A3 confirms `RL`'s mutants. (Fifth text, 2026-12-31: superseded by steer 14. The file is not lifted, the two changes' hunks stand side by side, and A3 confirms nothing of `RL`'s.)

## Answers to advise round 4

(Fifth text, 2026-12-31.) `reviews/2026-12-31-advise-4.md`; steer 14 and 15. The cited code was read before the answers were written.

**Must change**

1. *Answered by steer 14.* The type guard of a record is in `entry_from_map/1`, which no permitted hunk touches, so the comparison holds it. The review's mutant is one of the altered files the comparison test must refuse (D3, "The permitted hunks"). What the fourth text added under R11 is kept as examples of what the comparison holds and owes no test. Read: `deploy/registry.ex:130–144`, `147–186`, `190–195`, `211–336`, `356–411`.
2. *Taken (steer 15).* D3, "R11, what a start admits": a row with a domain, a port and a VM contributes a desired route that can be published if the routing checks pass.

**Should change**

- *The outside action's actor: taken.* D3's order list and TA1: an ordinary non-owner, `%{user_id: "bob"}` against Alice's app.
- *The rehearsal's base line: taken.* D6, "What the way back goes back to"; RH0 and R0.

**Steer 14, beyond the review.** D3 has the hunks P1 to P5 by function, what is not touched, the altered files, the two changes' hunks in either order, the division of R1 to R14 with the lists of those that bind, and the escape. D4's commit 1, A3 and the proposal follow. One fork is reported: hunk P4.

## Answers to advise round 5

(Sixth text, 2026-12-31.) `reviews/2026-12-31-advise-5.md`; steer 16. Read before the answers: `deploy/registry.ex:147–163`, `317–336`.

**Must change**

1. *Taken as stated.* D3: the third mutant of "R7, the writer" is the wrapper discarding a failed result of `/3`, with its test on `put`'s path; the successful-rename test stays; under hunk P4, only the handler's reaction is held and the wrapper's answer binds. Tasks A3 and TA1.

**Should change**

- *The wrapper's head: taken.* D3, hunk P4: `_ = app_name`, and today's body reused as it stands.
- *TA4's invalid record: taken.* Valid JSON with the exact name and a string where the time of update belongs; D3's list for R12 has the mutant it tells apart.
- *The other change's order instructions: already corrected.* The review read `../archive/2026-12-31-add-registry-complete-load/design.md` at `3b4a5d6c`. Its second text (`fa989d9f`) replaced those lines with "Beside `DE`": both changes keep the file compared, their hunks side by side. No further commit there was needed.

## Answers to advise round 6

(Seventh text, 2026-12-31.) `reviews/2026-12-31-advise-6.md`; steer 17. Read before the answers: `../archive/2026-12-31-add-registry-complete-load/design.md`, D6, at `77646df8`.

**Must change**

1. *Answered by reference (steer 17).* The second read with the driver stopped, its time limit, and the driver killed while stopped otherwise: the plan, "The second read". D6 here states none of it; task R1 records it.
2. *Answered by reference (steer 17).* The hold over every registry write from R0, and a rollback compared with a base line taken when the hold is taken again: the plan, "The hold" and "The base line". Tasks R0, R2 and R4. No file is restored.

**Should change**

- *A verified candidate before the test edit: answered by reference.* the plan, "After the deploy": the activation's report and the running release are read first, and the test edit runs for a verified candidate only. Tasks R2 and R3.

**Beside the review** (steer 17). `RL` is not deployed after this change; D6, "Order". Where these answers say the plan, the seventh text said `RL`'s D6, whose rules the plan now holds. D3 says in one sentence that its two commit orders are not deploy orders. No rule of the plan was found not to fit; one is stricter here than it needs to be, and is taken as it stands: no rollback while a registry finding is open, also when the release to go back to already holds `RL`.
