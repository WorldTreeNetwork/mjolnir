# Iroh relay

## Requirements

### Requirement: Mjolnir home relay

The gateway, Iroh-enabled guest agent, and the CLI's Iroh shell and TCP proxy
SHALL try `https://iroh-relay.worldtree.network` as their home relay, using
native Ed25519 authentication. They SHALL preserve direct transports, peer
address lookup, caller-supplied relay hints and endpoint identity.

#### Scenario: Healthy local service

- GIVEN the WorldTree relay responds to the signed handshake
- WHEN a Mjolnir endpoint comes online
- THEN it registers there without a shared token or a QUIC address discovery probe against WorldTree.

#### Scenario: Home relay unavailable

- GIVEN a new endpoint or one which has lost its home relay connection
- WHEN WorldTree stays offline for three seconds
- THEN that endpoint switches to n0's production relays without rebinding or changing keys.

#### Scenario: Gateway restart

- GIVEN the HTTPS gateway also serves the relay hostname
- WHEN the gateway starts
- THEN it accepts incoming traffic independently of its own home relay connection.

### Requirement: Public relay and address discovery

WorldTree SHALL maintain HTTPS relay service at both the public gateway name `edge.worldtree.network` and the published relay name `iroh-relay.worldtree.network` with native Ed25519 challenge admission and QUIC address discovery on UDP 7842 using a publicly trusted certificate. Operators SHALL notify client maintainers before changing the URL, discovery port or admission rule.

#### Scenario: New public client

- GIVEN a client with a newly generated key and the WorldTree relay URL
- WHEN it connects from a supported network
- THEN it can use the relay without enrollment and discover its public UDP mapping.
- AND a WebSocket upgrade from an arbitrary browser origin can reach the relay challenge.

### Requirement: Public relay operating limits

The service SHALL support configurable per-sender bandwidth and burst limits, a connection-accept limit and descriptor budgets sized for at least 20,000 idle relay connections. Operators SHALL be able to read session, byte, throttle and rejection counters from the host.

#### Scenario: Sustained relayed upload

- GIVEN a client sending reliable stream data above the sustained allowance
- WHEN its burst is exhausted
- THEN the relay slows reads and the receiver can reassemble a complete 1 MiB message.

#### Scenario: Certificate renewal

- GIVEN the gateway renews the certificate for the relay hostname
- WHEN the discovery service reloads the credentials
- THEN established relay WebSockets stay connected.

### Requirement: Gateway QUIC termination

The gateway SHALL optionally terminate public QUIC for Iroh address discovery using the same reloadable certificate resolver as HTTPS. The gateway SHALL report the client address observed on the public UDP socket and serve configured discovery metrics on loopback.

#### Scenario: Named certificate rotation

- GIVEN HTTPS and QUIC listeners and an updated named certificate
- WHEN the gateway reloads its certificates
- THEN new QUIC and HTTPS handshakes for that hostname use the updated certificate without restarting the listeners.
