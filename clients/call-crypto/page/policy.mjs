// SPDX-License-Identifier: AGPL-3.0-or-later
// Shared, schema-validated page policy used by BOTH the build (finalize.mjs) and the built-asset
// acceptance server (serve-built.mjs). The controller (lib/mjolnir/call_page.ex) implements the same
// rules against the same security-headers.json and manifest; tests compare real responses.
import { createHash } from "node:crypto";
import { lstatSync, readFileSync } from "node:fs";
import { join } from "node:path";

export const MANIFEST_SCHEMA = "mjolnir-call-manifest/1";
export const HEADER_SCHEMA = "mjolnir-call-headers/1";
export const NAME = /^[A-Za-z0-9_-][A-Za-z0-9._-]{0,127}$/;
export const BUILD_ID = /^[0-9a-f]{16,64}$/;
export const TYPES = {
  ".js": "text/javascript",
  ".css": "text/css",
  ".json": "application/json",
  ".txt": "text/plain",
  ".svg": "image/svg+xml",
  ".png": "image/png",
  ".woff2": "font/woff2",
};

export const sha256 = (b) => createHash("sha256").update(b).digest("hex");

// One policy schema, implemented identically in lib/mjolnir/call_page.ex `headers/1` and checked by
// both suites against page/headers-vectors.json (C3 server/build review R6). Fully constrained:
// exact header names (shell/asset may set only Cache-Control, never override common), fixed values
// for the non-CSP headers, and a parsed CSP whose directives and sources come from fixed sets.
const COMMON = ["Content-Security-Policy", "Cross-Origin-Opener-Policy", "Cross-Origin-Resource-Policy", "Permissions-Policy", "Referrer-Policy", "X-Content-Type-Options"];
const FIXED = {
  "Referrer-Policy": "no-referrer",
  "X-Content-Type-Options": "nosniff",
  "Cross-Origin-Opener-Policy": "same-origin",
  "Cross-Origin-Resource-Policy": "same-origin",
};
const CACHE = { shell: "no-store", asset: "public, max-age=31536000, immutable" };
const PERMISSION_FEATURES = ["camera", "display-capture", "microphone"];
// directive -> [allowed sources, exact?]  (exact: the list must equal it; otherwise a nonempty subset)
const CSP_DIRECTIVES = {
  "default-src": [["'none'"], true],
  "script-src": [["'self'"], true],
  "worker-src": [["'self'"], true],
  "style-src": [["'self'"], true],
  "img-src": [["'self'"], false],
  "media-src": [["'self'", "blob:", "mediastream:"], false],
  "connect-src": [["{relays}"], true],
  "frame-ancestors": [["'none'"], true],
  "base-uri": [["'none'"], true],
  "form-action": [["'none'"], true],
};

const sameKeys = (o, keys) => o && typeof o === "object" && !Array.isArray(o) && Object.keys(o).sort().join("\n") === [...keys].sort().join("\n");

export function cspOk(csp) {
  const seen = new Set();
  for (const part of csp.split(";")) {
    const [name, ...srcs] = part.trim().split(/ +/).filter(Boolean);
    if (!name) continue;
    const rule = CSP_DIRECTIVES[name];
    if (!rule || seen.has(name) || !srcs.length || new Set(srcs).size !== srcs.length) return false;
    seen.add(name);
    const [allowed, exact] = rule;
    if (!srcs.every((x) => allowed.includes(x)) || (exact && srcs.length !== allowed.length)) return false;
  }
  return seen.size === Object.keys(CSP_DIRECTIVES).length;
}

function permissionsOk(v) {
  const items = v.split(",").map((x) => x.trim());
  const feats = items.map((x) => /^([a-z-]+)=\((self)?\)$/.exec(x)?.[1]);
  return !feats.includes(undefined) && [...feats].sort().join(",") === PERMISSION_FEATURES.join(",");
}

export function validateHeaders(spec) {
  if (!sameKeys(spec, ["schema", "common", "shell", "asset"]) || spec.schema !== HEADER_SCHEMA) throw new Error("headers_invalid");
  if (!sameKeys(spec.common, COMMON) || !sameKeys(spec.shell, ["Cache-Control"]) || !sameKeys(spec.asset, ["Cache-Control"])) throw new Error("headers_invalid");
  for (const k of ["common", "shell", "asset"])
    for (const v of Object.values(spec[k])) if (typeof v !== "string" || !/^[\x20-\x7e]+$/.test(v)) throw new Error("headers_invalid");
  for (const [k, v] of Object.entries(FIXED)) if (spec.common[k] !== v) throw new Error("headers_invalid");
  if (spec.shell["Cache-Control"] !== CACHE.shell || spec.asset["Cache-Control"] !== CACHE.asset) throw new Error("headers_invalid");
  if (!permissionsOk(spec.common["Permissions-Policy"])) throw new Error("headers_invalid");
  if (!cspOk(spec.common["Content-Security-Policy"])) throw new Error("headers_unsafe");
  return spec;
}

