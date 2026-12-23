# mjolnir-blob-mesh

Standalone MIT OR Apache-2.0 client for public bao-g16-v1 downloads. Uses
iroh-blobs 0.103.1 over Iroh 1.4.1, the verified HTTP proof source, the
shared transfer core and the durable sparse sink. See [ADR 0023] and the
[verified download contract].

## Downloads

Create a Session with a trusted Pin (stored-byte BLAKE3 root and length),
a trusted access classification, a fixed provider directory and explicit
limits. Open a SparseSink with the same pin and a maximum window size at
least as large as the session's. Call download with the desired half-open,
group-aligned interval and a cancellation token. A final short window can
end at the pinned length. An empty pin verifies locally against the empty root.
Use SparseSink::publish for whole-object verification and publication.

The session reads missing extents from the sink journal, splits them into
bounded windows and tries providers in directory order. Provider loss,
invalid proofs and rejected responses put the current window back in the
scheduler. The scheduler skips a failed provider for that window. The sink
commits a window only after the complete proof passes. Disk errors return
directly to the caller. Reuse the session across retries and sink reopens to
retain cumulative accounting. The session accepts one active window.
Journal scans and durable commits run synchronously.

Iroh makes one raw Get request per attempt and checks the eight-byte
little-endian prefix against the pin before decoding the bounded proof. The
reservation covers the request frame, prefix, worst-case proof and a trailing
byte probe. It charges the request frame once writing starts and the response
bytes consumed, including on cancellation or failure. HTTP reserves the
bounded proof body after the headers and charges body bytes through the
shared HTTP source. Both use the same ledger. Accounting covers application
bytes as described above. Transport retransmits, HTTP headers and protocol
read-ahead are outside that ledger.

Iroh cancellation interrupts dial or stream I/O. HTTP cancellation is
observed between verified groups or at the blocking request deadline. Await
the cancelled call to settle reservations. A durable commit already started
can finish. Only committed windows count on resume.

## Configuration and authority

