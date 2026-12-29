READER: codex gpt-6.3-astra high
VERDICT: send-back
PART A VERDICT: send-back
PART B VERDICT: send-back

# Final gateway and controller review

I would hold both rollout steps. The normal six-name upgrade worked. A failed order's two-hour wait disappeared in under a second, and a real gateway served a different backend from the one the controller confirmed. Rollback does not recover spent orders or a stopped VM.

I reviewed D1–D8 and the gateway-certs scenarios at gateway `d41e7d0a` including `e26670e9`, `e284fd34`, `2f98f253` and controller `04354501`. The controller sources and tests match that commit. Rust paths below are relative to `native/mjolnir_gateway/src/` and Elixir paths to `lib/mjolnir/`. “Today” compares the previous production behavior and supplied facts. I did not inspect production. All reproductions used disposable local files, loopback services or stand-ins.

## Must fix before the gateway rollout

### A1 · High · A fresh-looking incumbent erases an incomplete attempt

`issuer.rs:256–271,328–337,405–414,472–486`, `store.rs:178–182`. I seeded a 90-day leaf with 20 days left. With a 30-day lead, the CA refused its renewal with 429 and Retry-After 7200. I verified the two-hour record, changed the lead to one day and reloaded. The issuer deleted the record without storing anything. Restoring 30 days and restarting ordered the same name again about 261 ms after the first pass began. Alternating unreadable/readable/unreadable on a fresh bundle also produced two orders without a config change.

I also denied directory sync after a successful bundle rename by making the name directory write/search only at finalize. TLS got the issued fingerprint and the attempt initially remained. The next HUP deleted that attempt while the directory still could not be opened for sync. Visibility alone cannot prove durable storage.

**Today** the combined issuer has no per-name persisted wait or this cleanup path. **Smallest fix** delete the unconditional fresh-branch unlink at 266–270. Clear only on a known durable, successful, non-due replacement in `keep`. A leftover wait can expire harmlessly. Test both refusal and unsynced rename across a second pass and a restart.

### A2 · High · A failed parent sync is skipped on retry

`store.rs:91–98,212–237,269–274`, `acme.rs:888–896`, `issuer.rs:407–408`. With a seeded account and no names tree, I made `acme/` mode 0300. The first pass created `names/`, failed to open its parent for sync and placed zero orders. I restarted without repairing permissions. Because `names/` existed, the second pass skipped the failed sync, ordered and served a leaf while `acme/` still could not be opened. A second name can encounter the same gap in the first pass. A power loss can lose the ancestor and the pre-order wait. The test verified the skipped sync. I did not simulate power loss.

**Today** production has an existing combined cache and no per-name tree. **Smallest fix** before ordering, create the fixed path and sync the name directory after the attempt rename plus `names/`, `acme/` and the state root on every attempt. Remove the recursive existence-based durability shortcut. Likewise retry the state-root sync before registration when account setup previously failed there.

### A3 · High · Startup can serve B with A's marker

`main.rs:2223–2228,2352–2357,2385–2409,1782,1806–1819`, `publish.rs:19–38,145–153`. I left A's valid digest mode 0444 in a 0555 state directory and started with B. Both unlink and truncate failed. HTTP served B while A's marker remained, even after installation failed. If an unrelated file then reverts to A under the same publication ID, a fresh check can match A while B runs. Both revisions can share a single publication ID.

**Today** there is no applied marker. **Smallest fix** if startup cannot invalidate earlier evidence, do not expose a different table until it can invalidate or replace that evidence. Fail startup on a surviving conflicting digest if necessary. Preserve serving and retry when the marker is simply absent. Test a readable stale file with both removal and truncation denied.

### A4 · High · The offline listener check compares the wrong sockets

`config.rs:640–663,743–745`, `main.rs:2269–2272,2309–2331`. With plain TCP and QUIC metrics on the same nonzero loopback address and QUIC UDP on port zero, check exited 0 and classify returned parked. The daemon exited 1 with “Error starting metrics server” and “Address already in use”. Conversely the validator rejected TCP and QUIC UDP sharing an address and port, which use different transports.

