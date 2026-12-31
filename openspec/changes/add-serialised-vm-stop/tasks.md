# Tasks

Second text, 2026-12-31. `D1` to `D12` are in [`design.md`](design.md); "steer point n" is [`steer.md`](steer.md); `DE` is `add-domain-edit-on-current-row`. A task states no rule of its own. The tasks keep their names from the first text; A1 to A3, TA1 to TA3, RH2 and RH3 moved to `DE` with steer point 1, so those names are absent here. B5 is new with steer point 5.

Every commit obeys the invariant of D10. Its inventories are a start, not a limit.

## Before the build

- [ ] P1 The contract is accepted by a review, which tries D1 first (steer point 7).
- [ ] P2 `DE` has landed on `main` (D2). The build starts from there.
- [ ] P3 The builder reads the points of the design's "Unverified" and reports any that does not hold before B2.

## The build

- [ ] B1 `BaseFile.transact/1` counts and `BaseFile.activity/0` reads; `Mjolnir.Application` creates the counters before its first child (D6). Commit 1 of D10.
- [ ] B2 `Mjolnir.VM` answers `{:stop_by, expiry}` (D4). Commit 2 of D10.
- [ ] B3 `Mjolnir.Deploy.Stop`: the worker, steps 1 to 10 of D3, the numbers and the seams `:at` and `:now` (D5, D11). Commit 3 of D10.
- [ ] B4 `Deploy.Runtime` notes the activity before it asks for the publication, starts the worker, waits and kills by D5, and reports by D7. `VM.stop_if/2` and the helpers that moved leave. Commit 4 of D10.
- [ ] B5 The comparison of D8 (steer point 5).
  - In commit 2, `vm.ex` leaves the byte comparison. The same commit holds one test for each of V1 to V8 and the order test of `main`'s order. Mutants, one row each in the builder's report with the test and the failing line: the state read by id a second time (V1); the `running` match dropped (V2); the first comparison of the process dropped (V3); the second dropped (V4); `VM.stop/1` called in the catch (V5); the rescue of the registry's error dropped (V6); the expiry not compared (V7); the state not compared in the new clause (V8).
  - In commit 4, `deploy/runtime.ex` leaves the comparison. The same commit holds one test for each condition D8 lists for that file and for each of steps 2 to 8 of D3, and the order test asserts D3. Mutants, one row each: for every listed condition, that condition removed; for the order, steps 5 and 6 exchanged, and the clock of step 8 read before step 6.
  - `deploy/vm_lock.ex` stays in the comparison.

## Tests

- [ ] TB1 *Every condition, and the order.* A clean stop records its reads through the seams; the record is the order of D3. For each of steps 2 to 8 one case in which only that condition fails: nothing is sent (the stand-in counts requests: none), the result is `kept` with the word of D7. *Wrong implementation that must fail, per case:* the worker without that step. For step 7: `VMRegistry` is restarted at the gate before step 7 while the old process lives.
- [ ] TB2 *The stop that takes effect later (D4), forced.* A stand-in answers its state read and then blocks in a call until the test releases it.
  - released before the expiry: `:accepted`, it ends once, `stopped`;
  - released after the expiry (the clock seam is advanced): it answers `{:refused, :expired}`, runs on, is still registered; the deploy had `unknown` with `no_answer` and sentence S3; the stand-in received one request in all. *Wrong implementation that must fail:* `GenServer.stop/3` in step 9, under which the stand-in ends when released.
  - accepted, and its `terminate` held past the wait: `unknown` with `ending`; it ends once when released.
  - the clause of the real `Mjolnir.VM`, called directly: an expiry in the past and a state that is not `running` are refused and the process state is unchanged; an expiry ahead stops with `:normal`.
- [ ] TB3 *The schedule of D1.* B replaced A and is confirmed; at the gate before step 6 a deploy replaces B with C and its publication is confirmed and loaded; the gate is released. A is stopped, no row names A, the generated file has no route to A, and the name is served at C. Then the same gate with an adoption of A started: it waits for the lock, A's count is unchanged at step 6, A is stopped, and the adoption answers that the VM is not found. Then C already served before step 4: A is kept with `veto`. This test records D1; its first two cases assert no keep.
- [ ] TB4 *The deadline (D5).*
  - another process holds A's lock past the end: the deploy returns `kept` with `deadline` within the end plus one second, the stand-in received nothing, and after the holder lets go an adoption of A takes the lock within a second (the killed worker left none behind);
  - a gate before step 8 held past the send limit: `kept`, `deadline`, nothing sent;
  - a gate before step 9, after the clock was read, held past the expiry and then released before the end: the request arrives expired, the stand-in refuses, `kept` with `expired`;
  - the same gate held past the end: the deploy kills the worker; no `dispatching` was seen, `kept`, nothing is sent afterwards;
  - the worker killed by the test just after `dispatching`: `unknown`;
  - evidence older than the window at step 8 (gate before step 6, clock advanced): `kept`, `stale`.
  *Wrong implementation that must fail the third case:* an expiry computed at the send, not at step 8.
