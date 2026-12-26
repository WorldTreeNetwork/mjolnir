# Proposed next runtime packet: C3 browser execution (R1), Linux custody (R2), real gateway → Bandit (R3)

Status: **proposal plus prepared harness.** Nothing here has been run on Linux, in a browser or
against a gateway. No Framework, browser, Linux, gateway or deploy job has been started. The R2
and R3 harness files are written and compile on macOS, where they are excluded by tag. They are
ready for source review. Each run still needs parent approval.

Written against the artifact refresh at accepted source 16983248
(`clients/call-crypto/logs/c3-repair/f4-refresh/README.md`). The earlier revision of this file
(1bc47fb8) contained material stale claims. Its corrections come first.

## 0. Corrections to the 1bc47fb8 revision

| stale claim (1bc47fb8) | correct fact | how it went wrong |
|---|---|---|
| "R3 blocked: the gateway has no `unix:` backend or `require_tls`" | **False.** The gateway unix/TLS interface landed in bafaf4aa, was repaired in 41f27f46 and 6c2c5b80, and was independently accepted in 5c0ab311. Bead .9.11.1 is closed. The interface is in `native/mjolnir_gateway/src/config.rs` (`RouteDecl.backend = "unix:/abs"`, `require_tls`, `UNIX_SOCKET_PATH_MAX_BYTES = 100`) and `main.rs` (`call_ingress_plaintext_denial`, SNI/Host check, `LocalBackendUnreachable` → 502). The contract is `spikes/c3-ingress/GATEWAY-UNIX.md`. No new Rust is needed. **What is still owed is R3 integration evidence.** | My search piped through `head`, which cut the output after the first ten `acme.rs` lines. I then read that absence as a fact and did not open `config.rs` or `main.rs`. |
| The disposable relay must keep the legacy SPKI/developer-mode BYPASS | **Not assumed any more.** C2 built and proved a normal-trust relay with a rolling certificate (receipts normalized in 21341c49). The harness binary is pinnable, and R1 now tries normal trust first (§1) | I carried the C2/C3 driver label forward without checking the C2 normal-trust preparation |
| R2 creates and removes `useradd`/`groupadd` accounts | **Withdrawn.** R2 uses numeric uid/gid credentials per subprocess (`setpriv`) and refuses any id the host assigns. No account, service or global file changes (§2) | — |
| R2 runs `call_ingress_test.exs` as root | **Withdrawn.** That suite's permission-failure control deliberately fails when no gid is refused, and root is never refused. Running it as root and calling the result a product failure would be wrong. R2 has its own file | — |

## 1. Source facts versus live availability

Source facts were checked at HEAD f78cf1ad in this repository. Live facts are unknown until the
run host is inspected, and none of them is claimed here.

| item | source fact (verified here) | live availability (unverified) |
|---|---|---|
| gateway source | `native/mjolnir_gateway` tree `d14eac00f686…`. It is unchanged from 5c0ab311 to HEAD. `native/Cargo.lock` blob `7c465016e061…` is also unchanged | It has to be built on the Linux host. The R3 `build` step refuses any other tree or lock |
| gateway crate evidence | `cargo test -p mjolnir-gateway --lib unix_` plus the `gateway_ingress` tests. The latter are compiled into the **bin** target through `#[path = …/spikes/c3-ingress/gateway_ingress_tests.rs]` | Test binaries and their sha256 are recorded by `r3 build` |
| gateway server start | No CLI flags. Environment: `GATEWAY_CONFIG`, `GATEWAY_CONFIG_D` (its default is `<parent>/gateway.d`, so it has to be overridden), `STATE_DIRECTORY`, `MJOLNIR_HTTP01_DIR`. ACME is off unless `GATEWAY_ACME=enabled`. The log line "Gateway ready" comes after "Iroh endpoint bound" | **Unknown:** whether the Iroh endpoint binds and reaches "Gateway ready" in a loopback-only netns, where the home relay `edge.worldtree.network` cannot be reached. The 30 s ready deadline settles this either way |
| controller ingress | `Mjolnir.CallIngress` with `%Config{path, dir, owner, group, host, port}`. Custody is prepare → bind → seal → release. The origin port is the external authority | Elixir 1.20.4 / OTP 27.3.4.19 are listed for the Framework (CLAUDE.md). That is not re-checked |
| relay (C2 harness) | `harness` sha256 `a13cb7141a36a4e9d710bf34bb39a7b131fd958702225bf812fb36de937c9d15` (fixture c2-gate2, `reviews/2026-12-05-c2-fixture-evidence-receipts.txt`). Each run mints a fresh P-256 leaf into `<dir>/relay.pem`, valid 13 days, SAN `DNS:localhost, IP:127.0.0.1`. The recorded instance is DER sha256 `95dcfc07…`, valid Dec 1 to Dec 14 2026 | The binary has to exist on the run host with that hash, or be rebuilt from fixture c2-gate2 and re-hashed. **The pin is per run.** Never pin the recorded `95dcfc07…`. Pin the `relay.pem` that run wrote |
| product relay trust | The product page passes no `serverCertificateHashes`. Policy relays are explicit `https://host:port` only (`page/policy.mjs`), so moq's `http://` fingerprint fetch cannot be reached. Product-page relay trust is the browser's normal certificate verification. `https://localhost:<port>` passes the policy | **Unknown:** whether Chromium WebTransport over QUIC, and Firefox WebTransport, accept a leaf trusted in a disposable profile (§3.2) |
| browsers | `c3-accept.mjs` uses system Chromium (`CHROMIUM_BIN`), Playwright 1.64.1, and firefox-1555 (157.0) through `PWFF` | Versions on the run host must be recorded. The earlier `/tmp` Playwright directory is not durable |
| artifact | build `6f148e2777fde335c73b`, provenance `322beef2…8474`, sources `6fcc0d651808`. Hosted sha256: capture-worker `b9973e7e…`, capture-worklet `ed626331…`, render-worklet `cee73a7f…` | The tarball and the digest are transferred separately |

