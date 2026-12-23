# SPDX-License-Identifier: AGPL-3.0-or-later
# Copyright (C) 2026 World Tree Network Foundation and the Mjolnir contributors

"""Run the unchanged legacy public handler against the generated test artifacts."""

import http.client
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import threading

RECORD = "f070b7f:infrastructure/raspi/image/serve/image-http"
POINTER_FIELDS = (
    "image_hash", "sha_hash", "manifest_hash", "sha256", "bytes", "image_name", "git_commit",
)
FILES = ("/edgebox/latest.img.xz", "/edgebox/latest.sha256", "/edgebox/latest.manifest")
PATHS = ("/health", "/edgebox/latest", *FILES)


def request(address, method, path):
    conn = http.client.HTTPConnection(address, timeout=5)
    try:
        conn.request(method, path, headers={"Host": "downloads.vm.worldtree.network"})
        response = conn.getresponse()
        return response.status, {k.lower(): v for k, v in response.getheaders()}, response.read()
    finally:
        conn.close()


def compare(old, new, path, base):
    method, path = path
    old_status, old_headers, old_body = request(old, method, path)
    new_status, new_headers, new_body = request(new, method, path)
    assert old_status == new_status, (method, path, old_status, new_status)
    if old_status != 200:
        return
    old_media = old_headers["content-type"]
    assert old_media == new_headers["content-type"], (method, path)
    if base != "/edgebox/latest":
        assert old_headers["content-length"] == new_headers["content-length"], (method, path)
        assert old_body == new_body, (method, path)
    if base in FILES:
        assert old_headers["content-disposition"] == new_headers["content-disposition"], (method, path)
        assert old_headers["cache-control"] == "public, max-age=300"
        assert new_headers["cache-control"] == "public, no-cache, no-transform"
        assert new_headers["etag"].startswith('"b3-')
        assert new_headers["x-content-type-options"] == "nosniff"
    if base == "/edgebox/latest":
        assert old_headers["cache-control"] == new_headers["cache-control"] == "no-cache"
        if method == "GET":
            legacy = json.loads(old_body)
            managed = json.loads(new_body)
            publication = managed.pop("publication")
            assert legacy == managed
            assert len(legacy) == 10
            for key, alias in zip(("download", "sha256_url", "manifest_url"), FILES):
                permanent_path = "/" + publication[key].split("/", 3)[3]
                assert request(new, "GET", permanent_path)[2] == request(new, "GET", alias)[2]
        else:
            assert not old_body and not new_body
            for address, headers in ((old, old_headers), (new, new_headers)):
                assert int(headers["content-length"]) == len(request(address, "GET", path)[2])


def main():
    checkout, managed, origin = sys.argv[1:]
    source = subprocess.check_output(["git", "-C", checkout, "show", RECORD])
    status, _, record = request(managed, "GET", "/edgebox/latest")
    assert status == 200
    record = json.loads(record)
    with tempfile.TemporaryDirectory(prefix="edgebox-parity-", dir=".") as temp:
        pointer = Path(temp) / "latest.json"
        os.environ.update(
            EDGEBOX_BLOB_DOOR=f"http://{managed}",
            EDGEBOX_IMAGE_PUBLIC=origin,
            EDGEBOX_POINTER_FILE=str(pointer),
        )
        module = {"__name__": "legacy_image_http"}
        exec(compile(source, RECORD, "exec"), module)
        with module["ThreadingHTTPServer"](("127.0.0.1", 0), module["PublicHandler"]) as server:
            thread = threading.Thread(target=server.serve_forever, daemon=True)
            thread.start()
            try:
                old = f"127.0.0.1:{server.server_port}"
                for path in PATHS:
                    if path != "/health":
                        assert request(old, "GET", path)[0] == 404
                pointer.write_text(json.dumps({key: record[key] for key in POINTER_FIELDS}))
                for base in PATHS:
                    for suffix in ("", "?ignored=yes"):
                        for method in ("GET", "HEAD", "POST"):
                            compare(old, managed, (method, base + suffix), base)
            finally:
                server.shutdown()
                thread.join()


if __name__ == "__main__":
    main()
