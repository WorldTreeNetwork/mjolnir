# Call page rollout review, 26 December 2026

**Overall verdict [inferred] — DO NOT RUN as written.** The first controller cutover needs a recovery path that works without the API. The environment change needs a protected way back after disconnection. A valid public route can become fatal to every site hours after acceptance.

[read] Step and line references are to `docs/runbooks/call-page-rollout.md` at `fec9b179`. I used sections 2 and 4 of the C3 release readiness audit and both 26 December call delivery reviews to check the failure cases against the code after the revert. [run] denotes a local check, [read] denotes repository evidence and [inferred] denotes operational consequences and required changes. I made no production connection.

| Step | Verdict [inferred] | Reason [inferred] |
|---|---|---|
| Preparation, sections 4.1–4.6 | RUN AFTER CHANGES | Pin the inputs, establish real baselines and prepare recovery first. |
| 1. Catch up the controller | DO NOT RUN | The old release cannot manage all new state and guarded recovery requires a working controller. |
| 2. Copy and deploy with calls off | RUN AFTER CHANGES | Protect the upload and record the actual stage 1 target. |
| 3. Retain a second page release | RUN AFTER CHANGES | Repeating stage 2 overwrites the first target. |
| 4. Enable the socket | DO NOT RUN | A failed start or interrupted edit can strand both releases on the same file. |
| 5. Publish the route | DO NOT RUN | Neither publication nor the lifetime of the route is protected against a fatal merge. |
| 6. Verify and call | RUN AFTER CHANGES | Strengthen the proof, use the page's mint flow and specify when to withdraw. |
| Section 6. Disable | RUN AFTER CHANGES | Withdrawal and restart need verified recovery. Do not run the optional downgrade without the stage 1 compatibility gate. |

## P0. Loss of the controller or all gateway routes

### 1. Stages 1–3, lines 422–434, 479 and 503, and section 6 step 4 need an offline recovery path

[read] `scripts/deploy.sh` hands activation to a host unit. `scripts/cutover-release.sh` invokes its adjacent `release_control.py`. In that file, `activate` needs a working operator socket, guest checks and database quiescence before switching. It changes the link, writes evidence, installs the unit and restarts. An exception normally switches the link back, writes `rollback_requested`, restores the unit, restarts and verifies. Recovery itself can fail. A failed baseline may leave no journal. A nonzero deploy can also mean successful rollback.

[run] With the real activation function and the repository's fake host, I failed candidate verification and injected a write error recording `rollback_requested`. The link pointed back, the journal still said `switched` and only the candidate restart had run. [inferred] Rerunning guarded activation while the API or a required guest is unavailable cannot repair this.

[inferred] Add a recovery card available through independent root access. Before each cutover save the physical tree, release stamp, actual unit, environment and guest/site baseline outside the release. On disconnect identify the exact transient unit and evidence by candidate. Let any live activation finish. Compare the journal, link, installed unit and live release before acting. For a verified rollback stop and investigate. If down, exclude other writers, withdraw any public call route, restore the compatible environment, atomically repoint the stable link and restore the matching unit from the saved copies. Run `systemctl daemon-reload`, `systemctl reset-failed mjolnir` and `systemctl restart mjolnir`. Verify the original stamp, operator socket, Postgres, guests and sites. Give exact, rehearsed commands and the restore contact if this fails. Never depend on the broken active tree or the latest directory by time.

### 2. Sections 2, 4.1 and 9, stages 1–5 and disable need an exclusive window

[read] Only activation takes `/var/lib/mjolnir/releases/activation.lock`. Section 4a counts units and processes once. The manual rollback unit has a different name. The runbook records unattended service restarts. `gateway/route_reconciler.ex` schedules writes at boot and at 15, 60 and 180 seconds, and on VM events. `lib/mjolnir/gateway/certs.ex` also writes files and requests reloads.

