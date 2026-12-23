# Tasks

The contract is proposed. Local implementation and qualification can proceed.
Production needs an isolated bucket, release credentials and cutover evidence.

## Gate 0: review

- [x] Fresh security and architecture review recorded under `reviews/`
- [x] Record the offline Edgebox owner, delegated CI key and weekly 90-day renewal policy in `proposal.md`
- [ ] Qualify the isolated signing job before provisioning the CI key
- [ ] `add-verified-blob-downloads` accepted, and `mjolnir-weew.6` and `.7` landed
- [ ] Rebase the two `blob-store` MODIFIED blocks if the living text changed

## `mjolnir-weew.8`: isolation and upload proof

- [ ] Before any code, record guest door behaviour as a regression test: two guests, `.obao`, HEAD, re-PUT, status codes
- [x] Create a private managed bucket and service key. Verify separate version reads and record capabilities.
- [ ] Provision a separate operator reclaim key before any reclamation.
- [x] Managed binary, unit, user, environment, paths and startup refusals, including symlinks and a shared key ID
- [x] `InaccessiblePaths=` on the guest unit. Check as root inside its namespace
- [x] Verify cross-bucket read and list denials in both directions.
- [ ] Verify cross-bucket write denials in an isolated test environment.
- [x] Counting-store test: guest GET, HEAD, PUT and `.obao` for a managed root, cold and cached, cause no managed access
- [ ] Nonce, intent, whole-body hashing, SHA-256 and receipt. Cover every upload and receipt scenario
- [x] Index confirmed before a receipt. Inject index build and write failures
- [ ] Deny restricted releases by default. Pilot client encrypts before hashing
- [ ] Import the guest inventory. Restricted releases of those roots are refused
- [ ] Uninstall the managed service on a test host and rerun the guest regression

## `mjolnir-weew.9`: records, retention, resolver

- [ ] Record crate, MIT OR Apache-2.0, with `identikey-auth` =0.1.0 and `dcbor`. License check
- [x] Vectors for all five kinds, plus negatives for each rejection rule. Generate them once and confirm them with a second implementation
- [x] Authority, release, head and withdrawal commits with compare-and-advance under concurrency
- [ ] Kill the process at every step in design D10, with B2 up and down
- [ ] Projection rebuild and sequencer loss with complete, stale and conflicting B2 archives
- [x] Pin query tests: shared roots, last 3 targets, `retain_until`, withdrawal
- [ ] Reclaim command: dry run, grace, race with upload, recovery of a hidden version
- [x] Publication policy and presentation for the gateway. Existing gateway tests pass unchanged
- [ ] Slot identity, `Connection: close` and forged `X-Forwarded-For` through a real `mjolnir-gateway`
- [ ] CLI resolver and saved state. Test rollback, conflict, expiry, first contact, minimum sequence and a crash while saving
- [x] Resume across a head change and a withdrawal, with the process killed
- [ ] `SIGTERM` drain
- [ ] Runbook: provisioning, authority rotation, stolen key, withdrawal, rebuild, reclaim

## `mjolnir-weew.10`: Edgebox cutover

- [ ] Stage 0: record the live route, unit, pointer, token locations and firewall rules
- [ ] Save `image-http` responses for every URL and method as parity fixtures
- [ ] Check that the runner can hand the image to a separate publish job. Otherwise return to review
- [ ] Publish job, build-number check, verification through the public host, weekly renewal and expiry alert
- [ ] Kill CI after each step. Run two builds in reverse finishing order
- [ ] Publish the namespace fingerprint in the Edgebox repository
- [ ] Stage 1 and 2: dual publishing and the parity comparison
- [ ] Stage 3: route switch, with a download running across it. Then switch back and forward
- [ ] Evidence: browser download and resume, curl resume, `mj` restart across a head change, SHA-256
- [ ] Evidence: release rollback and forward, Mjolnir redeploy and rollback, rebuild from B2
- [ ] Stage 4: 14-day soak
- [ ] Stage 5: archive the unit and pointer, stop `image-http`, revoke the token on the host and in Forgejo, then confirm the old token fails

## Gates

- [ ] `cargo test`, clippy and fmt for each touched crate
- [ ] Guest door tests pass without edits
- [x] `openspec validate add-blob-publications --strict`
