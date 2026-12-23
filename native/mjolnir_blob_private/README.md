# mjolnir-blob-private

AGPL-3.0-or-later host library. It serves holder-bound private raw and proof
reads under the proposed `mjolnir/blob-use/v1` profile. It joins
`mjolnir_blob_auth`, `mjolnir_blob_ledger` and `mjolnir_blob_door`, and adds no
cryptography, listener, token minting or storage of its own.

**The profile is not adopted, so every request is denied.** An adopted verifier
needs the `qualification` feature of `mjolnir_blob_auth`. The default build denies access. The explicit
`qualification` feature includes an issuer adapter for local tests.
It does not configure a trusted issuer or enable a production listener.

Design: `openspec/changes/add-blob-use-profile/design.md` D4-D10.

## One read

| Step | What happens | Storage |
|---|---|---|
| 1 | Blob Door parses the route, root and proof query. | none |
| 2 | The verifier checks the credential against the interval that the door's own selection rules give for these headers. | none |
| 3 | The exact body cost is computed, including each 64-byte proof pair. | none |
| 4 | A response slot is taken: 32 in total, 4 per holder. | none |
| 5 | The ledger matches the signed parent and epoch to its register, checks every ancestor for revocation and expiry, and issues a lease of at most five seconds. | none |
| 6 | The door applies conditional headers. 304, 412, 416, HEAD and empty bodies stop here and cost nothing. | proof HEAD reads its index |
| 7 | That cost is reserved against the grant and every ancestor. | none |
| 8 | Storage opens, for this root and inside this interval only. | yes |
| 9 | Each chunk is released only under a live lease. | yes |
| 10 | The whole reservation is settled when the response is gone. | none |

A denial at any step before the first chunk is the door's ordinary `404`, byte
for byte. A holder with no free slot gets `503 busy`.

## While streaming

- The lease is renewed every second on a timer, whether or not the client is
  reading. Revocation or an epoch change stops the read at the next renewal and
  closes the storage stream even if the client has stopped polling.
- If the ledger is unavailable, renewal is retried until the current lease
  ends. That is at most five seconds.
- An attenuated expiry applies even when the ledger registered a later one.
- A body that nobody polls for 30 seconds is stopped.

## Settlement

The ledger has no refund, so any reservation is charged in full.

| Completion | Meaning here |
|---|---|
| `delivered` | The last chunk was handed to the HTTP layer. It does not prove receipt. |
| `disconnected` | The response was dropped first. |
| `ambiguous` | Authority ended, storage failed or the body had the wrong size. |

Settlement runs from `Drop` on a blocking thread. If it fails or the process
dies, the row stays outstanding, still counts against every ceiling, and
`Ledger::recover_ambiguous` charges it at the next start.

## What the host must do

- Insert a `SessionBinding` request extension derived from the authenticated
  channel. A request without one is refused. **No such binding exists in
  Mjolnir yet.** Tests inject one.
- Use GET /storage/auth/v1/challenge on that channel. It returns the
  canonical challenge and session id as two dCBOR byte strings. No object
  access occurs. The router limits issuance to eight per binding and 64 total
  per second, subject to the verifier's 64 outstanding challenge cap. Requests
  without a transport-provided binding and unadopted configurations are denied.
- Run `recover_ambiguous` under exclusive startup fencing, then pass
  `Ledger::open_existing`. That call refuses a path with a symlink in it.
- Pass a managed private `RangeSource`, never the legacy store.
- Set socket write deadlines on the listener.
- Implement `Manifests` to serve manifest grants, or pass `NoManifests`. The
  verifier checks each snapshot's digest.

## Known limits

- An origin failure after the reservation spends budget, because the ledger
  has no refund.
- Leases and settled reservations are never deleted from the ledger.
- Regrant is an issuer operation outside the read router. Share handles live in
  `mjolnir_blob_share`, and this crate refuses them.
- One SQLite connection serves all requests in the process.

## Test

```
cargo test --locked --manifest-path native/mjolnir_blob_private/Cargo.toml
```

This directory is its own workspace. Tests take about seven seconds because
the lease tests wait on real time.

## Regrant qualification

With `--features qualification`, `issuer::IssuerState` implements
`RegrantHost` against a schema 2 ledger. It takes an independently opened
connection to the same provisioned file, a trusted clock and an authenticated
manifest source. Run it on a blocking worker. It never stores issuer keys.
A second submission of the same nonce cannot return a child, including
after reopening the database. Test keys are throwaway values.