[inferred] A quiet process list or an hour away from 06:00 cannot prevent a restart between link and unit changes, after environment rename, or before a rejected route is removed. A process-name match can also be an idle upgrade helper. Specify how to drain active package jobs, suspend and verify automatic restart sources, exclude concurrent deploys, settings edits, route and certificate writes, and restore their prior schedules after verifying disk and service state. Hold the activation lock for manual controller edits through recovery. Let the activation helper acquire its own lock for deploys. Recheck inputs, resources and fresh protected backups, including signing keys and a tested off-host restore, for each separate window. A temporary freeze cannot solve finding 3.

### 3. Sections 3, 4.6, 5a, 8.3 and 9.2 leave a permanent collision path

[read] Both A and B match configured apexes in `config/config.exs`. `config/runtime.exs` can add more. `lib/mjolnir/gateway/routes.ex` derives routes from registry and extra domains for live or intended-running VMs. It writes `apps.toml` before signaling. The API accepts a deploy domain. Nothing reserves the call key. Rust `config.rs:959–1025,1086–1098` rejects a duplicate Unix key, any TCP declaration on it, even with a bad address, or an alias there. `main.rs:1851–1859,2192–2232` retains the table on a load error during HUP and exits 1 on that error at startup.

[inferred] A later app binding or recovery of a previously inactive app can freeze all updates and break the next unattended start. Removing only the Unix route can then send old invite links to that app. Replace the recommendation for A with a hard prerequisite. Reserve the hostname across app admission, generation, static routes and aliases independently of call enablement, including during rollback and retirement. Alternatively provision C separately and verify that no effective generator suffix covers it. Check the live registry, dormant claims, static entries and Sites bindings. Keep the reservation until old links and DNS are retired. On collision isolate the competing binding before serving that name again. Daily grep cannot protect a restart.

### 4. Stage 5a–b, appendix A and section 8.3 can approve an unstartable gateway

[run] The exact helper rejected an ordinary TCP collision. It printed OK for a protected single `[route]`, a path containing `/../`, a different socket, a duplicate in `.scratch.toml` and duplicate Unix routes on another key. [read] Rust `config.rs:427–478,642–789,959–1098` rejects four of those merges. A different valid socket can load and misroute. Rust enumerates hidden files with a TOML extension. Python's glob misses them. The helper accepts a table as a list and checks uniqueness only on the requested key. Unreadable or syntactically broken drop-ins can instead be skipped by Rust and a reduced table swapped successfully.

[inferred] Before publication require the reviewed running executable and next-start binary, effective TOML mode, `GATEWAY_CONFIG`, `GATEWAY_CONFIG_D`, service identity, permissions and longest matching apex. Strings in a binary are insufficient. Validate a frozen copy of the whole proposed merge with the matching Rust loader in isolation as the gateway user. Refuse skips, other key conflicts, wrong schema, unexpected or extra routes and any backend except the exact socket with boolean TLS. Check listener, certificate and ACME startup inputs separately. Block publication or restart if this cannot be established. The installed server has no check-only command. Do not launch a second live server as a test.

### 5. Stage 5b, its undo, stage 6 steps 1–7 and emergencies lack a reliable restore

[read] A free route key does not establish that `call.toml` is unused. Direct `install` can replace unrelated content or expose a partial file. The undo deletes it. `systemd/mjolnir-gateway.service` only sends HUP. `main.rs:2192–2309` swaps before certificate work and ignores listener changes. Another HUP can produce the same count. Undo reads old journal lines and skips reload if removal fails. A stopped gateway cannot reload.

[inferred] Require an unused destination including symlinks, retain a known-startable set and publish a complete, verified non-TOML temporary file by same-directory atomic rename without overwriting anything. Use a host-side recovery deadline that survives disconnect. Record the journal cursor, invocation and file hashes on both apply and withdrawal. Require a fresh merge and swap for stable inputs, no skips, failures or intervening restart, and fresh TLS, plaintext, API and unrelated-site probes. Check SNI and certificate errors after the swap. Any uncertain outcome or failed public check in steps 1–7 triggers withdrawal immediately. Restore the prior files before diagnostics. Remove only this attempt's addition and confirm withdrawal even if the file is already gone. Reload if alive. If dead, verify the restored merge, reset-failed, start and prove recovery regardless of the log wording. Reconcile later legitimate route changes instead of insisting on an old count.

