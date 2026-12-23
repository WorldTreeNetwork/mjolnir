# mjolnir-blob-resolver

Resolve a publication name once, pin the release, and refuse to splice a later
alias into that download.

The crate is a standalone workspace under MIT OR Apache-2.0. It links
`mjolnir-blob-publication` for verification and does not open a proof request
or write a CLI. The parent sets `Mjolnir-Release-Id` from the pinned release
id on every proof request.

```sh
cargo test --locked --manifest-path native/mjolnir_blob_resolver/Cargo.toml
```

## API

```rust
let resolver = Resolver::https(origin, timeout, verifier, namespace, directory)?;
let pinned = resolver.resolve(&ResolveQuery {
    name: &name,
    role: &role,
    minimum_head_seq: None,
}, now)?;
// parent: header Mjolnir-Release-Id = pinned.release_id
resolver.resume(&name, now)?;   // same pin, release fetched by id
resolver.confirm(&name, now)?;  // same check, immediately before publishing the file
```

`namespace` is the caller's trust anchor and must be the namespace inside
`verifier`. `origin` is `https://host` or `https://host:port` with no user,
path, query or fragment. `Resolver::loopback_fixture` allows `http://127.0.0.1`
or `http://[::1]` and nothing else.

`resolve` fetches `GET /publications/v1/{ns}/{name}/resolve`. The body is one
canonical dCBOR array of three byte strings: authority, head, release. The
publication verifier then applies its sequence, expiry and delegation rules.
Checkpoints and the pin are written before `resolve` returns.

`resume` and `confirm` fetch `GET /publications/v1/{ns}/{name}/releases/{id}`
for the pinned id only. A newer head is not consulted. `410` leaves the pin in
place. `abandon` deletes the pin and keeps the checkpoints, so an older head
is still a rollback.

## Limits

| Item | Limit |
|---|---|
| Resolve body | `MAX_RESOLVE_BODY` (three envelopes plus definite CBOR headers) |
| One envelope | `mjolnir_blob_publication::MAX_ENVELOPE_BYTES` (64 KiB + 256) |
| Release body | one envelope |
| Redirects | none (`301`, `302`, `303`, `307`, `308` fail) |
| Proxies, cookies, `Authorization` | not used |
| Content coding | `identity` only. `Content-Length` is required |
| Content type | `application/cbor` |
| Cleartext | literal loopback fixture only |

A body, or an envelope inside it, over the limit is rejected before signature
checks. A checkpoint file that fails to decode fails closed. It is not treated
as a first contact. Each resolver holds an exclusive filesystem lock on the state directory
for its lifetime. Use a private local directory. Do not share it with an
untrusted writer. Checkpoints prevent a server from rolling back saved
history. Deleting the local history removes that protection.
Resume checks both saved checkpoints and the pinned head-to-release link
before fetching the immutable release with cache revalidation.

## Not here

Byte transfer, proof windows, `Mjolnir-Release-Id` on the wire, and the managed
service. Those stay with the parent.
