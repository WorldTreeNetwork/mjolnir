# WorldTree Edge and the public Iroh relay

The public gateway is `edge.worldtree.network`. It serves the Iroh relay on
TCP 443 and Iroh QUIC address discovery on UDP 7842. The published relay hostname
`iroh-relay.worldtree.network` reaches the same services and uses the same
admission and traffic limits.

## Public client contract

| Service | Endpoint |
|---|---|
| Rendezvous and encrypted packet forwarding | `https://edge.worldtree.network` or `https://iroh-relay.worldtree.network`, TCP 443 |
| QUIC address discovery (QAD) | Either hostname, UDP **7842**, with a publicly trusted certificate for the selected name |
| Admission | Any Ed25519 endpoint key that completes the native iroh challenge. No enrollment, shared token or allowlist. |

Treat the hostname, discovery port and admission rule as public API. Announce
changes to client maintainers before changing any of the three. The service
has an IPv4 A record. On 2026-12-02 Mjolnir had neither a global IPv6
address nor an IPv6 default route. IPv6-only clients need a working translation
path until Mjolnir can serve and verify both protocols over IPv6.

For a native indexer client on iroh 1.5.x, use the WorldTree-only map below.
The URL-only constructor enables QAD on its default port (7842). A peer can
dial an endpoint ID with this relay URL supplied as its address hint.

```rust
use iroh::{Endpoint, RelayMode, RelayUrl, endpoint::presets};

let relay: RelayUrl = "https://edge.worldtree.network".parse()?;
let endpoint = Endpoint::builder(presets::Minimal)
    .clear_address_lookup()
    .relay_mode(RelayMode::custom([relay]))
    .bind()
    .await?;
```

Keep IP transports and the default HTTPS relay probes enabled. A native
peer can discover its public mapping, exchange reachability information
and attempt a direct path. NAT and firewall behavior determines whether
that attempt succeeds. End-to-end payloads remain encrypted. Browser
clients can use the WebSocket path from arbitrary web origins. The
gateway forwards the upgrade and relay subprotocol. An unrelated Origin
was tested through public TLS and received the signed-challenge frame.

Iroh 1.0.0 and 1.5.0 each discovered a public IPv4 mapping and transferred six 1 MiB messages through each hostname. Migration to a direct path between independent NATs is tracked in `mjolnir-kp7m`. A successful HTTPS ping checks only the TCP path.

## Traffic and connection limits

| Limit | Production setting |
|---|---|
| Bytes entering the relay from one WebSocket client | 524,288 B/s (512 KiB/s) sustained, 2,097,152 B (2 MiB) burst |
| New gateway-to-relay TCP connections | 200/s across the relay, burst of 1,000 |
| Soft and hard open-file limit | 65,536 each for the gateway and relay |

The byte limiter delays reads on each sender's connection. QUIC streams
reassemble the original application message across datagrams. The limit
applies to every application, including Mjolnir when its traffic is relayed.
Concurrent senders each have their own allowance. The indexer should use
its HTTP seed when appropriate. In the 2026-12-02 production check an iroh
1.5.0 client transferred six sequential 1 MiB payloads over relay-only
streams in 8.94 s including the initial burst, and the receiver checked
every byte. Both 1.0.0 and 1.5.0 passed the same test before cutover.

The upstream 1.5.0 server parses `accept_conn_limit` and
`accept_conn_burst` but does not enforce them. The dedicated nftables
chain limits new TCP SYNs to the loopback backend, including relay probes.
It rejects excess attempts before upgrade and leaves established connections
alone. The gateway's other virtual hosts and UDP discovery are outside this
rule. Configure byte limits in `/etc/mjolnir/iroh-relay.toml` and restart
the relay to apply. Configure the accept rate in
`/etc/mjolnir/iroh-relay-accept.nft` and run
`systemctl reload iroh-relay-accept` to replace its rules and reset its counter.

**Idle-connection capacity.** A relayed WebSocket holds two gateway file
descriptors, one relay descriptor, and one loopback source port for the shared
backend at `127.0.0.1:3340`. The production ephemeral range is
32768–60999 inclusive with no reserved ports. This puts a ceiling of
**28,232 simultaneous backend TCP tuples** on this single-address route.
The gateway FD bound alone is under 32,768 pairs. Both budgets accommodate
20,000 idle sessions (40,000 gateway FDs, 20,000 relay FDs, 20,000 ports).
Other gateway traffic, occupied ports, TIME_WAIT, and memory pressure can
lower usable capacity. These are verified configuration bounds. A 20,000-session
production soak has not been run.

## Metrics and health

On the host, both Prometheus endpoints bind exclusively to loopback. Operators
with SSH access can read them from a workstation:

```sh
ssh mjolnir 'curl -fsS http://127.0.0.1:9091/metrics'  # WebSocket relay
ssh mjolnir 'curl -fsS http://127.0.0.1:9092/metrics'  # QAD
ssh mjolnir 'nft list chain inet iroh_relay backend'
for host in edge.worldtree.network iroh-relay.worldtree.network; do
  curl -fsS "https://$host/ping" -o /dev/null -w "$host %{http_code}\n"
done
```

