# Tasks

**Provisional draft, not reviewed.** Nothing here is ready to build. The tasks were moved out of revision 3 of `add-one-certificate-store` when that change was split, and keep the numbers they had there (G8, C4, C5, TG27 to TG33, TG44, TC16, TC17, TC23, TC25, TC30), so that the two reviews of that change can still be followed. Its rehearsal lines TR1 to TR6 are HR1 to HR6 here, because the store change has new TR lines of its own. Design decisions are cited as D1 to D6 of this change; "the store design" is the design of `add-one-certificate-store`.

## Before this draft can be reviewed

- [ ] P1 `add-one-certificate-store` is built and folded
- [ ] P2 A proof name has been issued by the gateway's issuer on production and renewed by it, with the old renewal intact (rollout steps A3 and A4 of that change)
- [ ] P3 The five owed items of the store change's second review are settled in `design.md`, each with its tests: O5 admission across H1 and the deadline from the frozen inventory; O6 proof of the effective configuration at H5 and on undo; O7 recovery progress per row; O8 resuming after an allowed undo; O9 rollback composed with the unit lifecycle of `add-gateway-serving-query`
- [ ] P4 The two follow-on items are settled: O10 adoption implementation, including the place of `apply` in the order of the store lock; O11 rehearsal mechanics for the old path
- [ ] P5 The spec deltas listed in `design.md` under "Owed to the spec deltas once add-one-certificate-store is folded" are written against the folded specs and stamped
- [ ] P6 The orchestrator has decided whether the entitlement check of `mjolnir-nq5x` lands before admission opens (D6)
- [ ] P7 Review of the completed contract accepted (advise, other family)

## Gateway (`native/mjolnir_gateway/`)

- [ ] G8 `cert adopt plan | apply | verify`: raw block inventory, renewal owner, staging and publication that cannot replace, read-back through the store's reader, sync of the ancestors (D1)
- [ ] G13 The provenance word `adopted` is written by `apply`

## Controller (`lib/`, `config/`, `test/`, `scripts/`, `systemd/`)

- [ ] C4 `MJOLNIR_CERT_INSTALLS` (`open`, `frozen`; unset means `open`; any other set value means `frozen` and is logged as an error) and `MJOLNIR_CERT_INSTALLS_FROZEN_UNTIL`, the refusal and its message, the hourly error once the time has passed; `CertRequests.status/0` and the line at start report the mode in force in the running process (D2)
- [ ] C5 Remove `lib/mjolnir/gateway/certs.ex`, `renew_due` and the one-shot issue, `BaseFile.transact/1`, `systemd/mjolnir-cert-renew.{service,timer}`; `scripts/deploy.sh` no longer installs the timer and disables it on the host (D6)
- [ ] C8 Admission for every name: the allow-list and `MJOLNIR_CERT_STORE_NAMES` are removed; `cert_present`, `cert_state` and `GET /api/certs` come from the gateway for every name, the list choosing by `selected`; with no answer the list is `503 gateway_unavailable` (D6)
- [ ] C9 `CertRequests.seed/0`, with the binding word `operator` and the caller word `seed` (D6)
- [ ] C10 `scripts/smoke-custom-domain.sh` asserts that the hash of `gateway.toml` is the same before and after an issue, and probes the origin with the server name apart from the public probe

## Tests that can fail

Gateway:

- [ ] TG27 `cert adopt plan`: the verdicts of D1 for a single-name certificate, one with several names, an expired one, a key that does not match, and a wildcard host that the loader skips (read from the raw block). A row the old renewal served with no declaration after removal has renewal owner `none` and `plan` exits non-zero; with a request it becomes `adopt`; with `--accept-unrenewed` the exit is zero and the row is printed. The earliest refusal instant and the abort instant are printed. `plan` writes nothing
- [ ] TG28 `apply` stores a directory whose key and full chain equal the source through the store's reader, with the authority of the row and the provenance `adopted`; the source files and the configuration keep their bytes and modification time; a second run changes nothing; every `keep` row is skipped
- [ ] TG29 Competing commits: the gateway creates the name's directory after `apply` inspected and before it publishes, and the row is refused with the gateway's files unchanged; two `apply` processes at once publish each row exactly once
- [ ] TG30 An injected sync failure on the staged files, on `names/` and on `acme/`: the row is `not durable`, the exit is non-zero, and a rerun with a working sync succeeds
- [ ] TG31 A directory holding the same leaf with no authority, and with another authority, is a conflict and nothing is written; a directory holding another certificate is refused and unchanged; an empty directory is refused
- [ ] TG32 `apply` killed at every step: `names/` never holds part of a directory or a bundle without its authority, the staging place is cleaned by the next run, and that run completes
- [ ] TG33 `verify --candidate` exits non-zero and names the host when a block is removed for a name that was not adopted, when ACME is disabled in the candidate, when the adopted name's authority would be held, when the selection for the host is not the stored exact entry, and when the chain in the store differs from the block's; it exits zero when every removed block passes
- [ ] TG44 Cutover and its undo: with adopted bundles, a reload without the blocks serves the same leaf and chain for every host as before, and a reload with the blocks restored does too

