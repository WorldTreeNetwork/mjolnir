// SPDX-License-Identifier: AGPL-3.0-or-later
// Relay destinations come ONLY from trusted configuration (amendment §3): the controller renders
// MJOLNIR_CALL_RELAYS into <meta name="mjolnir-call-relays"> and into CSP connect-src from the same
// value. Invites, queries, pastes and the mint response's relay_host never select a relay.
export const RELAYS_MAX = 4;

export type RelayError = "relay_config_invalid";

/** `https://host:port` only: explicit port, no path beyond "/", no query, fragment or userinfo. */
export function parseRelays(content: string | null | undefined): { ok: true; relays: string[] } | { ok: false; error: RelayError } {
  const fail = { ok: false as const, error: "relay_config_invalid" as const };
  if (typeof content !== "string") return fail;
  const items = content.split(/[\s,]+/).filter(Boolean);
  if (items.length === 0 || items.length > RELAYS_MAX) return fail;
  const out: string[] = [];
  for (const item of items) {
    const m = /^https:\/\/([A-Za-z0-9.-]+):([1-9][0-9]{0,4})\/?$/.exec(item);
    if (!m) return fail;
    const port = Number(m[2]);
    let u: URL;
    try {
      u = new URL(item);
    } catch {
      return fail;
    }
    if (u.protocol !== "https:" || port > 65535 || u.username || u.password || u.hostname !== m[1].toLowerCase()) return fail;
    // Keep the explicit port text (URL drops a default 443), so CSP connect-src is exact.
    out.push(`https://${u.hostname}:${port}`);
  }
  return { ok: true, relays: [...new Set(out)] };
}

/** The admission JWT in the query is the single secret-bearing URL exception, for this relay only. */
export function admissionUrl(relay: string, token: string): string {
  const u = new URL(relay);
  u.searchParams.set("jwt", token);
  return `${relay}/?${u.searchParams}`;
}

/** Strip query strings and fragments from anything that might be reported. */
export function redact(text: string): string {
  return String(text)
    .replace(/[?#][^\s"'<>)]*/g, "?<redacted>")
    .replace(/\beyJ[A-Za-z0-9_-]*\.[A-Za-z0-9_-]*\.[A-Za-z0-9_-]*/g, "<jwt>");
}

/** Fetch options every page request uses (none carry credentials or follow redirects). */
export const FETCH_POLICY: RequestInit = { credentials: "omit", redirect: "error", referrerPolicy: "no-referrer", cache: "no-store" };
