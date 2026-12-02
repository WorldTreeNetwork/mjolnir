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
