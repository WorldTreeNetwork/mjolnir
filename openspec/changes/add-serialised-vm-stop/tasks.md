# Tasks

Second text after its review, 2026-12-31. `D1` to `D12` are in [`design.md`](design.md); "steer n" is [`steer.md`](steer.md); `DE` is `add-domain-edit-on-current-row`. A task states no rule of its own. A1 to A3, TA1 to TA3, RH2 and RH3 moved to `DE` with steer 1, so those names are absent here. Lines amended now carry "(second text, 2026-12-31)"; B0 and TB10 are new.

Every commit obeys the invariant of D10. Its inventories are a start, not a limit.

## Before the build

- [ ] P1 The contract is accepted by a review.
- [ ] P2 `DE` has landed on `main` (D2). The build starts from there.
- [ ] P3 The builder reads the points of the design's "Unverified" that are still open and reports any that does not hold before B2.

## The build

- [ ] B0 (Second text, 2026-12-31.) `Deploy.Registry` records whether its load was complete, logs the line of D1, and answers `generation/1` by it. Commit 0 of D10.
- [ ] B1 `BaseFile.transact/1` counts and `BaseFile.activity/0` reads; `Mjolnir.Application` creates the reference before its first child when none exists (D6). Commit 1 of D10.
- [ ] B2 `Mjolnir.VM` answers `{:stop_by, expiry}`, with the answer before the stop, and offers the lookup of D4. Commit 2 of D10.
- [ ] B3 `Mjolnir.Deploy.Stop`: the worker, steps 1 to 10 of D3; the guard and the numbers of D5; the classification of D7; the seams of D11. Commit 3 of D10.
- [ ] B4 `Deploy.Runtime` notes the activity immediately before it asks for the publication, starts the guard, waits by D5, and reports by D7, for a distinct displacement only; `Deploy.Orchestrator` carries the three `previous_vm` fields in its result and its type. `VM.stop_if/2`, `same_process?/2` and the helpers that moved leave. Commit 4 of D10.
- [ ] B5 The comparison of D8 (steer 5). The builder's report has one row per mutant: the mutant, the test (an existing one by file and line, or the new one), the failing line.
  - In commit 0, R13. Mutants: `generation/1` answering as before after an incomplete load; a skipped file not counted as incomplete; a failed listing not counted.
  - In commit 2, `vm.ex` leaves the byte comparison. The same commit holds one test for each of V1 to V10 and the order test of `main`'s order. Mutants: the state read by id a second time (V1); the `running` match dropped (V2); the first comparison of the process dropped, and the conditions read after it failed (V3); the second dropped (V4); `VM.stop/1` called in the catch, and the request sent again (V5); the rescue of the registry's error dropped (V6); the expiry not compared, and compared with "less than" (V7); the state not compared in the new clause (V8); the answer given through the stop tuple (V9); the lookup by the exact id only (V10).
  - In commit 4, `deploy/runtime.ex` leaves the comparison. The same commit holds one test for each row of D8's table for that file and for each of steps 2 to 8 of D3, and the order test asserts D3. Mutants: for every row, that condition removed; the previous VM taken from the row read before the write; the domain taken from the request and not from the written row; for the order, steps 5 and 6 exchanged, and the clock of step 8 read before step 6. (Second text, 2026-12-31.) The mutants of V1 to V6 and V10 are made once more, in the worker: among them a kill by id and a second request after a timeout and after an uncertain dispatch.
  - `deploy/vm_lock.ex` stays in the comparison.

## Tests

How things are observed, and the seams, are in D11.

- [ ] TB1 *Every condition, and the order.* A clean stop records its reads, by the reading functions or by tracing them (D8); the record is the order of D3. For each of steps 2 to 8 one case in which only that condition fails: nothing is sent (the stand-in counts requests: none), the result is `kept` with the word of D7. A pure check that the deploy has already made on the same body is failed by giving the worker its input directly. Inside step 2 three cases, one per condition in its order; when the process is no longer the registered one, no later read is in the record. Malformed evidence at step 4 and a failed count read at step 6 keep. *Wrong implementation that must fail, per case:* the worker without that step. For step 7: `VMRegistry` is restarted at the gate before step 7 while the old process lives.
- [ ] TB2 *The stop that takes effect later (D4), forced.* (Second text, 2026-12-31.) A stand-in answers its state read and then blocks in a call until the test releases it.
  - released before the expiry: `:accepted`, it ends once with reason `:normal`, `stopped`;
  - released after the expiry and before the worker's wait for an answer ends (the clock seam is advanced): the answer is `{:refused, :expired}`, the stand-in runs on and is still registered, `kept` with `expired`, one request in all;
  - released only after that wait has ended: the deploy has `unknown` with `no_answer` and sentence S3; the stand-in then refuses, runs on, and received one request in all. *Wrong implementation that must fail:* `GenServer.stop/3` in step 9, under which the stand-in ends when released;
  - the VM's real clause, run inside a test GenServer that hands the request to `Mjolnir.VM.handle_call/3` with a VM state and gates its own `terminate/2`: with the gate held past the wait for the end, `unknown` with `ending`, and the answer `:accepted` was received while the gate was held; with the process killed while the gate is held, `unknown` with `abnormal`; with the gate open, `stopped`. *Wrong implementation that must fail:* the answer given through the stop tuple, under which the first case reads `no_answer`;
  - a stand-in that ends for another reason while the request is queued: `unknown`, `gone`;
  - the clause called directly: an expiry in the past and a state that is not `running` are refused and the process state is unchanged.
