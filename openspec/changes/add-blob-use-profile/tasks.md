# Tasks

Track implementation against the two Beads below. Checked items have local qualification evidence only. The profile remains unadopted.

## `mjolnir-weew.11`: profile and proof

- [x] Door policy verifies a Biscuit against configured Ed25519 issuers using `identikey_capability::parse` and a verifier-owned allow rule for `blob_profile("mjolnir/blob-use/v1")`.
- [x] `token_identity` uses domain `mjolnir/blob-use/v1` over the exact decoded bearer bytes.
- [x] Holder check is a check, never a token fact. The injected fingerprint is auth-challenge v1 §5 via `holder_fingerprint`.
- [x] Auth-challenge `Response` and the D5 profile-tuple signature both verify, same Ed25519 key, same 32-byte nonce. Nonce is single-use, 30 seconds, no object lookup.
- [x] HTTP accepts only `Authorization: Bearer biscuit:<standard-base64>` on audience `mjolnir-blob-holder`. Query, cookie, and a second header are denial.
- [x] Release configuration has no `synthetic-blob-use-only` issuer and does not treat `identikey/blob-use/v1\0` as this domain.
- [x] `mjolnir_biscuit` gains no HTTP server and no second mint path.
- [ ] Deterministic tests for every profile scenario that is a credential, audience, or proof failure, with fixed keys, fixed nonce, and a fixed clock. Each denial performs zero reads on a counting `RangeSource`.

## `mjolnir-weew.12`: attenuation, regrant, revocation, budget

- [x] Attenuation is evaluated intact. A different holder key is denial.
- [x] Issuer regrant mints a new root token only when the old token authorizes `regrant`, copies every constraint, caps `blob_budget` at the shared unspent parent remainder, and records the stable parent grant id in `blob_parent`. Otherwise it mints nothing.
- [x] One ledger reserves and charges disclosed raw and proof bytes, including retries and descendants. A race of two reserves that do not both fit allows exactly one.
- [x] Epoch mismatch, revoked stable grant id (and its children), and an unreadable epoch or revocation set are denial. Leases last at most five seconds. Apply the five-minute adapter deadline only in API Proxy.
- [x] Share audience accepts only a 32-byte opaque handle, stored as a domain-separated Blake3, revocable, and rejected on the holder audience.
- [ ] Deterministic tests for every remaining scenario, plus renewal that preserves the counter, a disconnected reserve that is not refunded, and a child charge that fails when the parent remainder is short.
