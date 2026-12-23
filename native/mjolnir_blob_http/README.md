# mjolnir-blob-http

Blocking HTTP source for one Mjolnir gateway proof window. The crate has its
own Cargo workspace and lockfile and is licensed MIT OR Apache-2.0.

## API

Construct an HttpSource with new(gateway_origin, timeout). Use an HTTPS origin
such as https://gateway.example, with no credentials, path prefix, query, or
fragment. The timeout applies to the entire request, including response reads.
Use loopback_fixture for HTTP on an explicit loopback IP literal.

Call fetch(&pin, interval, &budget, &mut sink) with a trusted transfer Pin and
a group-aligned, half-open Interval already clipped to the pinned length. The
final group may end at a non-aligned object length. Use [0, 0) for an empty
object. Each call makes a GET to the versioned proof endpoint. The source
requires the gateway's proof response metadata and streams the Bao body into
the transfer crate's decoder. The TLS client uses bundled Web PKI roots.
Redirects, environment proxies, cookies, URL credentials and content decoding
are disabled.

A GroupSink receives verified groups in order as they are decoded. Treat the
writes as provisional until fetch returns Ok. Discard or reverify provisional
writes after any error, including one returned after the last group. Apply
durability and record completed extents in the caller.

Use one WireBudget for all attempts and providers in the transfer. The source
reserves the declared and bounded proof body length before reading it. It
charges bytes returned by the HTTP body reader, including proof bytes, bytes
read before failure and a byte read by the trailing-data probe. Bytes still
held in the reservation count against the shared ceiling during decoding.
The source releases unused capacity when the call exits. HTTP headers,
transport read-ahead and data outside the Content-Length frame are outside
the body accounting. Each request closes its connection, so bytes outside
that frame are discarded.

## Integration limits

The caller supplies pinned identity, retries, scheduling, storage and durable
progress. The source sends anonymous requests and has no grant acquisition,
credential injection, cancellation or raw-range fallback. The deadline
covers network I/O and the completion check. It cannot interrupt a caller's
blocking sink implementation.

Mock integration tests use loopback sockets and generate Bao fixtures with
bao-tree. TLS and live gateway interoperability require separate qualification.

Run from this crate with:

    cargo test --offline --locked
    cargo clippy --offline --locked --all-targets -- -D warnings

## External verification

Use `fetch` for verified downloads. The replica fleet uses
`unverified_proof` because it already owns a decoder and a single wire
budget across local and HTTP sources. This lower-level method checks
response metadata and enforces HTTP framing. Its reader yields untrusted
proof bytes. A caller must reserve, meter, decode and validate through EOF
before committing any window.
