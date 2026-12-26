# SEND-BACK

Independent review of `30a656c2`, `6800b2f4` and `2b08d2e1` against `bc58aac1`, read and tested at `e7144ccd`. Scope is G1–G4 of the December 26 C3 readiness audit, sections 2, 4 and 5. Keep the feature off. A healthy running controller can have a configuration on disk that prevents **both** the next start and its rollback. A gateway restart can independently take every site down.

## Findings

### 1. P0 — Activation can stop the last working controller on a bad relay edit

Suppose both releases have the page and the current process started with valid relays. Empty or break `MJOLNIR_CALL_RELAYS` on disk. The old process still answers health checks. `scripts/release_control.py:131-152,324-364` checks two manifest paths, takes a baseline, quiesces, switches the link, installs the unit and restarts. Only **then** does `lib/mjolnir/application.ex:15-22,145-154` check the list, after Biscuit authority initialization and before starting any supervisor children. Both releases with G4 raise using the same file (`config/runtime.exs:48-74`, `systemd/mjolnir.service:18-23`). The fallback restores the old link and unit, resets the failure counter and retries the same broken environment. The journal stays at `rollback_requested`, the API and controller-managed Postgres are unavailable, and the VM scopes remain separate (`scripts/release_control.py:290-321,356-364`, unit lines 5-6,57-65). A plain restart has no fallback at all.

The error names the variable and says “not set” or “invalid” without including its contents (`lib/mjolnir/call_page.ex:194-214`). Refusing an unusable call surface makes sense. Making an optional relay typo fatal to all tenants without a pre-stop guard does not.

**Repair.** Validate the proposed configuration with both packaged releases before switching, and before publishing environment edits. Preserve a known-good environment for recovery. Serialize edits with activation through verification and rollback. For unattended boots, prefer disabling the call listener and denying the call host with a loud diagnostic on relay failure, unless whole-controller failure is an explicit requirement. Never fall through to the API on that host.

### 2. P0 — The deploy probe can silently choose a page-free build for an enabled unit

`scripts/release_control.py:110-128,160-161,338-340,381-386` uses the same physical-line regex twice. The service reads a **required** file (`systemd/mjolnir.service:21`). Missing file means “disabled” to Python. A healthy process can survive deletion until cutover, when neither start can load the file. Other read errors propagate and stop the operation before switching.

Ordinary full-line `#` and `;` comments, CRLF, simple empty values including paired empty quotes, and last simple assignment work. Inline comments are value text to systemd. Python treats `export` as valid, unlike systemd. I reproduced “disabled” with the following file.

```sh
MJOLNIR_CALL_ORIGIN=https://call.example.test
export MJOLNIR_CALL_ORIGIN=
```

The invalid second key cannot clear the first in systemd. I also reproduced “disabled” when the apparent empty assignment was a line **inside another quoted multiline value**. Continuations and quotes need logical parsing. A lone nonempty export can conversely block a genuinely off deploy. Treating all ambiguity as enabled would prevent some omissions but still permits a restart on invalid input.

Unit overrides and drop-ins can add `Environment=`, manager variables via `PassEnvironment=`, reset or extend `EnvironmentFile=`, or apply final `UnsetEnvironment=`. File assignments override inline settings for the same name and later files win. Neither probe inspects these sources or the replacement unit. The build transient unit receives no controller env file (`scripts/deploy.sh:59-76,112,136-144`, `scripts/build-release.sh:32-58`). Both gates can therefore miss the same requirement. A valid paged fallback may recover after downtime. A page-free fallback with newly enabled settings cannot.

**Repair.** Refuse missing, unreadable and indeterminate state. Enforce the documented single-file contract against the effective and proposed units or evaluate their actual ordered sources with systemd. Return only a bounded status, never the environment. Reject unsupported grammar and conflicting sources. Use the same check for manual activation, and revalidate the locked inputs immediately before switching, after the potentially long snapshot and quiesce.

### 3. P0 — A gateway restart can publish a fatal configuration for every site

The minimum **hardened** revision in `docs/runbooks/call-page-ingress.md:50-58` is right. `bafaf4aa` introduced Unix transport, `41f27f46` tightened validation and `6c2c5b80` retained malformed protected intent including whitespace and a single route table. See `native/mjolnir_gateway/src/config.rs:427-439,713-726,759-789,959-1025,1091-1098`. Invalid TLS flags, paths, apexes and conflicting keys abort load. Invalid TOML in a drop-in can instead be skipped (lines 670-711). A missing backend at dial time is a different failure.

