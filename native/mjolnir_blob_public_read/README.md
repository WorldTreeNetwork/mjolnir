# Mjolnir managed public reads

This standalone AGPL host library exposes an Axum router for the public
publication, raw blob, Bao proof and optional Edgebox alias routes. It takes
a `PublicationLookup` and a Blob Door `RangeSource`. The router has no write
routes, credentials or listener startup code.

## Host integration

- Use the managed storage source and implement the lookup against the managed
  catalog. Each lookup must enforce public visibility, membership, withdrawal
  and live pins in one snapshot. Check visibility before returning an error
  that would reveal the existence of a release. Return a signed release as the
  evidence for a root lookup, including root-only lookups. A catalog method
  that returns only a length cannot establish this contract. The router
  checks the selected release ID, signed membership and signed length before
  entering Blob Door. It validates the current authority and head using the
  publication verifier's default policy and the host wall clock.
- Mount on a dedicated HTTP/1 loopback listener behind the host gateway.
  Supply transport-owned `ConnectInfo<SocketAddr>` and use a socket write
  deadline such as Blob Door's `GatewayListener`. The gateway must replace
  every incoming `X-Forwarded-For` field with a single client IP on its first
  request. The router sends `Connection: close` on each HTTP/1 response.
  Never let untrusted local processes reach this loopback listener directly
  or pool multiple client requests onto one backend connection. A malformed
  forwarding header uses the peer address. Requests without transport peer
  information fail closed.
- Configure the Edgebox namespace, name and HTTPS origin with
  `EdgeboxAliases`. Its release format uses the roles `image`, `checksum` and
  `manifest` and a signed source commit for the JSON compatibility record.
  The checksum and manifest aliases retain their legacy attachment names.
  The JSON retains the ten legacy fields and adds a `publication` object.
- The shared limiter allows 32 responses total and 4 per IP. NAT clients share
  their IP's allowance. Busy requests get `503` and `Retry-After: 1`. Catalog
  calls have a two-second deadline. Byte responses use Blob Door's streaming
  limits with a 24-hour grant ceiling. The host must enforce the socket
  deadline even when downstream stops polling the response body.

Every new request checks the catalog, including HEAD, ranges and conditional
raw reads. Withdrawn or unpinned matching public releases return `410`.
An in-flight response may continue after withdrawal. Shared caches may retain
immutable release responses for up to 24 hours. Alias files revalidate and
serve directly. A bare Range resumes only on a permanent artifact URL.
Verified clients still need to run their own signed-record and proof checks.
The raw routes inherit Blob Door's single-range support and strong ETag
semantics. Restrict proxy caching and transformations to the emitted policy.

## Tests

```sh
cargo test --locked
EDGEBOX_REPO=/path/to/Edgebox cargo test --locked edgebox_parity_against_actual_image_http -- --ignored
```

The optional parity test reads the legacy `image-http` from Edgebox commit
`f070b7f` using Git, executes its public handler on loopback and compares it
against the real Rust router and generated data. It expects Python 3 and a
local checkout that contains the commit. JSON is compared by field value.
The extra `publication` object and its corresponding Content-Length change
are intentional. Generated test seeds are public fixture data.