**Today** bind conflicts can fail startup, but the new D7 false approval and rejection of valid TCP/UDP sharing are new. The documented 80/443, UDP 7842 and metrics 9092 are distinct. **Smallest fix** replace `q.listen` with `q.metrics` in the TCP comparison, accounting for the metrics feature and overlapping TCP wildcard binds on Linux. Keep port zero exempt.

### A5 · High · A failed store can block the only issuer indefinitely

`store.rs:177–182,240–274`, `issuer.rs:451–460,472–474`. After A reached finalize I put a FIFO at its bundle path and denied directory writes. The normal reader refused the FIFO. Temp creation failed and the error guard called unbounded blocking `fs::read` on the FIFO. Four seconds into a 1.8-second budget B had no order and A's TXT was still live. Opening a FIFO writer released the issuer, B issued and a HUP replayed the outstanding delete. Existing listeners can still serve, but every renewal behind A is stuck. A large regular file here also bypasses the read limit.

**Today** no per-name readback path exists. **Smallest fix** remove the readback. Return a distinct post-rename sync failure from the writer, send the already validated material in that case and retain the attempt. Propagate every pre-rename failure directly. This also avoids losing the notification if a second read fails.

### A6 · High · A transient bundle read failure can leave a healthy name offline

`store.rs:186–207`, `catalog.rs:338–347`, `main.rs:1685–1699,1720–1733,1842–1856`, `issuer.rs:256–274`. With a fresh stored leaf and no fallback, I denied only the bundle read during reload, held the publisher at `reload:built`, restored permissions and released it. Enumeration had succeeded, so the new catalog omitted the name. TLS failed. The issuer saw a fresh file and sent nothing. Only another healthy reload restored the fingerprint. After the combined certificate expires this can take a live name offline despite its healthy disk copy.

**Today** the old primary stays live through route reloads. **Smallest fix** distinguish per-file I/O failure from genuine absence. Reuse the existing scan-error path for non-ENOENT bundle read errors on reload, retaining the live stored set while ACME is enabled. Keep the D4 scheduling rule for unreadable bundles and honor actual removal and ACME off.

## Must fix before the controller rollout

### B1 · High · A shadowed declaration can authorize stopping the previous VM

`config.rs:1328–1345`, `route.rs:139–146`, `gateway/publisher.ex:109–127,173–189`, `deploy/runtime.ex:593–607,629–640,666–674`. A serves the app. B displaces A. The candidate passes for B at `10.0.0.2:3000`. Between validation and activation I added a base TCP route for the same hostname to a third backend. The real gateway published the new digest. The fresh checker listed the base route first and B second. The controller accepted the matching digest and **any** matching declaration, returned success and invoked the stop for A. An HTTP request reached my third backend. The VM stop was recorded by a test double. The gateway correctly includes losing declarations for reservation and previous-address checks. Their presence does not prove which one serves.

**Today** the old controller can already stop without confirmation. This false positive in the new confirmation protocol breaks D8 even with a valid marker and an unchanged generation. It is independent of the registry fix in `04354501`. **Smallest fix** require a single unambiguous TCP route for the requested FQDN matching B's normalized IP and port in the fresh confirmed body. Treat conflicting routes as pending, preserve A and its warning, and retry. Keep checking every route for A on any port and ignore aliases as before. Apply the same conflict test to candidate validation where possible. Test an intervening base or earlier drop-in edit.

## Disposition of the 17 gateway findings