## 2. R2: Linux distinct-identity custody (prepared)

**Files.**
- `test/mjolnir/call_ingress_linux_custody_test.exs`, tagged `:linux_custody` and excluded by default.
- `scripts/c3/uds-probe.py`, standard library only, run with `python3 -I`. It prints one JSON line and never raises.
- `scripts/c3/r2-linux-custody.sh`.

**Identity design.** There are three principals, all real kernel credentials and none of them an
account:
- The **controller** is the root BEAM, which runs `Mjolnir.CallIngress`.
- The **gateway** has numeric uid/gid `R2_GW_UID/GID`, default 61001.
- The **other** principal has `R2_OTHER_UID/GID`, default 61002.

Each probe runs as
`timeout -k 2 10 setpriv --reuid=U --regid=G --clear-groups -- python3 -I <tmp>/uds-probe.py <op>`.
The runner refuses any uid or gid that `getent` resolves. It creates and deletes nothing outside
its own tree.

**Isolation.**
- **Private tree.** `mktemp -d /var/tmp/c3-r2.XXXXXX`, chmod 0755, removed by trap. The probe is
  copied there because the repository can sit under a 0700 home.
- **New namespace.** `unshare --mount --net --propagation private`, with loopback only. A tmpfs is
  mounted over `/tmp`, so the test app's fixed `/tmp/mjolnir-test` paths stay private and are not
  left root-owned. If `/var/lib/mjolnir/btrfs-test` exists, a tmpfs covers it too.
- **No repository writes as root.** `MIX_BUILD_ROOT` is in the temp tree, seeded from
  `_build/test`. The runner refuses to start unless `mjolnir-b3` and `mjolnir-biscuit` were
  prebuilt by the normal user; otherwise `test_helper.exs` would build them as root.
- **Deadline.** 900 s overall, plus 10 s per probe.

**Matrix.** Every row works on the real filesystem permission model.

| # | case | expected |
|---|---|---|
| C1 | **positive control:** `whoami` for both ids | exact uid/euid/gid/egid, groups `[]` |
| C2 | **positive control:** root through the sealed socket, and the gateway id through a deliberately open 0666 socket | `200`, then `204`. This proves the probe can connect, so the later EACCES results are permission results |
| 1 | after seal | dir `root:gw 0750`, socket `root:gw 0660`. The gateway id gets 200 with body length equal to the rendered shell. `Host: api.example.test` gives 404 |
| 2 | the other id | `get` and `stat` give EACCES |
| 3 | the gateway id tries create, unlink and rename in the directory | EACCES each time. Inode unchanged, listing is only `c.sock` |
| 4 | before seal (`Custody.prepare` only) | dir 0700. The gateway id gets EACCES on stat and on create |
| 5 | a socket at the path owned by the gateway uid | start fails, inode and owner unchanged |
| 6 | an ancestor owned by the gateway uid, or a root:gw 0775 ancestor | start fails and the directory is not created |
| 7 | shutdown | the sealed socket is removed |

