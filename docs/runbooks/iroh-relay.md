# WorldTree iroh relay

Set the relay URL to `https://iroh-relay.worldtree.network` in a stock iroh
client. Any Ed25519 endpoint key can connect. The client signs the relay's
fresh challenge with its private key, and the relay verifies the signature
against the endpoint ID before admitting it. This requires no enrollment or
shared token.

The gateway terminates TLS on TCP 443 and forwards WebSockets to
`iroh-relay.service` on loopback TCP 3340. Its DNS-only A record points
to Mjolnir. The named certificate uses Mjolnir's HTTP-01 issuer and the
existing daily certificate renewal timer. QUIC address discovery is disabled.

## Reinstall on Mjolnir

From a checkout on the host, as root, install the upstream x86-64 Linux
musl release matching Mjolnir's iroh 1.0.0 clients.

```sh
set -eu
stage=$(mktemp -d)
curl -fsSL https://github.com/n0-computer/iroh/releases/download/v1.0.0/iroh-relay-v1.0.0-x86_64-unknown-linux-musl.tar.gz -o "$stage/relay.tar.gz"
echo "f83b647485be157d15a0271f965c720ff43cff695cb07124907eacf8eaeb3cb2  $stage/relay.tar.gz" | sha256sum -c -
tar -xf "$stage/relay.tar.gz" -C "$stage" ./iroh-relay
install -m 0755 "$stage/iroh-relay" /usr/local/bin/iroh-relay
rm -rf "$stage"
install -m 0644 priv/iroh-relay/relay.toml /etc/mjolnir/iroh-relay.toml
install -m 0644 scripts/systemd/iroh-relay.service /etc/systemd/system/
systemctl daemon-reload
systemctl enable iroh-relay
systemctl restart iroh-relay
curl -fsS --retry 4 --retry-connrefused http://127.0.0.1:3340/ping
install -m 0644 priv/iroh-relay/gateway.toml /etc/mjolnir/gateway.d/iroh-relay.toml
systemctl reload mjolnir-gateway
```

On a fresh host, point DNS at the gateway and issue the named certificate
from the running release using
`Mjolnir.API.Certs.issue("iroh-relay.worldtree.network", domain: false)`.
Check public HTTPS with `curl -fsS https://iroh-relay.worldtree.network/ping`
(empty 200 response). The probe is public. To verify forwarding, connect two fresh endpoint keys and send a datagram through the relay.

## Mjolnir endpoints

The gateway, Iroh-enabled guest agent and `mj` Iroh shell and TCP proxy
use WorldTree first. If the handshake fails to complete for three seconds
at startup or after a disconnect, the same endpoint switches to n0's
production relay map. Each new endpoint tries WorldTree first again.
Peer relay hints still describe where to reach the peer. Direct paths and
n0 peer discovery stay enabled. The gateway starts accepting HTTPS while
its own relay connection is coming up.

Run the relay-only round trips from `native/` against the public services:

```sh
cargo test --locked -p mjolnir-protocol --features iroh --lib relay::tests -- --ignored
```

The fallback check holds a local test socket open without answering the
handshake. It exercises n0 without interrupting the public WorldTree service.
