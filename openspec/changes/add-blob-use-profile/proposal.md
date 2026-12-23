# add-blob-use-profile

> **PENDING**

Beads `mjolnir-weew.11` and `mjolnir-weew.12` only (epic `mjolnir-weew`).
Direction is [ADR 0023](../../../docs/decisions/0023-verified-blob-downloads.md)
§ Publications and authorization. Pins are in [`design.md`](design.md).

**Rigor:** architecture

This change specifies the policy behind the gateway's deny-by-default
`Policy` trait. It does not select that policy in API Proxy, and it does
not amend IdentiKey Protocol.

## Why

`mjolnir_blob_door::gateway` authorizes every read through `Policy`. The
only implementation is `DenyAll`. ADR 0023 says private reads use a shared
IdentiKey Biscuit blob-use profile: holder proof, attenuation, issuer-mediated
regrant, revocation, and a wire budget. That profile is not a protocol
document today.

`identikey-capability-v1` §6 calls application profiles non-normative and
"not this spec's job to freeze." §8 lists application profiles as out of
scope. §7's holder check applies only when a profile adds it. The crate
exposes `token_identity`, `decode_bearer`, `parse` (reject `holder` facts),
and `authorize` for a generic `right/2` fact. It has no blob facts.

API Proxy's living `blob-transfer` requirement "A hash is not a grant"
fails `AuthorizeRead`, `RenewRead`, and `BeginImport` until a blob-use
profile is adopted. In `crates/blob-transfer/src/auth.rs`, a non-test build
returns `Error::ProfileMissing` before any signature check. The test-only
verifier accepts a postcard token whose `profile` field is the string
`synthetic-blob-use-only`. Its signing prefix is the byte string
`identikey/blob-use/v1\0`. That prefix is adapter code. It is not a name in
`identikey-protocol`.

## What

- **`mjolnir-weew.11`.** A Mjolnir application profile, domain string
  `mjolnir/blob-use/v1`, evaluated in the door policy. Ed25519 Biscuit
  authority, holder **check** plus a verifier-injected fact, and a second
  signature over a closed dCBOR tuple. HTTP carries the biscuit only as
  `Authorization: Bearer biscuit:<standard-base64>`. Configured issuer
  public keys only. Release configuration cannot select the proxy's
  synthetic profile.
- **`mjolnir-weew.12`.** Attenuation cannot change the holder. A different
  key requires a new root token from the issuer, preserving every constraint
  against a shared remaining budget, or the regrant is refused. One ledger, epoch
  and lease revocation, a separate opaque share handle, and adversarial
  cases with fixed keys and a fixed clock.

## Impact

- Capabilities: `blob-store` gains requirements. No living requirement is
  edited. `biscuit-runtime` stays the redeem mint path and still exposes
  no HTTP.
- Modules, when implemented later: `native/mjolnir_blob_door` policy.
  No Elixir change. No edit to `identikey-protocol` or `api-proxy`.
- Gateway bind, loopback refusal, and `404` denial shape stay as
  `add-verified-blob-downloads` specifies them.
- API Proxy release behavior stays fail-closed. This change does not
  claim that proxy, Recrypt, or the protocol has adopted the profile.

## User journey & surfaces

An operator on the loopback gateway, with a biscuit minted by a configured
Ed25519 issuer and a fresh auth-challenge response from the holder key.

- **Working:** `GET` or `HEAD` of a raw object or a `bao-g16-v1` proof,
  with the bearer header and a single-use proof, returns only bytes inside
  the authorized half-open intervals, and the ledger charges them.
- **Empty:** a grant whose only interval is `0..0` on a zero-length object
  allows the empty body. Any other interval is denied.
- **Failed:** a bad signature, a replayed nonce, a stale epoch, or an
  exhausted budget is the same `404` as a missing object. The policy does
  not read the cache, the index, or B2.
- **Share:** an expiring opaque handle, audience `mjolnir-blob-share`, is
  possession of that handle. It is not a biscuit and is not accepted on
  the holder audience.
- **Off:** no configured issuer. The policy is `DenyAll`.

No new UI because the surface is the existing read-only gateway. Regrant
is an issuer function, not a gateway route. The gateway has no `POST`.

## Out of scope

- `mjolnir-weew.1` through `.10` and `.13` through `.16`
- Editing `identikey-protocol` or claiming that `identikey-capability-v1`
  now contains this profile
- Pointing API Proxy's release build at this profile, or accepting its
  postcard `synthetic-blob-use-only` token
- Third-party Biscuit blocks (capability §7.3: not v1)
- Publish, ingest, list, delete, or any write on the gateway
- A non-loopback bind, Iroh, or Recrypt decryption
- Protocol revocation sets or bloom filters
