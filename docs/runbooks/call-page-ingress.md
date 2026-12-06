> **Not ready for gateway-backed activation (review 7751cdb2).** The current
> gateway rewrites X-Forwarded-Proto only on the first HTTP request, then tunnels
> subsequent bytes. The trusted-ingress assumption below is not established for
> keep-alive or pipelined requests. Do not enable this arrangement until a
> request-complete transport boundary is implemented and reviewed. The dedicated
> call-host routing fence is independent and now denies mismatched origins before
> normal API/Auth dispatch. No production route has been enabled by this work.

# Call page ingress contract (add-call-e2ee C3, review R1)

**Status: contract and controller enforcement only.** No gateway route, DNS record, certificate or
host configuration has been created for a call origin. Nothing here is production-route
compatibility evidence until a deployed route is tested against it.

## What the controller compares

`Mjolnir.API.CallOriginPlug` serves the call page only when the request origin equals
`MJOLNIR_CALL_ORIGIN` exactly, as `{scheme, host, port}`:

| Configured origin | Resolved |
|---|---|
| `https://call.example.org` | `https`, `call.example.org`, **443** |
| `https://call.example.org:8443` | `https`, `call.example.org`, 8443 |
| `http://localhost` / `http://127.0.0.1:4123` | local testing only; default port 80 |

Anything else (`http` for a non-local host, a path, query, fragment, userinfo, uppercase scheme,
port outside 1..65535 or with a leading zero, a non-LDH host, a trailing dot, IPv6 literal) is no
origin at all: no call route on any host.

The request origin is built from connection facts:

- **Authority.** The single raw `Host` header, canonical, port in 1..65535 or omitted (omitted =
  the scheme default, never "any port"). It must equal the adapter's `conn.host`, so an
  absolute-form request target cannot disagree with it. A second `Host` header is refused.
- **Scheme.** The connection's own scheme only: direct TLS, or explicit local http testing.
  `X-Forwarded-Proto` is never a scheme fact. A request whose TCP peer is listed in
  `MJOLNIR_CALL_INGRESS_PEERS` has no usable scheme and is denied on the call host: trusted-proxy
  mode is **unsupported** until the proposal below is implemented and reviewed (review 7751cdb2
  R1b; test "proxy mode is unsupported").
- **Never read, from anyone:** `Forwarded`, `X-Forwarded-Host`, `X-Forwarded-Port`.

An invalid `MJOLNIR_CALL_INGRESS_PEERS` disables the call origin (fail closed). Every refusal is
the same 404 with one fixed deny policy (`CallOriginPlug.deny_headers/0`).

## What the gateway actually does (corrected)

The earlier version of this runbook said the gateway removes every client `X-Forwarded-Proto`. That
is true only of a connection's **first** request. Primary source, `native/mjolnir_gateway/src/main.rs`:

- `read_until_headers` (around line 564) reads until the first `\r\n\r\n` and returns that buffer,
  which may also hold body bytes and further pipelined requests.
- `set_or_replace_header` (around line 705) rewrites matching lines in that **first header block**
  only and copies the rest of the buffer unchanged.
- `handle_connection` (around line 1177) checks SNI against the first request's Host and stamps proto
  from the listener, once.
- `run_proxy_local` (around line 1111) writes that buffer, then `tokio::io::copy`s every later
  client byte raw to the backend.
- Bandit serves repeated and pipelined HTTP/1.1 requests on one connection (`handler.ex`, default
  `max_requests` 0), and the controller sets no cap.

So a second keep-alive or pipelined request on the same socket reaches the controller with
whatever `Host` and `X-Forwarded-Proto` the client wrote, from the loopback peer. On TLS, later
requests also skip the SNI/Host check. This is established from source, not from a live test.
**Header-based trust of the gateway hop is therefore withdrawn.**

## Proposal (for parent review): a connection-bound scheme, not a header

**P1 (recommended): a dedicated call ingress listener that only the gateway's TLS side dials.**

*Controller.*

- A second Bandit listener on a Unix socket, `MJOLNIR_CALL_TLS_INGRESS_SOCKET` (for example
  `/run/mjolnir/call-ingress.sock`, mode 0660, group of the gateway user `mjolnir`; the controller
  runs as root).
- Its plug is terminal and mounts nothing else. Every connection it accepts has the scheme `https`
  and the public port from `MJOLNIR_CALL_ORIGIN`, because of **which listener accepted it**, not
  because of any header.
- Per request it requires the single raw `Host` to equal the configured call host (port omitted or
  equal), then serves the page exactly as `CallOriginPlug` does, or returns the fixed deny.
- It never dispatches to `Mjolnir.API.Router`, Auth or any API.
- `X-Forwarded-*` and `Forwarded` are ignored.

*Gateway, transport only, no new HTTP parsing.*

- A local-route backend kind `unix:<path>`, dialed like `dial_local`.
- A route flag `require_tls = true`. A connection accepted on the plain listener for that host
  never dials the backend: the gateway writes a fixed refusal or a `308` to https itself.
- The TLS listener dials the socket and raw-copies exactly as today.

*Why it holds for keep-alive, pipelining and upgrades.*

- **Keep-alive and pipelining.** Every byte on that backend connection came from one TLS
  connection on the gateway's TLS listener, so `https` is true for every request on it.
- **Host.** `Host` is still client-written on later requests, but it is checked per request, and a
  non-call `Host` only ever gets the deny. Nothing on this listener reaches the API.
- **Upgrades.** Denied by the plug.

*Residual trust, stated.* Anyone who can open the socket can claim https. File permissions
restrict that to the gateway user, and what they obtain is the public call page. There is no new
shared secret and no forwarded-header trust.