On load error SIGHUP keeps the previous table, whereas startup exits 1 (`native/mjolnir_gateway/src/main.rs:1851-1859,2192-2232`). The warning is correct. But `scripts/deploy.sh:132-137,151-153` checks only base TOML syntax before installing and restarting. Even a clean initial check can become stale. A later app with the same route key can write a conflicting TCP drop-in and signal reload (`lib/mjolnir/gateway/routes.ex:81-99,196-228,344-346`, `route_reconciler.ex:5-12`). The rejected file remains on disk. A subsequent gateway deploy or reboot loses all listeners. A combined deploy has already activated the controller.

The runbook's listener-stripping check (lines 128-149) can exercise route parsing if all listeners including QUIC are absent. Both expected outcomes exit 1. Removing listeners skips TLS validation, the copy assumes default drop-ins, and the service can override paths via `gateway.env` (`config.rs:642-668,1268-1277`, `main.rs:1881-1884`, `systemd/mjolnir-gateway.service:9-20`). Reload success means the signal was sent. An immediate negative grep can race the handler.

**Repair.** Reserve the exact call route against generated routes. Validate the complete proposed merge with the candidate binary and service settings before file replacement or restart, ideally with a parse-only command and distinct success exit. Require positive confirmation of the table swap plus live probes. Restore the last good on-disk files on rejection, and keep the previous binary/unit for failed restarts.

### 4. P1 — A manifest is neither proof of the embedded page nor a rollback compatibility check

`scripts/release_control.py:131-152` accepts any matching regular-file result, including a followed symlink or an empty JSON object. The actual decision uses compiled literals (`lib/mjolnir/call_page.ex:152-186`, `lib/mjolnir/call_page/bound.ex:24-55`). A stray manifest can pass for a page-free binary. A lost manifest can block a good one. An older page-bearing unit can lack the directory required under a strict sandbox. The active symlink is assumed to identify the running release. Staging copies even the old release cache before rebuilding (`scripts/release_control.py:79-92,230-237,330-340`, `scripts/build-release.sh:14,73-78`).

Checking the current release is justified because it becomes the automatic rollback target. There is no first-enable deadlock. Deploy **one** compatible release with the feature off, verify it and its unit, then enable. A second is needed only to retain another enabled manual target. If enabled by mistake, withdraw any route and clear the effective settings first. If already down, restore service before guarded activation, which requires a working operator baseline. Manual rollback uses the active helper (`docs/runbooks/application-releases.md:84-99`, `scripts/cutover-release.sh:4-6`). Rolling back to an old helper can also remove the guard for the next manual operation.

**Repair.** As part of finding 1, evaluate the actual embedded build in both releases, verify the current release against the baseline and check both units for the required socket support. Refuse unknown compatibility while enabled. Keep a known guarded helper for manual rollback.

### 5. P1 — The documented restart procedure can pass on the wrong settings

`docs/runbooks/call-page-ingress.md:71-110,184-196` edits the live file **before** preflight. An unrelated restart in that interval reads the untested file. Bash sources it without fail-fast handling and can inherit values. For example, a relay followed by a space and `# primary` passes Bash but the extra tokens invalidate the systemd value. `eval` checks the installed module and parses configuration without starting the controller. It cannot prove a bind, ownership, group membership or readiness (`lib/mjolnir/call_ingress/config.ex:36-78`, `lib/mjolnir/call_ingress.ex:28-34,60-70`). With `Type=exec`, immediate stat/curl can race startup. A rate-limited service may require `reset-failed`.

**Repair.** Stage a protected copy, validate with unit-equivalent semantics, then install atomically. Apply the backup and transaction precautions in `docs/runbooks/application-releases.md:10-19` to enable and disable. Wait with a deadline for operator health, Postgres, guest continuity and the gateway-user socket response. On failure restore the saved file, reset failures, restart and verify. Turn-off order is sound (remove probe, withdraw route, clear settings, restart, then downgrade). Confirm withdrawal on fresh connections, allow for existing connections, check socket absence and service recovery, and clear deploy-side artifact exports if returning to page-free builds. Relay calls can outlive withdrawal.

### 6. P1 — Verification does not cover every use of the artifact

The independent digest is checked before remote staging and again on host ingestion. `clients/call-crypto/scripts/artifact.py:180-246` verifies provenance, pins, sources, archive name, size and hash and extracts the same bytes it hashed. `scripts/deploy.sh:77-112,136-137` sends the three required files and pins the build with `MJOLNIR_REQUIRE_CALL_PAGE=1`. Ordinary corrupt or changed bytes fail host verification. A digest alone on a host with calls disabled requests no artifact.