- [ ] TB3 *The schedule of D1.* B replaced A and is confirmed; at the gate before step 6 a deploy replaces B with C and its publication is confirmed and loaded; the gate is released. A is stopped, no row names A, the generated file has no route to A, and the name is served at C. Then the same gate with an adoption of A started, with a snapshot name supplied and A an admissible target, and the test waits until that adoption has reached its attempt to take the lock (second text, 2026-12-31): it waits for the lock, A's count is unchanged at step 6, A is stopped, and the adoption answers that the VM is not found. Then C already served before step 4: A is kept with `veto`. This test records D1; its first two cases assert no keep.
- [ ] TB4 *The deadline, the guard and the classification (D5, D7).* (Second text, 2026-12-31.)
  - another process really holds A's lock past the end: the deploy returns `kept` with `deadline` within the end plus the cleanup bound plus one second, the stand-in received nothing; after the holder lets go, an adoption of A gets the lock (polled with a limit, not expected at once);
  - a real holder of A's lock is killed: a later holder gets the lock, polled the same way;
  - a gate before step 8 held past the decide limit: `kept`, `deadline`, nothing sent;
  - evidence older than the window at step 8 (gate before step 6, clock advanced): `kept`, `stale`;
  - a gate before step 9, after the clock was read, held past the expiry and then released before the end: the request arrives expired, the stand-in refuses, `kept` with `expired`. *Wrong implementation that must fail:* an expiry computed at the send, not at step 8;
  - the same gate, with step 8 read just before the decide limit, held until after the decide limit and before the expiry: the stand-in accepts, `stopped`;
  - a stand-in whose clock equals the expiry accepts; one millisecond later it refuses;
  - the same gate held past the end: the guard kills the worker; no announcement was seen, `kept`, `deadline`, nothing is sent afterwards;
  - the worker killed by the test at the gate `:announced`, before the send: `unknown`, `died`, reported not before one second after the expiry; nothing was sent;
  - the worker killed after the request is in the blocked stand-in's mailbox: `unknown`, `died`, reported not before one second after the expiry; the stand-in, released before the expiry, accepts and ends; in a second run, released after it, refuses and runs on. No second request in either;
  - the worker killed by the test before any announcement: `kept`, `died`;
  - a worker that reports and ends at once: the result is the report, not `died`; a worker killed just after its report was sent: the same; the end reached with a report already waiting: the report;
  - the release of the lock stalls (the `:lock` seam) after the report: the deploy has its result at once; the guard kills the worker at the end;
  - the deploy's process is killed while the worker waits for the lock: the guard kills the worker, nothing is sent, the lock is free afterwards (polled), and the journal has the line;
  - the guard killed by the test: the worker ends with it, and the deploy reports `unknown`, `unproven`;
  - a message with another reference, and a second report after the first, change nothing.
- [ ] TB5 *The older base file (D6), forced, with the real `Certs.ensure/2`* and its `after_read` hook (`certs.ex:476`) on a base file in a temporary directory, against the simulated gateway. B replaced A. A route from J to A's address is in the base file; an install is held at `after_read`; the route is removed from the file; the publication is confirmed; the decision runs: `kept` with `base`, nothing sent. The install is released, writes J back and reloads: A runs and serves J. *Wrong implementation that must fail:* the decision without step 5. Further cases (second text, 2026-12-31: the first two are new):
  - *a completed overlap:* nothing in flight at the note; the install begins after the note and reads the file with J; J is removed before the publication's check; the install is released after the veto has answered and ends before step 5 (gate before step 5). Both reads show nothing in flight and the pairs differ: `kept`, `base`, nothing sent. *Wrong implementation that must fail:* step 5 passing whenever nothing is in flight at each read, under which A is stopped and J is routed to it;
  - *in flight at the note, ended by step 5:* `kept`, `base`, nothing sent;
  - an install that began and ended before the note, with J written: `kept` by `points`;
  - an install that begins at the gate before step 6, after step 5: A is stopped, and the base file it writes has no J;
  - no base-file edit at all: stopped.
  The first three cases once more with a publication confirmed by inference: the same results.
