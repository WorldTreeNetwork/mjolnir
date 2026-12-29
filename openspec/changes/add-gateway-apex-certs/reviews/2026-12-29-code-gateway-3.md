READER: codex gpt-6.3-astra high
VERDICT: send-back

# Gateway review 3

The original A1–A6 reproductions now pass. **A4 introduced a separate startup regression.** I served two endpoints on the same port with the previous gateway, then the reviewed gateway refused the identical file. The supplied production ports pass. The six-name upgrade and restart placed six orders and made zero registrations.

I reviewed `git diff d41e7d0a..a4a9b21b -- native/mjolnir_gateway` for `ef8f6241` and `a4a9b21b` against D1–D7, the gateway scenarios and the December 28 final review. The worktree's gateway matched the requested revision. Paths below are relative to `native/mjolnir_gateway/`. This review covers functional regressions, the documented failure cases and rollout compatibility. I did no independent vulnerability discovery or controller review.

## Must-fix · A4 rejects working wildcard listeners

`src/config.rs:646–680,761,1178,2114–2120`, `src/main.rs:2302–2305,2353–2354`. The validator treats the Linux default wildcard rules as unconditional. This affects check, classify and the daemon before its first bind.

I used the same TOML and port for both binaries on macOS. Plain HTTP listened on `[::]:57029`, TLS and QUIC each used `127.0.0.1:0`, and QUIC metrics used `127.0.0.1:57029`. I configured a parked apex, test relay off, a loopback ACME directory and no token.

* At `d41e7d0a`, check succeeded, classify returned `parked` and the daemon reached ready. I got HTTP 307 on `[::1]:57029/` and HTTP 200 on `127.0.0.1:57029/metrics`. I stopped it and reused the file.
* At `a4a9b21b`, check, classify and startup all exited 1 with “they cannot both bind”. With `0.0.0.0:57033` and loopback metrics the old binary also reached ready and the new one refused.

An operator using the same service port on separate address families can lose every listener at restart. Linux with IPv6-only wildcard sockets is also outside the assumption at line 676. I verified simultaneous binds with `IPV6_V6ONLY=1` locally, without running a Linux host. The supplied TCP 80/443, UDP 7842 and TCP 9092 layout passed check and classify. Metrics really is TCP and enabled in the resolved `iroh-relay 1.0.0` feature graph.

Keep the exact TCP collision and port-zero rules. Make wildcard overlap reflect the platform and IPv6-only setting used by the listeners. Test both policies offline and check the result against real binds on each supported platform. The unconditional Linux expectations at `tests/live_gateway/review.rs:367–372` and `src/config.rs:2114–2120` currently pass even where the old daemon can bind both sockets.

## Original findings

| Finding | Disposition and evidence |
|---|---|
| A1 | **Closed.** `src/issuer.rs:268–279,336–345,480–495`. With 20 days left on a 90-day leaf, a 429 and 7,200-second hint survived a 30-day to one-day lead change, HUP and restart back at 30 days. One order. Denying, restoring and denying the bundle read also gave one order. Mode 0300 at finalize let the rename succeed and denied directory sync. TLS served the new fingerprint and the wait survived HUP and restart. |
| A2 | **Closed.** `src/store.rs:101–111,259–272`, `src/acme.rs:919–939`, `src/issuer.rs:411–416`. With a seeded account, no names tree and mode 0300 on `acme/`, zero orders through retries and restart. Repair allowed issuance. With no account and mode 0300 on the state root, zero registrations through retries and restart, then one after repair. Creation precedes ancestor sync. The synced file, rename and name-directory sync all precede the order. A final sync failure can leave a conservative wait without an order. No power loss was simulated. |
| A3 | **Closed.** `src/publish.rs:21–45,63–67`, `src/main.rs:2241–2271`. With A's digest 0444 in a 0555 directory, the old binary served B while retaining A. The new one exited 1 before binding. A matching locked marker allowed startup. A writable directory allowed replacement of a 0444 marker across A → B → A. Absence is accepted. |
| A4 | **Original cases closed.** `src/config.rs:640–680`. With identical plain and metrics loopback addresses and UDP port zero, the old check succeeded and the daemon failed to bind metrics. All three new entry points refused. TLS and UDP sharing a nonzero port passed and served the same fingerprint. The wildcard regression above remains. |
| A5 | **Closed.** `src/store.rs:189–195,238–272`, `src/issuer.rs:459–469`. Held A at finalize, put a FIFO at the bundle path and denied directory writes. With a 1.8-second attempt budget B issued within the four-second observation window without a FIFO writer. A retained its wait, B served and no live TXT remained. The writer reports post-rename sync failure directly. |
| A6 | **Closed.** `src/store.rs:200–228`, `src/main.rs:1689–1714,1746–1750`. I denied the file read, restored it at `reload:built` and released the publisher. The original TLS fingerprint survived without another HUP or any CA activity. The checked-in directory substitution also passed. A removed peer disappeared and ACME off selected the static primary. |

The earlier disposition table's outstanding items 3, 6 and 13 close with A1/A5, A3 and A2. Item 8 remains open for wildcard compatibility. I found no regression in the other previously closed behaviors exercised by the suite.

