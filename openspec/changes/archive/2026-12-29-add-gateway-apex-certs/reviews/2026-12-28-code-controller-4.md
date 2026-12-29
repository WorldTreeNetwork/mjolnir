READER: codex gpt-6.3-astra high
VERDICT: send-back

Reviewed only the lib/ and test/ delta in `26586579` against D8 and the three round 3 findings. Paths below are relative to `lib/mjolnir/` unless otherwise marked.

## Must fix

### 1. Critical — A reboot can make the deploy stop a different, serving process

`deploy/runtime.ex:588–603,643–650,772–788`, `vm.ex:426–447,469–495,869–879,2721–2731`, `network.ex:56–63`.

A is registered as `99dn6s7bZoVpjzYciVNgN` and the displaced row uses its UUID `01234567-89ab-cdef-0123-456789abcdef`. The checked table serves the app on B at `10.240.86.130:3000` and a hand-written host at `10.224.22.140:9876`. Runtime reads A's recovered TAP address, `10.253.0.107`. While it waits for B's state or the lock, A reboots. Resume creates a TAP at the canonical allocator address, `10.224.22.140`. The hand-written host now reaches A. Reboot writes no deploy row, so the generation check passes. Runtime compares the table against the old address, then `VM.stop/1` resolves the ID again and stops the replacement. The prior allocator guard would have vetoed this particular stop.

I reproduced this with real D7 output, the deploy registry, TAP recovery, `VM.get/1` and `VM.stop/1`, using registered test GenServers. I paused B's state reply, exchanged A's processes and released B. The replacement received a normal stop and the deploy returned success. With a stable process and a route to its recovered address, the deploy correctly kept it.

**Smallest fix.** Bind the stop to the process that supplied the address. Read B first, then under the canonical lock resolve A once, check its live state and the generation, and stop only that PID. A conditional VM operation can check the expected address and running state in the target process. On disappearance, change or timeout return pending. Avoid the ID-based force-kill fallback on this path. Moving the lookup inside the lock alone leaves reboot free to replace the process.

### 2. High — A registration gap hides a still-running previous VM from the deployer

`deploy/runtime.ex:588–596,643–649,691–711,759–770`, `deploy/orchestrator.ex:624–628,669–673`, `application.ex:76–96`, `reconcile.ex:148–178,323`, `vm.ex:426–447,1361–1374,1491–1493`.

After a controller restart, A's independent VMM can still serve while its durable running record waits for reattachment. The API already accepts B. B displaces A and the checked publication contains B's route and a hand-written host still pointing to A. Before A registers, `VM.get/1` returns `:not_found`. The new `:gone` branch returns `:confirmed` before checking either backend. A remains up, both sets of scheduled jobs can run, and the open request gets neither A's ID nor the D8 shared-database warning. No later pass stops A. The registration gap is also possible between a crash and resume. A registered, blocked process returns `:unreachable` and correctly yields pending. Ordinary boot registers before init, but the separate resume claim can precede registration.

I reproduced the silent result with real StateStore running intent, an active-scope attach plan, real VM lookup and a D7 table containing both hosts. The response had neither `route` nor `route_detail`. Registering A immediately afterward resolved the UUID at the hand-written address. This branch preserves A but breaks D8's reporting contract.

**Smallest fix.** Treat a missing registration as unknown and use `keep_previous/4`. If retaining the quiet result for a definitively gone VM, require positive evidence it cannot still be live or recovering. At minimum, running intent, a pending attach or resume, or an unreadable liveness source must produce pending. Split the unconditional absence expectation at `test/mjolnir/gateway/cutover_test.exs:860–875` into gone and recovering cases.

### 3. High — A timed-out check can leave a same-group child after the immediate command exits

`gateway/config.ex:347–380,393–419`, `test/mjolnir/gateway/cutover_test.exs:574–640`.