*Required before activation.* These are regression tests, and none exist yet.

1. **Controller, a real Bandit on a temporary Unix socket, driven by a raw socket client:**
   - Keep-alive sequence:
     - `GET /call` with `Host` the call host: 200.
     - `GET /api/vms` with `Host` the call host: deny.
     - `GET /call` with `Host` the API host: deny.
     - `GET /call` with `X-Forwarded-Proto: http`: still served, because headers are ignored.
   - The same requests pipelined in ONE write: correct responses, in order.
   - An upgrade request: header-bearing 404.
   - The main :4000 router: call host plus loopback plus `X-Forwarded-Proto: https`: deny (today's
     test).
2. **Gateway:**
   - A `require_tls` route on the plain listener performs zero backend dials.
   - A TLS connection with a second, pipelined request carrying a spoofed proto and a changed Host
     delivers both on the one backend connection, where (1) decides them.
   - A `unix:` dial failure returns 502.
3. **Live control, after (1) and (2):** the real gateway and controller on a test host, with
   sequential and pipelined requests. No production route.

*Size.* Controller: one plug plus one supervised listener. Gateway: one backend variant, its dial,
and one route flag.

**Alternatives considered:**

- **Per-request header sanitization in the gateway.** This needs full HTTP/1.1 framing
  (Content-Length, chunked bodies, trailers, upgrades, pipelined buffers) in a general proxy.
  Rejected as a broad ad hoc patch.
- **Force one request per connection** (`Connection: close`, or stop copying after the first
  response). This needs response framing, and buffered pipelined bytes can still be consumed; it
  cannot be claimed without a live pipelined control. Rejected.
- **PROXY protocol v2** (connection-level TLS flag, `PP2_TYPE_SSL`). Also connection-bound and not
  forgeable by later requests, but ThousandIsland/Bandit has no native support, so it needs a
  custom transport. Viable but heavier than a separate socket.
- **Direct TLS on the controller.** Valid and supported today (`conn.scheme` is the fact). It needs
  a certificate on the controller and its own listener.

## P1 controller half (implemented, not activated)

Contract: review `2026-12-06-c3-p1-ingress-architecture-advise.md` (accept). Gateway half:
`openspec/changes/add-call-e2ee/spikes/c3-ingress/GATEWAY-UNIX.md`. Neither is deployed, and
the warning at the top of this file still applies until the gateway→Bandit integration evidence
lands.

| Env | Meaning |
|---|---|
| `MJOLNIR_CALL_TLS_INGRESS_SOCKET` | Unset or empty: no listener. Set: absolute normalized path in a dedicated directory, e.g. `/run/mjolnir-call/ingress.sock` (≤ 100 bytes) |
| `MJOLNIR_CALL_TLS_INGRESS_OWNER` | Numeric uid that owns the directory and socket (the controller's, `0` in production) |
| `MJOLNIR_CALL_TLS_INGRESS_GROUP` | Numeric gid of the gateway user (`getent group mjolnir`) |
| `MJOLNIR_CALL_ORIGIN` | Must be canonical `https://`. Its host and port (default 443) are the external authority |

If the socket is set and any of these is invalid, startup fails. No TCP fallback.

- **Supervision.** `Mjolnir.CallIngress` runs `Prepare → Bandit → Seal` under `one_for_all`.
  Bandit runs HTTP/1.1 only (HTTP/2 and WebSocket off), with a 15 s read timeout and a 5 s
  shutdown. Its only plug is `Mjolnir.CallIngress.Plug`: no API, Auth, operator or AIE.
- **Custody.**
  - Every ancestor must be a real directory owned by root or the owner, and not group- or
    world-writable unless sticky.
  - The directory is locked to `0700` before the bind. After the bind the socket is set to
    `owner:group 0660`, then the directory to `owner:group 0750`. The gateway can traverse and
    connect, but cannot write.
  - A live listener, a foreign socket, a symlink, a file or a directory at the path fails the
    start. A stale socket of the owner's is reclaimed only if its inode is unchanged.
  - Shutdown unlinks only the inode the listener sealed.
  - Recovery after a refusal: inspect the path, and remove it yourself only if nothing listens.
- **Per request.**
  - Exactly one canonical `Host`. It must name the configured host, with its port (omitted =
    443) equal to the configured port.
  - The adapter's host and port must agree with it, so an absolute-form target cannot override
    either.
  - `Forwarded` and `X-Forwarded-*` are never read.
  - A request with a nonzero `Content-Length`, any `Transfer-Encoding`, `Expect`, an upgrade or
    `CONNECT` gets the fixed 404 with `connection: close`. The body is not drained and the
    pipelined tail is not dispatched.
  - Everything else is served by `CallOriginPlug.serve/1`, or gets the fixed deny.
- **Residual.**
  - An absolute-form target that repeats the `Host` authority with an explicit `:80` cannot be
    told apart, through the Plug API, from an origin-form request. The `Host` header still
    decides the external authority, and only the same public shell is reachable.
  - Bandit parser errors (duplicate `Host`, port 0 or out of range) are Bandit's bounded `400`
    and close, not the plug's deny headers.

Evidence: `test/mjolnir/call_ingress_test.exs`. It runs a real Bandit on a temporary Unix socket
with a raw client: keep-alive, pipelined and split requests, HEAD, assets, the authority matrix,
bodies, upgrades and custody. Mutant receipts are under
`clients/call-crypto/logs/c3-repair/ingress-controller/`.

## Not covered

- HTTP/2 to the controller (`:authority` instead of `Host`): refused, because there is no single
  `Host` header. The gateway speaks HTTP/1.1 to local backends.
- Any gateway route, DNS or certificate for a call host: none exists. Nothing here authorizes one.
