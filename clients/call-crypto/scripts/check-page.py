#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Release-input check for the protected call page (amendment §4).

  check-page.py <dir> --repo <repo> [--require]   verify a built page directory
  check-page.py --sources <repo>                  print the source-graph sha256

A present page must be closed (every file manifested, regular, size and sha256 equal, nothing
extra), carry the expected moq pin, have a valid header policy, and have been built from the
CURRENT sources (sources_sha256). Any failure exits 1, so the release refuses a stale or broken
page. An absent page passes only without --require (MJOLNIR_REQUIRE_CALL_PAGE=1 also requires it):
the release then contains no call page and the controller serves no call route.
"""
import hashlib
import json
import os
import re
import stat
import sys

# One policy schema, identical to page/policy.mjs validateHeaders and lib/mjolnir/call_page.ex
# headers/1; all three are checked against page/headers-vectors.json (C3 server/build review R6).
_COMMON = sorted(["Content-Security-Policy", "Cross-Origin-Opener-Policy", "Cross-Origin-Resource-Policy",
                  "Permissions-Policy", "Referrer-Policy", "X-Content-Type-Options"])
_FIXED = {"Referrer-Policy": "no-referrer", "X-Content-Type-Options": "nosniff",
          "Cross-Origin-Opener-Policy": "same-origin", "Cross-Origin-Resource-Policy": "same-origin"}
_CACHE = {"shell": "no-store", "asset": "public, max-age=31536000, immutable"}
_FEATURES = ["camera", "display-capture", "microphone"]
_CSP = {  # directive -> (allowed sources, exact?)
    "default-src": (["'none'"], True), "script-src": (["'self'"], True), "worker-src": (["'self'"], True),
    "style-src": (["'self'"], True), "img-src": (["'self'"], False),
    "media-src": (["'self'", "blob:", "mediastream:"], False), "connect-src": (["{relays}"], True),
    "frame-ancestors": (["'none'"], True), "base-uri": (["'none'"], True), "form-action": (["'none'"], True),
}


def _csp_ok(csp):
    seen = set()
    for part in csp.split(";"):
        toks = [t for t in part.strip().split(" ") if t]
        if not toks:
            continue
        name, srcs = toks[0], toks[1:]
        rule = _CSP.get(name)
        if rule is None or name in seen or not srcs or len(set(srcs)) != len(srcs):
            return False
        seen.add(name)
        allowed, exact = rule
        if not all(x in allowed for x in srcs) or (exact and len(srcs) != len(allowed)):
            return False
    return len(seen) == len(_CSP)


def _permissions_ok(v):
    feats = []
    for item in (x.strip() for x in v.split(",")):
        m = re.fullmatch(r"([a-z-]+)=\((self)?\)", item)
        if not m:
            return False
        feats.append(m.group(1))
    return sorted(feats) == _FEATURES


def header_policy(spec):
    """'ok', 'headers_invalid' or 'headers_unsafe' for a security-headers.json document."""
    obj = lambda o: isinstance(o, dict)
    if not obj(spec) or sorted(spec) != ["asset", "common", "schema", "shell"] or spec.get("schema") != "mjolnir-call-headers/1":
        return "headers_invalid"
    c, sh, a = spec["common"], spec["shell"], spec["asset"]
    if not (obj(c) and obj(sh) and obj(a)) or sorted(c) != _COMMON or list(sh) != ["Cache-Control"] or list(a) != ["Cache-Control"]:
        return "headers_invalid"
    for m in (c, sh, a):
        for v in m.values():
            if not isinstance(v, str) or not re.fullmatch(r"[\x20-\x7e]+", v):
                return "headers_invalid"
    if any(c[k] != v for k, v in _FIXED.items()) or sh["Cache-Control"] != _CACHE["shell"] or a["Cache-Control"] != _CACHE["asset"]:
        return "headers_invalid"
    if not _permissions_ok(c["Permissions-Policy"]):
        return "headers_invalid"
    return "ok" if _csp_ok(c["Content-Security-Policy"]) else "headers_unsafe"

PIN = "4a6f522483168ace392718d68b58a402533c897d"
NAME = re.compile(r"\A[A-Za-z0-9_-][A-Za-z0-9._-]{0,127}\Z")
BUILD_ID = re.compile(r"\A[0-9a-f]{16,64}\Z")
TYPES = {"text/javascript", "text/css", "application/json", "text/plain", "image/svg+xml", "image/png", "font/woff2"}


def sha(b):
    return hashlib.sha256(b).hexdigest()


def sources_sha(repo):
    """Hash of every input that shapes the bundle: the page, the call modules, the bridge/policy
    modules it imports, and the build tooling. Tests and fixtures are excluded."""
    base = os.path.join(repo, "clients", "call-crypto")
    picked = []
    for sub in ("page", "call"):
        d = os.path.join(base, sub)
        for n in sorted(os.listdir(d)):
            p = os.path.join(d, n)
            if n == "node_modules" or n.endswith((".test.ts", ".test.mjs")) or not os.path.isfile(p) or os.path.islink(p):
                continue
            picked.append(f"{sub}/{n}")
    for n in sorted(os.listdir(base)):
        p = os.path.join(base, n)
        if n.endswith(".ts") and not n.endswith(".test.ts") and os.path.isfile(p) and n not in ("pinned-support.ts", "test-writable-signal.ts"):
            picked.append(n)
    picked += ["scripts/build-page.sh", "scripts/check-page.py"]
    h = hashlib.sha256()
    for rel in sorted(picked):
        with open(os.path.join(base, rel), "rb") as f:
            h.update(f"{rel}\0{sha(f.read())}\n".encode())
    return h.hexdigest()


def regular(path):
    st = os.lstat(path)
    if not stat.S_ISREG(st.st_mode):
        raise SystemExit(f"check-page: not a regular file: {path}")
    with open(path, "rb") as f:
        return f.read()


def verify(d, entry, label):
    b = regular(d)
    if len(b) != entry.get("size") or sha(b) != entry.get("sha256"):
        raise SystemExit(f"check-page: {label} size/sha256 mismatch")
    return b


TEXT = (".js", ".css", ".html", ".json")


def canonical_build_id(d, bid, names):
    base, placeholder = f"/call/assets/{bid}/".encode(), b"/call/assets/__MJOLNIR_BUILD_ID__/"

    def unsub(b, name):
        return b.replace(base, placeholder) if name.endswith(TEXT) else b

    line = lambda n, b: f"{n}\0{sha(b)}\n"
    parts = [line(n, unsub(regular(os.path.join(d, "assets", bid, n)), n)) for n in names]
    parts.append(line("index.html", unsub(regular(os.path.join(d, "index.html")), "index.html")))
    return sha("".join(parts).encode())[:20]


def check(d, repo):
    m = json.loads(regular(os.path.join(d, "manifest.json")))
    if m.get("schema") != "mjolnir-call-manifest/1" or not BUILD_ID.match(m.get("build_id", "")):
        raise SystemExit("check-page: manifest schema/build_id invalid")
    bid = m["build_id"]
    g = m.get("graph", {})
    if g.get("moq_pin") != PIN:
        raise SystemExit(f"check-page: built from moq {g.get('moq_pin')}, expected {PIN}")
    want = sources_sha(repo)
    if g.get("sources_sha256") != want:
        raise SystemExit(f"check-page: STALE page: built from sources {g.get('sources_sha256')}, current {want}; rebuild with scripts/build-page.sh")
    verify(os.path.join(d, "index.html"), m["shell"], "shell")
    hdr = json.loads(verify(os.path.join(d, "security-headers.json"), m["headers"], "headers"))
    verdict = header_policy(hdr)
    if verdict != "ok":
        raise SystemExit(f"check-page: header policy {verdict.removeprefix('headers_')}")
    names = set()
    for a in m.get("assets", []):
        n = a.get("name", "")
        if not NAME.match(n) or ".." in n or n in names or a.get("type") not in TYPES:
            raise SystemExit(f"check-page: bad asset entry {n!r}")
        names.add(n)
        verify(os.path.join(d, "assets", bid, n), a, n)
    if "index.js" not in names:
        raise SystemExit("check-page: no index.js entry")
    # Canonical build id (review R3): finalize hashes the PLACEHOLDER form of every emitted file
    # (sorted by name) plus the shell, takes 20 hex digits, then substitutes the versioned base.
    # Reverse the substitution and re-derive it: a set changed together with its manifest
    # entries no longer matches its own id. (Integrity of the set, not a signature.)
    if canonical_build_id(d, bid, sorted(names)) != bid:
        raise SystemExit(f"check-page: build id {bid} is not the canonical id of these bytes")
    # Closed: nothing on disk beyond the manifest.
    expected = {"manifest.json", "index.html", "security-headers.json"} | {f"assets/{bid}/{n}" for n in names}
    found = set()
    for root, dirs, files in os.walk(d):
        for n in dirs + files:
            p = os.path.join(root, n)
            if os.path.islink(p):
                raise SystemExit(f"check-page: symlink {p}")
        for n in files:
            found.add(os.path.relpath(os.path.join(root, n), d).replace(os.sep, "/"))
    extra = found - expected
    if extra:
        raise SystemExit(f"check-page: unmanifested files: {sorted(extra)[:5]}")
    print(f"check-page: OK build {bid}, {len(names)} assets, sources {want[:12]}")


def main(argv):
    if argv[:1] == ["--sources"]:
        print(sources_sha(argv[1]))
        return
    d = argv[0]
    repo = argv[argv.index("--repo") + 1]
    require = "--require" in argv or os.environ.get("MJOLNIR_REQUIRE_CALL_PAGE") == "1"
    if not os.path.lexists(d):
        if require:
            raise SystemExit(f"check-page: {d} missing and a call page is required")
        print(f"check-page: no call page at {d}; the release serves no call route")
        return
    check(d, repo)


if __name__ == "__main__":
    main(sys.argv[1:])