GNU timeout removes the recycled-PID hazard and kills a group whose direct command stays alive. Its timer ends when that command exits. I ran `Config.check/1` with a 300 ms limit and a shell checker that started a TERM-ignoring child inheriting stdout, then exited zero. All three processes shared the timeout PGID. The open descriptor held the port until the 500 ms grace expired. The call returned `:gateway_config_unreadable` at 801 ms. The child wrote a sentinel at 1.15 seconds. I also killed the owner after the child started. The checker exited on a broken pipe and the child again wrote the sentinel. Closing the port cannot stop that child. Both checked-in fixtures keep the direct shell looping, which misses this case.

This violates D8's explicit cleanup guarantee for a timed-out check. I reproduced it with a wrapper. The shipped offline Rust checker has no such helper today. I saw no evidence of this leak with that binary.

**Smallest fix.** Keep the process monitored by GNU timeout alive through descendant cleanup. For this case a supervisor can own an internal stdout pipe, wait for both checker exit and pipe EOF, and keep draining if the BEAM port disappears. On Linux a child subreaper can instead wait for all descendants. Keep the timeout group anchored throughout and avoid signaling PIDs found by enumeration. Add both early-exit and broken-pipe sentinel cases.

## Other decisions

- **Round 3a closed.** `gateway/route_reconciler.ex:170–184` monitors and unconditionally kills the active writer on normal stop, waiting up to one second for DOWN. The held worker was dead before the replacement started. Its check has no rename authority.
- **Round 3b partial.** Stable UUID and canonical lookups use the same resolver as stop. Missing network, bad address and unreachable state retain A. Findings 1 and 2 cover process replacement and absence.
- **Round 3c partial.** Nonpositive integer budgets started nothing. Limits of 1, 2, 3, 10 and 25 ms all returned 137 without a late sentinel. Explicit port closure and owner death cleaned up a silent group while its checker waited. Valid JSON with status 124 or 137 failed. A simulated systemctl returning either code left a stale marker pending and required fresh matching evidence for success. Missing timeout failed closed without launching the command. The unit allows executable reads and group signals, requires no ordinary /tmp write and uses whole-service cleanup only at service stop. Finding 3 remains.
- **Admission and adoption.** Domain set shares one checked document. Domainless admission skips D7 even when timeout is missing and the immediate cutover path is unchanged. Adoption maps snapshot disappearance to VM-not-found before put and retains the canonical lock and second liveness check.

## Deliberate breaks

Each ran alone against all 39 tests in `test/mjolnir/gateway/cutover_test.exs` with seed 789. Restoring the code returned 39 passes.

| Break | Result |
| --- | --- |
| Remove the terminate callback's worker kill | 1 failure, normal stop at line 1106 |
| Use the canonical allocator for A only | 1 failure, legacy live address at line 815 |
| Add two seconds to the GNU limit while keeping the port deadline | 3 failures, output and child cleanup, owner death and short deadline at lines 574, 609 and 1349 |

## Can follow

- **Medium** — `gateway/config.ex:371–378`, `systemd/mjolnir.service:65–66`. Inherited stderr printed an unsupported inline dummy token in a TOML diagnostic. Supported token-file contents stayed out of the check. Discard checker stderr via /dev/null without merging it into JSON.
- **Low** — `api/domains.ex:73–76,194–201`. An invalid name now incurs a full checker call before returning 400. Move the shared snapshot after `Names.check/1`.
- **Low** — `gateway/publisher.ex:286–297`. An injected reload callback ran after its caller returned deadline. Cancel timed-out callbacks. Production uses the separate systemctl path.

## Verification boundary

232 checked-in tests passed in 14 distinct single-file runs, including four local gateway binary tests. I repeated the restored cutover file separately and ran 13 temporary probes, some asserting the failures above. macOS, GNU coreutils 9.7, `MJOLNIR_API_PORT=4395`. The macOS prctl warning was nonfatal. VM processes, scope status, reload and applied markers were simulated. The systemd unit was reviewed statically. No Linux service, KVM, production contact, deployment, commit or push.
