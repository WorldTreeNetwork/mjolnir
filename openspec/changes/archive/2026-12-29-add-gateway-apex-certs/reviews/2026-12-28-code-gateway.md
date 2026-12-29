READER: codex gpt-6.3-astra high
VERDICT: send-back

# Gateway review of 0a7b0f20

Hold rollout step 1. A single certificate can still take down all listeners, and a single order can prevent all further renewals. This reviews D1–D7, the build interface and rollout. Rust paths below are relative to `native/mjolnir_gateway/src/`. D8 is outside this review.

## Must fix before production

1. **Critical — One expired file can crash startup or SIGHUP.** `main.rs:266–268,309–317,2406,2663`, `tls.rs:133–138`. A parseable `[[cert]]` with a 1969 expiry enters the separate reminder map. Formatting its negative timestamp panics in humantime 2.3.0 on the main path, even when the resolver would skip it. I reproduced this with a local leaf and the same parser and formatter. Log a checked timestamp or safe fallback and derive reminders from the live catalog.

2. **Critical — File I/O can stop every host.** `main.rs:2275–2278,2320–2324,2338,2644–2649`, `catalog.rs:279–282`, `store.rs:121–145`. An `acme` path that is a regular file aborts startup even with valid static TLS. An unremovable marker also exits. A FIFO in one certificate path blocks startup or the entire accept loop on reload, even after publication. Unbounded reads also allow memory exhaustion. Defer ACME directory creation to writes, handle marker failures without confirming a new digest, and use size-limited, nonblocking opens of regular files for certs and issuer inputs. Move blocking reads, parsing and syncs off the runtime and keep accepting during reload.

3. **Critical — The five-minute bound is ineffective.** `issuer.rs:127,150–152,208–235,246–250`, `main.rs:1854–1863`, `acme.rs:886–909,946–962,991`. The first zone walk is outside the budget and repeats inside it. DNS and CA calls block a Tokio worker on synchronous receives. ACME has no request timeout. A stalled finish can hold the TXT record, all later names and a single-worker runtime indefinitely. My 120 ms synchronous finish succeeded after about 147 ms with a 10 ms budget. Use cancellable async calls with per-request limits, one deadline starting before the first zone check and time reserved for cleanup. Pass the zone through once. Ensure timed-out work cannot issue later.

4. **High — Account failure or panic permanently disables issuance.** `acme.rs:873–883,994–1011`, `main.rs:1860–1863,2017–2071`, `store.rs:217–219`. One transient account error is replayed forever, including after repair. A dead actor leaves a disconnected sender. A DNS thread panic or an overflowing attempt timestamp kills the detached pass task, so future notifications do nothing. Initialize the account lazily after zone success, retry failed initialization, check timestamp arithmetic, and supervise each name and actor so a panic is logged and the next name and pass still run.

5. **High — Failed or invalid replacement can erase coverage and backoff.** `issuer.rs:154–162`, `store.rs:98–118,169–180`, `main.rs:2036–2042`, `catalog.rs:261–267`. I returned a valid pair for `other.example.com` when ordering `shop.example.com`. It was stored, reported successful and cleared the attempt. The resolver omitted it while the scheduler saw a fresh expiry. A later-dated wrong-name or future leaf can replace a working renewal. An invalid or older response with a still-due incumbent can also yield `KeptCurrent`, clear backoff and allow another order on the queued reload. Share one validator for incoming, incumbent, due and served material. Require a matching key, the sole requested SAN and valid dates before replacing. Derive expiry from the leaf and retain the attempt on any unsuccessful renewal.

6. **High — The one-hour wait can expire before the order starts.** `main.rs:2044–2048`, `issuer.rs:114–144,171–177`, `acme.rs:950–956`. After 65 minutes of earlier names, a failed late order gets a first retry time five minutes in the past. A queued HUP or restart reorders immediately. HTTP-date Retry-After is ignored, numeric delays use pass start, and a short hint doubles the first delay again. Read a clock per attempt, persist the full minimum before ordering, and extend from response time for either Retry-After form using checked arithmetic. Surface extension failures.

7. **High — An attempt is neither reliably durable nor fail-closed.** `store.rs:67–78,182–210`, `issuer.rs:119–145`. A mode-000 attempt in a writable name directory read as absent and was replaceable in my probe. Corrupt JSON does the same. Ignored directory open/sync errors and unsynced new parent entries permit an order whose record disappears on crash. Only NotFound means no attempt. Skip and report unreadable or invalid records for that name, sync newly created directory entries and propagate all durability failures before ordering or clearing backoff.

