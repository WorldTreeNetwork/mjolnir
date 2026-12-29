# add-one-certificate-store

> **PENDING**

Contract only. Node `mjolnir-08hs.2` of the campaign `mjolnir-08hs` (restructure-gateway-boundaries). The node asks for a human go-ahead before it is built; the grant recorded on `mjolnir-08hs` on 2026-12-29 lets the orchestrator flip this banner after an accepted review.

**Rigor:** architecture (public TLS, certificate ownership)
**Capabilities:** `gateway-certs`, `site-certs`, `gateway-serving-query`
**Depends on:** `add-gateway-serving-query` (node `mjolnir-08hs.1`, read at commit `c76cf5b8`). That change builds the query socket and lands first. It answers routes only, so this change adds one read operation, `certificates`, to the same socket.

## Why

Certificates for the gateway are issued by two programs and stored in two places. The gateway issues six worldtree names over DNS-01 inside its own process and keeps them in a per-name store. The controller issues every other name over HTTP-01 by starting a second copy of the gateway binary each night, copies the result under `/etc/mjolnir/certs`, and edits `[[cert]]` blocks into the operator's `gateway.toml` as text. That second path is 1,039 lines of Elixir with its own lock, and it carries three open bugs: one failing name stops every other renewal (`mjolnir-l2g1`), two hostnames can share a directory and a certificate is written as two files (`mjolnir-v8g6`), and an app owner can obtain a certificate for an operator name (`mjolnir-nq5x`). It is also why production cannot drop `[acme].domains`: nothing says which issuer owns a name, so without the pin the gateway would order 22 names over DNS-01, ten of them in zones its token cannot write (`mjolnir-xies`).

## What

1. The gateway's issuer is the only program that orders certificates for names the gateway serves, over DNS-01 and over HTTP-01, and the only writer of the per-name store.
2. Every wanted name has one declared issuer. The base configuration decides it for the operator's names: `[acme].domains`, a `[[cert]]` block (a manual certificate), or the new `certificates = "dns-01" | "http-01" | "none"` on `[[domain]]`. Names the controller asks for are HTTP-01 and never outrank a base declaration.
3. The store records which issuer produced each certificate. A requested name can never replace a certificate it did not produce.
4. The controller stops editing `gateway.toml`. It writes one file, `cert-requests.json`, reloads the gateway, and asks the running gateway, over the query socket, whether the certificate is served before it reports a domain as ready.
5. Renewal of HTTP-01 names moves into the gateway's issuance pass. The nightly timer and the controller's renewal code are removed.
6. A copy-only command, `mjolnir-gateway cert adopt`, moves the existing `[[cert]]` certificates into the store without a new order. The operator then removes the adopted blocks.

## Impact

- Capabilities: MODIFIED `gateway-certs` (names, per-name certificates, the serialized-edits requirement is replaced), MODIFIED `site-certs` (issuing is a request, renewal leaves the controller), ADDED one requirement to `gateway-serving-query`, the capability that `add-gateway-serving-query` creates; this change is folded after that one.
- ADRs: one new ADR, "one certificate store". The orchestrator assigns the number, because `add-gateway-serving-query` takes one at the same time. ADR 0024 stays as written; the new one changes its rule that a `[[cert]]` host does not remove a name.
- Code removed: `lib/mjolnir/gateway/certs.ex` (all of the TOML editing), `renew_due` and the one-shot issue in `lib/mjolnir/api/certs.ex`, `Mjolnir.Gateway.BaseFile.transact/1`, `systemd/mjolnir-cert-renew.{service,timer}`.
- Code kept: `mjolnir-gateway cert issue` and the HTTP-01 webroot, which the relay certificate (`scripts/relay-issue.sh`) and `--manual` still use.

## User journey & surfaces

No new UI because the outcome already reaches `mj cert issue`, `mj cert ls`, `mj domain` status (`cert_present`), `gateway.toml` with `systemctl reload mjolnir-gateway`, and `mjolnir-gateway config check`.

- **Working**: an app owner runs `mj cert issue shop.example.com`. The command returns `installed` with the expiry once the gateway serves the certificate, usually within half a minute. `gateway.toml` is byte for byte what it was.
- **Empty**: a name nobody asked for has no certificate of its own and is served by a covering wildcard or the default certificate, as today.
- **Failed**: the CA refuses the name, for example because its DNS does not point at this host. The command reports the failure, the name stays requested, and the gateway tries again after its recorded wait. A certificate that was already served stays served.
- **Pending**: the gateway has not finished within two minutes. The command returns `pending`; `mj cert ls` and the domain status show the certificate when it is served.
- **Off**: with `[acme].enabled = false`, or a gateway binary older than this change, the controller returns `503 certificate_requests_unsupported` and writes nothing. When the query socket gives no answer, a request is still added and the command returns `pending`.
- **Operator**: an apex in a zone the Cloudflare token cannot write gets `certificates = "http-01"` (or `"none"` beside a manual `[[cert]]`) and a reload. `config check --json` shows the issuer of every name before the reload.

## Out of scope

- Dropping `[acme].domains` on production. This change makes it possible; the step stays `mjolnir-xies`.
- Hostname entitlement and per-owner quotas (`mjolnir-nq5x`). Design D11 says what this change does so it does not get worse and where the check attaches.
- Uploading a manual certificate through the API (`mjolnir-gge.12.4`). The `ensure(mode: :origin_ca)` seam is removed with the editor; nothing in the product calls it. A manual certificate stays an operator `[[cert]]` block.
- The on-disk format of issuance state beyond one `owner` file per name (`mjolnir-08hs.3`).
- Whether issuance runs in its own process (`mjolnir-08hs.6`).
- Withdrawing a request automatically when an app domain or site alias goes away. A requested name renews until an operator withdraws it, as an installed `[[cert]]` does today.
- The relay certificate, which keeps its own script and directory.
- Deleting `/etc/mjolnir/certs` and `/var/lib/mjolnir-gateway/issued`. Rollout step R6 files a bead for it.