- [ ] TB6 *The counter.* Two edits one after the other leave `began` and `finished` equal and two higher; a holder killed inside `transact/1` leaves them apart, and the next `transact/1` brings them together before it counts itself; `ensure/2` calls `transact/1` once per call; without a reference `activity/0` is `:unknown` and the decision keeps; a note of one reference and a read of another keeps; a second start of the application in one node keeps the reference it finds, with a process inside `transact/1` across it (second text, 2026-12-31).
- [ ] TB7 *The result (D7).* (Second text, 2026-12-31.) For each pair of result and word of D7: the deploy's fields, the journal line and the sentence; the same three fields in the orchestrator's result and in the last line of the deploy API's answer. The `untyped` case uses the check of the earlier binary, as TR3 of the `remove-elixir-gateway-parser` rehearsal: the sentence is S2 with `untyped`, and `route` is `pending`. A VM kept by the veto logs the veto's line and the `kept (veto)` line. The cases of "Every keep of the earlier controller" all still keep. On each of the two guest paths: a first deploy, and a redeploy onto the same canonical id, whose publication fails and whose check of the new VM fails, give `route: "pending"` with the detail of today and no `previous_vm` field; the same successful give no `route` field and no journal line; a distinct displacement with a failed publication gives S1a with `route`, and with a confirmed publication that does not show the name at the new VM gives S1b with `served`, `omitted` or `target`.
- [ ] TB8 *With the real gateway* (hooked binary, D11): a redeploy stops its previous VM on a `socket` and on an `unchanged` confirmation; a drop-in that routes another name to A keeps it with `points` when it is in the check and with `veto` when it is live only; a reload held at `reload:built` at step 4 keeps with `veto`; TB5's first case once more against the real binary.
- [ ] TB9 *Settings.* (Second text, 2026-12-31.) Under `off`, and with a publication confirmed by inference: TB2, TB4 (its first case) and TB5 (its first two cases) give the same results; the gateway is asked nothing (the seam counts no question); the body judged is the one the confirmation returned. So with typed routes, `off` and a clean publication during an install the VM is kept, where the earlier controller stopped it; the spec's rebase says so.
- [ ] TB10 *The load rule (D1).* (Second text, 2026-12-31.) Rows J and H both name A; the registry is started on a directory in which J's file cannot be read: the start logs the line of D1 and `generation/1` answers the error. H is redeployed to B and confirmed, with a gate before step 7 that, if it is ever reached, makes J's file readable, restarts the registry alone and asks for a publication, which then routes J to A. With the rule the decision ends at step 6: `kept`, `registry`, nothing sent, the gate never reached; the test then makes the same recovery itself, and A runs and serves J. *Wrong implementation that must fail:* `generation/1` answering as on `main`, under which the gate is reached, the recovery happens there, and A is stopped while J is routed to it. Further: a file that is not JSON and a file that is no valid record make the load incomplete; a listing that fails makes it incomplete; a directory that does not exist, and one with no bad file, are complete; after the bad file is repaired and the registry restarted, a routed redeploy stops its previous VM; a restart of the registry alone between the displacement and step 6 keeps with `count`.

## Gates

- [ ] G1 Mac: gateway, deploy and API suites over at least four seeds at every commit of D10; the warning set compared with `warnings-4acf8ce9.txt`.
- [ ] G2 Linux, OTP 27, in the campaign's test VM (`. /srv/rehearsal/bin/env.sh`; tree `/srv/mj`), hooked binary required: the three suites at each commit, the full tree once at the head. `MJOLNIR_API_PORT` set per run. Failures of the full tree that belong to the families failing on the base commit in that VM are listed apart and count neither for nor against the gate.
- [ ] G3 Code review before the rehearsal, with the mutant rows of B5 in hand.

## Rehearsal, in the test VM

Snapshot `gateway-restructure-test-vm-2026-12-30`, `--memory 8192`. No KVM there: a previous VM is a stand-in process, as in the `remove-elixir-gateway-parser` rehearsal. (Second text, 2026-12-31.) The precondition of D12 is read before every controller restart of the rehearsal, RH9 in both directions included, and its value recorded. After every restart the stand-ins are started and registered again before the next line (D12).

