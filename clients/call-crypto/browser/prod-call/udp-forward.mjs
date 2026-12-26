// SPDX-License-Identifier: AGPL-3.0-or-later
// Test-only UDP forwarder, bound to 127.0.0.1. It copies datagrams unread and unchanged, so the QUIC
// and TLS session stays end to end between the browser and the relay, certificate check included.
// Why it exists: clients/call-crypto/logs/prod-call/2026-12-26.md ("Chromium on this Mac").
import dgram from "node:dgram";

export async function forward(host, port) {
  const flows = new Map(); // browser source port -> upstream socket
  const counts = { flows: 0, toRelay: 0, fromRelay: 0, errors: 0 };
  const near = dgram.createSocket("udp4");
  near.on("message", (msg, from) => {
    let far = flows.get(from.port);
    if (!far) {
      far = dgram.createSocket("udp4");
      far.on("message", (m) => (counts.fromRelay++, near.send(m, from.port, from.address)));
      far.on("error", () => counts.errors++);
      flows.set(from.port, far);
      counts.flows++;
    }
    counts.toRelay++;
    far.send(msg, port, host);
  });
  near.on("error", () => counts.errors++);
  await new Promise((r) => near.bind(0, "127.0.0.1", r));
  return { port: near.address().port, counts, close: () => [near, ...flows.values()].forEach((s) => s.close()) };
}
