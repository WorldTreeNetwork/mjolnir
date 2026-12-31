# Tasks

Second text after its review, 2026-12-31. `D1` to `D12` are in [`design.md`](design.md); "steer n" is [`steer.md`](steer.md); `DE` is `add-domain-edit-on-current-row`. A task states no rule of its own. A1 to A3, TA1 to TA3, RH2 and RH3 moved to `DE` with steer 1, so those names are absent here. Lines amended now carry "(second text, 2026-12-31)"; B0 and TB10 are new. Third text, 2026-12-31 (steer 15): `RL` is `add-registry-complete-load`; B0, the R13 line of B5, most of TB10 and of RH10 moved there, and lines amended for it carry "(third text, 2026-12-31)". Fifth text, 2026-12-31 (advise round 3, steer 26 to 32): B3 to B5, TB4, TB7 and the rollout are rewritten for the narrowed contract; "the plan" is `../add-registry-complete-load/rollout-plan.md`. Fourth text, 2026-12-31 (advise round 2, steer 17 to 23): B2 to B5, TB1, TB2, TB4 to TB7, RH5, R0, R4, R5 and O3 are amended and carry "(fourth text, 2026-12-31)". `DE` is at its fifth text and `RL` at its second.

Every commit obeys the invariant of D10. Its inventories are a start, not a limit.

## Before the build

- [ ] P1 The contract is accepted by a review.
- [ ] P2 `DE` and `RL` have landed on `main` (D2; third text, 2026-12-31). The build starts from there.
- [ ] P3 The builder reads the points of the design's "Unverified" that are still open and reports any that does not hold before B2.

## The build

- [ ] B1 `BaseFile.transact/1` counts and `BaseFile.activity/0` reads; `Mjolnir.Application` creates the reference before its first child when none exists (D6). Commit 1 of D10.
- [ ] B2 `Mjolnir.VM` answers `{:stop_by, expiry}`, with the answer before the stop, and offers the lookup of D4: hunks W2 and W3 of D8, and no other line of `vm.ex` (fourth text, 2026-12-31). Commit 2 of D10.
- [ ] B3 (Fifth text, 2026-12-31.) `Mjolnir.Deploy.Stop`: the function the deploy calls, which starts the keeper and the worker, waits to the end and classifies by T3 and T4 of D7; the worker, steps 1 to 10 of D3; the keeper and the numbers of D5; the seams of D11. Commit 3 of D10.
- [ ] B4 (Fifth text, 2026-12-31.) `Deploy.Runtime` notes the activity immediately before it asks for the publication, calls that function, and reports by D7 with the decision line, for a distinct displacement only: hunks Q1 to Q5 of D8, and no other line of `deploy/runtime.ex`. `Deploy.Orchestrator` carries the three `previous_vm` fields in its result and its type. `VM.stop_if/2` and `same_process?/2` leave: hunk W1. A line outside the hunks that has to change is reported before it is changed (D8). Commit 4 of D10.
- [ ] B5 The comparison of D8 (steer 17, 24, 32). The builder's report has one row per mutant: the mutant, the test (an existing one by file and line, or the new one), the failing line. It lists every changed line of `vm.ex` and `deploy/runtime.ex` under its hunk, and says that none is outside. (Fifth text, 2026-12-31: `strip_helpers/1` is retired first, D8.)
  - In commit 2, `vm.ex` leaves the byte list and is compared by hunks W2 and W3, with the altered files of D8. Mutants: those of V7, V8, V9 and V11.
  - In commit 3: the mutants of V1 to V6, V10, M1 to M4, M8, M9 and M14, each made in `deploy/stop.ex` (V10 also in W2).
  - In commit 4, the comparison of `deploy/runtime.ex` gains Q1 to Q5 and that of `vm.ex` gains W1, each with its altered files. Mutants: M5 to M7 and M10 to M13; for Q1, Q2 and Q4, each keep given the word of another row of T2; and every mutant of commit 3 once more on the worker as wired.
  - `deploy/vm_lock.ex` stays in the byte comparison. What D8 names as held owes no row.

