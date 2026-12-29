# add-gateway-apex-certs

> **ACTIVE BUILD, FOLDED 2026-12-29** into living spec [`gateway-certs`](../../../specs/gateway-certs/spec.md); archived here.
>
> Fold reconciliation. The text below is the original proposal. Live on production since 2026-12-29: gateway `899b72c6`, controller `87eec25f`. One statement did not come true: `[acme].domains` was not removed from production (What, item 3; design rollout step 3). Removing it there yields 22 names, not six, so the pin stays and the question is `mjolnir-xies`. The vendored `native/vendor/instant-acme` landed after the design and is not described in it.

Activated by the campaign grant on `mjolnir-9514` ("get your plan reviewed, then orchestrate completing those changes", Duke, 2026-12-28). The gateway tasks (G) are active now. The controller tasks (C) start when the D8 cutover rule is accepted in `reviews/2026-12-28-advise-5.md`.

**Rigor:** architecture (public TLS)
**Capability:** gateway-certs (new)

## Why

Every ACME name shares one certificate, so one bad name blocks issuance for all of them. On reload that keeps the old certificate. At startup the gateway exits even when the cached certificate is still valid (`load_or_issue(..).await?` in `main.rs`), so a bad name can pass a reload and take every site down at the next restart. A wildcard is a side effect of `fallthrough`, production pins its names by hand in `[acme].domains`, and the controller keeps a second apex list that has drifted before (startupcentral.build, 2026-08-07).

## What

1. The gateway serves whatever certificates it has at startup and issues in the background.
2. One ACME certificate per name, chosen by SNI.
3. `wildcard = true|false` on `[[domain]]`. `[acme].domains` becomes optional and is removed from production.
4. The controller takes apexes and validation from the gateway itself (`mjolnir-gateway config check`).

## Impact

- Capabilities: ADDED `gateway-certs`. `site-certs` is unchanged.
- ADRs: 0024 (one ACME certificate per name)

## User journey & surfaces

No new UI because the outcome already reaches `gateway.toml` + `systemctl reload mjolnir-gateway`, `mj domain set` and `mj deploy`.

- **Working**: an operator adds a `[[domain]]` with `wildcard = true` in a zone the token covers and reloads. The wildcard certificate serves without restarting either service.
- **Empty**: a name whose zone the token cannot see gets no ACME certificate. `[[cert]]` still serves it. The log names it once.
- **Failed**: issuance for one name fails. Its old certificate, while usable, keeps serving, and other names are unaffected.
- **Off**: `[acme].enabled = false` behaves as it does today.

## Out of scope

- Widening the Cloudflare token (Duke, in Cloudflare).
- `mj domain add` and wildcards in `POST /api/certs/issue`.
- Removing redundant `[[cert]]` entries under `*.vm.worldtree.network`.
- The duplicate `ExecReload` drop-in (`mjolnir-1mlg`). Single-flight issuance here removes its harm.