The default policy accepts IPv4 loopback Iroh peers and literal-loopback HTTP
fixtures. General direct transport and HTTPS require Network::Direct.
Configure the client Iroh bind address separately from each peer's advertised
socket and expected endpoint identity. The client bind can use port zero.
The client publishes no service address. For Iroh, a connected UDP socket
enforces the exact configured remote IP and port for each attempt. Iroh
authenticates the endpoint over that route. Address lookup, port mapping and
optional network probes are disabled. Relay transport is off unless a provider
uses the [relay-only route](#relay-only-providers). The client exposes
no provider handler, ticket parser, push path or mechanism for consuming
route hints. The HTTP source uses a fixed origin, rejects redirects and can
bind requests to a specific release ID. All providers must agree on the
same release binding. A withdrawal stops retries. Iroh Get, direct or relayed,
is only eligible for public hash-only sessions because it cannot carry a
release ID. HTTPS uses the origin's DNS name
and Web PKI validation. Deployment IP egress policy for HTTPS belongs
outside this client.

The caller must establish that an object can be fetched publicly before
selecting Access::Public. Access::HolderBound returns an error before
transport construction. Grant verification, challenges, credentials and
secret custody belong to a separate authorized adapter. API Proxy's loopback
restriction, holder checks, limits and signed qualification gate remain
independent. The 1 GiB object and 2 GiB cumulative limits here are defaults
for this client.

## Relay-only providers

`Session::with_relays` takes a list of `ApprovedRelay` values, separate from the
provider directory. A `Location::IrohRelay` entry names a peer and a relay URL
that must match an approval. `Session::new` approves no relays. There is no
default relay.

- An approval is an HTTPS origin and one IP address. The client dials that
  address and validates the certificate for the URL's host with Web PKI roots.
  It does not query DNS for the relay. An address change needs a new approval.
- `Network::Loopback` accepts only loopback relay addresses. Other addresses
  need `Network::Direct`. Its `bind` applies to direct UDP, not to the relay's
  TCP connection, whose source address the operating system selects.
- Plain HTTP is accepted only for a literal loopback address, for fixtures.
- URLs with credentials, a path, a query or a fragment are rejected. Relay
  authentication tokens are not supported.
- A peer can appear once in the directory, so a relay route cannot have a direct
  route as its fallback. Provider fallback follows the directory as before.

Iroh 1.4.1 does not treat its relay map as an allowlist. An endpoint given
another relay URL dials it. Each attempt here therefore creates an endpoint with
a single relay URL, a resolver that knows only that host, no IP transport and no
address lookup. Without an IP transport the client has no socket for hole
punching and cannot use addresses the provider or relay reports. QUIC address
discovery, HTTPS probes, captive portal checks and proxies are off. The
WebSocket client does not follow redirects.

Do not build these endpoints with `mjolnir_protocol::relay::bind`, which
switches to the public n0 relays when its primary is lost, or with Lightning
Mesh's `build_endpoint`, which enables discovery and IP transports. A deployment
can approve the same WorldTree Edge relay those use, by URL and address.

The relay operator sees the provider's endpoint ID, a new client endpoint ID for
each attempt, the client's address, and traffic timing and volume. Iroh encrypts
the content end to end. An unreachable or refusing relay uses the full attempt
timeout before the next provider is tried.

## Verification and qualification

From this crate, run:

```sh
cargo test --offline --locked
cargo clippy --offline --locked --all-targets -- -D warnings
cargo fmt --check
```

Fifteen tests passed on Apple silicon macOS on 2026-12-23.
The mixed-source test downloaded a group from the stock iroh-blobs memory-store provider, shut down that
provider, reopened the sink and requested only the final missing window
from two HTTP fixtures. The first HTTP proof was corrupt. The second completed
the file. The test checks the HTTP intervals, cumulative charge, released
reservations and final bytes. Other tests cover a wrong Iroh length prefix,
Iroh cancellation with a live request, HTTP cancellation with a stalled
response, an outstanding reservation, a retry blocked by the cumulative
ceiling, and fail-closed route and holder selection. All test sockets use
loopback.

Relay tests run an iroh-relay 1.4.1 server on loopback. They cover a relayed
download with relay loss and HTTP fallback, cancellation, a relay that refuses
the client, a relay that answers with a redirect, a private-CA HTTPS relay with
the wrong trust roots or pinned address, and rejected approvals. In the
refusal and redirect tests the provider also listens on loopback UDP and is
never contacted there. For observed routes, a stock Iroh client given the same relay address opens a direct
path to the provider. This client stays on the relay.

The resolved host dependency tree contains no AGPL license and has no
dependency on API Proxy, BEAM or the Mjolnir service runtime. The cross-target
license tree could not be enumerated offline because the cache lacks
windows-link 0.101.0.

The opt-in `direct_private_interface_requires_opt_in` test passed on
2026-12-23 with Rust 1.95 on aarch64 Linux, on a Docker internal network.
The server and client used separate ports on the same private IPv4
interface. The loopback policy denied this peer. Explicit direct mode
verified the file. Run only on an isolated network with
`MESH_FIXTURE_IP` set to its assigned private address and
`cargo test --locked --offline -- --include-ignored`. All nine tests
that existed then passed. The relay tests have not run on Linux.
This checks interface binding, not cross-host routing.

Network qualification still needs cross-host direct and denied-route
measurements, live HTTPS interoperability, operation
of the peer directory and egress controls, and memory, latency and throughput
measurements on production-sized objects. Before a deployment approves a relay,
it needs a reviewed relay policy and a cross-host relayed acceptance run. Private authorization and the API
Proxy release gate require separate evidence. The crate is unwired and
enables no deployed listener or routing.

A download reuses a successful Iroh connection for consecutive windows to
one configured peer. Failure drops the connection before trying another
provider. Successful failover changes the preferred provider. On drop the
client closes QUIC and gives the endpoint up to two seconds to flush the
close frame. The direct-route test checks two windows on one connection
and a provider-observed close within three seconds. Delivery of a close
frame is best effort if the runtime or network goes away.

[ADR 0023]: ../../docs/decisions/0023-verified-blob-downloads.md
[verified download contract]: ../../openspec/changes/add-verified-blob-downloads/specs/blob-store/spec.md

## Direct and relay qualification, 2026-12-23

All 17 tests passed on aarch64 Linux with Rust 1.95 in a Docker internal
network, including the private-address opt-in case. All 16 default tests
passed on macOS. The relay tests use local fixtures and pinned addresses.
One direct connection served two consecutive windows and closed at the
provider within three seconds. The suite also exercised relay loss with
HTTP failover, denial, a redirect, TLS trust and prevention of direct path
upgrade. No live relay was contacted. The private interface belongs to
one container. Cross-host routing and production policy remain unqualified.