**Command (Framework, after review and approval):**

```bash
cd ~/work/IdentiKey/mjolnir   # at the reviewed commit
(cd native && cargo build -p mjolnir-blob-door --bin mjolnir-b3 && cargo build -p mjolnir-biscuit)   # as dorje
sudo env PATH="$PATH" MIX_HOME="$HOME/.mix" scripts/c3/r2-linux-custody.sh <out>
```

The output is `<out>/r2-run.log`, sanitized, ending in `rc=`.

**Not covered.** The gateway; R3 covers it. The accepted macOS custody suite is not re-run as
root, for the reason in §0.

## 3. R1: worker and worklet execution under the served policy, normal trust

### 3.1 Page trust

The page is served by the **real** stack: R3's gateway TLS listener, then the Unix socket, then
`CallIngress`, which serves the **staged** refreshed artifact. `R3_PAGE_DIR` points the
controller at it. The gateway certificate is a run-local self-signed leaf for `call.example.test`,
imported as a trust anchor into the disposable browser profile. Name mapping goes to 127.0.0.1:
Chromium uses `--host-resolver-rules="MAP call.example.test 127.0.0.1"` and Firefox uses
`network.dns.localDomains`. Both change DNS only, not trust.

**Still to write and review before R1 can run.** R3 is an ExUnit suite that stops its stack after
each test. R1 needs a reviewed "hold" entry point that keeps that stack up for the duration of
the browser run, with the same deadlines. It does not exist yet and is named here rather than
improvised.

**Labelled fallback.** If that entry point is not ready, the page can come from
`serve-built.mjs` (parent-owned F5, used as is) on `http://localhost:<port>`. A localhost origin is
a secure context, so no certificate is involved and nothing is bypassed. It is labelled
**LOCAL-ORIGIN (not TLS)**, never "normal trust".

### 3.2 Relay trust

The relay is the C2 harness above. After it writes `relay.pem`:

- **Chromium.** Use a temporary `HOME`, then
  `certutil -d sql:$HOME/.pki/nssdb -A -t "P,," -n relay -i relay.pem`, and the same for the page
  certificate. Pass no `--ignore-certificate-errors-spki-list` and no
  `--webtransport-developer-mode`.
- **Firefox.** Use a disposable profile, then `certutil -d sql:<profile> -A -t "P,," …` for both
  certificates, then `launchPersistentContext(<profile>)`.

Both trust anchors are leaves, because the harness self-mints its leaf and its accepted bytes are
not changed.

**Live questions** (answered by the run, not here):
1. Does Chromium's verifier honor a locally trusted *leaf* for QUIC/WebTransport?
2. Does Firefox allow HTTP/3/WebTransport when a third-party root is present? Its pref
   `network.http.http3.disable_when_third_party_roots_found` may refuse it.

**Fallbacks, each labelled separately in the result JSON:**
- **Chromium:** `--ignore-certificate-errors-spki-list=<run key>` plus
  `--webtransport-developer-mode` = **BYPASS**, as in C2/C3.
- **Firefox has no equivalent flag.** If the anchor path fails, the result is recorded as a
  failure.
- Setting the HTTP/3 third-party-root pref to false in the disposable profile is a different kind
  of change, labelled **PREF**. It enables HTTP/3 with a user-trusted root and does not disable
  verification.

Page trust and relay trust are reported as two separate fields. Neither is ever folded into a
single "trusted".

### 3.3 Execution observation (registration and execution, not fetch)

DOM and frame counts alone cannot show that a Worker or an AudioWorklet ran. A 200 on the
network, or a matching sha256, shows only that the bytes were *delivered*. **R1 never counts a
fetch as execution.**

The chosen observation is **test-only instrumentation in the page realm**: a Playwright
`addInitScript` that is not part of the product bytes. It changes no served byte or header, and
CDP init scripts are not subject to the page CSP. It is labelled
`observation: instrumented-realm` in the result. Before any page script runs, it wraps:

