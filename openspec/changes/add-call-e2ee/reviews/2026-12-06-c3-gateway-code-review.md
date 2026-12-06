# C3 P1 gateway-half fresh code review

> **VERDICT: send-back — three finite configuration findings**
> **Reviewed:** bafaf4aaafe15add9e6c20ae422c9d8854794109 against accepted P1 d29b586e57fa04a8e875b2b0303c34caf7f54fe2.
> **Reader:** user-appointed Codex review sub-agent; no delegation.
> **Tracking:** mjolnir-rurh.9.11 remains in progress; corrections filed as mjolnir-rurh.9.11.1.

The transport implementation meets the gateway-half separation in P1, but configuration acceptance is incomplete. Correct the following before gateway-unit acceptance. This review does not accept the whole ingress, controller socket custody, or deployment.

## Findings

### 1. P1 — malformed Unix drop-in can remove the protected route on reload

`native/mjolnir_gateway/src/config.rs:666–677` deserializes each drop-in into `FileConfig` and skips any error before Unix validation runs. A syntactically valid TOML Unix route with `require_tls = "true"` instead of boolean `true` therefore disappears. With a valid base domain and that single drop-in, production `load()` returns `Ok` with **zero routes**. On SIGHUP this successful result replaces the previous table, permitting the existing alias/fallthrough/sites disposition instead of retaining the TLS-only route. A missing required field in that drop-in has the same structural problem.

This violates P1's startup/reload error and no-silent-fallback requirement. Preserve ordinary TCP drop-in compatibility while ensuring recognizable Unix declarations with schema errors fail the load. Add a regression using the actual base-plus-drop-in loader and a previously good Unix route; assert that the invalid load cannot install a replacement table. This is distinct from the existing malformed-TCP-drop-in skip test.

### 2. P2 — Unix path validation accepts noncanonical and unusable paths

`config.rs:419–445` checks `Path::components()` for `CurDir`, but that iterator normalizes interior `.` segments. `unix:/tmp/./call.sock` is accepted despite the explicit no-dot contract and GATEWAY-UNIX.md claim. `/` and `/tmp/` followed by 200 ASCII `x` bytes are also accepted. The latter exceeds Unix socket address capacity on both intended Linux and local macOS; no encoded-byte path bound is checked at configuration load. Root-only paths cannot name a socket.

Validate the raw path representation before component normalization, require a socket filename, and enforce a documented platform-compatible pathname byte limit. Do not require the socket to exist during config parsing: missing runtime sockets must still take the fixed-502 path. Add dot, repeated/trailing separator policy, root-only, length-boundary, NUL, relative and parent-component cases. Current code does reject embedded controls/NUL, relative paths, empty paths and `..`; these are not reported as bypasses. Trimming the whole backend also means trailing whitespace/control bytes can disappear before validation, so canonical spelling should be deliberate.

### 3. P2 — conflict validation occurs after legacy skip paths

`config.rs:942–960` parses a TCP address before checking whether its key collides with a Unix route. A valid Unix route plus a same-key TCP declaration with `backend = "bad-address"` loads successfully. `config.rs:1007–1030` similarly skips an alias with an invalid node before checking a Unix conflict. A same-key alias with `node = "bad-node"` loads successfully. The Unix key is retained in both reproductions, so this is not a demonstrated dial bypass; it violates the accepted whole-load conflict rejection and the handoff's claim that **any** alias on that key is fatal.

Preflight all declared keys against the Unix-key set before TCP/alias skip logic. Cover both declaration orders, invalid TCP backend, invalid alias node, and the supported empty-subdomain Unix apex route. Retain historical skip/first semantics for keys with no Unix declaration.

## Verified transport and routing properties

