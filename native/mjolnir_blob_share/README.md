# Mjolnir HTTP blob shares

Standalone AGPL host library for ADR 0023 and the draft blob-use profile.
The `qualification` feature opts in to the library API. The crate has no
listener, router, storage backend configuration, or HTTP issuance endpoint.

## Host contract

1. Provision a private SQLite share database with `ShareStore::provision` and
   an existing shared blob ledger. Use canonical paths in host-owned
   directories. All workers for the same authority must use the same
   authoritative ledger and share database. Startup and requests open
   existing files. Use a trusted Unix clock.
2. Call `issue` only from trusted issuer code. The `IssueAuthority` must check
   explicit delegation authority and approve the exact service, namespace,
   parent lineage, resource, interval, expiry, epoch and budget. The ledger
   has no resource policy. The issuer must apply the verified parent scope
   and decline any restriction that the share or the registered ancestor
   counters cannot preserve. Store the revocation ID for administrative
   revocation. Deliver the secret over a confidential channel for use in
   exactly one Authorization field. Keep it out of links, cookies and logs.
3. Use only the dedicated `mjolnir-blob-share` route. Supply an
   `HttpExchange` from verified confidential transport and trusted route
   configuration, with a liveness check for that specific request. Pass
   original headers and report any URL credential attempt. Neither this
   exchange nor the issuer decision can come from client assertions.
   Map denial to the ordinary missing response without touching origin,
   cache or index. Apply `Cache-Control: private, no-store, no-transform`
   and `Referrer-Policy: no-referrer`. Redact request targets, headers,
   identifiers and credentials from telemetry.
4. Use the exact immutable plan from `Session::begin` for metadata, origin
   and delivery. Before any disclosure confirm origin metadata against the
   plan, guard it with `check_live`, and call `release` for each body chunk
   before handing it to the transport. Renew at window boundaries and
   before the lease expires. Cancel pending reads and writes at the current
   deadline and close the origin on denial, disconnect or deadline. Call
   `finish` after handing off the exact planned response. Run synchronous
   database calls on an appropriate blocking worker.

Run `cargo test --locked --offline --features qualification` to exercise
the host API. A default build exposes no service. Every bearer is a secret,
including in fixtures. No request grants direct access to B2.

The share database stores a domain-separated BLAKE3 digest of each random
handle, alongside immutable scope and lineage. SQLite uses an indexed
digest lookup and the returned digest is compared with BLAKE3's constant-time
equality. SQLite lookup timing itself is not constant-time. Handle reuse
while live is intentional. Each delivery spends again against the share and
its ancestors. The ledger charges disconnects in full and counts unsettled
reservations after a crash. Registration commits before the handle mapping.
An interrupted issuance can leave an unusable ledger child without a mapping.

Raw GET and HEAD use Blob Door's selection rules. A mismatched If-Range can
select the full object, which requires full coverage. Proof GET and HEAD
require an exact length pin and an aligned authorized interval. HEAD has
zero body cost. Other HTTP preconditions and unsatisfiable ranges currently
deny. Host wiring, conditional response handling, retention pins and live
transport qualification are integration work.
