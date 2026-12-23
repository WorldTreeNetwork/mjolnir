# mjolnir-blob-ledger

AGPL-3.0-or-later host library. One SQLite file accounts blob-use bytes
across processes. It does not mint biscuits, store secrets, share handles,
or open a socket. The private read qualification router uses this ledger.

Design notes: `openspec/changes/add-blob-use-profile/design.md` D7–D10.
The door still owns verification. The ledger owns shared counters.

## Open

```rust
let mut ledger = mjolnir_blob_ledger::Ledger::open_existing(path)?;
```

`open` and `open_existing` use WAL, full synchronous writes, a one-second
busy timeout, and foreign keys. Use `open` for explicit provisioning.
`open_existing` requires a provisioned, non-symlink path and upgrades a
version 1 ledger to version 2 in a transaction. The migration preserves
grants, epochs, counters, reservations, and leases. Missing databases are
never created by this entry point. Uninitialized and unsupported versions
return `Error::UnsupportedSchema`.

Call `recover_ambiguous(now)` under exclusive startup fencing, before admitting any workers.
Recovery reads at most 64 outstanding IDs per page. Every row still in `reserved` is settled as `Completion::Ambiguous` and
the full byte count moves from outstanding to charged. A second call
changes nothing. There is no automatic refund.

## Keys

A counter is `(issuer, namespace, grant_id)`.

| Field | Shape |
|---|---|
| Issuer | 1..=128 bytes, no NUL. A label, not a public key. |
| Namespace | Same bounds. Matches `blob_ns`. |
| Grant id | 64 lowercase hex characters (32 bytes). Stable across attenuated encodings. |
| Reservation id | 1..=128 bytes, no NUL. Unique in this file. Caller-chosen. |
| Scope digest | 64 lowercase hex characters. |

Same-holder attenuation keeps the grant id, so it spends the same counter.
A regrant is a new grant id whose parent is that id. Issuer and namespace
must match the parent. A different issuer is `WrongIssuer`. A different
namespace is `WrongNamespace`. A missing parent is `ParentMissing`. A
self-parent is `Cycle`. The child ceiling and expiry cannot exceed the
parent. Registration inserts the grant and a zero counter in one
transaction.

Share-handle traffic uses the same parent grant id. The digest of the
handle stays in the door.

## Regrant host mapping

After verification, the host maps `ChildRegistration` to
`RegrantRegistration` and calls `Ledger::register_child`.

| Ledger field | Verified auth input |
|---|---|
| `child.key` | Child issuer, namespace, and grant ID |
| `child.parent` | Same issuer and namespace with `parent.grant_id` |
| `child.ceiling`, `epoch`, `expires_at`, `now` | Child budget, epoch, expiry, and caller clock |
| `signed_parent_grant_id` | Optional `parent.parent_grant_id` |
| `parent_ceiling`, `parent_expires_at` | Effective `parent.ceiling` and `parent.expires_at` |
| `holder_fingerprint`, `recipient_fingerprint` | Decode `parent.holder` and child `holder` from lowercase hex to 32 bytes |
| `session_id`, `nonce`, `parent_token_identity` | `parent.session_id`, `parent.nonce`, `parent.token_identity` |
| `scope_digest` | Child scope digest |

Use checked conversions for unsigned values and the ledger ID parsers.
Return `Some(())` only after a successful commit. Conversion failures and
ledger errors return `None`. The host supplies verified identities and scope.
Use `register_child` for regrants to commit the child, empty counter, and proof
metadata together. Each nonce is single-use for its parent grant key.
Issuance checks available budget without reserving bytes. Later descendant
reservations enforce the effective ceiling against the immediate parent's
total charged and outstanding bytes, including spends from other paths.

## Epoch, revocation, expiry

`set_epoch` stores the live generation for one issuer and namespace.
Register, reserve, and lease issue or renew require it. Each grant in the
chain must carry that same epoch. A mismatch is `EpochMismatch`.

`revoke` sets the stable grant id. Later reserve and lease calls walk
ancestors and return `Revoked` if any row is revoked. That covers every
attenuated encoding of the id and every descendant. Revocation does not
erase charged or outstanding bytes.

A grant with `expires_at <= now` is `Expired`. `now` is the caller's Unix
clock. The library does not read the system clock.

Settle still runs after revoke, epoch change, or expiry, so a crash cannot
drop a reserve that already happened.

## Reserve and settle

`reserve` takes `BEGIN IMMEDIATE` and adds `bytes` to outstanding on the
grant and every ancestor, or commits nothing. `bytes` must be positive.
The caller passes the real body size. HEAD and empty conditional responses
pass nothing (zero is rejected; skip the call). Proof requests pass the
exact encoded size, including each 64-byte parent pair. Retransmissions
are new reservation ids.

Two connections that each reserve 60 against a remaining 100 produce one
allow and one `CeilingExceeded`. The remainder is 40.

Every repeated reservation ID returns `ReservationConflict`. Use `reserve_attenuated` with the verified lower ceiling for restricted presentations. Epochs cannot decrease. A child ceiling must fit the unspent balance at issuance, including ancestor reservations.

`settle(id, completion, now)` charges the entire reserve exactly once:

| Completion | When the door uses it |
|---|---|
| `Delivered` | The response finished. |
| `Disconnected` | The client went away. |
| `Ambiguous` | The host cannot prove that zero bytes were delivered. |

A second settle with the same completion returns the row. A different
completion is `CompletionConflict` and the charged total stays. Nothing
in this crate moves bytes back to the ceiling.

## Leases

`issue_lease` and `renew_lease` do not change counters. `ttl_secs` is
1..=5 (`MAX_LEASE_SECS`). The stored deadline is `min(now + ttl, grant
expires_at)` and must be strictly after `now`. Renew must present the
same grant, scope digest, holder label, session, and audience. Anything
else is `LeaseIdentityMismatch` and the row is unchanged. Renew checks
epoch, revocation, and expiry again. An expired lease requires fresh authorization.

Labels are opaque strings. They are not keys.

## What the door does around a read

1. Verify the biscuit or share handle, including holder, scope, and audience.
2. `reserve` the exact byte count, or skip it when the body is empty.
3. Only then read the object or the proof index.
4. Bind one response plan to that reservation id and a lease of at most five seconds.
5. On a clean finish, `settle(..., Delivered)`. On disconnect, `Disconnected`.
   On an unknown outcome, `Ambiguous` or `recover_ambiguous` at next start.
6. A lease refresh calls `renew_lease` with the same identity fields.
   A new request is a new reservation and a new proof, not a refresh.

Proxy caps (1 GiB object, 2 GiB session, five minutes) are not applied
here. A small ceiling can reserve a small range of a large object.

## Build

This directory is its own Cargo workspace so the AGPL crate is not linked
into the MIT client workspace.

```
cargo test --locked --manifest-path native/mjolnir_blob_ledger/Cargo.toml
```

`native/Cargo.toml` does not list or exclude this path yet. A parent
`cargo build` in `native/` will refuse until that exclude line exists.