### 6. Stages 4a–e, stage 4 undo and section 6 step 3 can strand or overwrite the environment

[read] `systemd/mjolnir.service` requires the file. `application.ex`, `call_page.ex` and `call_ingress.ex` can fail startup on a missing page, bad socket config, failed prepare, bind or seal. Both trees consume the same settings. Step 4c permits proceeding after failed evaluation. Nothing compares live bytes with the original just before rename. The fixed backup can be overwritten on retry. The root RPC helper and the activation verifier source the file in Bash. Even unquoted values can contain shell expansions that systemd treats literally. Line 604 restarts even if comparison fails. Disable has no fresh rollback copy and emergency use of the stage 4 copy can undo later unrelated edits.

[inferred] Make validation mandatory. Verify the loaded and on-disk units, drop-ins, required regular file, simple assignment grammar, no overrides or pending reload, active tree and approved embedded ID. Use a new private recovery directory per attempt and record its path and the shell definitions needed after reconnecting. Save the current file, unit, checksums and intent before changing anything. Reject shell-active syntax before any RPC or deployment and avoid printing secrets in diffs or process arguments. Recompare immediately before atomic replacement. Require exact parsed values for enable and disabled values for off. Test retained targets with their own units. Protect the rename through health confirmation with a host-side timed restore or a second operator with independent access and explicit interruption instructions. Chain successful install and comparison before reset and restart. On failure restore and verify this attempt's prior known-good bytes. If already down, use a current known-good off file without requiring live SQL. Preserve later unrelated settings. Remove any probe and withdraw the route even if the gateway is down. Reconcile incomplete attempts before retrying.

## P1. Invalid rollback targets, missed outages or false acceptance

### 7. Stage 1 and section 6 step 4 assume an unproved downgrade to 79bfc50e

[read] I compared `lib/mjolnir/vm.ex`, `reconcile.ex`, `deploy/registry.ex`, `state_store.ex`, `config/config.exs` and `config/runtime.exs` with `79bfc50e`. Ordinary Linux state has no obvious blanket schema migration. New bun-microkernel records carry image and handoff fields. The old registry ignores new fields, old resume options discard guest kind and old reconciliation uses a rootfs. A restartable guest without a live scope or rootfs takes the missing-rootfs failure path and repeated failures can retire it. Activation restores no state. The new production config also parses `MJOLNIR_TAP_POOL_SIZE` as 0–64 and drops the old `MJOLNIR_ALLOWED_MOUNT_PREFIXES` override for new API spawns.

[inferred] Gate stage 1 on testing both directions with representative state and installed sidecars. Check those two settings and dependent spawn workflows. Back up VM intent, registry, images and required escrow as well as databases and configuration. Freeze incompatible writes from the first cutover while relying on the old tree, including during automatic verification. Inspect current records before any later downgrade. If incompatible state exists, recover on a compatible newer release with calls off. Do not restore stale state over live tenants. Ignoring call variables alone establishes no downgrade guarantee.

### 8. Sections 4.5–4.6, stages 1–4 and disable can pass with a broken service

[read] `after_restart` falls through after 30 misses, has unbounded curls and returns the final PID comparison even if Postgres failed. `scripts/operator-curl.sh` falls back to TCP and `api/router.ex` exposes health there. The API starts before socket sealing and guest reconciliation runs asynchronously. The optional URL file can be missing or empty. `sites` ignores curl errors and two failed or empty samples can match. `release_control.py:167–203,257–268` exempts baseline 000 and 5xx and checks the deadline between attempts. The 300 seconds is no hard bound.

[inferred] Require a clean equal revision, nonempty expected guest inventory, known good URL coverage across the gateway and actual pre-route responses for the chosen host. Stop on collection failure, unexpected statuses or unexplained drift. Preserve the original baseline when refreshing. Require bounded calls directly through the operator socket, expected health stamp, stable new invocation, no restart loop, Postgres success, matching VM identities, guest boot, agent, mount or app checks and public probes after every transition and undo. Recheck after the final settle pass. Fail explicitly at the deadline. Require successful directory inspection and no socket when off. For enabled probes use actual service credentials, disable curl config and proxies, and bracket the unrelated-user refusal with successful allowed connections. Exit 7 alone also describes a missing listener.

