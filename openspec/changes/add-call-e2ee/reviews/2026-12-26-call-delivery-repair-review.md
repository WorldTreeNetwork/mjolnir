# SEND-BACK

Reviewed the seven commits from `80580f28` through `69e51418` against `fc8f9637` on main. Keep calls off and hold the new gateway rollout. A successful check can still lead to a cold-start failure for every site. The controller tools now catch the original relay typo before activation, but a supported settings change can still take the controller down.

Line numbers refer to `69e51418`. RC means `scripts/release_control.py`, GW means `native/mjolnir_gateway/src/`, and guide means `docs/runbooks/call-page-ingress.md`.

## Earlier findings

| # | Status | Retest and evidence |
|---|---|---|
| 1 | Partly resolved | Empty or invalid relays on disk with a healthy old process now fail the process comparison or both-release check before snapshot. A later edit fails before switch (RC 592–614, 963–985, tests 666–724). No reproduction through ordinary guarded activation. Plain restart, boot and an interrupted settings transaction still have no such protection (Justfile 289–291, lib/mjolnir/application.ex 15–21, 147–154). |
| 2 | Partly resolved | Missing file, export, quoted multiline and duplicate reproductions refuse (RC 191–242, tests 624–640, 736–759). No silent omission found on the shipped single-file path. The off shortcut still trusts incomplete evidence about other sources and the replacement unit, see 6 below. |
| 3 | Partly resolved | The candidate rejects a pre-existing protected conflict before deploy, and the exact app host is filtered while configured (RC 1383–1391, lib/mjolnir/gateway/routes.ex 123–178). Still reachable via fallback or emergency disable with the route installed, then reconciliation and restart. See 1–4 below. |
| 4 | Partly resolved | Record, manifest, embedded ID, unit directory and live stamp checked when enabled (RC 453–485, 525–561, 971–974). Off builds and named rollback units have blind spots. Helper preservation is best effort. |
| 5 | Partly resolved | Staging, real config parsing, atomic rename, reset and health checks improve the normal path (RC 657–767, 1040–1141). Identity, transactions, crash recovery and fallback remain unsafe. |
| 6 | Partly resolved | Private snapshot and constrained names close the provenance reopen (scripts/deploy.sh 113–136, 153–162, clients/call-crypto/scripts/artifact.py 195–250). Packaging compares files, but ownership comes late and the first off activation never checks embedded bytes. |
| 7 | Resolved | Both numeric reproductions fail. The controller accepts a conservative subset, as intended (lib/mjolnir/call_page.ex 27, 102–105, 138–175, clients/call-crypto/call/relay-config.ts 10–30). |
| 8 | Partly resolved | Transfer and first host ingestion now precede base replacement. Build, seal and activation checks still follow it (scripts/deploy.sh 159–198). |
| 9 | Resolved | The added SSH probe has a 20 s connect limit and 150 s default total, regular-file check and strict answer handling (scripts/deploy.sh 12–19, 79–107, RC 231–242). CLAUDE.md 81–97 corrects flags and socket gating. This does not bound the whole deploy. |
| 10 | Partly resolved | Site boundary, explicit SAN guidance, SNI, withdrawal and nonempty asset checks improved (guide 41–50, 203–262). Bare apex, config mode, renewal and post-disable reservation still matter. |
| 11 | Partly resolved | Kill now requires fresh result, changed PID, restart count, custody and new allowed/denied connections (scripts/test-call-ingress-unit.sh 97–119). Stronger modeled failures and module tests still leave real systemd, packaging and recovery unproved. |

## Findings and smallest repairs

### 1. P0 — Generated writes can still strand the whole gateway

The ordinary same-name app collision is much less likely while enabled. But a failed change can remove the origin automatically, and the recovery table also prescribes direct disable (RC 1133–1140, guide 341–347). Neither removes the Unix route. The reservation then disappears. A colliding app can reappear at boot, on a VM event or during a settle pass (config/prod.exs 9, lib/mjolnir/gateway/route_reconciler.ex 5–12, 23–39, routes.ex 152–178, 265–284). HUP retains the old table, while reboot, crash restart or `just gateway-restart` exits on that same merge (GW config.rs 1014–1028, main.rs 1880–1888, 2231–2241, Justfile 335–336). A later guarded binary deploy normally refuses. This is conditional, not a claim that every bad TCP route is fatal.

Certificate issue and renewal also rewrite the **base** and PEM files without validation. The helper treats even failed reload as success (lib/mjolnir/api/certs.ex 160–179, 264–273, lib/mjolnir/gateway/certs.ex 284–315, 358–363, 783–819). These are routine writers. A bad merge is less frequent than a write, but one surviving rejection can cost every site.

