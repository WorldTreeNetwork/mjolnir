#!/usr/bin/env python3
"""Run an unprivileged publication rehearsal with five co-installed binaries.

Usage: scripts/check-ikey-ceremony.py --bin-dir /path/to/binaries
The managed host needs free loopback ports 7224 and 7225. It uses disposable
storage and dummy B2 configuration. Authority-only ingest uses the local journal.
"""
import argparse
import hashlib
import http.client
import json
import os
from pathlib import Path
import socket
import subprocess
import tempfile
import time


READ_PORT = 7224
INGEST_PORT = 7225


def request(port, method, path, body=None):
    connection = http.client.HTTPConnection("127.0.0.1", port, timeout=3)
    try:
        headers = {"Content-Type": "application/cbor"} if body is not None else {}
        connection.request(method, path, body, headers)
        response = connection.getresponse()
        return response.status, response.read()
    finally:
        connection.close()


def managed_replay(root, start, run, env, namespace, records, forged):
    for directory in ("state/sequencer", "state/projection", "state/spool",
                      "cache", "guest", "btrfs", "cred"):
        (root / directory).mkdir(parents=True)
    (root / "cred/b2-application-key").write_text("fixture")
    values = dict(
        B2_BUCKET="test-managed", B2_KEY_ID="fakeManaged", B2_REGION="us-west-004",
        LEGACY_BUCKET="test-guest", LEGACY_KEY_ID="fakeLegacy",
        LEGACY_OVERLAY_IP="10.200.0.1", CACHE_BYTES="8192", NAMESPACE=namespace,
        READ_BIND=f"127.0.0.1:{READ_PORT}", INGEST_BIND=f"127.0.0.1:{INGEST_PORT}",
        NAMESPACE_BYTES="2097152", OBJECT_BYTES="1048576", SPOOL_BYTES="2097152",
        PUBLIC_ORIGIN="https://downloads.example.invalid",
        INGEST_AUDIENCE="https://ingest.example.invalid/v1",
        STATE_DIR=root / "state", CACHE_DIR=root / "cache",
        LEGACY_CACHE_DIR=root / "guest", BTRFS_ROOT=root / "btrfs",
    )
    config = dict(env, CREDENTIALS_DIRECTORY=root / "cred")
    config.update({"MANAGED_" + name: value for name, value in values.items()})
    run("mjolnir", "server", "blob", "init", "--offline", env=config)

    for restart in (False, True):
        for port in (READ_PORT, INGEST_PORT):
            with socket.socket() as probe:
                probe.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
                probe.bind(("127.0.0.1", port))
        with start("mjolnir-blob-managed", "serve", env=config) as server:
            try:
                deadline = time.monotonic() + 15
                while time.monotonic() < deadline:
                    assert server.poll() is None, f"managed server exited with {server.returncode}"
                    try:
                        assert request(READ_PORT, "GET", "/health") == (200, b"ok\n")
                        break
                    except ConnectionRefusedError:
                        time.sleep(0.05)
                else:
                    raise RuntimeError("managed server did not become ready")

                route = "/ingest/v1/records"
                if not restart:
                    status, body = request(INGEST_PORT, "POST", route, forged)
                    assert (status, json.loads(body)) == (403, {"error": "unauthorized"})

                for index, (envelope, record_id) in enumerate(records):
                    if not restart:
                        signed = root / f"apply-{index}.cbor"
                        signed.write_bytes(envelope)
                        accepted = run("mjolnir", "--json", "server", "blob", "apply", str(signed))
                        assert json.loads(accepted) == {"applied": True, "status": 201}
                        continue
                    status, body = request(INGEST_PORT, "POST", route, envelope)
                    response = json.loads(body)
                    if restart and index < len(records) - 1:
                        assert status == 409, (status, response)
                        assert response["current_seq"] == len(records), response
                        assert response["current_id"] == records[-1][1], response
                    else:
                        assert status == (200 if restart else 201), (status, response)
                        assert response == {"id": record_id}, response
            finally:
                if server.poll() is None:
                    server.terminate()
                    try:
                        server.wait(timeout=35)
                    except subprocess.TimeoutExpired:
                        server.kill()
                        server.wait()
                        raise
            assert server.returncode == 0, f"managed shutdown exited with {server.returncode}"

    report = run("mjolnir-blob-managed", "inventory", env=config)
    assert json.loads(report) == {"kind": "complete", "commits": len(records),
                                  "namespace": namespace}