### 9. Sections 4.4–4.5, stage 2 and appendix C trust the artifact path too early

[read] `ART_BUILD` comes from unchecked JSON before provenance validation and becomes part of remote root commands and recursive deletion. A failed exported substitution can leave an empty ID. The transfer lines can run after an existing-directory refusal. `artifact.py:180–246` checks provenance and tar later during the build. Appendix C omits the deploy script's fail-fast remote wrapper, so a failed revision write can be masked by successful mise trust.

[inferred] Pin a private stable snapshot to the independent acceptance digest first. Validate the exact reviewed hexadecimal build ID, archive name, digest, size, source graph and fixed file list before constructing paths. Chain create, transfer and verification. Require a new private root-owned directory and clean up only the validated child created by this attempt. Never remove a reused path or parent. Apply the same input checks and fail-fast commands to appendix C or omit it once forwarding lands. Recheck the working tree and pin for each deployment. Budget for staged copies, partial builds and caches even on refusal.

### 10. Stages 2–3, lines 473–503, lose the manual rollback target

[read] Stage 1 prints its path without retaining it. Repeating the stage 2 checks in stage 3 overwrites `page-release-1` with the current tree. The documented undo can reactivate itself. The newest evidence directory can belong to another activation or have no journal.

[inferred] Save each verified absolute target once under a distinct name, starting with the actual baseline. Match each deploy's printed evidence path, verified phase, previous and candidate paths, physical link, stamp and live page ID and count. Require distinct trees. A second paged tree is optional for automatic rollback. If skipped, explicitly prohibit returning to the page-free stage 1 tree while enabled.

### 11. Sections 4.2(c) and 8 do not keep subsequent deployments safe

[read] At `a110390c`, `deploy.sh` still omits the flags. The stage 2 inline variables alone will build another page-free release. The isolated build never reads the controller environment. Omitting all three exports still permits a page-free build. Section 8 checks only a grep count. The controller requires a page for either origin or socket. No activation check validates the next call settings or proves the socket on rollback. `just restart` bypasses activation entirely.

[inferred] Require the forwarding change or the corrected appendix C before stage 2. While enabled restrict every controller entry point to the reviewed artifact-bearing procedure. Require the flag and pair, revalidate the effective environment, both packaged pages and units before switching, and repeat socket and public verification after success or rollback. Split build from activation for these checks if necessary. If the procedure cannot ensure this, disable first. Preserve a compatible off recovery path.

### 12. Appendix B, steps 4e and 6.1 can certify the wrong evidence

[run] With mocked curl, the unmodified verifier printed 11 of 11 passed for a tar with the same asset twice, empty success policies, no shell placeholder and mismatching declared archive and manifest hashes. [read] It trusts the directory anew, checks only headers listed there, prints the requested relay string and uses assertions for several gates. Optimized Python removes those gates. An exception can exit without printing FAIL. The normal build checks are stronger.

[inferred] Revalidate the exact snapshot against independent provenance, build ID and asset count on each machine. Require distinct assets, fixed policy keys, actual placeholder and rendered relay meta and CSP. Use explicit failures, direct proxy-free requests, one final response and both exit zero and the expected PASS summary. Treat exceptions or partial output as failures. Keep the byte, MIME, denial and duplicate-header comparisons.

### 13. Steps 4c and 6.8 can misdiagnose a failed call

[run] The Elixir origin, relay and socket parsers accepted the example values. The tuple wraps at width 200. Elixir accepted `https://127.1:443` while `call/relay-config.ts` rejected it. [read] In `clients/call-crypto/page/app.ts:81–184`, Start generates a room and a host label. `call/owner-token.ts` enforces that label, so literal `owner` fails. `call/owner-invites.ts` checks the root and distinct guest labels. Opening the link alone does not join.

[inferred] Compare parsed values, including the full canonical relay list, against approved values and the client parser. Start a protected call first, run the exact displayed owner command, accept its JSON, run the displayed guest command under the same login, create the private link and have both participants select Join and grant media access. Repeat with fresh credentials and swapped engines. Keep tokens and fragments out of evidence. Record a media failure as unresolved until admission, browser, transport and relay are distinguished. Do not declare acceptance on HTTP alone.

