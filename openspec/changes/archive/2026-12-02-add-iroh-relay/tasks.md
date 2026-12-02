# add-iroh-relay delivery

- Implemented the preferred home relay and n0 fallback in the Iroh-enabled guest agent, gateway, and both Iroh CLI entry points.
- Removed the gateway startup dependency on its own HTTPS relay route.
- Verified 321 native tests, the boot-only guest build, and two relay-only public round trips. The fallback case stalled the primary handshake. In a separate check, stopping an established test relay moved the same endpoint ID to n0.
- Deployed static gateway and guest-agent binaries on Mjolnir on 2026-12-02. The gateway registered with WorldTree on restart. A fresh Ubuntu guest advertised the WorldTree URL, matched the deployed agent checksum, and returned the expected bytes through the rebuilt CLI. The test VM was removed.
- The one-line TCP echo completed with a receive-side close warning. Follow-up: mjolnir-j0d0.