8. **High — Reload can issue with the wrong configuration.** `config.rs:1117–1124,1785–1813`, `main.rs:2024–2035,2358–2376,2674–2687`. Env mode and TOML using only `CLOUDFLARE_API_TOKEN` silently skip every pass. Changing token file A to B tests B but LiveDns still uses A. Disabling ACME with static TLS can keep ordering new names, and enabling it after startup starts no worker. Use one current config snapshot per pass, including enabled, email, directory and token source. Restore the existing token loader, validate and deduplicate env pins before using them as paths, and wake one worker on reload.

9. **High — TXT cleanup silently leaks records.** `main.rs:1887–1925`, `issuer.rs:217–250`. Remove or rotate the token during propagation and deletion can return success without a request or use a different credential. A failed DELETE is discarded. A stop during the wait loses the only record ID. Keep the creating client for the attempt, track its exact zone and ID until deletion, perform bounded cleanup on success, error, timeout and shutdown, and log and retry outstanding owned IDs. Never sweep a shared TXT owner.

10. **High — Issuance can undo a completed certificate reload.** `main.rs:1957–1967,2059–2063,2644,2684–2687`. An issuer callback starts rebuilding from config A. SIGHUP installs B and its new exact certificate. The callback stores A last, then reload updates the snapshot. If the next pass has no work, TLS and QUIC retain A indefinitely. Serialize catalog publication with snapshot changes or atomically merge only the new stored name into the latest catalog. Keep file I/O outside the lock.

11. **High — Valid keys are rejected and a wrong SAN discards the last good entry.** `catalog.rs:157–165,203–213,249–259,279–282`. A matching SEC1 key passed rustls `keys_match()` but failed the rcgen check locally. The ring build of rcgen requires PKCS#8 here. Separately, replacing a declared host's files with a matching pair for another host overwrote its good entry and left it unselectable. Check the actual rustls CertifiedKey and require SAN coverage of the declared host before replacing its last good entry.

12. **High — Static TLS can serve an unrelated certificate.** `main.rs:1979–1999`, `catalog.rs:97–137`. With ACME off, a valid static wildcard for `shop.example.com` loses to an old cached exact cert or an unrelated default such as an apex-only `[[cert]]`. A transient static read failure also drops the working primary. In static mode retain exact overrides, use the configured primary for other names, exclude stale ACME state and keep a still-configured good primary on failed reread.

13. **High — Unreadable drop-ins can erase live routes.** `config.rs:828–864`, `main.rs:2605–2637`. With a mode-000 `gateway.d`, check exited 0 with empty hosts locally. Enumeration errors disappear, and reload skips individual read failures. A permission change can therefore replace the running table and digest with a partial set, including loss of a unix route. Treat only an absent optional directory as empty. Propagate enumeration and file read errors in check and reload before swapping, preserving the specified parser tolerance.

14. **High — Check can greenlight an unstartable rollout.** `main.rs:2112–2116,2310–2313`, `config.rs:1452–1457`. A valid domain with no listeners passed the real CLI with exit 0. The daemon exits 1 after the operator has stopped the old binary. Share the at-least-one-listener validation between server, reload and check before reporting success.

15. **High — The controller can miss a reserved host.** `config.rs:1299–1316`. With the same TCP hostname in `apps.toml` and later `operator.toml`, check reported only the generated host locally. The controller cannot detect the external reservation, so rendering can keep shadowing the operator. Include every otherwise valid route declaration and source in the inventory before choosing the first routing winner, or reject the cross-file conflict in check. Preserve routing precedence.

## Can follow