**Repair.** Reserve the hostname independently until explicitly retired. Give all writers one gateway lock and one publication helper. Under it, stage the complete proposed base and sorted drop-ins, use the installed binary's `--config` and `--config-d` as the service, refuse skipped intended changes, then atomically publish, confirm that generation and restore on failure. Stage certificate pairs together. Guard the restart recipe too. Avoid blocking controller startup on a lock already held by activation.

### 2. P0 — The documented bare apex can break the shared ACME order

Guide 175–183 permits an empty subdomain. For a `none` apex with derived SANs, GW config.rs 597–612 adds both the apex and **.apex**. I got exit 0 and one Unix route from the built checker for that case with TLS, ACME and a dummy token. check_config.rs 76–84 only checks for a nonempty list. The invalid identifier goes unchanged into the order (acme.rs 349–359). HUP reports the swap before asynchronous issuance, which can fail while the current certificate still covers the apex. On restart the cache needs every identifier, issuance is synchronous and failure propagates before service (acme.rs 273–308, main.rs 1974–1993, 2253–2261, 2291–2331). Both binaries use the same files.

**Repair.** For an empty label reuse the apex. Validate every derived identifier, add a regression test and exclude bare-apex auto-derivation from rollout until fixed. Require a usable cached primary covering the proposed shared names before unattended restart, or provision coverage separately first. Check the actual order and cache even when public SNI works.

### 3. P0 — Gateway deploy can install a different binary or report success while down

RC 1383–1414, 1477–1488 locks install-config only. Two deploys share `.next` and `.previous`. B can replace A's checked path before A renames it, pairing B's bytes with A's unit. A config change can also invalidate both starts after the check. The restore scope begins after binary replacement, unit copy and daemon-reload. It requires both predecessors, restores no config and runs directly under SSH (scripts/deploy.sh 206–211). A disconnect can abandon it. The final check is outside recovery and can say “nothing changed” after installation.

RC 1263–1274 samples at roughly 0, 2, 4, 6 and 8 seconds, sleeps again and returns true. Death in the final sleep is missed. A restart before sample one becomes the baseline. A slow ACME attempt can stay alive throughout without serving HTTPS. A false failure can also stop a working new binary and restart an old one that rejects today's files. A detected early death with both backups and compatible unchanged configuration does restore and resample.

**Repair.** Run the entire operation in a host-owned unit under the gateway lock with per-run backups and unique staging. Check both binaries against frozen inputs and the units they will run under. Cover first replacement through final verification. Require a fresh invocation, no intervening restart, a final sample and bounded live listener/site probes on both paths. Preserve or restore a known-startable merge and report failed recovery explicitly.

### 4. P1 — A swap can confirm the wrong file, and exceptions bypass restore

RC 1201–1233, 1344–1373 always installs the default path. The server may have selected another `GATEWAY_CONFIG` or frozen env mode. The proposed check forces TOML. HUP can reload unrelated settings and genuinely log a swap (GW config.rs 381–385, 642–675, main.rs 2224–2264). The transient uses current user/group and selected environment properties, omitting candidate changes, private tmp, home restrictions and state directory (systemd/mjolnir-gateway.service 9–29). A file visible to the check may be hidden at startup.

The positive signal is real but only a substring after a cursor, unrelated to PID or content. Another HUP can supply it, info filtering can suppress it, and listener changes are ignored. Thirty journal calls with 20 s timeouts exceed the promised 15 s (RC 1235–1254, 1295–1301). Rejection or timeout returned normally triggers restoration. I injected a reload exception after rename and found the new file still live. A cursor/read exception can do the same. Death after swap is unchecked.

**Repair.** Require the running and next service to agree on TOML mode, paths, identity and sandbox or refuse. Confirm invocation and loaded generation plus fresh probes against one deadline. Protect every step after rename, restore disk before fallible diagnostics, restart if dead and verify recovery.

### 5. P0 — Supported socket settings can stop the controller or certify a disconnected gateway

A real local packaged eval returned `complete=true` for owner 1. The shipped service creates a root directory. Custody requires the configured uid and rejects that directory (systemd/mjolnir.service 9–12, 50–54, lib/mjolnir/call_ingress/config.ex 44–76, custody.ex 95–113, call_ingress.ex 77–83). This is predictable before stopping Postgres. Restore can recover after interruption, unless the tool dies. RC 711–727 also grants the probe the **requested** gid. A wrong gid can pass while the gateway lacks access. The test stubs that response (scripts/test_release_control.py 1036–1058).

