# Tasks

## Gateway (`native/mjolnir_gateway/`, `systemd/mjolnir-gateway.service`, `systemd/gateway.toml.example`, `docs/decisions/0024-*`)
- [ ] G1 Wanted names and the `wildcard` key (D1)
- [ ] G2 Per-name store and the read-only combined certificate (D4)
- [ ] G3 Background issuer: zone check, attempt record, bounded sequence, TXT cleanup (D2, D3)
- [ ] G4 Resolver: selection order, usability checks, last good `[[cert]]`, TLS and QUIC (D5)
- [ ] G5 Startup order, early SIGHUP, unit setting, reload with a missing file (D6)
- [ ] G6 Full-hostname matching (D6)
- [ ] G7 `config check --json` with `--replace` and `digest`, `applied-config`, `config classify` (D7)
- [ ] G8 A test for every scenario; example config; ADR 0024

## Controller (`lib/`, `config/`, `test/`, `scripts/smoke-custom-domain.sh`)
- [ ] C1 `Mjolnir.Gateway.Config` and its three consumers (D8)
- [ ] C2 Validated, applied and serialized rendering, with retry
- [ ] C3 Host rules on set, deploy and render; publish before the old VM stops, on both runtime paths. The deploy stops the previous VM only after a confirmed publication that serves the new one; otherwise it leaves it and names it (revision 7). Test: an unrelated edit during confirmation, two quick reloads, a reload that stalls after reading, a rejected then repaired config with no VM event, overlapping deploys, adoption on both sides of the stop, two adoptions in a row while waiting, a domain edit on a second app that names the previous VM followed by moving that app, a hidden extra-domain reference to the previous VM (by app name and by VM id) that surfaces while waiting and is gone again from the registry before the stop decision, with the render that captured it applied and still pending, a domain set, changed or cleared during the build, a second host on the previous VM at another port and as an IPv4-mapped address, a deploy during the first boot render, a controller restart after an unconfirmed deploy; the serving VM stays up in all of them, except when an inherited domain was cleared before the registry write, where the existing domainless cutover applies
- [ ] C4 `Classify` delegates to `config classify`
- [ ] C6 Base-file lock and `remove_acme_pin/1`
- [ ] C5 Remove `:acme` mode and app-side `[[domain]]` creation; update messages and the smoke script

## Rollout
- [ ] R1 Gateway deployed, config unchanged, all public hosts verified
- [ ] R2 Controller deployed, `apps.toml` unchanged
- [ ] R3 Pin removed on production and verified
- [ ] R4 CLAUDE.md and runbooks describe the new procedure