## Tests

How things are observed, and the seams, are in D11.

- [ ] TB1 *Every condition, and the order.* A clean stop records its reads, by the reading functions or by tracing them (D8); the record is the order of D3. For each of steps 2 to 8 one case in which only that condition fails: nothing is sent (the stand-in counts requests: none), the result is `kept` with the word of D7. A pure check that the deploy has already made on the same body is failed by giving the worker its input directly. Inside step 2 three cases, one per condition in its order; when the process is no longer the registered one, no later read is in the record. Malformed evidence at step 4 and a failed count read at step 6 keep. *Wrong implementation that must fail, per case:* the worker without that step. For step 7: `VMRegistry` is restarted at the gate before step 7 while the old process lives. (Fourth text, 2026-12-31; mutants M1 to M3 of D8.)
  - *The lock comes first.* Another process holds A's lock: the stand-in has had no state read when the test looks, and gets one after the holder lets go.
  - *The request goes to the process that was read.* At the gate before step 9, A's registration is given to a second stand-in: the first receives the one request, the second none.
  - *Two failures at once.* A gate before step 8 held past the decide limit with evidence older than the window: `deadline`, not `stale`.
- [ ] TB2 *The stop that takes effect later (D4), forced.* (Second text, 2026-12-31.) A stand-in answers its state read and then blocks in a call until the test releases it.
  - released before the expiry: `:accepted`, it ends once with reason `:normal`, `stopped`;
  - released after the expiry and before the worker's wait for an answer ends (the clock seam is advanced): the answer is `{:refused, :expired}`, the stand-in runs on and is still registered, `kept` with `expired`, one request in all;
  - released only after that wait has ended: the deploy has `unknown` with `no_answer` and sentence S3; the stand-in then refuses, runs on, and received one request in all. *Wrong implementation that must fail:* `GenServer.stop/3` in step 9, under which the stand-in ends when released;
  - the VM's real clause, run inside a test GenServer that hands the request to `Mjolnir.VM.handle_call/3` with a VM state and gates its own `terminate/2`: with the gate held past the wait for the end, `unknown` with `ending`, and the answer `:accepted` was received while the gate was held; with the process killed while the gate is held, `unknown` with `abnormal`; with the gate open, `stopped`. *Wrong implementation that must fail:* the answer given through the stop tuple, under which the first case reads `no_answer`;
  - a stand-in that ends for another reason while the request is queued: `unknown`, `gone`, told before the expiry; the kill during `terminate/2` above gives `abnormal` before the expiry too;
  - (fourth text, 2026-12-31) a stand-in that is not `running` and takes the request after its expiry: `expired`, not `not_running`;
  - the clause called directly: an expiry in the past and a state that is not `running` are refused and the process state is unchanged.
