// Only events emitted after the action can prove its notification.
export function retiredAfter(events, offset, epoch) {
  return events.slice(offset).some((event) => event.kind === "instance_ended" && event.epoch === epoch);
}

/**
 * How the browser trusts the disposable relay certificate.
 * WebTransport serverCertificateHashes (normal pinned trust) needs a certificate that is valid now
 * and whose whole validity span is at most 14 days. With `requireNormal`, anything else is an
 * error: no developer-mode or SPKI bypass is ever used or labelled as pinning.
 * `cert` = { validFrom, validTo, subjectAltName, fingerprint256, spki } (node X509Certificate-like).
 */
export function trustPlan(cert, now, requireNormal) {
  const from = Date.parse(cert.validFrom);
  const to = Date.parse(cert.validTo);
  const days = (to - from) / 864e5;
  const current = now >= from && now < to;
  const names = String(cert.subjectAltName ?? "");
  const named = /DNS:localhost\b/.test(names) || /IP Address:127\.0\.0\.1\b/.test(names);
  const pinnable = current && days <= 14 && named;
  if (pinnable)
    return { pinnable, label: "serverCertificateHashes (normal pinned trust)", hash: cert.fingerprint256.replaceAll(":", "").toLowerCase(), args: [] };
  const why = !current ? "not currently valid" : days > 14 ? `validity ${Math.round(days)} days > 14` : "no localhost/127.0.0.1 SAN";
  if (requireNormal) throw new Error(`normal trust required but the relay certificate is not pinnable: ${why}`);
  return {
    pinnable,
    label: `BYPASS (not certificate validation): webtransport-developer-mode + spki-flag; ${why}`,
    hash: "",
    args: [`--ignore-certificate-errors-spki-list=${cert.spki}`, "--webtransport-developer-mode"],
  };
}