## Smaller fixes and test limits

* **Retry-After overflow is fixed.** `src/issuer.rs:394–400,501–514,524–535`. With the maximum unsigned 64-bit seconds value, six HUPs produced one registration attempt. The order record held 86,400 seconds and survived restart. Unit tests also retained a representable two-day wait.
* **Can-follow · The account log reports the raw hint as the effective wait.** `src/issuer.rs:395–400,501–503`, `tests/live_gateway/review.rs:529–535`, `tests/live_gateway/more.rs:345`. The live test explicitly waits for `hold_secs=18446744073709551615` while the clock helper schedules one day. Log the effective duration and keep the original hint in a separate field if useful.
* **Release gate passed in isolation.** `build.rs:8–19`, `src/hooks.rs:5–8`. I used Cargo with the unchanged build script and compile guard in a disposable minimal crate. Release without hooks and dev with hooks passed. Release with hooks, release with package debug assertions enabled and an inherited release profile with assertions all failed in the build script. Disk space precluded a full release build of the dependency graph.
* **TXT rotation works between names.** `src/store.rs:138–153`, `src/issuer.rs:602–626`. Four failing journals no longer held up the fifth. The cap and deadline still apply. The cursor is per name. In a separate five-ID single-journal fixture, four persistent failures consumed all four slots in each of five passes. The fifth ID got zero tries until the earlier failures cleared. This bounds the rotation claim and does not reopen the tracked cleanup work.

## First start and rollback

The additional startup decision is the uncleared-marker check before bind. On a healthy state directory an ordinary stale file can be unlinked even if the file itself is read-only. A first upgrade from the combined binary normally has no marker. A normal restart or re-upgrade can replace one. The old binary ignores it. The new refusal also covers an uncleared marker that cannot be read or matched exactly. Check state-directory permissions separately from offline config validation.

Fresh certificates skip issuance. An expired attempt file can remain on disk indefinitely. I seeded an expired 7,200-second record beside a fresh leaf, confirmed the idle pass preserved it, removed the leaf and reloaded. The order proceeded immediately and the next backoff was 14,400 seconds. Expiry removes the block while retaining the backoff history. Successful durable storage of a non-due replacement clears it.

I repeated the synthetic six-pin walk with a matching account, combined coverage, 27 exact pairs including an override for a pin, five route drop-ins, QUIC and two HUPs 100 ms apart during finalize. Six orders followed pin order. All 27 exact fingerprints, the five backends and the QUIC override held before and after issuance and on restart. No extra order or registration followed. The checked-in T03 also verified incremental selection, continuous handshakes and unchanged bytes, modes and timestamps of the legacy files. The real pin list was unavailable.

The zone check, lazy account reuse, one-at-a-time ordering, TXT propagation and cleanup budgets, and D5 selection order are unchanged. Issuance stays on its own thread. Catalog reload and marker I/O stay off the accept loop (`src/main.rs:1824–1846,1854–1868,2415–2444`). The HTTP-01 read is now capped at 4 KiB (`src/main.rs:619–625`). The production Cloudflare base remains fixed (`src/main.rs:1618–1628`). A distinctive fake token was absent from the gateway log, check JSON and marker in the refusal fixture. These are observations from the tested paths.

Keep the previous rollback window through gateway-only step 1. Before controller cutover, verify the old token loader, matching combined pair, explicit pin coverage, metadata, remaining lifetime beyond the renewal lead, and current routes and overrides as the service user. Restore the saved binary and unit, preserve live config, account, per-name state and journals, and verify TLS, QUIC and backends. After step 2 begins, fix forward. I did not start the legacy combined issuer, inspect production or run systemd.

## Verification

I ran `cd native && cargo test -p mjolnir-gateway --offline` before and after the experiments with a disposable target, local package debug information disabled, incremental compilation off, and a loopback-restricted test runner. Both runs passed 158 library, 62 binary, 70 live and one TLS error-path test. UID 501 exercised the permission cases with no root skips. All changes for negative controls and supplemental tests were confined to disposable copies.

Against the pre-fix source, 11 of 12 new live tests failed. A5 timed out waiting for B. The overflow order kept 3,600 seconds. The oversized HTTP-01 response failed its bound. TXT rotation happened to pass because the old scan was unsorted. I then broke seven fixes separately, restoring each before the next run.

| Single change | Observed failure |
|---|---|
| Clear attempts on the fresh branch | Both A1 tests lost their records |
| Skip the parent sync after the first try | A2 counted one order while the directory was still unreadable |
| Ignore the surviving marker mismatch | A3 reached ready with A's marker |
| Compare UDP instead of metrics | A4 accepted the metrics conflict |
| Discard the unread list | A6 got a TLS AccessDenied alert |
| Start every sorted replay at index zero | The fifth journal never got a delete |
| Use unchecked account deadline addition | Six HUPs and timer passes produced 24 registrations instead of one |

I verified the restored source against the requested revision, cleaned the gateway artifacts in the disposable target before the last run and ran `git diff --check` on the scoped diff. No real CA, DNS API, public relay or production server was contacted.