**Repair.** Enforce owner 0 and the actual gateway group on these units before install. Probe using the real service credentials and restrictions. Check the effective socket backend and host when changing an existing route. Verify ingress on enabled activation and rollback too (RC 854–869, 925–937).

### 6. P1 — Validation does not establish the next effective unit

RC 301–332, 372–385, 580–621 uses loaded properties, reads other sources once and runs eval only on a mention. An off candidate with another EnvironmentFile passes the conditional checks. A newly created optional file, an optional glob treated as a literal missing path, or pending drop-in edits can be invisible to the final comparison of env bytes and cached show text. For example a previously absent optional file supplying an origin after snapshot can break both page-free starts. These extra call sources violate the rollout contract, but the advertised refusal is incomplete. The old process environment cannot predict them.

RC 1050–1075 tests `--also-release` with the installed unit and active pins. Its own unit may lack the directory, or a compatible different build may be rejected. Check can pass with no live process. RC 1012–1022, 1544–1551 silently tolerates failed helper retention outside the lock. The fallback in docs/runbooks/application-releases.md 96–102 may then run an old guard.

**Repair.** Enforce the canonical required file on both effective units even off, refuse unsupported sources or pending reloads, and recheck all inputs under lock. Check extras as shipped with their own records. Distinguish configuration from liveness and require a verified retained helper before downgrade.

### 7. P1 — Settings edits can remove unrelated secrets and interrupt active transactions

RC 245–271, 1027–1037 drops any line containing the prefix. I passed a synthetic `RELEASE_COOKIE=has_MJOLNIR_CALL_inside` and a broken call assignment to the remover. It returned zero bytes. Both enable and disable can do this. Neither repeats the live input comparison after snapshot nor calls quiesce (RC 895–903, 1077–1122). Disable treats any snapshot error, including a guest failure on a live host, as recovery without a baseline. The guide omits the production backup and transaction requirements of docs/runbooks/application-releases.md 10–19.

**Repair.** Remove only recognized assignment keys, preserve unrelated lines and refuse ambiguous edits. Compare live bytes and unit again, require backup and quiescence for planned changes, and limit degraded verification to confirmed down recovery. Check the parsed probe hostname independently of snapshot success, including case and explicit port (RC 1103–1107).

### 8. P1 — Recovery is neither crash-safe nor specific to startup failure

The lock is real for the default check/change/activate paths (RC 49–53, 1450–1458, 1543–1547). It excludes neither independent restarts nor other writers. The state transitions are as follows (RC 693–709, 729–774, 1040–1183).

| Boundary | Disk and running state on failure |
|---|---|
| Check, live or proposed | Reads and optionally evaluates, checks gateway only when enabled. No live install or restart. Private work directory can remain. |
| Enable proposal, page pins, gateway, healthy baseline, or disable removal and source checks | Failure leaves live bytes and process alone. Disable can continue without guest or public checks. |
| Save previous, record validated, install | Until rename the old file remains. Backup may already be overwritten, even on an idempotent retry. Equal and healthy returns without restart despite the printed claim. |
| Crash after rename before restart | Proposal on disk, old process or still down. Journal can say validated or installed. No replay. Next restart consumes the proposal. Preserve both files before retrying. |
| Restart or verification raises | Normally restores prior disk bytes, resets, restarts, verifies and exits failed with restored. Prior bytes may themselves be broken. A failed rewrite or journal operation can halt recovery before restart. A kill leaves whichever file was last renamed and old, new or no process. |
| Restore verification fails | Any failure, even guest drift, RPC or public HTTP, triggers a third start with call lines removed. Off may be running while the old call URL still fails the same baseline. A failed last check leaves off bytes and uncertain health. No route withdrawal. |

The previous file is **not** the intended proposal. A requested phase does not diagnose the cause. `Refusal` can claim nothing changed after recovery, and 24 attempts with blocking work are not a five-minute deadline (RC 754–767, 1159–1183, 1453–1463). Guide 311–347 cannot recover an unreadable, missing, linked, non-UTF-8 or unclosed file by disable alone.

**Repair.** Use a host-owned transaction, durable per-run prior copy and intent before rename, fsync the directory, reconcile incomplete operations before overwriting backups and keep recovery independent of journal errors. Separate controller startup from endpoint/guest regressions. Preserve reservation, withdraw routes and adjust probes before deliberate fallback. Document manual restore of a readable known-good file, process/disk reconciliation and verified service recovery.

### 9. P1 — The no-secret guarantee is too broad