- **Medium — D2 diagnostics** (`issuer.rs:110–113,127–130`, `main.rs:2052–2065`). Missing tokens and invisible zones go silent because the pass report is discarded. Log state changes and recovery per name without secrets.
- **Medium — Reused authorizations** (`acme.rs:1030–1058`). A valid authorization without a DNS challenge fails, or gets unnecessary TXT and ready requests. Skip validation for valid authorizations and proceed to readiness/finalization.
- **Medium — Legacy output guard** (`main.rs:2179–2201`, `acme.rs:490–512`). An explicit one-shot `cert issue --out <state>/acme` can overwrite all three rollback files. Reject that resolved destination before either challenge path and preserve separate HTTP-01 outputs.
- **Medium — Duplicate alias fallback** (`config.rs:1372–1399`). Two aliases for one routed FQDN let the last overwrite the first fallback node and port. Deduplicate aliases by FQDN before attaching fallback or reporting accepted aliases.
- **Medium — Classify errors** (`config.rs:716–720,747–750`, `main.rs:2134–2137`). An inaccessible base parent returned exit 0 and `reject` locally. Match actual read errors, reserving missing-file handling and startup env fallback for NotFound.
- **Medium — Startup ordering** (`main.rs:2235–2270,2358–2382,2427–2493`). A failed TLS bind can already have started account and order work. Register SIGHUP first on the server path and start issuance only after listeners and serving state are ready.
- **Low — Temporary state and reminders** (`acme.rs:105–119`, `store.rs:185–209`, `main.rs:202–215,2391`). A stale account temp can retain permissive modes, failed writes leave temp files and healthy static TLS warns about 1970. Use exclusive private temps with cleanup and report the real catalog expiry.

## Gateway scenario coverage

| Spec scenario | What can break while tests stay green |
| --- | --- |
| Restart with a bad name | Missing. No startup with stored files, failed live issuance, handshake and log assertion. StartupGate is unused by main. |
| One name fails | Partial. The fake open error exercises pass continuation. The hang test sleeps in propagation. A blocked finish, dead actor, panic or unusable second certificate escapes. |
| Drop-in route | Covered for a new replacement by `replace_for_a_file_that_does_not_exist_yet`. The existing-file test checks apex presence only. Assert absence for an actual server load too. |
| New wildcard that cannot issue | Missing. Both entries in the nearby failure test start missing. No config change, existing due exact or verified renewal. |
| Wildcard on a none apex | Routing only. No SIGHUP, wanted-name or two-order assertion. |
| Foreign zone | The fake proves no open for None. Eager account traffic, real adapter error mapping and recovery on token reload are untested. |
| Two reload signals | Missing. A standalone Notify and two sequential passes with hand-supplied expiry never run two signals during one live order, restart or failed storage. |
| Upgrade | Partial. A constructed catalog tests selection. No pinned config, legacy files, actual TLS/QUIC handshake, incremental issuance or old-loader rollback. The clone test calls one resolver twice. |
| Unusable exact certificate | The expired-exact selector is covered. File loading, handshake, refusal window, wrong SAN, last-good replacement and resolver wiring can still break. |
| Nested apex added | The already-nested in-memory index is covered. No real before/after reload, backend or alias target/port assertion, cross-apex unix conflict or retained failover test. |

The remaining scenarios exercise the controller. On the gateway side of **New apex**, **Invalid config, then repaired**, **Protected host**, **Redeploy with an unreadable config**, **Route cannot be published** and **Confirmation is missed**, add binary checks for exit codes, exact output and replacement ordering, complete source inventory, rejection with unchanged routes and marker, and swap-before-marker under write failure. The failure test in `publish.rs:151–162` changes a stand-in and removes the old marker itself. **Install during pin removal** is controller-only.

Other gaps include direct tests of the actual pinned and unpinned `names` list, including shadowed aliases and exact names under wildcards. The old SAN tests exercise `derive_san_list`, which the issuer no longer uses. The TXT test counts deletes and checks the zone, never the IDs. The restart test seeds its own attempt. Storage tests pass fictitious expiry values and wrong SANs. Exercise the real failure paths with a controllable clock, local fake services and on-disk fixtures.

## Verification and boundaries

The offline locked build succeeded. All 101 selected library and 21 selected binary tests passed. Throwaway Rust, OpenSSL and CLI probes ran outside the repository. No production contact, real ACME or Cloudflare calls, deployment or controller review.

I found no ordinary daemon write or removal of the combined pair or metadata. The pinned TOML path deduplicates names, and the daemon reads the combined leaf directly. The unit runs as `mjolnir:mjolnir` and sets `RestartForceExitStatus=SIGHUP`. New attempts and bundles were 0600 locally, and the marker test verifies 0644. Production ownership and live handshakes were not checked. Startup constructs the table first, reload stores it before writing the digest, and rejected base loads leave it unchanged. HTTP-01 interception, unix TLS enforcement, Iroh port parsing and ordinary alias fallback remain in place.
