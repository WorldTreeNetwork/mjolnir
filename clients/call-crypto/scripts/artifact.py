#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Call-page artifact archive (C3 server review R2).

  artifact.py pack <page-dir> <out.tar>
      Deterministic tar of a finalized page directory: sorted members, regular files and
      directories only, uid/gid 0, mtime 0, modes 0644/0755, no names, PAX format.

  artifact.py stage <artifact-dir> <dest> --expect-provenance-sha256 <hex> --repo <root> [--record <file>]
      Verify an artifact produced by scripts/produce-artifact.sh and extract its page into a NEW
      private directory <dest> (which must not exist; directories 0700, files 0600):
        * provenance.json's sha256 equals the EXPECTED digest, which the release caller supplies
          separately from the artifact directory (review 47dd4bcc F2): the directory's own
          SHA256SUMS is a consistency check, not the anchor;
        * provenance is strictly the mjolnir-call-artifact/1 schema (exact keys) and carries the
          pins in producer-pins.json: moq pin and bun.lock digest, bun version/ZIP/binary and node
          version/binary for a platform with a full production pin, install.tree == "pinned" with
          that platform's tree digest. `recorded-unpinned` (PRODUCER_RECORD_TREE) is refused;
        * mjolnir.sources_sha256 equals the extracted manifest's graph.sources_sha256 AND the
          sources of <root> (the release source tree); the manifest's moq pin is the pin;
        * the archive matches provenance (name, digest, size); every member is a regular file or
          directory with a safe relative name (no absolute path, `..`, link, device, duplicate);
          the extracted manifest's sha256 and build id equal the provenance.
      --record writes what was verified (build id, provenance and manifest digests, archive name
      and digest) to a NEW file as JSON, from the bytes that were checked. A caller that needs the
      archive name takes it from there, never from a second read of provenance.json (call
      delivery review 2026-12-26, finding 6).
      Any failure exits 1 and leaves no <dest>. This is not an atomic no-follow ingest: <dest>'s
      parent must be a real directory owned by the caller, and the caller keeps <dest> private
      and unchanged until it is compiled (scripts/build-release.sh compares `digest` around the
      compile).

  artifact.py digest <dir>
      sha256 over every path under <dir> with its type, mode and, for files, content sha256
      (lstat; links are reported as links, never followed).
