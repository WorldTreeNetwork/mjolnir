#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Call-page artifact archive (C3 server review R2).

  artifact.py pack <page-dir> <out.tar>
      Deterministic tar of a finalized page directory: sorted members, regular files and
      directories only, uid/gid 0, mtime 0, modes 0644/0755, no names, PAX format.

  artifact.py stage <artifact-dir> <dest>
      Verify an artifact produced by scripts/produce-artifact.sh and extract its page into a NEW
      directory <dest> (which must not exist): SHA256SUMS covers the archive and provenance; the
      provenance archive digest and name match; every member is a regular file or directory with
      a safe relative name (no absolute path, `..`, link, device or duplicate); the extracted
      manifest's sha256 equals the provenance. Any failure exits 1 and leaves no <dest>.
"""
import hashlib
import io
import json
import os
import re
import shutil
import sys
import tarfile

SAFE = re.compile(r"\A[A-Za-z0-9_][A-Za-z0-9._-]*\Z")
MAX_MEMBERS = 512
MAX_BYTES = 64 * 1024 * 1024


def die(msg):
    print(f"artifact: {msg}", file=sys.stderr)
    sys.exit(1)


def sha(b):
    return hashlib.sha256(b).hexdigest()


def pack(src, out):
    entries = []
    for root, dirs, files in os.walk(src):
        dirs.sort()
        for n in sorted(dirs + files):
            p = os.path.join(root, n)
            if os.path.islink(p):
                die(f"link refused: {p}")
            entries.append(os.path.relpath(p, src).replace(os.sep, "/"))
    with tarfile.open(out, "w", format=tarfile.PAX_FORMAT) as t:
        for rel in sorted(entries):
            p = os.path.join(src, rel)
            info = tarfile.TarInfo(rel)
            info.uid = info.gid = 0
            info.uname = info.gname = ""
            info.mtime = 0
            if os.path.isdir(p):
                info.type, info.mode = tarfile.DIRTYPE, 0o755
                t.addfile(info)
            elif os.path.isfile(p):
                with open(p, "rb") as f:
                    data = f.read()
                info.size, info.mode = len(data), 0o644
                t.addfile(info, io.BytesIO(data))
            else:
                die(f"non-regular refused: {rel}")


def stage(art, dest):
    if os.path.lexists(dest):
        die(f"{dest} exists; staging needs a new directory")
    sums = {}
    with open(os.path.join(art, "SHA256SUMS")) as f:
        for line in f:
            digest, name = line.rstrip("\n").split("  ", 1)
            sums[name] = digest
    for name in ("provenance.json",):
        if name not in sums:
            die(f"SHA256SUMS lacks {name}")
    prov_bytes = open(os.path.join(art, "provenance.json"), "rb").read()
    if sha(prov_bytes) != sums["provenance.json"]:
        die("provenance.json does not match SHA256SUMS")
    prov = json.loads(prov_bytes)
    if prov.get("schema") != "mjolnir-call-artifact/1":
        die("provenance schema invalid")
    name = prov["archive"]["name"]
    if not re.fullmatch(r"call-page-[0-9a-f]{16,64}\.tar", name) or sums.get(name) != prov["archive"]["sha256"]:
        die("archive name/digest not covered by SHA256SUMS")
    data = open(os.path.join(art, name), "rb").read()
    if sha(data) != prov["archive"]["sha256"] or len(data) != prov["archive"]["size"]:
        die("archive digest mismatch")

    tmp = f"{dest}.staging-{os.getpid()}"
    os.makedirs(tmp, mode=0o755)
    try:
        seen, total = set(), 0
        with tarfile.open(fileobj=io.BytesIO(data), mode="r:") as t:
            members = t.getmembers()
            if len(members) > MAX_MEMBERS:
                die("too many members")
            for m in members:
                parts = m.name.split("/")
                if m.name in seen or not all(SAFE.match(p) for p in parts):
                    die(f"unsafe member name {m.name!r}")
                seen.add(m.name)
                target = os.path.join(tmp, *parts)
                if m.isdir():
                    os.makedirs(target, mode=0o755, exist_ok=True)
                elif m.isfile():
                    total += m.size
                    if total > MAX_BYTES:
                        die("archive too large")
                    os.makedirs(os.path.dirname(target), mode=0o755, exist_ok=True)
                    with open(target, "xb") as f:
                        f.write(t.extractfile(m).read())
                    os.chmod(target, 0o644)
                else:
                    die(f"non-regular member refused: {m.name!r}")
        manifest = open(os.path.join(tmp, "manifest.json"), "rb").read()
        if sha(manifest) != prov["page"]["manifest_sha256"]:
            die("manifest does not match provenance")
        if json.loads(manifest).get("build_id") != prov["page"]["build_id"]:
            die("build id does not match provenance")
        os.rename(tmp, dest)
    finally:
        if os.path.lexists(tmp):
            shutil.rmtree(tmp)
    print(f"artifact: staged build {prov['page']['build_id']} from {prov['mjolnir']['rev'][:12]} -> {dest}")


def main(argv):
    if argv[:1] == ["pack"] and len(argv) == 3:
        pack(argv[1], argv[2])
    elif argv[:1] == ["stage"] and len(argv) == 3:
        stage(argv[1], argv[2])
    else:
        die("usage: artifact.py pack <page-dir> <out.tar> | stage <artifact-dir> <dest>")


if __name__ == "__main__":
    main(sys.argv[1:])