| # | Status | Code and result |
|---|---|---|
| 1 | Closed | `main.rs:2062–2071,2093–2098`. Ordinary and relay reissue paths allowed. Two real local HTTP-01 runs succeeded. |
| 2 | Closed | `main.rs:1777–1802,1824–1834,1878–1915`. One publisher awaits each swap and receives parsed material. |
| 3 | Open | `issuer.rs:472–486,264–270`. Durable handoff precedes unlink, but a later pass loses the unsynced wait and readback can fail. A1, A5. |
| 4 | Closed | `main.rs:1842–1858,1878–1886,2465–2513`, `files.rs:20–44`. No issuance disk reads in accept, no dummy resolver. A5 affects the issuer separately. |
| 5 | Closed | `main.rs:1783–1801,2503–2512`. One persistent receiver and a retained Notify permit cover HUP during work. |
| 6 | Open | `publish.rs:124–153`. Reload ordering and absent-marker retry work. Startup can retain stale evidence, A3. |
| 7 | Closed | `config.rs:813–871`. Dangling directory, enumeration and listed-file errors propagate. |
| 8 | Open | `config.rs:640–663`. No listeners and identical HTTP/HTTPS fail consistently. Metrics and UDP are confused, A4. |
| 9 | Closed | `issuer.rs:479–486,604–624`, `store.rs:165–167`. One-third lifetime cap, already-due wait and PEM size check. |
| 10 | Closed | `store.rs:169–172`, `catalog.rs:245–255`. Same schedule window ignores a future incumbent. |
| 11 | Closed | `acme.rs:897–918`. Daemon rejects a saved directory mismatch before reuse. |
| 12 | Closed | `config.rs:127–143`, `main.rs:1617–1642`, `hooks.rs:4–7`. TOML cannot redirect the token. Standard release rejects hooks. See the custom profile caveat. |
| 13 | Open | `store.rs:212–237`. Normal path syncs through the root. A failed parent sync disappears on retry, A2. |
| 14 | Closed | `main.rs:1685–1699,1730–1746`. Directory scan failures retain the stored set, failed combined reads retain the fallback, off skips both. A6 covers individual files. |
| 15 | Closed | `issuer.rs:108–132,154–171`. Actual OS spawn refusal retried and caught runtime panics restarted. A detached outer thread remains a limitation. |
| 16 | Closed | `acme.rs:922–954,698–706`, `issuer.rs:279–294,367–401`. Preflight, shared hold and pending key prevent ordinary per-name registrations. See overflow below. |
| 17 | Closed | `catalog.rs:137–169,192–208`. Child-only combined and static IP-only no-SNI handshakes passed. |

## First start and rollback