The normal marker and activation records omit raw env values. RC 597–614, 669–691, 769–774, 1108–1110 intentionally copy the entire file. SIGKILL can leave scratch bytes. A fresh backup is 0600, but truncation follows links and preserves an existing file's mode. The generated Mix launcher passes the file's RELEASE_COOKIE in argv for eval (systemd/mjolnir.env 6–9, generated bin/mjolnir 29–30, 126–139). Inline Environment properties also reach argv. RC 889–893 still sources systemd syntax in Bash as root for RPC. RC 744–767, 1175–1183 includes raw exception text, including a former socket path on failure. I found no ordinary echo of the whole settings file.

**Repair.** Use exclusive private rotated backups and crash cleanup, restrict process visibility and avoid secret-bearing arguments where possible. Use systemd file semantics for RPC. Return allowlisted errors and test with canaries across process listings, journals, scratch and evidence.

### 10. P1 — The first off build is not checked end to end, and base replacement is early

Rsync preserves sender metadata before running staged code. Ownership repair follows several build commands, and the recursive chown/chmod AND-list can skip chmod on chown failure (scripts/deploy.sh 146–167, scripts/build-release.sh 13–18, 43–56). Sealing compares source and packaged files. The compiled literals are separate (lib/mjolnir/call_page/bound.ex 29–50). With no settings RC 964–967 checks only record and manifest. With calls on RC 552–555 compares the embedded ID. No wrong bytes reproduced under a trusted stable builder. A later enable catches an absent module before serving.

Base deletion (scripts/build-rootfs-arch.sh 126–136) precedes repeated ingestion, compile, audit, seal and activation. Late errors still leave a changed base. Deploy lines 197–211 can claim rollback or an untouched gateway after a failed rollback, partial gateway install or disconnect.

**Repair.** Preserve receiver control from initial transfer, fail each ownership step independently, verify a digest of the packaged embedded page against the reviewed input even off when requested, and publish a separately staged base after checks. Report observed phases and uncertainty.

### 11. P1 — The exit trap can remove an unrelated directory

scripts/deploy.sh 22–28 registers recursive cleanup before clearing inherited `CALL_WORK` at line 78. Invalid flags, absent host or failed initial SSH (40–71) can delete an inherited path even on a no-call deploy. This was inspected only.

**Repair.** Initialize the private variable before the trap and register deletion only after successful mktemp. Test early exits using a disposable sentinel.

### 12. P2 — First rollout and withdrawal instructions overstate what was proved

Gateway-only leaves the active tree alone (scripts/deploy.sh 60–66, 189–211). Guide 82–106 immediately invokes the new Python command from the old controller tree. A pre-repair host may also lack call-origin.sh for recovery. Use the staged reviewed helper until the repaired controller is active. Verify the retained guard before relying on it. Keep the order of gateway, paged controller off, validated enable, then route and public probes, subject to the fixes above.

Guide 206–228 conflates env fallback with TOML. GATEWAY_ACME_DOMAINS applies only in env mode. Explicit TOML domains win even over extra certificates (GW config.rs 642–648, 849–865, 1254–1263, 1350–1355). Renewal attempts at most one due eligible non-wildcard daily (lib/mjolnir/api/certs.ex 149–186). Verify actual ownership and renewal. Guide 249–259 follows redirects and checks a build substring in the shell. Require direct same-origin responses and reviewed shell policy.

Guide 313–335 has the right normal order, but a non-200 includes connection failure or a broken backend. Require successful TLS and the intended denial on fresh connections, verify no API/site fallback, drain old connections and enforce reservation until DNS and certificates are retired. Existing media can continue. Apply the same protections to emergency recovery. R3 still defaults to the old tree (scripts/c3/r3-gateway-bandit.sh 22–26, 42–47).

## Builder positions and operating limits

1. **Active release for settings, both releases for activation** is the right minimum. A settings rollback needs a known-good file. One paged release suffices. Two could be deployed while off, so requiring two would add work without a literal deadlock. The off path does not always execute a release, and a named target check is weaker than activation.
2. **Strict detection** is justified for missing or unreadable files. systemd/mjolnir.service 18–23 requires the file. scripts/bootstrap-host-arch.sh 794–805 and bootstrap-host-ubuntu.sh 1221–1233 create it 0600 or preserve it. The shipped template parses off. Comment refusal is conservative. For legacy mentions use the reviewed standalone tool to remove settings safely before upgrading. Never discard unrelated lines.
3. **Deferring generated writes** is unacceptable before rollout. The normal exact collision is addressed, but emergency off can recreate it automatically. A shared publication path and durable reservation are the minimum.

