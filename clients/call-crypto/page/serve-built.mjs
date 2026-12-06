#!/usr/bin/env node
// SPDX-License-Identifier: AGPL-3.0-or-later
// Built-asset acceptance server (amendment §4). Serves ONLY a finalized build directory, with the
// same route rules and the same security-headers.json as Mjolnir.API.CallOriginPlug. No HMR, no dev
// transforms, no exceptions. Local acceptance only; never a production service.
//
//   node serve-built.mjs <built-dir> [--port N] [--host 127.0.0.1] [--relays "https://h:p ..."]
// Prints "serve-built listening http://<host>:<port>/call build <id>" once ready.
import { createServer } from "node:http";
import { loadPage, parseRelays, renderShell, responseHeaders } from "./policy.mjs";

const args = process.argv.slice(2);
const dir = args[0];
const opt = (name, dflt) => {
  const i = args.indexOf(name);
  return i >= 0 ? args[i + 1] : dflt;
};
if (!dir) {
  console.error("usage: serve-built.mjs <built-dir> [--port N] [--host H] [--relays LIST]");
  process.exit(2);
}
const page = loadPage(dir);
const relays = parseRelays(opt("--relays", process.env.MJOLNIR_CALL_RELAYS ?? ""));
const host = opt("--host", "127.0.0.1");
const port = Number(opt("--port", "18130"));
const ASSET = /^\/call\/assets\/([0-9a-f]{16,64})\/([A-Za-z0-9_-][A-Za-z0-9._-]{0,127})$/;

function send(res, status, headers, body, head) {
  res.writeHead(status, { ...headers, "content-length": Buffer.byteLength(body) });
  res.end(head ? undefined : body);
}

function deny(res, head) {
  send(res, 404, { ...responseHeaders(page.headers, "deny", relays), "content-type": "text/plain; charset=utf-8" }, "not found", head);
}

export function route(req) {
  const raw = req.url ?? "";
  const q = raw.indexOf("?");
  const path = q < 0 ? raw : raw.slice(0, q);
  const query = q < 0 ? "" : raw.slice(q + 1);
  const upgrade = req.headers.upgrade !== undefined || /upgrade/i.test(String(req.headers.connection ?? ""));
  if (!["GET", "HEAD"].includes(req.method) || q >= 0 || query || upgrade) return { kind: "deny" };
  if (path === "/call" || path === "/call/") return { kind: "shell" };
  const m = ASSET.exec(path);
  if (m && m[1] === page.buildId && page.assets.has(m[2])) return { kind: "asset", name: m[2] };
  return { kind: "deny" };
}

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
  deny(res, head);
});
server.on("upgrade", (_req, socket) => socket.destroy());
server.listen(port, host, () => console.log(`serve-built listening http://${host}:${port}/call build ${page.buildId}`));