| Question | What to read |
|---|---|
| How many authenticated sessions are connected? | Current authenticated client sessions = `relayserver_accepts_total - relayserver_disconnects_total` on 9091. |
| How much traffic used the relay? | Rate of change of `relayserver_bytes_sent_total` for forwarded payload bytes, or `relayserver_bytes_recv_total` for ingress. Adding the two counts both legs. |
| How often did clients hit the cap? | `relayserver_conns_rx_ratelimited_total` counts connections throttled at least once. `relayserver_bytes_rx_ratelimited_total` counts bytes triggering a delay. Both are aggregate counters. |
| How many new connection attempts were rejected by the accept limiter? | The nft chain's reject rule has a packet counter for excess SYNs, including retries. |
| Is discovery being used? | `relayserver_qad_connections_total` on 9092 counts successful QAD handshakes. Subtract `relayserver_qad_connections_closed_total` for active QAD connections. |

Process counters reset at restart. Direct peer traffic bypasses the relay.
To distinguish direct transfers from idle peers, inspect the selected path
on the client as well as these counters.

## Reinstall on Mjolnir

The **Mjolnir gateway** terminates TLS on TCP 443 and QUIC on UDP 7842.
Its Iroh handler reports the source address observed at that UDP socket.
The WebSocket backend still forwards encrypted peer traffic. The QUIC listener
supports the Iroh address-discovery ALPN `/iroh-qad/0`. UDP 443 belongs to
the separate media relay. The WebSocket backend runs iroh-relay 1.5.0. The
gateway embeds the upstream QAD server from its locked Iroh dependency
(1.0.0); the QAD module is identical in the 1.0.0 and 1.5.0 releases.

Add this table to the base `/etc/mjolnir/gateway.toml`, alongside the
existing named certificate. The listener is opt-in. Socket changes require a
gateway restart. Certificate renewal uses the gateway's existing SIGHUP path
and updates both transports for new handshakes.

```toml
[quic]
protocol = "iroh-qad"
listen = "0.0.0.0:7842"
metrics = "127.0.0.1:9092"
```

On a fresh host, install a QUIC-capable gateway, point DNS at it, install the gateway route, and
issue both named certificates using
`Mjolnir.API.Certs.issue("iroh-relay.worldtree.network", domain: false)` and
`Mjolnir.API.Certs.issue("edge.worldtree.network", domain: false)`.
Ensure the public network permits TCP 443 and UDP 7842. From a checkout as
root on x86-64 Linux:

```sh
set -eu
stage=$(mktemp -d)
archive=iroh-relay-v1.5.0-x86_64-unknown-linux-musl.tar.gz
curl -fsSL "https://github.com/n0-computer/iroh/releases/download/v1.5.0/$archive" -o "$stage/$archive"
echo "935892e4ad570d694f7ad2780f800077b99fd72d9a56ac982792fdd04ef631b4  $stage/$archive" | sha256sum -c -
tar -xf "$stage/$archive" -C "$stage" ./iroh-relay
install -m755 "$stage/iroh-relay" /usr/local/bin/iroh-relay.next
mv -fT /usr/local/bin/iroh-relay.next /usr/local/bin/iroh-relay
rm -rf "$stage"
install -m644 priv/iroh-relay/relay.toml /etc/mjolnir/iroh-relay.toml
nft -c -f priv/iroh-relay/accept.nft
install -m644 priv/iroh-relay/accept.nft /etc/mjolnir/iroh-relay-accept.nft
install -m644 scripts/systemd/iroh-relay*.service /etc/systemd/system/
install -m644 priv/iroh-relay/gateway.toml /etc/mjolnir/gateway.d/iroh-relay.toml
systemctl daemon-reload
systemctl enable iroh-relay
systemctl start iroh-relay-accept
systemctl reload iroh-relay-accept
systemctl restart iroh-relay mjolnir-gateway
ufw allow in proto udp to 45.76.77.97 port 7842 comment 'WorldTree iroh address discovery'
```

For an upgrade from the standalone QAD service, stage the new gateway on
a separate UDP port with a separate metrics port. Verify both client
versions. Back up the gateway executable and base configuration, then stop
and disable `iroh-qad-renew.path` and `iroh-qad.service` before restarting
the gateway with the production ports. To roll back, restore the previous
gateway binary and base configuration, restart the gateway, then re-enable
and start the standalone service and its renewal path.

## Mjolnir clients

Mjolnir's gateway, Iroh-enabled guest agent and CLI Iroh shell and TCP
proxy keep their WorldTree-first HTTPS policy and existing direct paths
and peer discovery. Those clients opt out of WorldTree QAD. A three-second
handshake outage switches their endpoint to n0 for its remaining lifetime.
The public indexer configuration above uses WorldTree exclusively.

Run Mjolnir's relay-only regression checks from `native/` with
`cargo test --locked -p mjolnir-protocol --features iroh --lib relay::tests -- --ignored`.