| hook | what it records | what it shows |
|---|---|---|
| `AudioWorklet.prototype.addModule(url)` | URL, then resolve or reject | Resolve means the module graph was fetched **and evaluated** in the worklet scope, which is what the specification attaches to the promise. A reject is recorded with its error |
| `AudioWorkletNode` constructor | processor name (`capture` / `render`), and success or the thrown `InvalidStateError` | **Registration.** Construction succeeds only if the evaluated module called `registerProcessor(name)`, so this is direct proof that the processor code ran |
| `node.port.addEventListener("message")` | per-node message count | **Execution of `process()`.** The capture worklet posts from `process()`, and the render worklet posts its state from `process()`. These messages exist only if the audio thread ran the processor. The listener does not call `port.start()`; the page's own `onmessage` starts the port, so the instrumentation does not change when the port starts |
| `Worker` constructor plus `addEventListener("message")` | URL, `{type:"ready", supported}` and the count of `{type:"frame"}` | **Worker execution.** `ready` is posted by the worker's top-level code and `frame` by its capture loop, so neither can come from a fetch alone. `page.on("worker")` gives URL equality but is only supporting evidence |
| Chromium only: CDP `WebAudio.enable` → `audioNodeCreated` | `AudioWorkletNode` creations seen by the engine | independent corroboration from outside the page realm. Firefox has no equivalent, so its evidence is the realm hooks only, recorded as such |

**Why this choice.** Each signal is produced by code that has to have run, and the hooks observe
without driving the page. The residual risk is that the instrumentation itself perturbs the realm.
For that reason the same run also records the uninstrumented DOM contract (`data-frames`
advancing, render audio attached), and the two must agree. CSP violations
(`securitypolicyviolation` plus console) must be zero.

**Negatives.** Served by a reviewed test-only server copy; the product server is not edited:
- a hosted 404 fails closed with its error code, and no other URL is tried;
- a wrong `Content-Type` is refused;
- a CSP without the worker source records a violation, and `addModule` rejects or the worker
  never posts `ready`.

**Browsers.** System Chromium (version recorded) and Playwright firefox-1555, in a disposable
`PLAYWRIGHT_BROWSERS_PATH` that is hashed. WebKit is out of scope. Media is synthetic:
Chromium fake devices, and Firefox's fake media prefs as in C2.

## 4. R3: real gateway TLS → Bandit (prepared)

**Files.** `test/mjolnir/call_ingress_gateway_test.exs` (tag `:gateway_integration`, excluded by
default), `test/support/call_ingress_wire.ex`, and `scripts/c3/r3-gateway-bandit.sh`. The wire
module is a transport-generic copy of the accepted reader, extended with TLS. The accepted
`call_ingress_test.exs` is unchanged.

**Interface used, exactly as accepted.** The route:

```toml
[[route]]
apex = "example.test"
subdomain = "call"
backend = "unix:<abs path ≤ 100 bytes>"
require_tls = true
```

plus `listen`, `listen_tls`, `connect_timeout_secs = 3`, `[tls] cert/key` and
`[[domain]] suffix`. `GATEWAY_CONFIG_D` is set to an empty per-case directory.

**Build** (unprivileged, `r3 build <out> [rev]`):
- `git archive` of `native/` and the spike test file. There is no worktree and no checkout change.
- It refuses unless the gateway tree is `03a379bd…` and `Cargo.lock` is `2aefd1bf…` (pins moved
  2026-12-26 to the gateway on `main`; they were `d14eac00…` and `7c465016…`).
- `cargo build --locked --release` and `cargo test --no-run`, then the accepted crate evidence:
  `--lib unix_` and `--bin mjolnir-gateway gateway_ingress`.
- `receipt.txt` records rev, tree, lock, the spike blob, the release binary sha256, each test
  binary sha256, rustc/cargo versions and the four rc values.

**Run** (Linux, root, `r3 run <out>`):
- It re-hashes the binary against the receipt.
- It works in a private `/var/tmp` tree and mints a one-day P-256 leaf for `call.example.test`.
  The leaf is ephemeral and deleted on exit.
- It uses `unshare --mount --net` with loopback only (the namespace prints its link count and
  confirms there is no default route), plus the tmpfs overlays from R2.
- The gateway runs as numeric uid/gid 61001 through `setpriv --clear-groups`, and the runner
  refuses an assigned id. A **positive control** reads `/proc/<gateway>/status` and checks that
  the uid is 61001, there are no supplementary groups, and `exe` is `mjolnir-gateway`.
- The ingress socket is owned by root with group 61001, so the gateway reaches it by group, as in
  production custody.

