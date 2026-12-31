# Tasks

First text, 2026-12-31. `D1` to `D12` and `FORK 1` to `6` are in [`design.md`](design.md); a task states no rule of its own. Written on the recommended option of every fork; a task that another option removes or changes says so.

Every commit obeys the invariant of D10. The inventories of D10 are a start, not a limit.

## Before the build

- [ ] P1 The forks are decided and recorded in `steer.md`, and the contract is accepted by a review.
- [ ] P2 The builder reads the three points of the design's "Unverified" and reports any that does not hold before B2.

## Part A, the registry (D2)

Under FORK 6 (a) this part, with TA1 to TA3, is its own change and ships first.

- [ ] A1 `Registry.set_domain/4`, the five steps of D2. Commit 1 of D10.
- [ ] A2 `Domains.set_domain/3` and `Domains.remove_domain/2` take `:actor` and call A1; their `ops` seam offers `registry_set_domain` in place of `registry_put`; the router passes the actor it authorised. Commit 2 of D10.
- [ ] A3 `veto_test.exs`: `registry.ex` and `domains.ex` leave the byte comparison in the commit that edits each; the router comparison gains the two hunks of A2 and nothing else (D8).
- [ ] TA1 *The operation by itself.* For both actions:
  - the row read back after a set and then a remove has its VM id, owner, port, stateful flag, release, URL and four guest fields as before, a later time of update, and the count of the VM it names was raised once per edit;
  - no row: `not_found`, also for the operator, and no file is created;
  - the operator succeeds on a row of any owner and on a row without an owner; a user is refused on a row without an owner; a Sites token is refused; an owner whose stored id is in the other of its two spellings succeeds;
  - an action outside the two, and `:set_domain` with `nil`, are refused;
  - a write that fails (the registry's directory replaced by a plain file, which fails for root as well) leaves the table and the count as they were. *Wrong implementation that must fail:* the table changed before the rename.
- [ ] TA2 *Race 2, forced.* The real `Domains` code with a gate in its `registry_get` seam: the edit is held after its first read of a row that names A; a deploy replaces A with B and runs to its end; the edit is released. The row names B with the edited domain, A's count is unchanged, A is stopped, and the next render has a route to B and none to A. *Wrong implementation that must fail:* the read and write of `main`.
- [ ] TA3 *The owner changed.* The router's authorisation passes; a gate holds the edit; an operator's forced adoption gives the app another owner; the edit is released: the answer is the 404 of an app that is not found and the row is unchanged. *Wrong implementation that must fail:* the edit applied to the current row without the actor. The existing test of the other ordering (`cutover_test.exs`, "Previous VM adopted while waiting") passes.

## Part B, the stop (D3 to D7)

- [ ] B1 `BaseFile.transact/1` counts and `BaseFile.activity/0` reads; `Mjolnir.Application` creates the counters before its first child (D6). Commit 3 of D10. Not built under FORK 1 (b) or (c).
- [ ] B2 `Mjolnir.VM` answers `{:stop_by, expiry}` (D4). Commit 4 of D10. `vm.ex` leaves the byte comparison here (D8). Not built under FORK 2 (b).
- [ ] B3 `Mjolnir.Deploy.Stop`: the worker, steps 1 to 10 of D3, the numbers and the seams `:at` and `:now` (D5, D11). Commit 5 of D10.
- [ ] B4 `Deploy.Runtime` notes the activity before it asks for the publication, starts the worker, waits and kills by D5, and reports by D7. `VM.stop_if/2` and the helpers that moved leave. `runtime.ex` leaves the byte comparison (D8). Commit 6 of D10.
- [ ] TB1 *Every condition, and the order.* A clean stop records its reads through the seams; the record is the order of D3. For each of steps 2 to 8 one case in which only that condition fails: nothing is sent (the stand-in counts requests: none), the result is `kept` with the word of D7. *Wrong implementation that must fail, per case:* the worker without that step. For step 7: `VMRegistry` is restarted at the gate before step 7 while the old process lives.
- [ ] TB2 *Race 4, forced.* A stand-in answers its state read and then blocks in a call until the test releases it.
  - released before the expiry: `:accepted`, it ends once, `stopped`;
  - released after the expiry (the clock seam is advanced): it answers `{:refused, :expired}`, runs on, is still registered; the deploy had `unknown` with `no_answer` and sentence S3; the stand-in received one request in all. *Wrong implementation that must fail:* `GenServer.stop/3` in step 9, under which the stand-in ends when released.
  - accepted, and its `terminate` held past the wait: `unknown` with `ending`; it ends once when released.
  - the clause of the real `Mjolnir.VM`, called directly: an expiry in the past and a state that is not `running` are refused and the process state is unchanged; an expiry ahead stops with `:normal`.
- [ ] TB3 *Race 1, as far as it goes.* B replaced A and is confirmed; at the gate before step 6 a deploy replaces B with C and its publication is confirmed and loaded; the gate is released. A is stopped and the name is served at C; B's stop is C's own. Then the same gate with an adoption of A started: it waits for the lock, A's count is unchanged at step 6, A is stopped, and the adoption answers that the VM is not found. This test records D1; it asserts no keep.
- [ ] TB4 *The deadline.*
  - another process holds A's lock past the end: the deploy returns `kept` with `deadline` within the end plus one second, the stand-in received nothing, and after the holder lets go an adoption of A takes the lock within a second (the killed worker left none behind);
  - a gate before step 8 held past the send limit: `kept`, `deadline`, nothing sent;
  - a gate before step 9, after the clock was read, held past the expiry and then released before the end: the request arrives expired, the stand-in refuses, `kept` with `expired`;
  - the same gate held past the end: the deploy kills the worker; no `dispatching` was seen, `kept`, nothing is sent afterwards;
  - the worker killed by the test just after `dispatching`: `unknown`;
  - evidence older than the window at step 8 (gate before step 6, clock advanced): `kept`, `stale`.
  *Wrong implementation that must fail the third case:* an expiry computed at the send, not at step 8.
- [ ] TB5 *Race 3, forced, with the real `Certs.ensure/2`* and its `after_read` hook (`certs.ex:476`) on a base file in a temporary directory, against the simulated gateway. B replaced A. A route from J to A's address is in the base file; an install is held at `after_read`; the route is removed from the file; the publication is confirmed; the decision runs: `kept` with `base`, nothing sent. The install is released, writes J back and reloads: A runs and serves J. *Wrong implementation that must fail:* the decision without step 5, under which A is stopped and J is routed to it. Further cases: an install that began and ended before the note, with J written: `kept` by `points`; an install that begins at the gate before step 6, after step 5: A is stopped, and the base file it writes has no J; no base-file edit at all: stopped.
- [ ] TB6 *The counter.* Two edits one after the other leave `began` and `finished` equal and two higher; a holder killed inside `transact/1` leaves them apart, and the next `transact/1` brings them together before it counts itself; `ensure/2` calls `transact/1` once per call; without the counters `activity/0` is `:unknown` and the decision keeps.
- [ ] TB7 *The result (D7).* For each word of D7 the deploy's fields, the journal line and the sentence. The `untyped` case uses the check of the earlier binary, as the `RP` rehearsal's TR3: the sentence is S2 with `untyped`, and `route` is `pending`. A VM kept by the veto logs the veto's line and the `kept (veto)` line. The cases of "Every keep of the earlier controller" all still keep.
- [ ] TB8 *With the real gateway* (hooked binary, D11): a redeploy stops its previous VM on a `socket` and on an `unchanged` confirmation; a drop-in that routes another name to A keeps it with `points` when it is in the check and with `veto` when it is live only; a reload held at `reload:built` at step 4 keeps with `veto`; TB5's first case once more against the real binary.
- [ ] TB9 *Settings.* Under `off`, and with a publication confirmed by inference, TB2, TB4 (first case) and TB5 (first case) give the same results.

## Gates

- [ ] G1 Mac: gateway, deploy and API suites over at least four seeds at every commit of D10; the warning set compared with `warnings-4acf8ce9.txt`.
- [ ] G2 Linux, OTP 27, in the campaign's test VM (`. /srv/rehearsal/bin/env.sh`; tree `/srv/mj`), hooked binary required: the three suites at the head of each part, the full tree once. `MJOLNIR_API_PORT` set per run. Failures are compared with the families that fail on the base commit in that VM.
- [ ] G3 Code review of each part before its rehearsal.

## Rehearsal, in the test VM

Snapshot `gateway-restructure-test-vm-2026-12-30`, `--memory 8192`. No KVM there: a previous VM is a stand-in process, as in the `RP` rehearsal. The preflight of D12 is read before every controller restart and its value recorded. Lines RH2 and RH3 belong to Part A, RH4 to RH8 to Part B.

- [ ] RH0 Save what the later lines go back to: the controller release that is live on production (its commit recorded), the gateway binary and unit, the configuration files, `cert-requests.json` or the fact that there is none.
- [ ] RH1 The release of RH0: a redeploy of the test app stops its previous stand-in. This is the base line.
- [ ] RH2 The release of Part A: set and remove the test app's domain through the API. The row keeps its VM id and guest fields; a redeploy between two edits is confirmed and stops its previous stand-in.
- [ ] RH3 The same edit by a user after an operator's forced adoption to another owner: 404, row unchanged.
- [ ] RH4 The release of Part B: a redeploy stops its previous stand-in; the journal has the `stopped` line.
- [ ] RH5 With a drop-in that routes another name to the stand-in's address: kept, word `points`, sentence S2 in the deploy's output. Remove the drop-in and reload.
- [ ] RH6 A base-file edit held open through the cutover (by `rpc`, `BaseFile.transact/1` around a wait): kept, `base`. After it ends the next redeploy stops its previous stand-in.
- [ ] RH7 A stand-in that blocks after its state read: the deploy returns `unknown` within the end of D5; released afterwards, the stand-in is still running. A lock on the stand-in held by `rpc` past the end: `kept`, `deadline`; the lock is free afterwards.
- [ ] RH8 The gateway replaced alone by the binary without typed endpoints that the `RP` rehearsal used (built from `54f9c0b1`): a redeploy keeps with `untyped` and S2. The gateway of RH0 again: the next redeploy stops.
- [ ] RH9 The way back: the controller of RH0 over the state this change wrote. It starts, reads the registry, confirms a publication, and a redeploy stops its previous stand-in. Then forward again.

## Rollout

Run by the owner, or by the orchestrator under the grant on `mjolnir-08hs`, after G1 to G3 and the rehearsal lines of the part. Not before A3 of `remove-elixir-gateway-parser` is done and recorded (D12). Under FORK 6 (a) the lines run once per part; under (b) once.

- [ ] R0 Save a rollback set `/var/lib/mjolnir/rollback/serialised-stop-<date>/` (0700 root): the path of the live controller release, a copy of the deploy registry directory, `mjolnir-gateway serving` with the answering pid and `MainPID`, what every public host serves, `CertRequests.status/0`, and `SUMS`. Kill the campaign's test VM.
- [ ] R1 Immediately before the deploy, the preflight of D12. Then the command of D12.
- [ ] R2 Check: the controller is active and every VM re-attached; the call page answers 200; the next publication is confirmed as `unchanged` or `socket`; `GET /api/apps` shows every row with its VM id, domain and guest fields as in the copy of R0; the public hosts serve as saved.
- [ ] R3 Part A: on the owner's test app, set the domain to its present value and read the row: only the time of update changed. Part B: a redeploy of that app; the journal shows `previous VM <id> stopped` and no `kept` or `unknown`.
- [ ] R4 Watch for one day: `journalctl -u mjolnir -o cat | grep -E "previous VM .* (kept|unknown) \("`. Any `deadline`, `stale`, `expired`, `no_answer`, `ending` or `internal` is reported to the orchestrator with its lines; `base` is expected only beside a certificate install or renewal.
- [ ] R5 **Way back.** The preflight of D12 and zero claims. Activate the release recorded in R0 by the runbook's controller rollback (`docs/runbooks/application-releases.md`), check as R2. Nothing on disk needs restoring (D12); the registry copy of R0 is evidence, not a step. VMs named as kept or unknown since R1 are looked at by hand before any `mj kill`.

## Afterwards

- [ ] O1 `docs/runbooks/application-releases.md` and `CLAUDE.md`: the three results and their words; the grep of R4; that `route: "pending"` means an incomplete cutover; the settings of D5.
- [ ] O2 Beads: on `mjolnir-migo` the words a later retry would start from (D9, limit 2); on `mjolnir-k9rm` the decision of FORK 3; on `mjolnir-08hs.8` that the counter of D6 stays when the `[[cert]]` editor goes; on `mjolnir-08hs.7` limit 3 of D9.
- [ ] O3 At the fold, the three sentences of the pending `gateway-serving-query` requirements that the spec delta names.