- [ ] RH0 Save what the later lines go back to: the controller release that is live on production, which then holds `DE` (its commit recorded), the gateway binary and unit, the configuration files, and the fact that there is no `cert-requests.json`.
- [ ] RH1 The release of RH0: a redeploy of the test app stops its previous stand-in. This is the base line.
- [ ] RH4 The release of this change: a redeploy stops its previous stand-in; the journal has the `stopped` line.
- [ ] RH5 With a drop-in that routes another name to the stand-in's address: kept, word `points`, sentence S2 in the deploy's output and the three fields in the last line of the API's answer. Remove the drop-in and reload.
- [ ] RH6 A base-file edit held open through the cutover (by `rpc`, `BaseFile.transact/1` around a wait): kept, `base`. After it ends the next redeploy stops its previous stand-in.
- [ ] RH7 (Second text, 2026-12-31.) A stand-in that blocks after its state read: the deploy returns `unknown` with `no_answer`; released afterwards, the stand-in is still running. Then a new redeploy, whose previous VM is the stand-in the row names now: that one's lock is held by `rpc` past the end: `kept`, `deadline`; the lock is free after the holder lets go.
- [ ] RH8 The gateway replaced alone by the binary without typed endpoints that the `remove-elixir-gateway-parser` rehearsal used (built from `54f9c0b1`): a redeploy keeps with `untyped` and S2. The gateway of RH0 again: the next redeploy stops.
- [ ] RH10 (Second text, 2026-12-31.) The load rule: with the controller stopped, one registry file of a spare app is made unreadable; started, the journal has the line of D1 and a redeploy keeps with `registry`; the file is repaired and the controller restarted; the next redeploy stops.
- [ ] RH9 The way back: the controller of RH0. It starts, confirms a publication, and a redeploy stops its previous stand-in. Then forward again.

## Rollout

Run by the owner, or by the orchestrator under the grant on `mjolnir-08hs`, after G1 to G3 and the rehearsal. Not before the deploy of `DE` is done and recorded (D12).

- [ ] R0 (Second text, 2026-12-31.) The two preconditions of D12, read and recorded: that of `DE` D6, and no `Deploy.Registry skipping` line since the controller's last start. If either does not hold, or the status cannot be read, the rollout stops here. Then save a rollback set `/var/lib/mjolnir/rollback/serialised-stop-<date>/` (0700 root): the path of the live controller release, `mjolnir-gateway serving` with the answering pid and `MainPID`, what every public host serves, the answer of `GET /api/apps`, the status as read, and `SUMS`. Kill the campaign's test VM.
- [ ] R1 (Second text, 2026-12-31.) The command of D12, with the second reading of the precondition as `DE` D6 and its task R1 have it.
- [ ] R2 Check: the controller is active and every VM re-attached; the journal has no `load incomplete` line; the call page answers 200; the next publication is confirmed as `unchanged` or `socket`; the apps of `GET /api/apps`, compared by name, equal those saved in R0; the public hosts serve as saved.
- [ ] R3 A redeploy of the owner's test app: the journal shows `previous VM <id> stopped` and no `kept` or `unknown`. The change of that app's service VM and backend is recorded for R5.
- [ ] R4 Watch for one day: `journalctl -u mjolnir -o cat | grep -E "previous VM .* (kept|unknown) \("`. Any `deadline`, `stale`, `expired`, `died`, `registry`, `no_answer`, `ending`, `abnormal`, `gone`, `unproven` or `internal` is reported to the orchestrator with its lines. (Second text, 2026-12-31.) `base` is expected beside any pass through the base-file lock: an install, a renewal, a removal, an unpinning, the removal of an automatic owner, also one that changed nothing or failed.
- [ ] R5 **Way back.** (Second text, 2026-12-31.) The precondition of `DE` D6, read again; without it there is no rollback. No deploy runs and thirty seconds have passed since the last one ended. Read `GET /api/apps` and what every public host serves: this is the state the rollback is compared with. Activate the release recorded in R0 by the runbook's controller rollback (`docs/runbooks/application-releases.md`). Check as R2, with the apps compared by name against the state just read, and the difference of that state from R0 explained by the changes recorded since R0. No file needs restoring (D12). Every VM named as `unknown` since R1, and every VM of a deploy the switch may have cut, is looked at after the restart, process, guest, row and routes, before any `mj kill`; VMs named as kept are looked at the same way.

## Afterwards

- [ ] O1 `docs/runbooks/application-releases.md` and `CLAUDE.md`: the three results and their words; the grep of R4; that `route: "pending"` means an incomplete cutover; the settings of D5; the line of D1 and what to do about it.
- [ ] O2 Beads: on `mjolnir-migo` the words a later retry would start from (D9, limit 2); on `mjolnir-k9rm` that it is the stated exception to D1 (D9, limit 1); on `mjolnir-08hs.8` that the counter of D6 stays when the `[[cert]]` editor goes; on `mjolnir-08hs.7` limit 3 of D9.
- [ ] O3 At the fold, the sentences of the pending `gateway-serving-query` requirements that the spec delta names.