- [ ] TB5 *The older base file (D6), forced, with the real `Certs.ensure/2`* and its `after_read` hook (`certs.ex:476`) on a base file in a temporary directory, against the simulated gateway. B replaced A. A route from J to A's address is in the base file; an install is held at `after_read`; the route is removed from the file; the publication is confirmed; the decision runs: `kept` with `base`, nothing sent. The install is released, writes J back and reloads: A runs and serves J. *Wrong implementation that must fail:* the decision without step 5, under which A is stopped and J is routed to it. Further cases: an install that began and ended before the note, with J written: `kept` by `points`; an install that begins at the gate before step 6, after step 5: A is stopped, and the base file it writes has no J; no base-file edit at all: stopped.
- [ ] TB6 *The counter.* Two edits one after the other leave `began` and `finished` equal and two higher; a holder killed inside `transact/1` leaves them apart, and the next `transact/1` brings them together before it counts itself; `ensure/2` calls `transact/1` once per call; without the counters `activity/0` is `:unknown` and the decision keeps.
- [ ] TB7 *The result (D7).* For each word of D7 the deploy's fields, the journal line and the sentence. The `untyped` case uses the check of the earlier binary, as TR3 of the `remove-elixir-gateway-parser` rehearsal: the sentence is S2 with `untyped`, and `route` is `pending`. A VM kept by the veto logs the veto's line and the `kept (veto)` line. The cases of "Every keep of the earlier controller" all still keep.
- [ ] TB8 *With the real gateway* (hooked binary, D11): a redeploy stops its previous VM on a `socket` and on an `unchanged` confirmation; a drop-in that routes another name to A keeps it with `points` when it is in the check and with `veto` when it is live only; a reload held at `reload:built` at step 4 keeps with `veto`; TB5's first case once more against the real binary.
- [ ] TB9 *Settings.* Under `off`, and with a publication confirmed by inference, TB2, TB4 (first case) and TB5 (first case) give the same results.

## Gates

- [ ] G1 Mac: gateway, deploy and API suites over at least four seeds at every commit of D10; the warning set compared with `warnings-4acf8ce9.txt`.
- [ ] G2 Linux, OTP 27, in the campaign's test VM (`. /srv/rehearsal/bin/env.sh`; tree `/srv/mj`), hooked binary required: the three suites at the head, the full tree once. `MJOLNIR_API_PORT` set per run. Failures are compared with the families that fail on the base commit in that VM.
- [ ] G3 Code review before the rehearsal, with the mutant rows of B5 in hand.

## Rehearsal, in the test VM

Snapshot `gateway-restructure-test-vm-2026-12-30`, `--memory 8192`. No KVM there: a previous VM is a stand-in process, as in the `remove-elixir-gateway-parser` rehearsal. The preflight of D12 is read before every controller restart and its value recorded.

- [ ] RH0 Save what the later lines go back to: the controller release that is live on production, which then holds `DE` (its commit recorded), the gateway binary and unit, the configuration files, `cert-requests.json` or the fact that there is none.
- [ ] RH1 The release of RH0: a redeploy of the test app stops its previous stand-in. This is the base line.
- [ ] RH4 The release of this change: a redeploy stops its previous stand-in; the journal has the `stopped` line.
- [ ] RH5 With a drop-in that routes another name to the stand-in's address: kept, word `points`, sentence S2 in the deploy's output. Remove the drop-in and reload.
- [ ] RH6 A base-file edit held open through the cutover (by `rpc`, `BaseFile.transact/1` around a wait): kept, `base`. After it ends the next redeploy stops its previous stand-in.
- [ ] RH7 A stand-in that blocks after its state read: the deploy returns `unknown` within the end of D5; released afterwards, the stand-in is still running. A lock on the stand-in held by `rpc` past the end: `kept`, `deadline`; the lock is free afterwards.
- [ ] RH8 The gateway replaced alone by the binary without typed endpoints that the `remove-elixir-gateway-parser` rehearsal used (built from `54f9c0b1`): a redeploy keeps with `untyped` and S2. The gateway of RH0 again: the next redeploy stops.
- [ ] RH9 The way back: the controller of RH0. It starts, confirms a publication, and a redeploy stops its previous stand-in. Then forward again.

## Rollout

Run by the owner, or by the orchestrator under the grant on `mjolnir-08hs`, after G1 to G3 and the rehearsal. Not before the deploy of `DE` is done and recorded (D12).

- [ ] R0 Save a rollback set `/var/lib/mjolnir/rollback/serialised-stop-<date>/` (0700 root): the path of the live controller release, `mjolnir-gateway serving` with the answering pid and `MainPID`, what every public host serves, the answer of `GET /api/apps`, `CertRequests.status/0`, and `SUMS`. Kill the campaign's test VM.
- [ ] R1 Immediately before the deploy, the preflight of D12. Then the command of D12.
- [ ] R2 Check: the controller is active and every VM re-attached; the call page answers 200; the next publication is confirmed as `unchanged` or `socket`; `GET /api/apps` equals the answer saved in R0; the public hosts serve as saved.
- [ ] R3 A redeploy of the owner's test app: the journal shows `previous VM <id> stopped` and no `kept` or `unknown`.
- [ ] R4 Watch for one day: `journalctl -u mjolnir -o cat | grep -E "previous VM .* (kept|unknown) \("`. Any `deadline`, `stale`, `expired`, `no_answer`, `ending` or `internal` is reported to the orchestrator with its lines; `base` is expected only beside a certificate install or renewal.
- [ ] R5 **Way back.** The preflight of D12 and zero claims. Activate the release recorded in R0 by the runbook's controller rollback (`docs/runbooks/application-releases.md`), check as R2. No file needs restoring (D12). VMs named as kept or unknown since R1 are looked at by hand before any `mj kill`.

## Afterwards

- [ ] O1 `docs/runbooks/application-releases.md` and `CLAUDE.md`: the three results and their words; the grep of R4; that `route: "pending"` means an incomplete cutover; the settings of D5.
- [ ] O2 Beads: on `mjolnir-migo` the words a later retry would start from (D9, limit 2); on `mjolnir-k9rm` that it is the one exception to D1 (D9, limit 1); on `mjolnir-08hs.8` that the counter of D6 stays when the `[[cert]]` editor goes; on `mjolnir-08hs.7` limit 3 of D9.
- [ ] O3 At the fold, the sentences of the pending `gateway-serving-query` requirements that the spec delta names.