1. Save the old binary, unit, live files and per-host fingerprints/backends. Check the merged files with the staged binary as `mjolnir` before restarting. `scripts/deploy.sh:102–105,121–123` itself checks only base TOML syntax before installing and restarting. Use gateway-only step 1. The old controller and daily timer stay in place.
2. After CLI setup the gateway registers HUP, clears the old marker, reads the base and five sorted drop-ins, binds plain TCP, loads the cache, combined pair and 27 exact entries, starts QUIC and TLS, binds Iroh and constructs routes. It starts the issuer and publisher immediately before the accept loop. Initial marker I/O and the first order can race the first accept. Neither CA nor DNS completion gates clients. A restart still entails a listener gap.
3. The pin replaces derivation. With no per-name bundles or attempts, **six separate orders in the array's first-occurrence order**, lowercase and deduplicated. Missing leaves tie and the expiry sort is stable. Neither the valid combined leaf expiring 2027-03-28, an exact override nor a new wildcard suppresses another pin. No extra order comes from the 27 entries or five drop-ins. The current literal pin array was not supplied. The older four-name runbook and the synthetic six-name test cannot establish its exact spelling or order.
4. Read token, list store, replay up to four known IDs within ten seconds, calculate due names. For each permitted name look up the challenge zone, lazily restore matching `account.json` once, persist its wait, open one order, create and journal TXT if required, wait 60 seconds, validate, finalize, store and notify before DELETE. Reusable authorizations skip TXT. The network budget is five minutes per name with ten seconds reserved for cleanup.
5. Both transports select usable exact `[[cert]]`, stored exact, one-label stored wildcard, combined, then default. Existing exacts including a valid edge override keep winning. Other covered hosts move off the combined pair incrementally. A wildcard can win before the exact arrives. A default outside its SANs fails hostname verification. With ACME off exact overrides and the static primary serve. A pass already underway can finish on its snapshot but late stored material is ignored while off.
6. Invisible zone means skip without ordering that name, then recheck on reload or the 12-hour pass. CA rejection leaves the prior coverage, attempts deletion of its own known TXT, retains the wait and proceeds. Normal waits double from one hour to 24 hours or a longer CA hint. The next pass checks eligibility when it runs. Account initialization failure instead holds all names for five minutes before registration or an hour if registration might have reached the CA, longer on a CA hint. The hold survives HUP and runtime panic. A changed token, email or directory can retry, and a new process forgets the hold. Persisted name waits survive process restart subject to A1/A2.
7. Two HUPs may coalesce or load twice. One publisher serializes both kinds of changes. A pass sees one snapshot and the latest queued snapshot follows. The nightly controller RPC selects at most one due named host, runs HTTP-01 as `mjolnir` under `issued/<slug>`, installs the pair and reloads. It does not renew the combined cache. The new controller's base-file lock applies from step 2.
8. The unit grants low-port bind capability and a writable `StateDirectory=mjolnir-gateway`. `ProtectSystem=true` permits this state path. The daemon needs readable config, token, key, account and parent traversal, plus directory read permission for listing and sync. Private tmp and protected homes make files there unsuitable. The controller reads the 0644 marker and publishes readable files under its writable config path. I tested unprivileged permissions on macOS. Linux systemd and actual host ownership remain unverified.
9. Roll back **only before step 2**. As `mjolnir` verify the old token loader gets a nonempty token, the combined pair matches, the leaf explicitly lists every pin, metadata parses and agrees, both actual and metadata lifetime exceed 30 days or the configured lead, and current exacts and routes remain usable. For March 28 the default cutoff is about February 26, 2027 at the expiry time. Restore the saved binary and unit, daemon-reload, restart and check every backend, TLS and QUIC. Preserve current config and timer edits, account, names and journals. The old loader ignores the new store and marker and returns to exact plus combined without ordering if the checks hold. Otherwise it may block or exit during synchronous issuance. It cannot replay new TXT journals. After controller cutover fix forward because it requires D7. I inspected the old loader at `0a7b0f20^` and tested legacy file preservation, without starting that binary.

## Controller fit and independent review of 04354501

- `gateway/publisher.ex:173–205,318–323` is the sole marker reader. ENOENT becomes unreadable, polls continue, reappearance triggers a fresh check with the publication ID, and timeout returns pending. `gateway/route_reconciler.ex:211–252` retries. `deploy/runtime.ex:559–571,700–720` keeps and names A. My local tests verified absence then actual publication and sustained absence with no stop. A stale valid marker is a separate problem.
- Version 1, lowercase digest, apex objects, names, source, backend, route/alias inventory, sorted candidate replacement and all four classification words agree on the standard paths. I independently recomputed the framed SHA-256, matched the candidate after rename and tested missing and malformed base, broken drop-in and all four words. Failures exited 1 with empty stdout, missing-base classify returned reject/0, and malformed drop-in was skipped for classify. The controller compares the gateway digest directly. B1 concerns what the inventory proves.
- `vm.ex:506–538,2766–2775` now rescues registry lookup ArgumentError across initial and repeat identity checks. Only the selected running PID receives a stop, with no ID-based forced fallback. `deploy/runtime.ex:593–625` checks the count and registry epoch after the blocking state read and address predicate under the canonical lock. The two new VM registry outage cases and a write during state read passed. The warning now allows for late termination. GNU stat follows the FD link. I found no new blocker in that commit itself.

## Verification and eight repeated breaks