**Deadlines.**
- Gateway ready within 30 s or the test fails.
- Stop: TERM, then KILL after 10 s.
- Each gateway is wrapped in `timeout -k 5 300`.
- Each wire read has a 5 s limit, and a timeout is a failure, never "closed".
- The whole run: 900 s.
- Trap: `pkill` of this run's binary path, then `rm -rf "${WORK:?}"`.

**TLS client.** `:ssl` with `verify_peer`, the run certificate as the only CA, SNI
`call.example.test` and https hostname matching. The two SNI-refusal cases cannot complete a
verifying handshake, so they use `verify_none`. They test the gateway's refusal, not trust, and
the code labels them that way.

**Matrix.**

| phase | case | expected |
|---|---|---|
| A (recording backend) | plain listener, call Host, a second request pipelined | 404 `not found`, `connection: close`, no Location, then closed; **0 dials** |
| A | TLS with SNI `other.example.test` and Host call | 421; 0 dials |
| A | TLS with no SNI | 421; 0 dials |
| A | **positive control:** TLS with matching SNI and Host | exactly **1** dial; the recorder sees `GET /call HTTP/1.1` |
| A | controller absent (path missing) | 502 `Bad Gateway`, then close; no fallback |
| B (real CallIngress) | keep-alive, four requests on **one** TLS connection: call, `/api/vms`, `Host: api.example.test`, spoofed `x-forwarded-proto: http` | 200 / 404 / 404 / 200; bodies equal the rendered shell; denials are the full fixed deny. Raw copy reaches the terminal plug for every later request |
| B | the same four pipelined in one write | the same statuses, and responses equal the keep-alive ones apart from `date` |
| B | exact authority on one connection: `:<tls port>`, bare host, `:443`, `:<plain port>`, `:<tls port>` | 200 / 404 / 404 / 404 / 200 |
| B | body and upgrade tails: content-length 1000000, chunked, expect, websocket, h2c, each followed by a pipelined `/api/vms` | deny with `connection: close`, never a 100, closed with **no dispatch**, under 4 s (no drain). Same cases as the accepted Unix suite |
| B | `POST` with `content-length: 0`, then a pipelined GET | 404 then 200 |
| B | **parity control:** the gateway path against a direct unix connection | the same status, headers apart from `date`, and body |

**Command (Framework, after review and approval):**

```bash
scripts/c3/r3-gateway-bandit.sh build <out>                                          # as dorje; long cold build, run in background with a 2 h limit
(cd native && cargo build -p mjolnir-blob-door --bin mjolnir-b3 && cargo build -p mjolnir-biscuit)
sudo env PATH="$PATH" MIX_HOME="$HOME/.mix" scripts/c3/r3-gateway-bandit.sh run <out>
```

## 5. Requirements still to check on the run host

| requirement | R2 | R3 | R1 |
|---|---|---|---|
| Linux, root through `sudo -H` (root SSH is off on the Framework) | ✓ | ✓ | — |
| `unshare`, `setpriv`, `ip`, `getent`, `timeout` (util-linux, iproute2, coreutils) | ✓ | ✓ | — |
| ids 61001 and 61002 unassigned (`getent` refuses otherwise; override through env) | ✓ | 61001 | — |
| Rust toolchain, plus network for the first `cargo` fetch (build step only, outside the netns) | — | ✓ | — |
| `openssl`, `certutil` (nss) | — | openssl | certutil |
| Chromium with WebTransport; Playwright 1.64.1 + firefox-1555, hashed | — | — | ✓ |
| C2 harness `a13cb714…` present or rebuilt from c2-gate2 | — | — | ✓ |
| display (Xvfb or a session) for fake media | — | — | ✓ |

## 6. Order and evidence

R2 comes first: no gateway build, cheapest. R3 next, with its build in the background. R1 last,
after the hold entry point is reviewed: Chromium before Firefox, normal trust attempted before any
labelled fallback.

Each run needs:
- a receipt README;
- the raw rc values;
- sanitized paths;
- tool versions and hashes;
- the exact artifact digest and gateway binary hash it consumed.

No closure follows from any one run. Existing limits stay: F2 custody, Darwin-measured tool pins,
no browser runtime acceptance yet, and all historical failures as recorded.

**Compile status here (macOS).**
- The two new test files compile with no warnings and run as `0 tests, 15 excluded`.
- `bash -n` passes on both runners.
- The probe's `whoami` and `stat` run under `python3 -I`.
- The accepted `call_ingress_test.exs` passes 43/43, unchanged.
- **None of the R2/R3 matrix rows has been executed.**