However, line 90 reopens the original provenance after validation. Lines 109-110 use that fresh name both as a local input path and inside a remote shell command without repeating the name constraint. A mutable input can cross a root command boundary before host verification. Separately, `scripts/build-release.sh:39-64,73-78` compares snapshots around forced compile. It cannot detect a transient substitution restored between reads, and the subsequent release step is outside the check. This depends on the audit's private, stable builder assumption. Staging starts at 0700 but archive-mode rsync can transfer sender ownership/modes, and the build repairs only `priv` explicitly.

**Repair.** Snapshot the three inputs privately, validate and transmit that same snapshot, and independently constrain the final filename before interpolation. Ensure the build tree and parents remain builder-controlled through packaging. Check the final embedded contents against the verified input before publication.

### 7. P1 — Some invalid relay lists still reach users

I ran both validators. `https://999.999.999.999:443` and `https://127.1:443` pass `require_relays!` but both produce `relay_config_invalid` in the client. The server uses a permissive host regex and port bound (`lib/mjolnir/call_page.ex:27,127-145`). The client also parses the URL and requires unchanged hostname spelling after lowercasing (`clients/call-crypto/call/relay-config.ts:10-29`, `page/app.ts:54-59`).

**Repair.** Use a shared conservative hostname and canonical IP policy with parity fixtures, including invalid and normalized numeric hosts. Validate before restart. Syntax checks cannot establish relay compatibility.

### 8. P1 — A late artifact refusal can follow destructive base-image work

Missing artifact, malformed digest, failed local ingestion, unknown response and a detected page-free active release stop before remote staging (`scripts/deploy.sh:51-97`). A transfer or host verification failure leaves a new partial tree and possibly changed caches, with the active link, unit and controller untouched. But `--rootfs` runs before host ingestion (`scripts/deploy.sh:122-137`). `scripts/build-rootfs-arch.sh:126-134` deletes and recreates the existing base. A late refusal does not undo that.

A missing target or fallback page caught at activation leaves the staged tree, state directory and lock file. There is no new activation journal, snapshot, link change, unit change or restart (`scripts/release_control.py:338-353,392-395`). “Nothing changed” refers only to cutover.

**Repair.** Complete artifact and controller checks before replacing a base, or build into a temporary subvolume and publish it separately after success. Distinguish staged and live state in refusal messages.

### 9. P2 — The extra probe on a host with calls disabled can block routine deployments

With a readable ordinary environment and no local artifact, the build invocation, page-free compile, activation sequence and lack of a listener are preserved. The added relay guard short-circuits. The differences include an SSH round trip, a second read of the host environment file during activation, new code/unit bytes and an additional runtime directory. `scripts/deploy.sh:8-11,43-76,136-152` skips the probe for gateway-only and relay-only. `--app-only` still restarts the controller and omits sidecars. `--gateway --full` restarts both, contrary to `CLAUDE.md:87` (compare lines 81,92). Socket alone also triggers the requirement.

Nonzero SSH/Python status exits under `set -e`. Unexpected stdout, including a banner, refuses. Batch mode and keepalives do not bound connection setup or a responsive SSH session with a blocked remote read. The probe has no wall-clock deadline.

**Repair.** Bound connection and total probe time, require a regular readable file and an unambiguous response, and report transport/parse failure without exposing contents. Correct the flag and socket guidance.

### 10. P2 — Hostname and certificate assumptions can invalidate the rollout

Leaving `*.vm.worldtree.network` does not guarantee a different browser site. HTTPS siblings under `worldtree.network` can still be same-site (`docs/runbooks/call-page-ingress.md:18`, `openspec/changes/add-call-e2ee/amendment-2026-12-06-h264-c3.md:121-124`). The SAN claim at lines 125-126 assumes auto-derivation. Explicit ACME domains take precedence over route derivation and certificate exclusions (`native/mjolnir_gateway/src/config.rs:1340-1348`). Certificate issuance can fail after route publication (`main.rs:2224-2238,2263-2302`).

**Repair.** Require a dedicated origin and a distinct registrable domain if site isolation matters. Check effective SAN settings, verify actual SNI coverage and renewal, and define withdrawal on failure. Keep the hostname reserved or retire its DNS and certificate configuration deliberately. The asset loop (runbook lines 155-167) only prints BAD and can run zero times. Require the expected build ID, asset count and successful comparisons before declaring success.

### 11. P2 — The tests do not establish restart safety

`scripts/test_release_control.py:18-56,120-181,293-326,341-405` exercises real guard ordering and the actual shell script. The stub supplies the state and records bytes, with no real SSH, rsync, systemd or packaged startup. The paged “rollback” is a second successful activation using empty JSON markers. Injected rollback failures run separately (lines 94-118). `scripts/test_build_release_call_page.py:26-37,107-144,156-206` exercises real ingestion with a stub compiler. The Elixir start test calls the real entry point with a fixture (bound test lines 155-220). The unit-file tests check strings (lines 20-32).

