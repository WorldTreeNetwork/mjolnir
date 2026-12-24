#!/usr/bin/env python3
"""Local throwaway authority rehearsal. Run as a non-root user on a trusted machine."""
import http.client
import json
import os
from pathlib import Path
import socket
import subprocess
import tempfile
import time


def main():
    if os.geteuid() == 0 or not __debug__:
        raise SystemExit("Run unprivileged with assertions enabled")
    os.umask(0o077)
    default = Path(__file__).resolve().parents[1] / "native/target/blob-checks"
    binaries = Path(os.environ.get("CARGO_TARGET_DIR", default)).resolve() / "debug"
    host = binaries / "mjolnir-blob-managed"
    offline = binaries / "mjolnir-blob-authority"
    with tempfile.TemporaryDirectory() as folder:
        p = Path(folder).resolve()
        for sub in ("state", "guest", "cache", "btrfs", "cred", "state/sequencer",
                    "state/projection", "state/spool", "owner", "ci"):
            (p / sub).mkdir()
        (p / "cred/b2-application-key").write_text("fixture")

        def sign(*args):
            return json.loads(subprocess.check_output([offline, *args], cwd=p, env={}))

        ns = sign("owner-keygen", "--out", "owner/test")["namespace"]
        for name in ("old", "new"):
            sign("ci-keygen", "--out", f"ci/{name}")
            sign("public", "--role", "ci", "--key-file", f"ci/{name}", "--out", name)
        old = json.loads((p / "old").read_text())["public_key"]
        owner = ["--namespace", ns, "--owner-key-file", "owner/test"]
        sign("first", *owner, "--ci-public", "old", "--out", "first",
             "--authority-days", "365", "--ci-days", "180")
        sign("add-ci", *owner, "--current", "first", "--ci-public", "new",
             "--out", "rotate", "--ci-days", "180")
        sign("remove-ci", *owner, "--current", "rotate", "--public-key", old,
             "--emergency", "--out", "revoke")
        values = dict(
            B2_BUCKET="test-managed", B2_KEY_ID="fakeManaged", B2_REGION="us-west-004",
            LEGACY_KEY_ID="fakeLegacy", LEGACY_BUCKET="test-guest",
            LEGACY_OVERLAY_IP="10.200.0.1", CACHE_BYTES="8192", NAMESPACE=ns,
            READ_BIND="127.0.0.1:7224", INGEST_BIND="127.0.0.1:7225",
            NAMESPACE_BYTES="2097152", OBJECT_BYTES="1048576", SPOOL_BYTES="2097152",
            PUBLIC_ORIGIN="https://example.org", INGEST_AUDIENCE="https://ingest.example/v1",
            STATE_DIR=p / "state", CACHE_DIR=p / "cache", LEGACY_CACHE_DIR=p / "guest",
            BTRFS_ROOT=p / "btrfs",
        )
        env = {"MANAGED_" + k: v for k, v in values.items()}
        env["CREDENTIALS_DIRECTORY"] = p / "cred"
        for port in (7224, 7225):
            with socket.socket() as sock:
                sock.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
                sock.bind(("127.0.0.1", port))
        subprocess.run([host, "provision"], env=env, check=True, timeout=10)
        for cycle in range(2):
            server = subprocess.Popen([host, "serve"], env=env)
            try:
                for _ in range(100):
                    assert server.poll() is None
                    try:
                        c = http.client.HTTPConnection("127.0.0.1", 7224, timeout=3)
                        c.request("GET", "/health")
                        assert c.getresponse().read() == b"ok\n"
                        c.close()
                        break
                    except ConnectionRefusedError:
                        time.sleep(0.05)
                else:
                    raise RuntimeError("startup timed out")
                for name in ("first", "rotate", "revoke"):
                    c = http.client.HTTPConnection("127.0.0.1", 7225, timeout=5)
                    c.request("POST", "/ingest/v1/records", (p / name).read_bytes())
                    response = c.getresponse()
                    if cycle and name != "revoke":
                        assert response.status == 409
                        assert json.loads(response.read())["current_seq"] == 3
                    else:
                        assert response.status == (201 if cycle == 0 else 200), response.status
                    c.close()
            finally:
                server.terminate()
                assert server.wait(timeout=15) == 0
        report = subprocess.check_output([host, "inventory"], env=env, timeout=15)
        assert json.loads(report) == {"kind": "complete", "commits": 3, "namespace": ns}
    print("Throwaway delegation, rotation, revocation, restart and inventory passed.")


if __name__ == "__main__":
    main()
