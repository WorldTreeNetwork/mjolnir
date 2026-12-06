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
- **Scheme.** If the TCP peer is listed in `MJOLNIR_CALL_INGRESS_PEERS`, the single
  `X-Forwarded-Proto` header, exactly `https` or `http`; anything else (missing, duplicated,
  comma list, other case) refuses. Any other peer: the connection's own scheme (the Bandit
  listener is plain HTTP, so `http`).
- **Never read, from anyone:** `Forwarded`, `X-Forwarded-Host`, `X-Forwarded-Port`.

An invalid `MJOLNIR_CALL_INGRESS_PEERS` disables the call origin (fail closed). Every refusal is
the same 404 with one fixed deny policy (`CallOriginPlug.deny_headers/0`).

## Trusted-ingress arrangement (chosen): existing gateway, loopback peer

Inspected `native/mjolnir_gateway/src/main.rs` (`handle_connection`, `set_or_replace_header`):

- TLS terminates in the gateway; on the TLS listener SNI must equal the Host's bare name (421
  otherwise). The Host header, including any client-supplied `:port`, is passed through unchanged.
- The gateway **removes every client `X-Forwarded-Proto` and writes its own**: `https` on the TLS
  listener, `http` on :80. It does not strip `Forwarded` / `X-Forwarded-Host`, which is why the
  controller never reads them.
- A local route dials its backend from the host itself, so the controller sees peer `127.0.0.1`.
  The site fallback splice also passes through `handle_connection`, so its proto is gateway-written.

Controller configuration for a call origin behind this gateway:

```
MJOLNIR_CALL_ORIGIN=https://<call host>
MJOLNIR_CALL_INGRESS_PEERS=127.0.0.1
```

Consequences, all tested in `test/mjolnir/api/call_origin_plug_test.exs`:

- `https://<call host>/call` through the TLS listener: served (Host `<call host>` or `:443`).
- The same host over the gateway's :80 (`proto=http`), or `Host: <call host>:4443`: 404.
- A guest VM (peer `10.200.0.x`, the `host_api_ip` path) sending `X-Forwarded-Proto: https`: its
  scheme stays `http`; 404.
- Loopback is not trusted unless configured. (Loopback is also not the operator; see
  `config/runtime.exs`.)

**Residual trust, stated:** any process on the host that can open TCP to 127.0.0.1:4000 can claim
`https`. That obtains only the public call page over plain HTTP from the host itself; it grants no
API scope, because the call host halts every non-page path before Auth. A different topology
(gateway on another machine) must list that peer's address explicitly and protect the hop.

**Alternative (not implemented): direct TLS.** Bandit terminating TLS for the call origin, with
`MJOLNIR_CALL_INGRESS_PEERS` unset, makes `conn.scheme` the fact. It needs a certificate on the
controller and a separate listener; not chosen because the gateway already owns ACME and SNI.

## Not covered

- HTTP/2 to the controller (`:authority` instead of `Host`): refused, because there is no single
  `Host` header. The gateway speaks HTTP/1.1 to local backends.
- The gateway route itself (`[[route]]` for the call host to `127.0.0.1:4000`), DNS and the
  certificate: unconfigured, outside this unit.
