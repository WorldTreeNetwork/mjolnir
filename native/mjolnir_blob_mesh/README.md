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
authenticates the endpoint over that route. Relay transport, address lookup,
port mapping and optional network probes are disabled. The client exposes
no provider handler, ticket parser, push path or mechanism for consuming
route hints. The HTTP source uses a fixed origin, rejects redirects and can
bind requests to a specific release ID. All providers must agree on the
same release binding. A withdrawal stops retries. Iroh Get is only eligible
for public hash-only sessions because it cannot carry a release ID. HTTPS uses the origin's DNS name
and Web PKI validation. Deployment IP egress policy for HTTPS belongs
outside this client.

The caller must establish that an object can be fetched publicly before
selecting Access::Public. Access::HolderBound returns an error before
transport construction. Grant verification, challenges, credentials and
secret custody belong to a separate authorized adapter. API Proxy's loopback
restriction, holder checks, limits and signed qualification gate remain
independent. The 1 GiB object and 2 GiB cumulative limits here are defaults
for this client.

## Verification and qualification

From this crate, run:

```sh
cargo test --offline --locked
cargo clippy --offline --locked --all-targets -- -D warnings
cargo fmt --check
```

Seven tests passed on Apple silicon macOS. The mixed-source test downloaded
a group from the stock iroh-blobs memory-store provider, shut down that
provider, reopened the sink and requested only the final missing window
from two HTTP fixtures. The first HTTP proof was corrupt. The second completed
the file. The test checks the HTTP intervals, cumulative charge, released
reservations and final bytes. Other tests cover a wrong Iroh length prefix,
Iroh cancellation with a live request, HTTP cancellation with a stalled
response, an outstanding reservation, a retry blocked by the cumulative
ceiling, and fail-closed route and holder selection. All test sockets use
loopback.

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
`cargo test --locked --offline -- --include-ignored`. All nine tests passed.
This checks interface binding, not cross-host routing.

Network qualification still needs cross-host direct and denied-route
measurements, live HTTPS interoperability, operation
of the peer directory and egress controls, and memory, latency and throughput
measurements on production-sized objects. Relay support requires a reviewed
relay policy and a relayed acceptance run. Private authorization and the API
Proxy release gate require separate evidence. The crate is unwired and
enables no deployed listener or routing.

[ADR 0023]: ../../docs/decisions/0023-verified-blob-downloads.md
[verified download contract]: ../../openspec/changes/add-verified-blob-downloads/specs/blob-store/spec.md
