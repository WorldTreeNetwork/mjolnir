# Proposed next runtime packet: C3 worker/worklet browser execution and Linux ingress custody

Status: **proposal only.** Nothing in it has been run, and no Framework, browser, Linux or deploy job
was started. It is written against artifact refresh at accepted source 16983248; see
`clients/call-crypto/logs/c3-repair/f4-refresh/README.md`. Each run needs parent approval.

Existing trust limits stay in force and are not waived by this packet:
- F2 custody: the caller supplies the expected provenance digest separately; the builder and the release workspace are trusted.
- Darwin-measured tool pins.
- The disposable-relay BYPASS label from C2/C3.
- No browser runtime acceptance exists yet.

## R1. Worker and worklet execution under the served policy (normal page trust)

**Goal.** Show that the three normalized loaders actually start in real browsers from the served,
versioned origin under the shipped headers. "Normal page trust" means:
- no page-origin certificate or CSP bypass;
- no extension;
- no `--disable-web-security`;
- no edited page bytes.

Only the disposable relay's self-signed WebTransport key keeps its labelled BYPASS
(`--ignore-certificate-errors-spki-list=<key>` and `--webtransport-developer-mode`), as in C2/C3.

**Fixtures (exact).**
- **Page.** The refreshed artifact `call-page-<build>.tar`, staged with `artifact.py stage …
  --expect-provenance-sha256 <digest>`. The digest is handed over separately from the artifact, as
  in the refresh receipts. Then check-page `--require` on the host that serves it. No rebuild there.
- **Server.** `page/serve-built.mjs <staged>/call --port 18131 --relays <relay origin>`. This file is
  parent-owned F5 and is used as is.
- **Relay.** The existing `HARNESS` binary: moq-relay 4a6f522 plus the mjolnir_relay decider, as
  used by `browser/c3-accept.sh`. Media is synthetic (Chromium fake devices).
- **Driver.** A new `browser/c3-loaders.mjs`, a sibling of `c3-accept.mjs` and reviewed before it
  runs. It records the following per browser:
  1. `page.on("worker")`: exactly one dedicated worker, whose URL equals
     `<origin>/call/assets/<build>/capture-worker.js`.
  2. Network log: exactly three hosted requests, each 200 from the page origin with the policy
     headers of `security-headers.json`. Comparison is byte-for-byte against the staged copy.
     Response bytes equal the staged hosted files (sha256).
  3. `securitypolicyviolation` listener plus console: zero violations during publish and watch.
  4. DOM evidence that capture started (`data-frames` advancing on the publisher) and that
     render-worklet audio is attached on the watcher. A recording `AudioWorkletNode` count via
     `page.evaluate` is not allowed, because the page exposes no diagnostics; only the DOM
     contract is used.
  5. **Negatives, served by a test-only `serve-built` copy.** These need a reviewed fixture and
     must not edit the product server:
     - a hosted file 404: the page fails closed with its error code, and no other URL is tried;
     - the wrong `Content-Type`: the worker/worklet refuses to load;
     - a CSP missing the worker source: a violation is recorded and nothing else is loaded.
- **Browsers.**
  - System Chromium (`CHROMIUM_BIN`, version recorded).
  - Playwright 1.64.1 Firefox build firefox-1555 (157.0), in a disposable
    `PLAYWRIGHT_BROWSERS_PATH`, for the publisher side, as in the `drive.mjs` C2 runs.
  - WebKit is out of scope (no AudioWorklet parity claim).

**Requirements to verify before the run** (on the Framework, Arch; not checked here):

| item | needed | known now |
|---|---|---|
| node | v26.3.0 for finalize/stage tools | pinned binary hash is darwin-aarch64 only; a linux-x64 hash must be measured and recorded, not assumed |
| Chromium | system `/usr/bin/chromium` with WebTransport | path used by earlier C2/C3 runs; version unknown until recorded |
| Playwright | 1.64.1 in a `PW` dir, firefox-1555 | used earlier from `/tmp/mjolnir-hang-pw`; that `/tmp` dir is not durable and must be re-created from the pinned lock, then hashed |
| HARNESS | moq-relay 4a6f522 + decider | must be rebuilt there or its earlier hash re-verified |
| artifact | refresh tarball + digest | from this Mac's refresh; transferred separately from the digest |
| display | Xvfb or a real session for fake media | to check |

**Out of scope for R1:** physical devices; network path; native helper; C4/I1 credential delivery;
any production origin.

## R2. Linux distinct-identity custody of the call ingress listener

**Goal.** Exercise `Mjolnir.CallIngress.Custody` (prepare → bind → seal → release) with real
distinct Linux identities. The macOS runs cannot do this. Identities:
- the controller runs as **root**;
- the socket group is a gateway user, e.g. a disposable `mjcallgw` standing in for `mjolnir`;
- a third, unrelated user is the "other" principal.

**Fixtures.** Disposable users and groups are created and removed by the run script, with a
cleanup trap. The directory is under a fresh `mktemp -d` below `/run` or `/tmp` (both recorded).
`mix test test/mjolnir/call_ingress_test.exs` and a new `@tag :linux_custody` file, reviewed first,
asserting:
1. After seal: the directory is `root:mjcallgw 0750` and the socket `root:mjcallgw 0660`, each
   lstat-verified. The gateway user can `connect()` and gets the page for the call `Host`.
2. The third user gets `EACCES` on traverse/connect. The gateway user cannot create, unlink or
   rename inside the directory.
3. Before seal, a `connect()` from the gateway user fails (directory still 0700). Bind/seal
   failure injection leaves a 0700 directory and a stopped listener.
4. Stale socket with an unchanged inode: replaced. Live listener, foreign-owned socket, symlink,
   file or directory at the path: start fails closed and nothing is unlinked.
5. Ancestor checks: a group-writable non-sticky ancestor, or a symlinked ancestor, refuses start.
6. Release unlinks only the sealed inode. A replaced endpoint survives.

**Requirements.**
- Linux with root (sudo), Elixir 1.20.4 / OTP 27.3.4.19 via mise. The Framework has these per
  CLAUDE.md; root SSH is off there, so `sudo -H`.
- `useradd`/`groupadd` permitted on a disposable host.
- No `/opt/mjolnir` change; no service restart.

**Not covered by R2:** the gateway.

## R3. Real gateway TLS → Bandit (blocked, not proposed to run)

The runbook's P1 requires two things in the gateway:
- a `unix:<path>` local backend;
- a `require_tls` route flag.

`native/mjolnir_gateway/src` contains neither: no `UnixStream` dial and no `require_tls`. The
connection-bound HTTPS premise (keep-alive and pipelined requests on one TLS connection, plain
listener refused) cannot be exercised until a reviewed gateway change lands. That change is
gateway Rust, outside this lane's permissions. Name the missing piece; do not substitute a proxy
or a synthetic socket for it.

## Order and evidence

R2 first: Linux only, no browser, cheapest. Then R1, Chromium before Firefox. Each run needs:
- a receipt README;
- raw rc values;
- sanitized paths;
- tool versions and hashes;
- the exact artifact digest consumed.

No closure follows from either run alone.
