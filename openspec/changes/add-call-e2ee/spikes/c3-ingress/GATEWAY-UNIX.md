# Gateway unix ingress (C3 P1, gateway half)

Contract: `openspec/changes/add-call-e2ee/reviews/2026-12-06-c3-p1-ingress-architecture-advise.md` (accept, d29b586e). Parent merges this note. The shared runbook is unchanged.

## Config the controller side should assume

```toml
[[route]]
apex = "example.org"
subdomain = "call"          # empty subdomain is the bare apex host
backend = "unix:/run/mjolnir/call-ingress.sock"
require_tls = true
```

`backend` is exactly the lowercase prefix `unix:` plus one absolute path, with no leading or trailing whitespace. The path is the raw spelling: no `.` or `..` segment, no repeated or trailing `/`, and not `/` alone. It must name a socket file. The pathname is at most 100 bytes, excluding the NUL. That is the shared cap with the controller listener: inside macOS `sun_path` (104 including NUL) and Linux (108 including NUL). 100 bytes loads; 101 does not. The count is UTF-8 bytes, not characters. `require_tls` must be boolean `true`. Omitted, `false`, or a string fails the whole load. The same failure covers an unknown apex, a bad label, a duplicate `(apex, subdomain)`, any other route on that key (including an unparsable TCP address, either order), `require_tls = true` on a TCP backend, and any `[[alias]]` on that key (including a bad node or an empty subdomain, either order). There is no Iroh fallback on a unix route. The socket does not have to exist at load; a missing socket is still the fixed 502 at dial time.

A drop-in that is not TOML, or whose schema error is an ordinary TCP route, is still skipped. A drop-in route that is structurally a `unix:` backend or that sets `require_tls`, and then fails schema checks (`require_tls = "true"`, missing fields), fails the whole `load()`. That includes a base file plus `gateway.d`. The check walks the parsed TOML tables, not comments. TCP routes without a unix key are unchanged: omitted `require_tls`, bad addresses, orphans, and duplicates still skip or keep the first TCP declaration. `load()` returns `Err` for these unix failures, so a caller that installs only `Ok` cannot swap in an empty table. The unit test checks that return value. It does not deliver SIGHUP to a process. The production reload branch still continues on `Err` (`main.rs`).

Default remains off: no unix route is implied.

## What the gateway does

- Plain listener, this route: fixed `404`, `connection: close`, the call deny header set, body `not found`, no `Location`. Zero unix, TCP, or Iroh dials, including when the buffer holds a second request.
- Existing ACME HTTP-01 still answers before routing. It does not dial this backend and it does not emit `Location`.
- TLS listener: first SNI must be present and equal the first request's host (port stripped) before the one `UnixStream` connect. Missing or mismatched SNI is `421` and does not dial. Connect uses `connect_timeout_secs` (default 15). Missing socket, refusal, permission, and timeout are one fixed `502` whose body is `Bad Gateway`, then close. The path and the OS error are logs only. No retry and no fallback.
- After that one connect, bytes are the existing raw copy. The first header block can still be rewritten. Later requests are not. Authority on those requests is the terminal controller, not this hop.

## Fixture the controller test needs

- Listen on the configured absolute unix path before the gateway dials.
- Speak HTTP/1.1. The gateway does not frame requests.
- One accepted connection carries the whole TLS connection, including a second pipelined request with a different `Host` and `X-Forwarded-Proto`.
- Tests here record those bytes. They do not run Bandit. A raw echo is not evidence that the terminal plug decided the later request.

## Evidence from this crate

`cargo test -p mjolnir-gateway --lib unix_` and the `gateway_ingress` binary tests. Isolated temp certs and temp sockets only. Not a production host, DNS name, or certificate install.

## Still open

The controller unix listener, socket custody, and the raw Bandit sequential/pipelined integration are Opus's half. This gateway is not activated and not deployed.

Parent follow-up to review 14668f1f: intent detection also examines a malformed
single `[route]` table, not just a `[[route]]` array. A route table containing
Unix backend or require_tls intent cannot silently disappear on schema failure.
Leading whitespace is recognized as Unix intent, then rejected as noncanonical;
it cannot fall through to legacy TCP skipping with omitted/false TLS. The actual
base-plus-drop-in loader regression covers both table forms and TLS states.
Focused checks: 56 config tests and 6 ingress tests pass locally; no SIGHUP or
Linux/integrated Bandit acceptance is claimed by these checks.
