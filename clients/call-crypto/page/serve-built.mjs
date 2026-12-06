#!/usr/bin/env node
// SPDX-License-Identifier: AGPL-3.0-or-later
// Built-asset acceptance server (amendment §4). Serves ONLY a finalized build directory, with the
// same route, authority, header and deny rules as Mjolnir.API.CallOriginPlug in direct mode
// (review R6). No HMR, no dev transforms, no exceptions. Local acceptance only; never a production
// service.
//
//   node serve-built.mjs <built-dir> [--port N] [--host 127.0.0.1] [--relays "https://h:p ..."]
//                        [--origin http://localhost:<port>]
// --host is only the listen address. --origin is the request authority, as MJOLNIR_CALL_ORIGIN:
//   * exactly one Host header, canonical, naming the origin host with its port (omitted = the
//     origin scheme's default); an absolute-form target's hostname must agree with that Host;
//   * the fragment is dropped and an empty `?` collapses, as the HTTP adapter does; a nonempty
//     query is denied; the path is matched undecoded;
//   * every refusal — wrong host, method, query, path, upgrade, CONNECT — is the same fixed
//     header-bearing 404 (DENY_HEADERS, identical to the controller's deny_headers/0). An upgrade
//     or CONNECT gets it on the raw socket with `connection: close`.
// Prints "serve-built listening http://<host>:<port>/call build <id>" once ready.
import { createServer } from "node:http";
import { DENY_HEADERS, defaultPort, loadPage, parseAuthority, parseOrigin, parseRelays, renderShell, responseHeaders } from "./policy.mjs";

const args = process.argv.slice(2);
const dir = args[0];
const opt = (name, dflt) => {
  const i = args.indexOf(name);
  return i >= 0 ? args[i + 1] : dflt;
};
const usage = (why) => {
  console.error(`serve-built: ${why}\nusage: serve-built.mjs <built-dir> [--port N] [--host H] [--relays LIST] [--origin URL]`);
  process.exit(2);
};
if (!dir) usage("no build directory");
const page = loadPage(dir);
const relays = parseRelays(opt("--relays", process.env.MJOLNIR_CALL_RELAYS ?? ""));
const host = opt("--host", "127.0.0.1");
const port = Number(opt("--port", "18130"));
const origin = parseOrigin(opt("--origin", `http://localhost:${port}`)) ?? usage("--origin must be canonical https, or http on localhost/127.0.0.1");
const ASSET = /^\/call\/assets\/([0-9a-f]{16,64})\/([A-Za-z0-9_-][A-Za-z0-9._-]{0,127})$/;
const DENY_BODY = "not found";

/** The adapter's view of a raw request-target: `{host|null, path, query}`, or null if unsupported. */
export function target(raw) {
  let rest = raw;
  let host = null;
  const abs = /^([A-Za-z][A-Za-z0-9+.-]*):\/\/([^/?#]*)(.*)$/s.exec(raw);
  if (abs) {
    const au = /^([^@:[\]]+)(?::[0-9]*)?$/.exec(abs[2]);
    if (!/^https?$/i.test(abs[1]) || !au) return null;
    host = au[1].toLowerCase();
    rest = abs[3] === "" ? "/" : abs[3];
  } else if (!raw.startsWith("/")) return null;
  const h = rest.indexOf("#");
  if (h >= 0) rest = rest.slice(0, h);
  const q = rest.indexOf("?");
  return { host, path: q < 0 ? rest : rest.slice(0, q), query: q < 0 ? "" : rest.slice(q + 1) };
}

function authorized(req, t) {
  const hosts = req.headersDistinct?.host ?? [];
  if (hosts.length !== 1) return false;
  const a = parseAuthority(hosts[0]);
  return !!a && a.host === origin.host && (a.port ?? defaultPort(origin.scheme)) === origin.port && (t.host ?? a.host) === a.host;
}

export function route(req) {
  const t = target(req.url ?? "");
  if (!t || !authorized(req, t)) return { kind: "deny" };
  const upgrade = req.headers.upgrade !== undefined || /upgrade/i.test(String(req.headers.connection ?? ""));
  if (!["GET", "HEAD"].includes(req.method) || t.query !== "" || upgrade) return { kind: "deny" };
  if (t.path === "/call" || t.path === "/call/") return { kind: "shell" };
  const m = ASSET.exec(t.path);
  if (m && m[1] === page.buildId && page.assets.has(m[2])) return { kind: "asset", name: m[2] };
  return { kind: "deny" };
}

// The controller's Bandit negotiates response compression (default on) and therefore marks every
// non-204 response `vary: accept-encoding`; mirrored here. Content-Encoding itself is transport
// level and not reproduced: wire parity is compared without Accept-Encoding.
const VARY = { vary: "accept-encoding" };

function send(res, status, headers, body, head) {
  res.writeHead(status, { ...headers, ...VARY, "content-length": Buffer.byteLength(body) });
  res.end(head ? undefined : body);
}

const denyHeaders = { ...DENY_HEADERS, "content-type": "text/plain; charset=utf-8" };

const server = createServer((req, res) => {
  const head = req.method === "HEAD";
  const r = route(req);
  if (r.kind === "shell")
    return send(res, 200, { ...responseHeaders(page.headers, "shell", relays), "content-type": "text/html; charset=utf-8" }, renderShell(page.shell, relays), head);
  if (r.kind === "asset") {
    const a = page.assets.get(r.name);
    const ct = /^(text\/|application\/json)/.test(a.type) ? `${a.type}; charset=utf-8` : a.type;
    return send(res, 200, { ...responseHeaders(page.headers, "asset", relays), "content-type": ct }, a.bytes, head);
  }
  send(res, 404, denyHeaders, DENY_BODY, head);
});

// Upgrade and CONNECT leave the HTTP framing; answer the same deny on the raw socket and close.
const rawDeny = (req, socket) => {
  const h = { ...denyHeaders, ...VARY, "content-length": String(Buffer.byteLength(DENY_BODY)), connection: "close" };
  socket.end(`HTTP/1.1 404 Not Found\r\n${Object.entries(h).map(([k, v]) => `${k}: ${v}\r\n`).join("")}\r\n${req.method === "HEAD" ? "" : DENY_BODY}`);
};
server.on("upgrade", rawDeny);
server.on("connect", rawDeny);
server.listen(port, host, () => console.log(`serve-built listening http://${host}:${port}/call build ${page.buildId}`));
