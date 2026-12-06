# C3 gateway configuration recheck

> **Verdict: SEND BACK — two remaining fail-closed gaps.**
> Gateway 41f27f46 against review 5498c673. User-appointed review sub-agent; no delegation.
> Tracking: mjolnir-rurh.9.11.1 stays open; mjolnir-rurh.9.11 stays in progress.

## P1: parsed single route table silently disappears from drop-ins

config.rs:755–757 requires route to be an array before inspecting intent. A syntactically valid single [route] table with apex = "example.org", subdomain = "call", backend = "unix:/tmp/call.sock", require_tls = true fails schema deserialization but its explicit Unix/TLS intent is missed. With a valid base domain (fallthrough = "iroh") and this sole gateway.d/test.toml, production load() returns Ok with zero routes. The same declaration in the base fails parsing. A reload could therefore replace the protected table with fallback disposition. Recognize explicit intent on the malformed single-table shape and reject it; no comment scan or blanket rejection of ordinary malformed TCP is needed.

## P1: whitespace before backend prefix bypasses Unix validation

config.rs:423–425 and 779–783 inspect only the first five bytes. backend = " unix:/tmp/call.sock" with require_tls omitted or false returns Ok with zero routes in both the base parser and production base-plus-drop-in loader. It enters the invalid-TCP skip at :1038 instead of reporting noncanonical Unix configuration. With true the non-Unix TLS guard rejects, but missing/false flags must also fail for recognizable Unix intent. Recognize whitespace-prefixed intent conservatively, then reject the raw spelling; do not trim it into a valid pathname. Cover base/drop-in and omitted/false/wrong-typed TLS plus whitespace/control prefix variants.

Both are invalid input returning success, not partial mutation of a live table. No live fallback request or SIGHUP was exercised.

## Accepted finite repairs

The original six negative probes now reject: interior dot, root-only, overlong path, malformed TCP same-key declaration, bad-node same-key alias, and string-valued require_tls in a Unix drop-in. Both conflict orders reject. Missing required fields and numeric backend with explicit TLS intent fail the drop-in load.

For recognized Unix prefixes, raw validation precedes PathBuf construction: lowercase prefix is mandatory; empty/relative paths, leading/trailing pathname whitespace, ASCII controls/NUL, dot/dotdot, repeated/trailing separators and root-only reject. No existence check was added. Fresh ASCII and UTF-8 probes at exactly 100 bytes load; 101 reject. This cap matches controller Config @max_path 100. Controller component characters and dedicated-directory constraints are stricter: cap alignment is not identical pathname acceptance.

The two-pass Unix-key set precedes TCP parsing; alias collisions precede node and empty-subdomain skips. Bad TCP/bad node and either declaration order are covered; the test also covers an empty-subdomain Unix apex alias conflict. Ordinary unrelated TCP skip/first behavior and comment-only Unix text remain compatible. These checks operate on successfully deserialized declarations.

Production load builds separate config values. Err propagates before installation; main.rs:2195–2207 retains the previous snapshot. Successful complete routing-table storage is unchanged. Model reload tests prove return-value retention only, not live signal delivery.

main.rs, route.rs and transport tests have no diff from 5498c673. Prior accepted transport properties remain, supported by six rerun tests: listener-derived TLS provenance, fixed plaintext404 without dial/redirect, ACME early handling, SNI before one Unix dial, fixed502/no fallback, and raw subsequent pipelined bytes. Recorder is not Bandit; timeout uses a pending future; permission case is not Linux custody proof.

## Fresh evidence and limits

Existing native/target, offline/locked, each command externally bounded to 60 seconds:

    cargo test --offline --locked -p mjolnir-gateway --lib config::tests:: -- --test-threads=1
    55 passed, 0 failed; 0.05 seconds test execution
    cargo test --offline --locked -p mjolnir-gateway --bin mjolnir-gateway gateway_ingress -- --test-threads=1
    6 passed, 0 failed; 0.43 seconds test execution

Disposable Rust probe linked the cached gateway rlib and called public config APIs. Exact source/output: sibling 2026-12-06-c3-gateway-41f27f46-evidence.txt. Existing tests pass but miss the two inputs above.

Whole .9.11 awaits controller custody and actual TLS-to-Bandit sequential/pipelined Linux integration; separately tracked absolute-form authority remains independent. No repository source edits, Framework/build-host/browser/deploy operations, subagents, activation or closure. Concurrent Opus server/client changes preserved.
