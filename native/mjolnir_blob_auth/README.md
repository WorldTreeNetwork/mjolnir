# mjolnir-blob-auth

AGPL-3.0-or-later host library. It verifies one holder-bound private read under
the proposed `mjolnir/blob-use/v1` profile. It opens no socket, holds no
private key and reads no object storage. A release build contains no code that
mints. The `qualification` feature adds the issuer side of a regrant.

**The profile is not adopted.** `Config::default()` denies every request with
`Denial::Unadopted`, before it parses a token or calls the host. The only
adopted value comes from `Adoption::qualification()`, which exists under the
`qualification` feature. Do not enable that feature in a release build.

Design: `openspec/changes/add-blob-use-profile/design.md` D1-D8.

## Order of checks

1. The response answers a challenge this verifier issued to this transport
   session. An Ed25519 key signed it. Responses carrying a post-quantum signature are refused in full before
   verification until identikey-auth permits a patched fips204 (at least
   0.5.1, RUSTSEC-2026-0682). Never strip a signature to accept the response.
   The challenge is now spent, whatever happens next.
2. An issuer configured for the route's namespace signed the token. Every fact
   and check is one this verifier knows.
3. Holder, operation, expiry and live epoch match.
4. The host's actual selection lies inside one effective interval. Nothing is
   rounded. A `bao-g16-v1` selection must already be group-aligned.
5. The same key signed the D5 tuple, which the verifier builds itself.
6. The verifier injects the holder and request facts, and Biscuit evaluates
   every block.

## What the host does

- Pass every raw value of `Authorization` and `Mjolnir-Blob-Proof` to
  `Presentation::parse`. Answer every `Denial` as a missing object.
- Derive `SessionBinding` from the authenticated channel. No such binding
  exists in Mjolnir yet, so tests inject one.
- Implement `Host` without reading storage. `select` receives the signed object
  length. Return the interval that the response will really cover, including a
  full-body fallback, and deliver exactly that.
- Rate-limit challenge issue. The verifier caps outstanding challenges at 64.
- Take a `VerifiedRead` to `mjolnir_blob_ledger` before any origin read. This
  crate does not check revocation, ancestry or spend.

| `VerifiedRead` | Ledger |
|---|---|
| `issuer`, `namespace`, `grant_id` | `GrantKey` |
| `budget` | `effective_ceiling` of `reserve_attenuated` |
| `parent_grant_id` | must equal the registered parent |
| `scope_digest` (hex), `holder`, `session_id` | `LeaseRequest` identity |
| `expires_at` | also caps the lease |

The ledger's lease deadline uses the expiry it registered. When attenuation
shortened the expiry, the host must stop at `VerifiedRead::expires_at`.

## Accepted attenuation

Each check has one query, no scope and exactly this shape. Anything else in an
appended block is refused.

```
check if holder($fp), $fp == "<64 lowercase hex>"
check if request_op("read")
check if request_target($t), {"<base58 root>"}.contains($t)
check if request_interval($s, $e), $s >= START, $e <= END
check if request_time($t), $t < UNIX_SECONDS
check if request_budget($b), $b <= BYTES
```

`request_op("regrant")` is recognized and denies a read. `request_budget` is
the ceiling the verifier will enforce, not the amount already spent.

`request_op("regrant")` also denies a regrant: the child could read, which that
token cannot.

## Regrant, for qualification

`Verifier::qualify_regrant` lets the current holder hand a narrower grant to
another key (design D7). It exists only under the `qualification` feature, and
it still needs an adopted `Config`. The caller lends the issuer key per call.

1. The holder answers a fresh challenge. The issuer that signed the parent must
   be the lent key.
2. The parent has `blob_delegate("1")`, no operation check, a live epoch and
   the presenting holder. The recipient is a different key.
3. An appended holder check refuses the handoff. It would exclude either the
   parent or the recipient.
4. The child is one interval of one object, inside the narrowed parent. A
   budget or expiry above the parent's effective one is refused, not clipped.
5. The holder signed the D5 tuple below.
6. The child is signed, read back through the ordinary read path and compared
   with the signed scope.
7. `RegrantHost::register_child` records it. Only then is the token returned.

```
["mjolnir/blob-use/v1", "proof", parent_token_identity, nonce,
 "mjolnir-blob-holder", service_id, session_id, child_scope_digest,
 "regrant", "ISSUER", "grant", root, length, start, end,
 child_budget, child_expiry, epoch, recipient_fingerprint]
```

The child has a new random grant id, `blob_parent`, a holder check for the
recipient and no delegation. Every other parent check travels unchanged in a
second block, so a target check also shows the recipient the other roots it
lists.

### What blocks a production issuer

- **Adoption.** `identikey-protocol` and API Proxy have not adopted the profile.
- **The ledger.** The qualification-only bridge in
  [mjolnir_blob_private](../mjolnir_blob_private/README.md) uses a schema 2
  ledger for durable lineage, nonce replay and shared parent ceilings.
  Production needs a trusted issuer process and exclusive recovery fencing.
- **The session.** `SessionBinding` still has no real transport behind it.
- **The issuer key.** Where it lives, and who may call the issuer, is undecided.

## Choices the design leaves open

Another implementation must make the same ones, so adoption has to settle them:

- The Datalog shapes above.
- The challenge audience is `mjolnir-blob-holder/<service_id>`.
- `scope_digest` covers the narrowed resource. An attenuated manifest is
  filtered, encoded again and then hashed.
- `may_delegate` is a CBOR boolean. A `request_op("read")` check makes it false.
- `blob_interval` facts must appear in ascending order.
- A regrant signs the child's scope digest, budget and expiry. The parent is
  bound through its token identity.
- "Idempotent" issuance means at most one child per parent and nonce. A lost
  child token is not sent again. The holder repeats the request with a new
  challenge, and the lost child stays registered until it expires or is revoked.

## Not here

A production issuer, share handles, leases, revocation, accounting and any HTTP
route.

## Test

```
cargo test --locked --manifest-path native/mjolnir_blob_auth/Cargo.toml
cargo test --locked --manifest-path native/mjolnir_blob_auth/Cargo.toml --features qualification
```

This directory is its own workspace.
