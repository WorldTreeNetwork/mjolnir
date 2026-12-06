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

export function validateHeaders(spec) {
  const keys = Object.keys(spec ?? {}).sort().join(",");
  if (spec?.schema !== HEADER_SCHEMA || keys !== "asset,common,schema,shell") throw new Error("headers_invalid");
  for (const k of ["common", "shell", "asset"])
    for (const [n, v] of Object.entries(spec[k])) if (!/^[A-Za-z-]+$/.test(n) || typeof v !== "string") throw new Error("headers_invalid");
  if (!spec.common["Content-Security-Policy"] || !spec.common["Referrer-Policy"]) throw new Error("headers_invalid");
  if (/unsafe-|wasm-unsafe-eval|\*/.test(spec.common["Content-Security-Policy"])) throw new Error("headers_unsafe");
  return spec;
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
