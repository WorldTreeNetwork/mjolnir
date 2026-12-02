## ADDED Requirements

### Requirement: Public relay and address discovery

WorldTree SHALL maintain HTTPS relay service at `iroh-relay.worldtree.network` with native Ed25519 challenge admission and QUIC address discovery on UDP 7842 using a publicly trusted certificate. Operators SHALL notify client maintainers before changing the URL, discovery port or admission rule.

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
