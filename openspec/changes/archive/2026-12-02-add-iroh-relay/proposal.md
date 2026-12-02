# Prefer the WorldTree iroh relay

> **ACTIVE BUILD**

Mjolnir runs a public iroh relay behind its HTTPS gateway. Use it as the
home relay for the gateway, Iroh-enabled guest agent and CLI shell and TCP
proxy. Carry forward n0 address lookup and direct connections. The media
relay's separate endpoint is a later integration.

Iroh 1.0 selects a home relay by network measurements. Adding WorldTree
to the public map would let a public relay win during healthy operation.
Start with WorldTree alone. After a continuous three-second handshake
outage, switch the existing endpoint to the upstream production relay map
for its remaining lifetime. A new endpoint tries WorldTree again.

The gateway must accept HTTPS before its own relay handshake completes,
because the relay's public WebSocket route uses that listener.
