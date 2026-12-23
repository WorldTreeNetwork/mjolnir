# mjolnir-blob-auth

AGPL-3.0-or-later host library. It verifies one holder-bound private read under
the proposed `mjolnir/blob-use/v1` profile. It opens no socket, mints nothing,
holds no private key and reads no object storage.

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

## Choices the design leaves open

Another implementation must make the same ones, so adoption has to settle them:

- The Datalog shapes above.
- The challenge audience is `mjolnir-blob-holder/<service_id>`.
- `scope_digest` covers the narrowed resource. An attenuated manifest is
  filtered, encoded again and then hashed.
- `may_delegate` is a CBOR boolean. A `request_op("read")` check makes it false.
- `blob_interval` facts must appear in ascending order.

## Not here

Regrant, share handles, leases, revocation, accounting and any HTTP route.

## Test

```
cargo test --locked --manifest-path native/mjolnir_blob_auth/Cargo.toml
```

This directory is its own workspace.