- `ListenerProvenance::Plain` versus `Tls { sni }` is supplied by the accepting listener, independent of headers. Matching first SNI/Host is checked before any Unix dial; missing SNI selects 421 before dial. The legacy TCP SNI/proto behavior remains unchanged.
- A selected plaintext Unix route returns the fixed 404 body `not found`, no-store/CSP/COOP/CORP/Permissions-Policy/referrer/nosniff headers, `Connection: close`, and no Location. Its early return precedes Unix/TCP/Iroh dial or fallback. Buffered later spoofed proto headers cannot change this branch. Tests count Unix accepts; absence of TCP/Iroh backend dials is additionally established by control-flow inspection, not a three-transport dial counter.
- HTTP-01 handling still returns before routing, with no backend dial or redirect. Token characters are restricted before joining the existing challenge directory. No new request-derived filesystem path is used for Unix ingress: only operator configuration supplies the socket path.
- The Unix branch performs exactly one `UnixStream::connect` wrapped in the existing configured timeout (default 15 seconds), and returns without TCP/sites/Iroh retry or fallback. Missing/refused/permission errors and timeout map to fixed `502 Bad Gateway`, `Connection: close`, without path/OS detail in the response. Initial request headers remain bounded by five seconds and 8192 bytes.
- `run_proxy_local` is the existing raw bidirectional copy generalized over backend stream type. It adds no parser. Only the first X-Forwarded-Proto header block is rewritten; later Host/proto bytes remain raw. Raw Host including its port and the request target are preserved for terminal authority checks. The gateway intentionally does not validate the external authority port or every later request. Default-443 versus nondefault-port, duplicate Host, and absolute-target authority decisions remain mandatory terminal-plug obligations under P1 section 2.
- A normal invalid Unix declaration returns `Err` before any live table installation. `main.rs:2195–2221` continues on load error and atomically stores only a successful complete table; existing connections retain their snapshot. Finding 1 concerns an invalid input incorrectly returning success, not a partially mutated live table.
- Unset Unix routes remain off. Existing TCP parsing, duplicate keep-first, alias fallback and route precedence are retained apart from the explicitly new rejection of `require_tls = true` on TCP. Gateway code already requires Unix signal support; the unguarded UnixStream addition is consistent with Linux/macOS targets, not evidence of Windows portability. Linux socket permissions have not been independently exercised by this macOS review.

## Fresh local evidence and limits

Read root and OpenSpec AGENTS/project instructions, bd prime, the accepted P1 report, current gateway config/route/main and included ingress test source, and `spikes/c3-ingress/GATEWAY-UNIX.md`. Reviewed files were unchanged from bafaf4aa during this pass.

Using the existing `native/target`, offline and locked, each command bounded externally to 60 seconds:

```text
cargo test --offline --locked -p mjolnir-gateway --lib config::tests:: -- --test-threads=1
51 passed, 0 failed (0.04s test execution)

cargo test --offline --locked -p mjolnir-gateway --bin mjolnir-gateway gateway_ingress -- --test-threads=1
6 passed, 0 failed (0.45s test execution)
```

A disposable stdin Rust probe linked the existing cached gateway rlib without repository source changes or a new Cargo cache. It called public production config APIs and reported:

```text
dot: accepted=true
root: accepted=true
overlong: accepted=true
invalid tcp duplicate: accepted=true
invalid alias conflict: accepted=true
wrong-type unix dropin: Ok(0)
```

The six ingress tests include real local TLS, a first matching SNI/Host and pipelined changed Host/spoofed proto recorded on exactly one Unix accept; mismatch/missing SNI and plaintext record zero accepts. The recorder is **not Bandit** and gives no evidence of per-request terminal decisions. Timeout is tested using a pending future through the production timeout helper, not an induced kernel backlog timeout. The permission case uses a mode-000 directory and checks 502 without asserting the precise errno; it is not Linux permission/custody acceptance. The reload unit test models retaining a previous config rather than delivering SIGHUP to a process; production reload flow was inspected separately.

No controller/client edits, heavy build, Framework/build-host operation, deployment, new subagent, or integration closure occurred. `.9.11` remains open for actual TLS-to-Bandit sequential/pipelined decisions, exact-authority matrices, protected socket lifecycle and Linux custody evidence, in addition to these finite gateway fixes.
