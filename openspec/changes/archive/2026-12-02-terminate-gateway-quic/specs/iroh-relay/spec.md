## ADDED Requirements

### Requirement: Gateway QUIC termination

The gateway SHALL optionally terminate public QUIC for Iroh address discovery using the same reloadable certificate resolver as HTTPS. The gateway SHALL report the client address observed on the public UDP socket and serve configured discovery metrics on loopback.

#### Scenario: Named certificate rotation

- GIVEN HTTPS and QUIC listeners and an updated named certificate
- WHEN the gateway reloads its certificates
- THEN new QUIC and HTTPS handshakes for that hostname use the updated certificate without restarting the listeners.