def ceremony(root, binaries):
    env = {
        "HOME": root,
        "XDG_DATA_HOME": root,
        "XDG_CONFIG_HOME": root,
        "IDENTIKEY_NO_KEYCHAIN": "1",
    }
    wallet_env = dict(env, IDENTIKEY_WALLET_PASSWORD="disposable-ceremony-password")

    def start(tool, *args, env=env, capture=False):
        return subprocess.Popen(
            [binaries / tool, *args], cwd=root, env=env, stdin=subprocess.DEVNULL,
            stdout=subprocess.PIPE if capture else None,
            stderr=subprocess.PIPE if capture else None,
        )

    def finish(process, error=None):
        try:
            stdout, stderr = process.communicate(timeout=30)
        except subprocess.TimeoutExpired:
            process.kill()
            process.communicate()
            raise
        if error is None:
            assert process.returncode == 0, (process.args, stderr.decode(errors="replace"))
        else:
            assert process.returncode > 0 and error.encode() in stderr, (
                process.args, process.returncode, stderr.decode(errors="replace"),
            )
        return stdout

    def run(tool, *args, env=env, error=None):
        with start(tool, *args, env=env, capture=True) as process:
            return finish(process, error)

    def ikey(*args, **kwargs):
        return run("ikey", "--wallet", "ceremony.ikeyw", *args, **kwargs)

    def identity(*args):
        return ikey("id", "--non-interactive", *args, env=wallet_env)

    def auth(*args, **kwargs):
        return ikey("auth", *args, **kwargs)

    identity("new", "--file", "owner.key")
    identity("import", "owner", "--file", "owner.key")
    identity("new", "other", "--no-pq")
    owner = json.loads(identity("public", "wallet:owner", "--output", "owner.pub"))
    assert owner == json.loads((root / "owner.pub").read_bytes())
    namespace = owner["namespace"]
    owner_args = ("--identity", "owner", "--non-interactive", "--namespace", namespace)
    ci_keys = []
    for name in ("ci", "next-ci"):
        identity("new", "--file", f"{name}.key")
        public = json.loads(identity("public", f"file:{name}.key", "--role", "ci",
                                     "--output", f"{name}.pub"))
        assert public == json.loads((root / f"{name}.pub").read_bytes())
        assert public["role"] == "ci" and "namespace" not in public
        ci_keys.append(public["public_key"])

    first_args = ("--namespace", namespace, "--ci-public", "ci.pub",
                  "--authority-days", "365", "--ci-days", "180")
    # The authority CLI reads whole seconds at startup. Launch both together
    # and retry only if they cross a clock tick before comparing exact bytes.
    for attempt in range(5):
        file_record, wallet_record = f"file-{attempt}.cbor", f"wallet-{attempt}.cbor"
        with start("mjolnir-blob-authority", "first", "--owner-key-file", "owner.key",
                   *first_args, "--out", file_record, capture=True) as file_process:
            first = json.loads(auth("new", "--profile", "blob-publication",
                                    "--identity", "owner", "--non-interactive",
                                    *first_args, "--out", wallet_record, env=wallet_env))
            file_result = json.loads(finish(file_process))
        if first["issued"] != file_result["issued"]:
            continue
        assert (root / wallet_record).read_bytes() == (root / file_record).read_bytes()
        break
    else:
        raise RuntimeError("file and wallet authority commands did not share a timestamp")

    rotated = json.loads(auth("delegate", *owner_args, "--current", wallet_record,
                              "--ci-public", "next-ci.pub", "--ci-days", "180",
                              "--out", "rotate.cbor", env=wallet_env))
    revoked = json.loads(auth("revoke", *owner_args, "--current", "rotate.cbor",
                              "--public-key", ci_keys[0], "--emergency",
                              "--out", "revoke.cbor", env=wallet_env))

    records = []
    previous = ()
    for seq, (name, signed, delegates) in enumerate(
        ((wallet_record, first, ci_keys[:1]), ("rotate.cbor", rotated, ci_keys),
         ("revoke.cbor", revoked, ci_keys[1:])), start=1
    ):
        inspected = json.loads(auth("inspect", "--namespace", namespace, "--file", name,
                                    *previous))
        assert inspected.pop("checked_against_authority") == bool(previous)
        assert inspected == signed
        assert (inspected["kind"], inspected["seq"], inspected["signer"]) == (
            "authority", seq, owner["public_key"],
        )
        assert {d["public_key"] for d in inspected["delegates"]} == set(delegates)
        records.append(((root / name).read_bytes(), inspected["id"]))
        previous = ("--authority", name)

    # An otherwise well-formed authority with a modified Ed25519 signature.
    first_bytes = records[0][0]
    forged = first_bytes[:-1] + bytes([first_bytes[-1] ^ 1])
    (root / "forged.cbor").write_bytes(forged)
    auth("inspect", "--namespace", namespace, "--file", "forged.cbor",
         error="signature verification failed")

    for selection, credentials, reason in (
        ((), wallet_env, "--owner-key-file"),
        (("--identity", "missing"), wallet_env, "no other identity was tried"),
        (("--identity", "other"), wallet_env, "does not own the namespace"),
        (("--identity", "owner"), env, "no other identity was tried"),
    ):
        auth("new", *selection, "--non-interactive", *first_args, "--out", "refused.cbor",
             env=credentials, error=reason)
        assert not (root / "refused.cbor").exists()

    image = "edgebox.img.xz"
    commit = "0123456789abcdef0123456789abcdef01234567"
    payload = b"image"
    sha = hashlib.sha256(payload).hexdigest()
    (root / image).write_bytes(payload)
    (root / f"{image}.sha256").write_text(f"{sha}  {image}\n")
    (root / f"{image}.manifest").write_text(
        f"format_version=1\ngit_commit={commit}\nimage_sha256={sha}\nimage={image}\nprofiles=pi\n"
    )
    bundle = ("--authority", wallet_record, "--namespace", namespace, "--version", "1",
              "--build", "41", "--commit", commit, "--image", image,
              "--checksum", f"{image}.sha256", "--record", f"{image}.manifest",
              "--now", str(first["issued"]))
    ci = ("--identity", "file:ci.key", "--non-interactive")
    plan = json.loads(run("mjolnir", "publish", "plan", "--offline", *ci, *bundle))
    assert plan["network"] == "not contacted" and plan["namespace"] == namespace
    (root / "mjolnir.toml").write_text(
        f'[publish.edgebox]\nname = "edgebox-image"\nnamespace = "{namespace}"\n'
        f'authority = "{wallet_record}"\n[publish.edgebox.artifacts]\n'
        f'image = "{image}"\nchecksum = "{image}.sha256"\nmanifest = "{image}.manifest"\n'
    )
    named = json.loads(run("mjolnir", "publish", "plan", "edgebox", "--offline", *ci,
                           "--build", "41", "--version", "1", "--commit", commit,
                           "--now", str(first["issued"])))
    assert named["release_id"] == plan["release_id"]
    assert plan["release_id"] and plan["image_sha256"] == sha
    run("mjolnir", "publish", "release", "--execute", "--offline", *ci, *bundle,
        "--loopback", "--ingest", f"http://127.0.0.1:{INGEST_PORT}",
        "--public", f"http://127.0.0.1:{READ_PORT}", error="--execute conflicts with --offline")

    managed_replay(root, start, run, env, namespace, records, forged)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bin-dir", required=True, type=Path)
    args = parser.parse_args()
    if os.geteuid() == 0 or not __debug__:
        parser.error("run unprivileged with assertions enabled")
    binaries = args.bin_dir.resolve()
    for tool in ("ikey", "mjolnir-blob-authority", "mjolnir-blob-publish",
                 "mjolnir-blob-managed", "mjolnir"):
        path = binaries / tool
        if path.is_symlink() or not path.is_file() or not os.access(path, os.X_OK):
            parser.error(f"expected a regular executable at {path}")
    os.umask(0o077)
    with tempfile.TemporaryDirectory(prefix="check-ikey-ceremony-") as directory:
        ceremony(Path(directory).resolve(), binaries)
    print("Disposable identity, signer parity, offline refusal and managed replay passed.")


if __name__ == "__main__":
    main()
