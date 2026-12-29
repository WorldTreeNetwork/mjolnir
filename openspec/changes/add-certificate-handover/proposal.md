# add-certificate-handover

> **PENDING**

> **PROVISIONAL, not reviewed.** To be completed after `add-one-certificate-store` has issued and renewed proof names on production. Nothing here is ready to build. The text was moved out of revision 3 of `add-one-certificate-store` when that change was split on 2026-12-29, and its second review found it wanting in the ways `design.md` lists under "Owed from review round 2 of add-one-certificate-store". Those items are not solved here.

Node `mjolnir-08hs.8` of the campaign `mjolnir-08hs` (restructure-gateway-boundaries).

**Rigor:** architecture (public TLS, certificate ownership, a migration of live certificates)
**Capabilities:** `gateway-certs`, `site-certs`
**Depends on:** `add-one-certificate-store` (node `mjolnir-08hs.2`), built, folded, and proven on production: a proof name issued by the gateway's issuer and renewed by it, with the old renewal intact.
**Blocks:** `mjolnir-08hs.3` (single issuance state) and `mjolnir-08hs.6` (separate issuer process).

## Why

`add-one-certificate-store` builds the gateway's HTTP-01 issuer, the store's records, the requests file and the query operation, and runs them on production for a few names the operator chooses. It leaves every existing certificate where it is: 27 `[[cert]]` blocks in `gateway.toml`, installed by the controller's one-shot issue and renewed one a night by a timer. So after that change production still has two issuers, two stores, and the three bugs of the old one (`mjolnir-l2g1`, `mjolnir-v8g6`, `mjolnir-nq5x`), and the node's original acceptance is not met: nightly renewal does not yet write only the store, and the `[[cert]]` editing code is still in `lib/`.

This change is the move. It is its own change because moving live certificates has failure modes the issuer does not have: a window in which nobody renews, a rollback that has to restore renewal and not only bytes, and two programs and a base file that must be rolled back together.

## What

1. The new path is opened to every name. The allow-list of `add-one-certificate-store` ends, and `POST /api/certs/issue`, the certificate list and `cert_present` use the gateway for every name.
2. A copy-only command, `mjolnir-gateway cert adopt`, moves the existing `[[cert]]` certificates into the store without a new order, and can only create a name's directory, never replace one. Its plan names who renews every existing certificate after the move. The operator then removes the adopted blocks.
3. The handover keeps the old nightly renewal running until one handoff step, and freezes new certificate installs from that step until the rollback window is closed, so that restoring the saved files and the saved release restores renewal for every certificate.
4. The nightly timer, the one-shot issue in the controller, the `[[cert]]` editing in `lib/mjolnir/gateway/certs.ex` and `Mjolnir.Gateway.BaseFile.transact/1` are removed. The controller stops writing `gateway.toml`.

## Impact

- Capabilities: MODIFIED `gateway-certs` (the serialized-edits requirement is replaced; the allow-list requirement of `add-one-certificate-store` is withdrawn), MODIFIED `site-certs` (issuing is a request for every name, renewal leaves the controller).
- ADRs: an amendment to `docs/decisions/0026`, or a new one, decided when this draft is completed.
- Configuration: two controller settings, `MJOLNIR_CERT_INSTALLS` (`open` or `frozen`; unset means `open`) and `MJOLNIR_CERT_INSTALLS_FROZEN_UNTIL`. `MJOLNIR_CERT_STORE_NAMES` is removed. The operator sets `certificates` on the apexes whose names move.
- Commands: `mjolnir-gateway cert adopt plan | apply | verify`.
- API: `POST /api/certs/issue` can answer 202, 409 and the 503 refusals for every name, and `503 certificate_installs_frozen` during the window; `GET /api/certs` answers `503 gateway_unavailable` when the gateway gives no answer.
- Code removed: `lib/mjolnir/gateway/certs.ex` (all of the TOML editing), `renew_due` and the one-shot issue in `lib/mjolnir/api/certs.ex`, `Mjolnir.Gateway.BaseFile.transact/1`, `systemd/mjolnir-cert-renew.{service,timer}`, the allow-list.
- Code kept: `mjolnir-gateway cert issue` and the HTTP-01 webroot, which the relay certificate (`scripts/relay-issue.sh`) and `--manual` still use.

## User journey & surfaces

No new UI because the outcome already reaches `mj cert issue`, `mj cert ls`, `mj domain` status, `gateway.toml` with `systemctl reload mjolnir-gateway`, and `mjolnir-gateway config check`.

- **Working**: an app owner runs `mj cert issue shop.example.com` for any custom domain. The command returns `installed` once the gateway serves the certificate. `gateway.toml` is byte for byte what it was. No timer runs at night; the gateway renews every HTTP-01 name itself.
- **Frozen**: during the rollback window of the handover, a certificate for a name that has none yet is refused with `503 certificate_installs_frozen` and a message that says why and until when. Names that already have a certificate are served and renewed as usual.
- **Operator**: `cert adopt plan` shows, for every existing `[[cert]]` block, whether it can be moved and who renews it afterwards, and refuses to pass while any certificate the timer served would be left without a renewer.
- **Failed, pending, off, managed by the operator**: as in `add-one-certificate-store`, now for every name.

## Out of scope

- Dropping `[acme].domains` on production (`mjolnir-xies`), which becomes possible after this change.
- Hostname entitlement and per-owner quotas (`mjolnir-nq5x`). Opening admission to every name makes two of its points sharper, and `design.md` says which.
- Deleting `/etc/mjolnir/certs` and `/var/lib/mjolnir-gateway/issued`. A rollout step files a bead for it.
- The on-disk format of issuance state (`mjolnir-08hs.3`) and a separate issuer process (`mjolnir-08hs.6`).