`cargo test -p mjolnir-gateway --offline` passed before mutation and again after restoration. 154 library, 62 binary unit, 58 live gateway and one TLS error-path test passed. The additional synthetic six-pin fixture used a seeded matching account, 90-day combined leaf, 27 exact pairs, five drop-ins, QUIC and two HUPs 100 ms apart during finalize. Six orders followed pin order with zero registrations. Exact fingerprints and routes survived before and after, including the edge QUIC handshake.

A temporary oversized first thread stack made the OS return EAGAIN. Static TLS worked while ACME was off. After enabling by HUP the retry issued on the latest snapshot about two seconds later. Separate injected panics after account refusal and after order refusal preserved the shared 7200-second hold and the persisted name wait respectively. A token change recovered registration and a second name issued after restart. A full process restart retried registration once. Successful sync tracing showed state root, account directory, parent of names, names and per-name directory. SIGTERM during propagation left one known TXT. Restart deleted it without reordering. No real CA, Cloudflare, public relay or production host was used.

Each break below ran separately against the checked-in live test and was restored. All eight tests failed for the intended reason.

| Break | Observed failure |
|---|---|
| Stop the pass on the first error | T02 never issued good.example.com |
| Skip startup marker removal | T05 saw the earlier digest at the startup barrier |
| Disable stored wildcard lookup | T07 saw the default fingerprint behind an expired exact |
| Shorten initial wait to 30 seconds | T13 read 30 instead of 3600 after a short hint |
| Clear account hold each pass | T08 counted 13 registrations instead of one |
| Raise replay cap from 4 to 400 | T13 counted seven deletes in one pass |
| Delete TXT only on success | T13 retained records after refused orders |
| Treat a failed store listing as empty | T10 observed zone, account and order traffic |

With `MJOLNIR_API_PORT=4395` I ran each Mix file separately. All 153 tests passed including four `:gateway_binary` tests against this checkout's binary, 43 cutover, 32 controller certs, 30 certs, 26 routes, eight route reconciler, five classify and five routes resuming. Two additional controller probes reproduced B1 and safe timeout. No EnvHandoffTest, live VM, systemd deployment or real timer run. All temporary source changes were restored.

## Can follow

- **Medium, new** — `hooks.rs:4–7`, `main.rs:1625–1642`, `scripts/build-native.sh:67–69`. Standard release check passed and release with hooks failed, but explicitly enabling both the feature and package release debug assertions passed Cargo check. The shipping command enables neither. Gate the hooks on a test-only binary or reject the release profile independently of assertions.
- **Medium, new** — `acme.rs:864–873`, `issuer.rs:386–393`. A synthetic u64-max Retry-After overflowed Instant, the per-name catch ran and a reload registered again. Use checked addition and a conservative fallback hold.
- **Medium, new** — `config.rs:803–810,889–897`, `gateway/config.ex:37–43,433–442`. A custom GATEWAY_CONFIG_D changes daemon inventory while the CLI uses siblings, potentially preventing confirmation. Use one explicit directory or reject that unsupported override. No such production override was supplied.
- **Medium, existing cleanup exposure** — `issuer.rs:417–438,581–599`, `main.rs:2498–2519`. SIGTERM does not drain the issuer and a lost POST response leaves no ID to replay. Bound shutdown cleanup and never guess ownership.
- **Medium, new** — `issuer.rs:587–599`. Four persistently failing deletes can monopolize repeated scans and starve later journals. Rotate the starting point while retaining the cap and deadline.
- **Low, new** — `issuer.rs:115–124,154–171`, `main.rs:1787–1792`. A panic outside the runtime catch would close the channel permanently. Observe the thread handle if more work moves outside the catch.
- **Low, existing** — `main.rs:2182–2221`, `systemd/mjolnir-gateway.service:32–34`. HUP during setup still relies on forced restart. Register it before logger, provider and CLI work.
- **High, existing** — `api/domains.ex:84–90`, `deploy/runtime.ex:596–605`. A stale full-row domain edit after the final count can still restore A. Update just the current domain in the registry as tracked by mjolnir-zdea.