/** Every refusal, page loaded or not: identical to Mjolnir.API.CallOriginPlug.deny_headers/0. */
export const DENY_HEADERS = Object.freeze({
  "cache-control": "no-store",
  "content-security-policy": "default-src 'none'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'",
  "cross-origin-opener-policy": "same-origin",
  "cross-origin-resource-policy": "same-origin",
  "permissions-policy": "camera=(), microphone=(), display-capture=()",
  "referrer-policy": "no-referrer",
  "x-content-type-options": "nosniff",
});

// Origin and Host grammar, identical to lib/mjolnir/call_page.ex parse_origin/1 and parse_authority/1.
const LABEL = /^[a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?$/;
const LOCAL_HOSTS = ["localhost", "127.0.0.1"];
const canonicalHost = (h) => h.length <= 253 && h.split(".").every((l) => LABEL.test(l));
const portOf = (digits, dflt) => (digits === undefined ? dflt : Number(digits) >= 1 && Number(digits) <= 65535 ? Number(digits) : NaN);
export const defaultPort = (scheme) => (scheme === "https" ? 443 : 80);

/** `{scheme, host, port}` or null: canonical https, or http on a local host only. */
export function parseOrigin(text) {
  const m = /^(https|http):\/\/([^/:?#@\s[\]]+)(?::([1-9][0-9]{0,4}))?\/?$/.exec(String(text ?? ""));
  if (!m) return null;
  const host = m[2].toLowerCase();
  const port = portOf(m[3], defaultPort(m[1]));
  if (!canonicalHost(host) || !(m[1] === "https" || LOCAL_HOSTS.includes(host)) || Number.isNaN(port)) return null;
  return { scheme: m[1], host, port };
}

/** A Host header value as `{host, port|null}` (host lowercased), or null. */
export function parseAuthority(raw) {
  const m = /^([^/:?#@\s[\]]+)(?::([1-9][0-9]{0,4}))?$/.exec(String(raw ?? ""));
  if (!m) return null;
  const host = m[1].toLowerCase();
  const port = portOf(m[2], null);
  return canonicalHost(host) && !Number.isNaN(port) ? { host, port } : null;
}

/** Explicit https://host:port only; invalid configuration yields [] (connect-src 'none'). */
export function parseRelays(text) {
  const items = String(text ?? "").split(/[\s,]+/).filter(Boolean);
  const out = [];
  for (const item of items) {
    const m = /^https:\/\/([A-Za-z0-9.-]+):([1-9][0-9]{0,4})\/?$/.exec(item);
    if (!m || Number(m[2]) > 65535) return [];
    out.push(`https://${m[1].toLowerCase()}:${Number(m[2])}`);
  }
  return items.length === 0 || items.length > 4 ? [] : [...new Set(out)];
}

export function responseHeaders(spec, kind, relays) {
  const connect = relays.length ? relays.join(" ") : "'none'";
  const merged = { ...spec.common, ...(kind === "asset" ? spec.asset : spec.shell) };
  return Object.fromEntries(Object.entries(merged).map(([k, v]) => [k.toLowerCase(), v.replaceAll("{relays}", connect)]));
}

const escapeHtml = (s) => s.replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" })[c]);
export const renderShell = (shell, relays) => shell.replaceAll("__MJOLNIR_CALL_RELAYS__", escapeHtml(relays.join(" ")));

function verified(path, entry) {
  const st = lstatSync(path);
  if (!st.isFile() || st.size !== entry.size) throw new Error(`asset_not_regular_or_size: ${path}`);
  const bytes = readFileSync(path);
  if (sha256(bytes) !== entry.sha256) throw new Error(`asset_hash: ${path}`);
  return bytes;
}

/** Load a built page directory exactly as the controller does: closed, verified, in memory. */
export function loadPage(dir) {
  const mst = lstatSync(join(dir, "manifest.json"));
  if (!mst.isFile()) throw new Error("manifest_not_regular");
  const m = JSON.parse(readFileSync(join(dir, "manifest.json"), "utf8"));
  if (m.schema !== MANIFEST_SCHEMA || !BUILD_ID.test(m.build_id) || !Array.isArray(m.assets) || !m.assets.length) throw new Error("manifest_invalid");
  const shell = verified(join(dir, "index.html"), m.shell).toString("utf8");
  const headers = validateHeaders(JSON.parse(verified(join(dir, "security-headers.json"), m.headers).toString("utf8")));
  const assets = new Map();
  for (const a of m.assets) {
    if (!NAME.test(a.name) || a.name.includes("..") || !Object.values(TYPES).includes(a.type) || assets.has(a.name)) throw new Error("asset_invalid");
    assets.set(a.name, { bytes: verified(join(dir, "assets", m.build_id, a.name), a), type: a.type });
  }
  return { manifest: m, buildId: m.build_id, shell, headers, assets };
}