- [ ] TB3 *The schedule of D1.* B replaced A and is confirmed; at the gate before step 6 a deploy replaces B with C and its publication is confirmed and loaded; the gate is released. A is stopped, no row names A, the generated file has no route to A, and the name is served at C. Then the same gate with an adoption of A started, with a snapshot name supplied and A an admissible target, and the test waits until that adoption has reached its attempt to take the lock (second text, 2026-12-31): it waits for the lock, A's count is unchanged at step 6, A is stopped, and the adoption answers that the VM is not found. Then C already served before step 4: A is kept with `veto`. This test records D1; its first two cases assert no keep.
- [ ] TB4 *The deadline, the classification and the return (D5, D7).* (Fifth text, 2026-12-31; steer 27 to 31: rewritten. The cases of the guard's start, its loss, its line and its forwarding are gone with their subject.)
  - another process really holds A's lock past the end: the deploy returns `kept` with `deadline` no later than the end plus the cleanup bound, and the stand-in received nothing;
  - a gate before step 8 held past the decide limit: `kept`, `deadline`, nothing sent; with evidence older than the window as well: still `deadline`;
  - evidence older than the window at step 8 (gate before step 6, clock advanced): `kept`, `stale`;
  - a veto or a count read that answers late, by its own limit of today: its own word when it fails, and `deadline` at step 8 when it passes late; the veto's journal line is that of `main`;
  - a gate before step 9, after the clock was read, held past the expiry and released no later than half a second after it: the request arrives expired, the stand-in refuses, `kept` with `expired`. *Wrong implementation that must fail:* an expiry computed at the send, not at step 8;
  - the same gate, with step 8 read just before the decide limit, held until after the decide limit and before the expiry: the stand-in accepts, `stopped`;
  - a stand-in whose clock equals the expiry accepts; one millisecond later it refuses;
  - the worker killed by the test before any announcement: `kept`, `died`, at once;
  - the worker killed at the gate `:announced`, before the send: `unknown`, `died`, at once; nothing was sent. *Wrong implementation that must fail:* that `DOWN` classified `kept`;
  - the worker killed after the request is in the blocked stand-in's mailbox: `unknown`, `died`; the stand-in, released before the expiry, accepts and ends, and in a second run, released after it, refuses. No second request in either;
  - a worker that reports and ends at once: the result is the report, not `died`, also for `stopped`, which has no word; a report that is already in the mailbox when the `DOWN` is taken wins;
  - a message with the reference and a pair outside T4: no report; the worker's end classifies. A message with another reference, and a second report after the first, change nothing;
  - the release of the lock stalls (the `:lock` seam) after the report: the deploy has its result at once;
  - a worker that neither reports nor ends by the end, with its kill made to have no effect in the test: the deploy returns `unknown`, `unproven`, no later than the end plus the cleanup bound. *Wrong implementation that must fail:* a wait without that bound;
  - *the keeper, as description (no promise is tested):* the deploy's process is killed while the worker waits for the lock: the worker ends and the lock is free afterwards (polled); the keeper killed: the worker ends, and the deploy reports by the worker's `DOWN`; a worker started with a dead keeper ends before any read.
- [ ] TB5 *The older base file (D6), forced, with the real `Certs.ensure/2`* and its `after_read` hook (`certs.ex:476`) on a base file in a temporary directory, against the simulated gateway. B replaced A. A route from J to A's address is in the base file; an install is held at `after_read`; the route is removed from the file; the publication is confirmed; the decision runs: `kept` with `base`, nothing sent. The install is released, writes J back and reloads: A runs and serves J. *Wrong implementation that must fail:* the decision without step 5. Further cases (second text, 2026-12-31: the first two are new):
  - *a completed overlap:* nothing in flight at the note; the install begins after the note and reads the file with J; J is removed before the publication's check; the install is released after the veto has answered and ends before step 5 (gate before step 5). Both reads show nothing in flight and the pairs differ: `kept`, `base`, nothing sent. *Wrong implementation that must fail:* step 5 passing whenever nothing is in flight at each read, under which A is stopped and J is routed to it;
  - *in flight at the note, ended by step 5:* `kept`, `base`, nothing sent;
  - an install that began and ended before the note, with J written: `kept` by `points`;
  - an install that begins at the gate before step 6, after step 5: A is stopped, and the base file it writes has no J;
  - no base-file edit at all: stopped.
  The first three cases once more with a publication confirmed by inference: the same results.
- [ ] TB6 *The counter.* Two edits one after the other leave `began` and `finished` equal and two higher; a holder killed inside `transact/1` leaves them apart, and the next `transact/1` brings them together before it counts itself; `ensure/2` calls `transact/1` once per call; without a reference `activity/0` is `:unknown` and the decision keeps; a note of one reference and a read of another keeps, with equal numbers in both; a note that is busy and a second sample equal to it keeps; an edit that begins between the two readings of `began` inside `activity/0` gives `:unknown` (fourth text, 2026-12-31; D6, "The instant of a sample"; mutant M9); a second start of the application in one node keeps the reference it finds, with a process inside `transact/1` across it (second text, 2026-12-31).
- [ ] TB7 *The result (D7).* (Second text, 2026-12-31.) For each row of tables T2 to T4 of D7, `stopped` without a word among them: the deploy's fields, the decision line and the sentence (fifth text, 2026-12-31); `untyped` and an incomplete registry together give `untyped`; the same three fields in the orchestrator's result and in the last line of the deploy API's answer. The `untyped` case uses the check of the earlier binary, as TR3 of the `remove-elixir-gateway-parser` rehearsal: the sentence is S2 with `untyped`, and `route` is `pending`. A VM kept by the veto logs the veto's line and the `kept (veto)` line. The cases of "Every keep of the earlier controller" all still keep. On each of the two guest paths: a first deploy, and a redeploy onto the same canonical id, whose publication fails and whose check of the new VM fails, give `route: "pending"` with the detail of today and no `previous_vm` field; the same successful give no `route` field and no journal line; a distinct displacement with a failed publication gives S1a with `route`, and with a confirmed publication that does not show the name at the new VM gives S1b with `served`, `omitted` or `target`.
- [ ] TB8 *With the real gateway* (hooked binary, D11): a redeploy stops its previous VM on a `socket` and on an `unchanged` confirmation; a drop-in that routes another name to A keeps it with `points` when it is in the check and with `veto` when it is live only; a reload held at `reload:built` at step 4 keeps with `veto`; TB5's first case once more against the real binary.
- [ ] TB9 *Settings.* (Second text, 2026-12-31.) Under `off`, and with a publication confirmed by inference: TB2, TB4 (its first case) and TB5 (its first two cases) give the same results; the gateway is asked nothing (the seam counts no question); the body judged is the one the confirmation returned. So with typed routes, `off` and a clean publication during an install the VM is kept, where the earlier controller stopped it; the spec's rebase says so.
- [ ] TB10 *The word for an incomplete load (D2, D7).* (Third text, 2026-12-31: the test of the rule itself is TL1 and TL2 of `RL`.) The worker with a count read that answers `{:error, :incomplete_load}`, once by the seam and once with a registry really started on a directory with a bad file: `kept`, `registry`, sentence S2, nothing sent. A count read that fails otherwise, and a restart of the registry alone between the displacement and step 6: `kept`, `count`. *Wrong implementations that must fail:* that answer reported as `count`; that answer taken as a match.

## Gates

- [ ] G1 Mac: gateway, deploy and API suites over at least four seeds at every commit of D10; the warning set compared with `warnings-4acf8ce9.txt`.
- [ ] G2 Linux, OTP 27, in the campaign's test VM (`. /srv/rehearsal/bin/env.sh`; tree `/srv/mj`), hooked binary required: the three suites at each commit, the full tree once at the head. `MJOLNIR_API_PORT` set per run. Failures of the full tree that belong to the families failing on the base commit in that VM are listed apart and count neither for nor against the gate.
- [ ] G3 Code review before the rehearsal, with the mutant rows of B5 in hand.

## Rehearsal, in the test VM

Snapshot `gateway-restructure-test-vm-2026-12-30`, `--memory 8192`. No KVM there: a previous VM is a stand-in process, as in the `remove-elixir-gateway-parser` rehearsal. The plan's certificate-store precondition is read before every controller restart of the rehearsal, RH9 in both directions included, and its value recorded (fifth text, 2026-12-31). After every restart the stand-ins are started and registered again before the next line (D12).

- [ ] RH0 Save what the later lines go back to: the controller release that is live on production, which then holds `DE` and `RL` (its commit recorded; third text, 2026-12-31), the gateway binary and unit, the configuration files, and the fact that there is no `cert-requests.json`.
- [ ] RH1 The release of RH0: a redeploy of the test app stops its previous stand-in. This is the base line.
- [ ] RH4 The release of this change: a redeploy stops its previous stand-in; the journal has the `stopped` line.
- [ ] RH5 (Fourth text, 2026-12-31; steer 23.) With a drop-in that routes another name to the stand-in's address: kept, word `points`; the map that `Runtime.start/4` returns in the release has sentence S2 in `route_detail` and the three fields, and the journal has the decision line and the veto's or the check's own lines as on `main` (D12). The API's last line is not part of this line; TB7 shows it. Remove the drop-in and reload.
- [ ] RH6 A base-file edit held open through the cutover (by `rpc`, `BaseFile.transact/1` around a wait): kept, `base`. After it ends the next redeploy stops its previous stand-in.
- [ ] RH7 (Second text, 2026-12-31.) A stand-in that blocks after its state read: the deploy returns `unknown` with `no_answer`; released afterwards, the stand-in is still running. Then a new redeploy, whose previous VM is the stand-in the row names now: that one's lock is held by `rpc` past the end: `kept`, `deadline`; the lock is free after the holder lets go.
- [ ] RH8 The gateway replaced alone by the binary without typed endpoints that the `remove-elixir-gateway-parser` rehearsal used (built from `54f9c0b1`): a redeploy keeps with `untyped` and S2. The gateway of RH0 again: the next redeploy stops.
- [ ] RH10 (Third text, 2026-12-31: the rule itself is rehearsed in `RL`.) With the controller stopped, a file that is no valid record is put into the registry directory; started, the journal has `RL`'s line, and a redeploy keeps with `registry`, S2 and the three fields; the file is moved out and the controller restarted; the next redeploy stops.
- [ ] RH9 The way back: the controller of RH0. It starts, confirms a publication, and a redeploy stops its previous stand-in. Then forward again.

## Rollout

(Fifth text, 2026-12-31; steer 29, 30: rewritten.) By the plan, `../add-registry-complete-load/rollout-plan.md`, steps R0 to R4, and not before the plan is accepted nor before the deploys of `DE` and `RL` are done and recorded (D12). This change adds:

- [ ] R0 Recorded before the hold: that the owner's test app has a running VM nothing else names. The rollback set is `/var/lib/mjolnir/rollback/serialised-stop-<date>/`. The campaign's test VM is killed.
- [ ] R1 As the plan.
- [ ] R2 As the plan.
- [ ] R3 **This change's test step** (D12): a routed redeploy of the owner's test app. Its assertions: no `route` field, the journal line `previous VM <id> stopped`, and that VM gone from `mj list`. Recorded: the test app's row. Then the plan's "The end of a test step".
- [ ] R4 **Way back**, by the plan, with D12's two additions: the settings read and the quiet interval kept before the restart; after it, the displacement records since this change went live read and each displaced VM looked at, before any `mj kill`.
- [ ] R5 **One day after.** The displacement records of the day are read (D12), and for each the decision line beside it, when there is one. Every displaced VM whose line is not `stopped`, or is missing, is looked at itself and reported to the orchestrator with its lines. `base` is expected beside any pass through the base-file lock. Nothing is counted.

## Afterwards

- [ ] O1 `docs/runbooks/application-releases.md` and `CLAUDE.md`: the three results and their words; how a displaced VM is found afterwards (D12); that `route: "pending"` means an incomplete cutover; the settings of D5; the word `registry` beside `RL`'s entry on its line (third text, 2026-12-31).
- [ ] O2 Beads: on `mjolnir-migo` the words a later retry would start from (D9, limit 2); on `mjolnir-k9rm` that it is the stated exception to D1 (D9, limit 1); on `mjolnir-08hs.8` that the counter of D6 stays when the `[[cert]]` editor goes; on `mjolnir-08hs.7` limit 3 of D9.
- [ ] O3 At the fold, the sentences of the pending `gateway-serving-query` requirements that the spec delta names, and every inherited scenario that ends in a stop, as its last bullet says (fourth text, 2026-12-31; steer 21).
