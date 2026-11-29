#!/usr/bin/env python3
"""Serve the relay cert's SHA-256 on TCP at the QUIC port.

@moq/net fetches http://localhost:PORT/certificate.sha256 (exactly 64 hex
characters, no newline) and dials https with serverCertificateHashes.
The relay listens on UDP only, so this TCP listener can share the port.
"""
import hashlib
import http.server
import pathlib
import socket
import sys

priv = pathlib.Path(sys.argv[1])
host, port_s = priv.joinpath("relay.txt").read_text().strip().rsplit(":", 1)
port = int(port_s)
pem = priv.joinpath("relay.pem").read_text()
body = pem.split("-----BEGIN CERTIFICATE-----", 1)[1].split("-----END CERTIFICATE-----", 1)[0]
der = __import__("base64").b64decode("".join(body.split()))
digest = hashlib.sha256(der).hexdigest().encode()
assert len(digest) == 64

class Handler(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        if self.path.split("?", 1)[0] != "/certificate.sha256":
            self.send_response(404)
            self.end_headers()
            return
        self.send_response(200)
        self.send_header("Content-Type", "text/plain")
        self.send_header("Content-Length", "64")
        self.send_header("Access-Control-Allow-Origin", "*")
        self.end_headers()
        self.wfile.write(digest)

    def log_message(self, fmt, *args):
        sys.stderr.write("fingerprint " + (fmt % args) + "\n")

socketserver = http.server.ThreadingHTTPServer(("127.0.0.1", port), Handler)
print(f"fingerprint {digest.decode()} on 127.0.0.1:{port}", flush=True)
socketserver.serve_forever()