Controller:

- [ ] TC16 With the setting unset, and with `open`, a new name is admitted and written. With `frozen` a new name is 503 `certificate_installs_frozen` with the message and its stated end and nothing written, while a name already requested and a base-declared name are answered as when open. With `frozzen` the controller behaves as frozen and logs the value as an error at start. After the stated end the hourly error is logged
- [ ] TC17 Frozen: `withdraw/1` is refused; setting an app's domain still works
- [ ] TC23 `seed/0` adds a `[[cert]]` host that is an app domain or a live site alias, with binding, reference and caller `seed`; skips one that is neither or that the base configuration declares; skips and reports one whose alias index cannot be read. (Owed item 5: as written this skips every manual row, because each has its own block)
- [ ] TC25 No code path starts `mjolnir-gateway cert issue`, and `BaseFile.transact/1` no longer exists
- [ ] TC30 `CertRequests.status/0` reports the mode in force in the running process and the stated end: a controller started without the setting reports `open` although the environment file has since gained `frozen`, and reports `frozen` after a restart. The line at start names the mode
- [ ] TC43 Every name takes the request path; no allow-list is read; the certificate list is built from the gateway alone and is 503 `gateway_unavailable` with no answer; for a host with a block and a stored entry the listed one is the `selected` one

Rehearsal (D5), in a Mjolnir VM with the previous binaries of gateway and controller and short-lived certificates from the stand-in CA:

- [ ] HR1 R1 to H5 forward, with one row inside its renewal lead at H5: the issuer renews it, the probe accepts that successor and refuses an unrelated certificate; every other row serves the fingerprint of H2
- [ ] HR2 An install attempted between H1 and R6 is refused with `certificate_installs_frozen`. With the setting left out at H1, `status/0` answers `open` and the handoff stops before H2 with nothing seeded or copied
- [ ] HR3 Procedure RB with the gateway kept: the old timer renews a row through its next due date, the old list shows every inventory row, and the new gateway creates no order for a row
- [ ] HR4 Procedure RB with both programs: the previous gateway starts on the result, with authority and provenance files, the requests file, the lock file and the staging place present, serves every row, and the old timer renews a row through its next due date
- [ ] HR5 A paused handoff: H1 done and H5 not reached within the limit; the undo runs and the old timer renews a row that is due
- [ ] HR6 The uid, mode and readability of every file `apply` reads and writes, as the gateway's user, on a tree copied with production's ownership

## Rollout (D3; each step needs the human's go-ahead for production)

- [ ] R0 Save the rollback material, the timer units and their enabled state included; run `plan` from the staged new binary
- [ ] R0a Rehearsal: HR1 to HR6 pass, and the rehearsals the owed items add
- [ ] R1 Gateway deployed, configuration unchanged; `config check --json` gives the same `names` as before; every row serves at the origin
- [ ] R3 Gate: every row at least seven days from refusal; every row has a renewal owner; the new controller release is staged
- [ ] H1 `MJOLNIR_CERT_INSTALLS=frozen` and the end time set; timer stopped and disabled, nothing in flight; new controller active. `CertRequests.status/0` on the running controller answers `frozen`, or the handoff stops here
- [ ] H2 Baseline: base file saved; fingerprint and `not_after` of every row from the origin with the server name; the public result recorded apart
- [ ] H3 Requests seeded and reported in force by the gateway; `certificates` set on the apexes; `plan` has no row `none`
- [ ] H4 `apply`
- [ ] H5 `verify`, adopted blocks removed, `config check`, reload; every row serves its H2 fingerprint or a verified successor. Reached within two hours of H1, or the handoff is undone
- [ ] W The abort instant is the due date of R6 and the value of `MJOLNIR_CERT_INSTALLS_FROZEN_UNTIL`
- [ ] R6 Close: installs `open`, by the abort instant. The human's go-ahead
- [ ] R7 File the bead for deleting `/etc/mjolnir/certs/<slug>` of adopted rows and `issued/`
- [ ] R9 `docs/decisions/0026` amended or followed by a new ADR; `docs/runbooks/application-releases.md`, CLAUDE.md and the deploying guide describe the new procedure, the freeze setting and procedure RB

## Not owed here

- R8, dropping the pin: `mjolnir-xies`, after R6, after the previous gateway binary stops being a rollback target, and after the candidate name sets were compared, Mimir included.
- Entitlement, automatic withdrawal and an allocation per owner: `mjolnir-nq5x`, subject to P6.
- A durable first-certificate count and cursor, and the account key inside one commit point: `mjolnir-08hs.3`.