"""
import hashlib
import importlib.util
import io
import json
import os
import re
import shutil
import stat
import sys
import tarfile

SAFE = re.compile(r"\A[A-Za-z0-9_][A-Za-z0-9._-]*\Z")
MAX_MEMBERS = 512
MAX_BYTES = 64 * 1024 * 1024
HERE = os.path.dirname(os.path.abspath(__file__))
HEX64 = re.compile(r"\A[0-9a-f]{64}\Z")
HEX40 = re.compile(r"\A[0-9a-f]{40}\Z")
SCHEMA = {
    "schema": None,
    "mjolnir": {"rev", "tree", "sources_sha256"},
    "moq": {"pin", "bun_lock_sha256"},
    "tools": {"bun", "node"},
    "install": {"tree", "node_modules_manifest_sha256", "files", "links", "packages"},
    "page": {"build_id", "manifest_sha256"},
    "archive": {"name", "sha256", "size"},
}
PRODUCTION = ("bun_zip_sha256", "bun_binary_sha256", "node_binary_sha256", "tree_sha256")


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


def load_pins():
    with open(os.path.join(HERE, "producer-pins.json")) as f:
        pins = json.load(f)
    if pins.get("schema") != "mjolnir-call-producer-pins/1":
        die("producer-pins.json schema invalid")
    return pins


def sources_sha(repo):
    spec = importlib.util.spec_from_file_location("check_page", os.path.join(HERE, "check-page.py"))
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod.sources_sha(repo)


def read_regular(path):
    """Contents of a regular file that is not a link (lstat, then O_NOFOLLOW open, then fstat
    must be the same object). Not a substitute for a private directory."""
    st = os.lstat(path)
    if not stat.S_ISREG(st.st_mode):
        die(f"not a regular file: {os.path.basename(path)}")
    fd = os.open(path, os.O_RDONLY | getattr(os, "O_NOFOLLOW", 0))
    try:
        fst = os.fstat(fd)
        if (fst.st_dev, fst.st_ino) != (st.st_dev, st.st_ino):
            die(f"{os.path.basename(path)} changed while opening")
        with os.fdopen(fd, "rb") as f:
            fd = None
            return f.read()
    finally:
        if fd is not None:
            os.close(fd)


def validate_provenance(prov, repo):
    """Strict schema + pins (review 47dd4bcc F2). Returns the manifest-facing fields."""
    pins = load_pins()
    if set(prov) != set(SCHEMA) or prov["schema"] != "mjolnir-call-artifact/1":
        die("provenance schema invalid (keys or schema id)")
    for k, keys in SCHEMA.items():
        if keys is not None and (not isinstance(prov[k], dict) or set(prov[k]) != keys):
            die(f"provenance.{k} keys invalid")
    m, moq, tools, inst = prov["mjolnir"], prov["moq"], prov["tools"], prov["install"]
    if not (isinstance(m["rev"], str) and HEX40.match(m["rev"]) and isinstance(m["tree"], str) and HEX40.match(m["tree"])):
        die("provenance mjolnir rev/tree are not git object ids")
    if set(m["rev"]) == {"0"} or set(m["tree"]) == {"0"}:
        die("provenance mjolnir rev/tree are null object ids")
    if moq != pins["moq"]:
        die("provenance moq pin/bun.lock digest are not the pinned ones")
    bun, node = tools["bun"], tools["node"]
    if not isinstance(bun, dict) or set(bun) != {"version", "platform", "zip_sha256", "binary_sha256"}:
        die("provenance tools.bun keys invalid")
    if not isinstance(node, dict) or set(node) != {"version", "binary_sha256"}:
        die("provenance tools.node keys invalid")
    if inst["tree"] != "pinned":
        die(f"provenance install.tree is {inst['tree']!r}: only a pinned dependency tree is a production artifact")
    plat = pins["platforms"].get(bun["platform"])
    if not plat or not all(k in plat for k in PRODUCTION):
        die(f"platform {bun['platform']!r} has no full production pin (bun binary, node binary, tree)")
    want = {
        "bun version": (bun["version"], pins["bun_version"]),
        "bun zip": (bun["zip_sha256"], plat["bun_zip_sha256"]),
        "bun binary": (bun["binary_sha256"], plat["bun_binary_sha256"]),
        "node version": (node["version"], pins["node_version"]),
        "node binary": (node["binary_sha256"], plat["node_binary_sha256"]),
        "dependency tree": (inst["node_modules_manifest_sha256"], plat["tree_sha256"]),
    }
    for label, (got, pinned) in want.items():
        if got != pinned:
            die(f"provenance {label} is not the pinned value")
    for k in ("files", "links"):
        if not isinstance(inst[k], int) or isinstance(inst[k], bool) or inst[k] < 0:
            die(f"provenance install.{k} invalid")
    if not isinstance(inst["packages"], list):
        die("provenance install.packages invalid")
    current = sources_sha(repo)
    if m["sources_sha256"] != current:
        die(f"provenance sources {str(m['sources_sha256'])[:12]} are not the release tree's sources {current[:12]}")
    return pins


def stage(art, dest, expect, repo, record=None):
    if record is not None and os.path.lexists(record):
        die(f"{record} exists; the record needs a new file")
    if not (isinstance(expect, str) and HEX64.match(expect)):
        die("an expected provenance sha256 (64 lowercase hex, supplied by the release caller) is required")
    if os.path.lexists(dest):
        die(f"{dest} exists; staging needs a new directory")
    parent = os.path.dirname(os.path.abspath(dest))
    pst = os.lstat(parent)
    if not stat.S_ISDIR(pst.st_mode) or pst.st_uid != os.geteuid() or pst.st_mode & 0o022:
        die("destination parent must be a real directory owned by the caller, not group/other writable")
    prov_bytes = read_regular(os.path.join(art, "provenance.json"))
    if sha(prov_bytes) != expect:
        die("provenance.json is not the expected artifact (sha256 differs from the caller's expectation)")
    sums = {}
    for line in read_regular(os.path.join(art, "SHA256SUMS")).decode().splitlines():
        digest, name = line.split("  ", 1)
        sums[name] = digest
    if sums.get("provenance.json") != expect:
        die("SHA256SUMS does not cover the expected provenance.json")
    prov = json.loads(prov_bytes)
    pins = validate_provenance(prov, repo)
    name, size, adigest = prov["archive"]["name"], prov["archive"]["size"], prov["archive"]["sha256"]
    if not (isinstance(name, str) and re.fullmatch(r"call-page-[0-9a-f]{16,64}\.tar", name)) or sums.get(name) != adigest:
        die("archive name/digest not covered by SHA256SUMS")
    data = read_regular(os.path.join(art, name))
    if sha(data) != adigest or len(data) != size:
        die("archive digest mismatch")

    tmp = f"{dest}.staging-{os.getpid()}"
    os.mkdir(tmp, 0o700)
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
                    os.makedirs(target, mode=0o700, exist_ok=True)
                elif m.isfile():
                    total += m.size
                    if total > MAX_BYTES:
                        die("archive too large")
                    os.makedirs(os.path.dirname(target), mode=0o700, exist_ok=True)
                    fd = os.open(target, os.O_WRONLY | os.O_CREAT | os.O_EXCL | getattr(os, "O_NOFOLLOW", 0), 0o600)
                    with os.fdopen(fd, "wb") as f:
                        f.write(t.extractfile(m).read())
                else:
                    die(f"non-regular member refused: {m.name!r}")
        manifest = read_regular(os.path.join(tmp, "manifest.json"))
        if sha(manifest) != prov["page"]["manifest_sha256"]:
            die("manifest does not match provenance")
        man = json.loads(manifest)
        if man.get("build_id") != prov["page"]["build_id"]:
            die("build id does not match provenance")
        graph = man.get("graph") or {}
        if graph.get("sources_sha256") != prov["mjolnir"]["sources_sha256"] or graph.get("moq_pin") != pins["moq"]["pin"]:
            die("manifest sources/moq pin do not match provenance")
        if record is not None:
            facts = {"build_id": prov["page"]["build_id"], "provenance_sha256": expect,
                     "manifest_sha256": prov["page"]["manifest_sha256"], "archive_name": name, "archive_sha256": adigest}
            fd = os.open(record, os.O_WRONLY | os.O_CREAT | os.O_EXCL | getattr(os, "O_NOFOLLOW", 0), 0o600)
            with os.fdopen(fd, "w") as f:
                json.dump(facts, f, sort_keys=True)
        try:
            os.rename(tmp, dest)
        except OSError:
            if record is not None:
                os.unlink(record)
            raise
    finally:
        if os.path.lexists(tmp):
            shutil.rmtree(tmp)
    print(f"artifact: staged build {prov['page']['build_id']} from {prov['mjolnir']['rev'][:12]} "
          f"(provenance {expect[:12]}, {prov['tools']['bun']['platform']} pinned) -> {dest}")


def digest(d):
    h = hashlib.sha256()
    for root, dirs, files in os.walk(d):
        dirs.sort()
        for n in sorted(dirs + files):
            p = os.path.join(root, n)
            st = os.lstat(p)
            rel = os.path.relpath(p, d)
            kind = "l" if stat.S_ISLNK(st.st_mode) else "d" if stat.S_ISDIR(st.st_mode) else "f" if stat.S_ISREG(st.st_mode) else "o"
            body = sha(read_regular(p)) if kind == "f" else (os.readlink(p) if kind == "l" else "")
            h.update(f"{rel}\0{kind}\0{stat.S_IMODE(st.st_mode):o}\0{st.st_uid}\0{body}\n".encode())
    print(h.hexdigest())


def main(argv):
    if argv[:1] == ["pack"] and len(argv) == 3:
        pack(argv[1], argv[2])
    elif argv[:1] == ["stage"] and len(argv) == 7 and argv[3] == "--expect-provenance-sha256" and argv[5] == "--repo":
        stage(argv[1], argv[2], argv[4], argv[6])
    elif (argv[:1] == ["stage"] and len(argv) == 9 and argv[3] == "--expect-provenance-sha256" and argv[5] == "--repo"
          and argv[7] == "--record"):
        stage(argv[1], argv[2], argv[4], argv[6], argv[8])
    elif argv[:1] == ["digest"] and len(argv) == 2:
        digest(argv[1])
    else:
        die("usage: artifact.py pack <page-dir> <out.tar> | "
            "stage <artifact-dir> <dest> --expect-provenance-sha256 <hex> --repo <root> [--record <file>] | digest <dir>")


if __name__ == "__main__":
    main(sys.argv[1:])
