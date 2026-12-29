READER: codex gpt-6.3-astra high
VERDICT: send-back

Reviewed only `82af70e0` against `e3edfe07`. Round 4 finding 1 and the stderr item are closed. Finding 2 is closed for a missing entry but remains open when the VM registry itself is unavailable.

## Must fix

### High — A VM registry restart can hide a running previous VM from the deployer

`lib/mjolnir/vm.ex:507–534,2762–2770`, `lib/mjolnir/deploy/runtime.ex:593–601`, `lib/mjolnir/deploy/orchestrator.ex:624–628,669–673`.

B displaces A and its publication confirms. Runtime reads B, takes A's lock and requests A's state. While A is answering, the VM registry goes down independently of the deploy registry and HTTP request. A traps exits and can keep running (`lib/mjolnir/vm.ex:1549,2522–2525`). If A replies before the registry returns, the identity check at line 515 raises `ArgumentError` for an unknown registry. The handler catches only exits. The first lookup at line 507 is outside that handler altogether. The deploy crashes after committing B. The open client receives neither A's ID nor the warning about concurrent jobs against the shared database. The replacement log survives.

I held A's state reply, stopped only the local VM registry under its supervisor, then released A. Both registered stand-ins survived, A retained running intent and the deploy row named B. I observed the exception at line 515 and separately at line 507. Replaying the held reply against the parent returned `pending` with A's ID and warning. Its subsequent B lookup was protected by `live_ip/2`.

**Smallest fix.** Use a lookup helper local to `stop_if/2` for the initial selection and both identity checks. Treat a registry lookup raising `ArgumentError` as unavailable, returning no match so Runtime takes the pending path. Keep the stop PID-bound. Test removal of the registry during the state reply and assert both processes survive and the open caller receives the ID and warning.

## Can follow

- **High, existing race with a wider window** — `lib/mjolnir/deploy/runtime.ex:593–599`, `lib/mjolnir/api/domains.ex:84–90,260–266`. A domain edit reads A before B displaces it and writes A back while the deploy waits for A's state. The generation check now precedes that wait, up to ten seconds. I built the new route to A from the resulting row, then released A. This commit stopped A and returned success. The parent saw the changed count and kept A. Move the generation check to the end of the predicate after the state read under the same lock. The underlying stale full-row write is already tracked as `mjolnir-zdea`.
- **Medium** — `lib/mjolnir/vm.ex:518–525`, `lib/mjolnir/deploy/runtime.ex:697–716`. A queued stop or slow termination outlives the timeout. The result and progress line say A is still running and both versions run, even when A subsequently exits normally. Say A may still be running and a requested stop may still finish. Keep the ID, check-before-kill instruction and shared-database warning.
- **Low** — `test/mjolnir/gateway/cutover_test.exs:1539–1546,1568`. Linux exposes FD 2 through a symlink. GNU `stat -c` reports the link's inode, so the assertion can fail with correct redirection. Use `stat -Lc` in the GNU branch. Verified the distinction with GNU stat and a symlink to /dev/null on macOS.

## Other decisions and verification

- **Finding 1 closed.** Runtime reads B first. Under the canonical lock, one PID supplies A's state and receives the normal stop. Later lookups only compare identity. A swap, death during the predicate, non-running state, suspended server or busy read did not stop another process. A missing registration with durable running intent returned pending with the previous ID. There is no ID-based force kill.
- **Teardown and time bound.** Ordinary Linux and microkernel redeploys stopped A. As with graceful `VM.stop/1`, real `VM.terminate/2` moved the fixture root into trash, passed the TAP configuration and a cleared root path to hypervisor cleanup, then deleted the running record. Cloud Hypervisor requests scope stop and TAP deletion at `lib/mjolnir/hypervisor/cloud_hypervisor.ex:163–194`. State read and stop each get their own timeout. With an 80 ms limit and a 250 ms delay after the reply or in termination, Runtime returned pending in 83 and 80 ms respectively. A second process acquired the lock before teardown completed. Both stops finished normally.
- **Stderr closed.** At `lib/mjolnir/gateway/config.ex:368–392` the shell replaces itself with GNU timeout, forwarding quoted positional arguments. A quoted executable path, spaces, both quote types, an empty argument, newline, glob, dollar sign and flags round-tripped exactly. Status 39 survived and the dummy diagnostic stayed off stdout and out of the captured run log. Deadline, group kill and owner-death tests passed. Invalid names skip the checker. I found no new secret exposure or unbounded stop wait.
- **Boundary.** 104 checked-in tests passed across seven single-file runs on macOS with `MJOLNIR_API_PORT=4395`. Temporary probes used registered GenServers, the local StateStore and deploy registry, simulated publication and a cleanup double. The Elixir sources and tests matched the reviewed commit. No live Linux service, KVM, production contact, deployment, commit or push.