`scripts/test-call-ingress-unit.sh:7-11,38-67,83-112` uses real custody and a real socket but substitutes the process, Postgres chown and numeric clients. The kill case leaves the old result in place, never asserts the wait condition on timeout, and checks no fresh connection after the kill.

**Repair.** Add environment disagreement, error, timing and post-snapshot edit cases, a failed paged cutover with verified fallback, mismatched manifest/module and older-unit cases, and a real packaged preflight. Require a new invocation/result and a successful gateway-identity connection after kill.

## Socket directory assessment

G1 is sound on inspection. `bc58aac1:systemd/mjolnir.service:50-51` already supplied `mjolnir` at 0750. Lines 10,17,27-29,50-54 now add a sibling under the same root service. With default runtime-directory preservation off, systemd normally removes and recreates both on restart and restore ownership at start. The old directory already had that lifetime. Postgres subsequently chowns it recursively (`config/prod.exs:25-27`, `lib/mjolnir/postgres/server.ex:190-206`). Operator and admit sockets stay there (`config/runtime.exs:106-107`, `scripts/release_control.py:22,284`). No repository consumer of the now multi-path `RUNTIME_DIRECTORY` was found.

The new empty root:root 0750 directory is not mode 0700. The unchanged custody code accepts it under trusted ancestors, locks to 0700, checks stale socket ownership and inode, seals socket 0660 then directory 0750 to root:gateway-group, and removes only the sealed inode (`lib/mjolnir/call_ingress/custody.ex:32-66,70-85,95-154`). Systemd cleanup is independent of that inode check. Keep this directory exclusive.

## Local evidence and release blocker

- Both published hashes matched the local artifact for build `6f148e2777fde335c73b`. With `ARTIFACT_DIR` and `ARTIFACT_REV=HEAD`, Python unittest ran **37 release-control + 13 build tests, all 50 passed, zero skipped**. Running the current 37 against archived `bc58aac1` produced **26 failure records including subtests and 2 errors**. Compatibility controls can pass on old code.
- In a disposable archive with cached dependencies, focused `mix test` stopped in `test/test_helper.exs:51-61` before tests. Offline Cargo lacked `aho-corasick 1.1.4` for `mjolnir-b3`. Direct ExUnit via `MIX_ENV=test mix run --no-compile` bypassed that helper. Bound page, unit file, ingress, origin plug, headers and wire parity gave **78 passed** on macOS, Elixir 1.20.4/OTP 29. The Linux scheduling helper warned about unavailable `prctl`. With the pre-change modules, unit and docs, **6 of 13 failed** in the two changed suites, including the real start assertion and both unit assertions.
- `bash -n` passed for deploy, build, cutover and the unit harness. Local parser and client/server probes are recorded above. No remote runtime, deployment or container was used.
- **Independent pre-existing packaging blocker.** Offline production `mix hex.audit` produced **10 SARIF results** for Mint, Plug and Postgrex on the identical lockfile (`mix.lock:22,26,29`). With that advisory data, `scripts/build-release.sh:65-72` refuses packaging even when off. Refresh the audit and resolve findings before a rollout. The host's advisory snapshot is unknown.

## Verification still needed on a real Linux host

1. Compare the installed effective unit, drop-ins, ordered environment sources and proposed unit in a disposable systemd installation. Exercise missing, unreadable, CRLF, quoted, multiline, export, duplicate and override cases against the actual process. Confirm refusal before stop and no secret leakage.
2. Run the unit harness and R2 with distinct identities. Repeat with the real release, sandbox and Postgres across off/on, clean restart, crash and stop. Check permissions, ownership, stale and foreign entries, gateway access, unrelated-user denial, operator/admit sockets and database readiness.
3. Exercise real transfer, staging ownership, transient build environment and packaged evaluation with accepted and corrupted inputs. Verify page-free default, first enable, later deploy, manual downgrade and injected automatic rollback, including bad environment and rate-limit recovery. Check the journal, API, database, VM PIDs, guest boot IDs, agents and mounts.
4. Run R3 against the current gateway including `7748f64d` and current TLS dependencies. Exercise generated conflicts, rejected reload, cold start and restoration on an isolated host. Verify SNI, plain HTTP refusal, API isolation, pipelining, all asset hashes and headers, other sites and withdrawal.
5. Before production approval, repeat the browser evidence against that stack and confirm compatibility with the intended installed relay using authorized two-person media tests. Browser and relay acceptance are separate from the Linux unit proof.
