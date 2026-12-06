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

/**
 * I2 verdict over the native reader's published JSON (mjolnir-rurh.9.9 R3). Evidence counts only if
 * it is bound to THIS run (nonce) and to the exact publication the Firefox page made (path and
 * epoch), reports no error, decoded at least `minFrames` video frames, and names at least one
 * non-empty codec read from the authenticated catalog. Returns { ok, reasons }.
 */
export function nativeVerdict(native, expect, minFrames = 10) {
  const reasons = [];
  if (!native || typeof native !== "object" || Array.isArray(native)) return { ok: false, reasons: ["result is not a JSON object"] };
  if (!expect?.runId || native.runId !== expect.runId) reasons.push(`runId ${JSON.stringify(native.runId)} is not this run`);
  if (!expect?.path || native.path !== expect.path) reasons.push(`path ${JSON.stringify(native.path)} is not this publication`);
  if (!expect?.epoch || native.epoch !== expect.epoch) reasons.push(`epoch ${JSON.stringify(native.epoch)} is not this publication`);
  if (native.error !== undefined) reasons.push(`native error: ${native.error}`);
  if (!Number.isInteger(native.decodedFrames) || native.decodedFrames < minFrames) reasons.push(`decodedFrames ${native.decodedFrames} < ${minFrames}`);
  const codecs = Array.isArray(native.codecs) ? native.codecs.filter((c) => typeof c === "string" && /^codec:\S+$/.test(c)) : [];
  if (codecs.length === 0) reasons.push(`no authenticated catalog codec${native.codecError ? `: ${native.codecError}` : ""}`);
  return { ok: reasons.length === 0, reasons, codecs };
}

/**
 * Native publisher health (mjolnir-rurh.9.10). complete_cross writes publisher.json as soon as an
 * owned publisher task panics or errors (final:false) and again at teardown (final:true). During a
 * drive, an absent file means "no failure reported yet" (never proof of health: the final word is
 * the cross exit status plus the final file, checked by i2-cross.sh). A present file must be this
 * run's and ok.
 */
export function publisherHealth(health, runId, { requireFinal = false } = {}) {
  if (health === undefined) return requireFinal ? { ok: false, reasons: ["no final publisher.json"] } : { ok: true, reasons: [], note: "no publisher failure reported by drive end" };
  if (!health || typeof health !== "object" || Array.isArray(health)) return { ok: false, reasons: ["publisher.json is not a JSON object"] };
  const reasons = [];
  if (!runId || health.runId !== runId) reasons.push(`publisher runId ${JSON.stringify(health.runId)} is not this run`);
  if (health.ok !== true) reasons.push(`native publisher failed: ${JSON.stringify(health.failures ?? [])}`);
  if (Array.isArray(health.failures) && health.failures.length) reasons.push(`${health.failures.length} publisher task failure(s)`);
  if (requireFinal && health.final !== true) reasons.push("publisher.json is not final");
  return { ok: reasons.length === 0, reasons };
}
