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

`backend` is exactly the lowercase prefix `unix:` plus one absolute path. No `.` or `..` component, no control characters. `require_tls` must be `true`. Omitted or `false` fails the whole load. The same failure covers an unknown apex, a bad label, a duplicate `(apex, subdomain)`, a TCP declaration on the same key, `require_tls = true` on a TCP backend, and any `[[alias]]` for that key. There is no Iroh fallback on a unix route.

TCP routes are unchanged: omitted `require_tls`, bad addresses, orphans, and duplicates still skip or keep the first TCP declaration. A failed load returns `Err`, and SIGHUP already keeps the previous table (`main.rs` reload `Err` branch).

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