**Ordinary host.** Expected controller build, activation and guarded manual return still use the page-free path when no artifact is requested. Extra reads include unit files, proc and a second show. Failures, banners, PID changes and ambiguous inputs can refuse. The first layout SSH remains unbounded, as do local reads during activation (scripts/deploy.sh 11, 68–87, RC 633–655). Plain restart is unchanged. Gateway-only skips the probe but adds checks, backup space, reset and sampling. Permission, transport or transient-unit errors can block a previously successful deploy. A combined deploy can leave the new controller active. See findings 1–4 for loss of service.

**Preflight and gateway scope.** config/runtime.exs 48–74 and lib/mjolnir/call_page/preflight.ex 60–170 agree on the six values and reuse startup checks. Eval loads config without Mjolnir supervision, port binding, socket preparation, Postgres or RuntimeDirectory allocation. Normal eval uses start_clean without the start command's distribution flag (generated launcher 78–89, 126–139). Custom VM flags, working directory and unit overrides remain outside that proof. The gateway tree is `0a44b11c10b3b51e5e1d0c9eca5a7eb1bd12cd91`. Diff confirms unchanged ingress and equivalent TOML loading, including skipped unreadable or malformed drop-ins (GW config.rs 642–761). New CLI dispatch precedes the old server (main.rs 1841–1888). Static TLS, listener presence and ACME prerequisites match. It cannot prove state directory creation, cached metadata/key loading, HTTP client construction, issuance, binds, QUIC or Iroh startup (main.rs 1919–2006, 2052–2084, acme.rs 216–229). Corrupt cache metadata alone can fail startup without any issuance attempt.

**Relay parity.** All 51 vectors agree in the required direction. Numeric final labels require canonical IPv4. Elixir additionally rejects xn-- labels, trailing dots, empty or hyphen-edge labels, DNS length violations and some Unicode whitespace separators. Comma-only operator syntax is narrower still. No controller-accepted rendered list found that the client rejects.

## Local evidence

macOS, no runtime host, deployment or container. Both published artifact hashes matched build `6f148e2777fde335c73b`. Python release control **103 passed**, build **18 passed**, no skips, including real checker and both compiled fixtures. Nine focused Elixir files **95 passed** with cached dependencies and --no-compile --no-deps-check after temporary compilation. The initial local ignored priv/call yielded nine Python failure records including subtests and two ExUnit failures expecting absence. Recompiling Embedded from unchanged source in an isolated page-free layout fixed those controls. Node parity **5 passed**. Locked offline gateway tests **216 passed** (147 + 68 + 1) using the requested cache. Five shell scripts passed bash -n and ShellCheck.

A local test-profile Mix package ran the exact eval expression with applied=true, nonode@nohost and no Mjolnir supervisor. Cached hpax and decimal differ from lock, local Elixir 1.20.4/OTP 29 differs from .mise.toml 4–5, and macOS lacks prctl. No production package or refreshed audit claim. The audit remains a release prerequisite (scripts/build-release.sh 76–83). Python models systemd, transfer, controller faults and journal outcomes. RealPreflightTests substitutes Config.Reader for the launcher, build tests stub mise, audit and packaging (scripts/test_release_control.py 4–12, 1437–1513, 1543–1566, scripts/test_build_release_call_page.py 32–54). Unit harness substitutes controller, Postgres and clients (lines 7–11, 38–81).

## Verification order on disposable Linux

1. On both provisioned unit layouts verify clean off operation, real show output, overrides, grammar, missing sources, timeouts and lock contention. Resolve audit findings and build pinned off/paged releases through real transfer, checking ownership, corrupt inputs and base preservation.
2. Compare packaged transient eval with actual service environment, distribution, listeners, runtime directories, database and secret visibility. Run the revised unit harness, R2 and actual service custody across restart, kill and stop, including wrong identities.
3. With independent recovery access and tested backups exercise settings and activation, transaction drain, old helper migration, injected failures, disconnects, kills at each rename, rate limits, restore, fallback and downgrade. Verify API, Postgres, VMM PIDs, guest boots, agents and mounts.
4. Exercise real gateway service identity, merged paths, generated conflicts, concurrent writers, failed reload and journal reads, delayed deaths, stale cache, failed issuance, rollback and cold restart. Verify every listener and unrelated site.
5. Repeat R3 against the reviewed tree and lock, then test SNI and renewal, HTTP denial, pipeline and API isolation, build and assets, withdrawal and recovery. Finish with authorized two-person browser and installed-relay evidence before production.