### 14. Section 6 leaves a different host after feature withdrawal

[read] Steps 1–3 leave the new release, runtime directory, dependencies, generated state, release trees and protected working copies. The API host's `/call` remains 404 instead of the recorded 401. A fixed 400 and historical route count are not universal withdrawal signals. Rust `route.rs` chooses the longest suffix and `main.rs` can use Iroh, Sites or parked handling without the Unix route. The gateway snapshots routes per connection. Existing relay calls may continue.

[inferred] Separate feature withdrawal from full host restoration. Back up and atomically edit the current probe JSON, preserve unrelated entries and remove the call probe before withdrawal. Confirm fresh intended denial with valid TLS, no guest or API fallback, drained old connections, listener absence and healthy unrelated services. Use the compatibility gate for any actual downgrade. Inventory and deliberately retain or retire DNS, certs, added apexes, deploy exports, artifacts, staged trees and secret-bearing backups. Do not revert repository changes as a host undo.

## P2. Make the repository prerequisites reproducible

### 15. Sections 4.2 and 4.5 need a clean checkout procedure and narrower forwarding scope

[run] In a disposable copy the audit failed on missing dependencies until I ran `MIX_ENV=prod mix deps.get --check-locked`. With cached Hex data the proposed update changed only Mint to 1.12.1, Plug to 1.21.0 and Postgrex to 0.23.1. Audit results went from ten to zero. The resulting lock matches landed commit `0e0c8d9d` byte for byte. Both written diffs applied to `fec9b179`. The proposed script passed Bash syntax, ShellCheck and all 27 deploy tests. Stub transport showed all three build flags on the valid pair and rejection of a parent segment. It also refused a gateway-only operation with an inherited digest alone.

[inferred] Fetch locked dependencies before auditing and require both successful exit and clean SARIF, then the full and call suites on the pinned toolchain. Keep the three lock changes. Scope validation to controller builds or explicitly clear the three exports for unrelated operations. Test both paths. The pass-through is sufficient for the stated build invocation subject to finding 11.

## Checks that support the sequence

[read] Commit `a110390c` adds the proposed sibling runtime directory and a comment. This is minimal. `systemd/mjolnir.service` runs as root with strict protection and mode 0750. `config/prod.exs` and `postgres/server.ex:190–206` confine the recursive socket-directory chown to the other sibling. `call_ingress/config.ex` and `custody.ex:32–154` accept the proposed path and owner under trusted ancestors. Prepare locks the directory to 0700 and can reclaim a stale owned socket. Seal verifies socket 0660 then directory 0750 with the configured group. [inferred] Verify exclusive empty use before the stage 1 RPC and actual gateway GID at execution. An incorrect but valid GID can seal successfully and deny the gateway. The RPC tests preparation only. Require real bind, seal and access after restart.

[read] `scripts/build-release.sh`, `call_page/bound.ex` and `call_page.ex` support the off build and compile-bound page checks. `api/call_origin_plug.ex`, `call_ingress/plug.ex` and gateway `main.rs:1117–1173,1253–1357` support the API-host 404, call-host denials, plaintext 404, mismatched SNI 421 and single Unix dial with 502 and no fallback. [run] The source digest starts `6fcc0d65`. The gateway tree matches `7748f64d` and its old lock matches the section 7 override. [read] Use the current `scripts/c3/r3-gateway-bandit.sh` with that revision as the build argument. A rebuild receipt alone does not identify the installed executable.

## Limits

[inferred] Host verification still needs the effective units, service identities and mount restrictions, environment and credential handling, restart controls, storage and memory margin, restore rehearsal, actual VM state and sidecars, route writers and complete merged files, running binaries, DNS, SNI, certificate cache and renewal. [run] I did not build a production release, run the full Mix suite, run systemd, R2 or R3, perform a real reload, restart or downgrade, or exercise the accepted artifact, browsers or installed relay. The helper failures used local fixtures. The audit used cached advisories.
